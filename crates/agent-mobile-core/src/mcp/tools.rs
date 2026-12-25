//! Typed device-tool layer (ADR 0009 decisions 4–8): registry with schemas,
//! argument validation, policy enforcement, observation identity and the
//! mapping from daemon results to structured outputs and error codes.

use super::backend::Backend;
use super::policy::{Policy, Tier};
use crate::device::ControlNode;
use crate::snapshot::SnapshotData;
use base64::Engine;
use once_cell::sync::Lazy;
use parking_lot::Mutex;
use serde::Deserialize;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const CONTRACT_VERSION: &str = "1.0.0-alpha.1";
pub const ERROR_CODES: [&str; 8] = [
    "STALE_OBSERVATION",
    "AMBIGUOUS_TARGET",
    "NOT_FOUND",
    "POLICY_DENIED",
    "DEVICE_UNAVAILABLE",
    "DEVICE_BUSY",
    "TIMEOUT",
    "INDETERMINATE",
];
const WAIT_FOR_MAX_MS: u64 = 30_000;
const LOGCAT_MAX_LINES: u64 = 2_000;
const CLEAR_MAX_CHARS: usize = 200;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolError {
    pub code: &'static str,
    pub message: String,
    /// Structured context such as completed batch steps.
    pub details: Option<Value>,
}

impl ToolError {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            details: None,
        }
    }
    fn denied(tool: &str) -> Self {
        Self::new(
            "POLICY_DENIED",
            format!("tool {tool} is not permitted by the active profile"),
        )
    }
    pub fn to_json(&self) -> Value {
        let mut value = json!({ "code": self.code, "message": self.message });
        if let Some(details) = &self.details {
            value["details"] = details.clone();
        }
        value
    }
}

#[derive(Debug)]
pub enum CallError {
    UnknownTool(String),
    InvalidParams(String),
    Tool(ToolError),
}

impl From<ToolError> for CallError {
    fn from(error: ToolError) -> Self {
        Self::Tool(error)
    }
}

pub struct ImageBlock {
    pub data_base64: String,
    pub mime_type: String,
}

pub struct ToolOutput {
    pub structured: Value,
    pub image: Option<ImageBlock>,
}

impl ToolOutput {
    fn data(structured: Value) -> Self {
        Self {
            structured,
            image: None,
        }
    }
}

pub struct ToolSpec {
    pub name: &'static str,
    pub description: &'static str,
    pub tier: Tier,
    pub input_schema: Value,
    pub output_schema: Value,
    pub annotations: Value,
}

// ----- schema helpers -------------------------------------------------------

fn obj(properties: Value, required: &[&str]) -> Value {
    json!({
        "type": "object",
        "properties": properties,
        "required": required,
        "additionalProperties": false,
    })
}

fn string(description: &str) -> Value {
    json!({ "type": "string", "description": description })
}

fn integer(description: &str, min: i64, max: i64) -> Value {
    json!({ "type": "integer", "description": description, "minimum": min, "maximum": max })
}

fn boolean(description: &str) -> Value {
    json!({ "type": "boolean", "description": description })
}

fn annotations(read_only: bool, destructive: bool, idempotent: bool) -> Value {
    json!({
        "readOnlyHint": read_only,
        "destructiveHint": destructive,
        "idempotentHint": idempotent,
        "openWorldHint": false,
    })
}

fn locator_schema() -> Value {
    json!({
        "type": "object",
        "description": "Semantic locator; must match exactly one node in a fresh snapshot.",
        "properties": {
            "resource_id": string("Exact resource id."),
            "text": string("Exact visible text."),
            "content_desc": string("Exact content description."),
            "role": string("Class name suffix, e.g. Button or EditText."),
        },
        "additionalProperties": false,
        "minProperties": 1,
    })
}

fn target_schema() -> Value {
    json!({
        "type": "object",
        "description": "Exactly one of: {observation_id, ref} from the current snapshot; {locator}; or {x, y} device pixels.",
        "properties": {
            "observation_id": string("observation_id returned by the snapshot that produced ref."),
            "ref": { "type": "string", "pattern": "^@?e[0-9]+$", "description": "Ref like @e12." },
            "locator": locator_schema(),
            "x": integer("Device pixel x.", 0, 100_000),
            "y": integer("Device pixel y.", 0, 100_000),
        },
        "additionalProperties": false,
    })
}

fn action_output() -> Value {
    json!({
        "type": "object",
        "properties": {
            "action_id": string("Host-side action identifier."),
            "status": { "type": "string", "enum": ["confirmed"] },
            "x": { "type": "integer" },
            "y": { "type": "integer" },
        },
        "required": ["action_id", "status"],
    })
}

fn node_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "ref": { "type": "string" },
            "depth": { "type": "integer" },
            "role": { "type": ["string", "null"] },
            "name": { "type": ["string", "null"] },
            "label": { "type": ["string", "null"], "description": "name, or descendant text for unnamed clickable containers." },
            "resource_id": { "type": ["string", "null"] },
            "content_desc": { "type": ["string", "null"] },
            "bounds": { "type": ["object", "null"] },
            "clickable": { "type": "boolean" },
            "enabled": { "type": "boolean" },
            "checked": { "type": ["boolean", "null"] },
        },
        "required": ["ref", "depth", "clickable", "enabled"],
    })
}

fn snapshot_output() -> Value {
    json!({
        "type": "object",
        "properties": {
            "observation_id": { "type": "string" },
            "foreground": { "type": ["object", "null"] },
            "node_count": { "type": "integer" },
            "returned": { "type": "integer" },
            "truncated": { "type": "boolean" },
            "nodes": { "type": "array", "items": node_schema() },
        },
        "required": ["observation_id", "node_count", "returned", "truncated", "nodes"],
    })
}

fn ok_output(extra: Value) -> Value {
    let mut properties = json!({ "ok": { "type": "boolean" } });
    if let (Some(base), Some(add)) = (properties.as_object_mut(), extra.as_object()) {
        for (key, value) in add {
            base.insert(key.clone(), value.clone());
        }
    }
    json!({ "type": "object", "properties": properties, "required": ["ok"] })
}

static REGISTRY: Lazy<Vec<ToolSpec>> = Lazy::new(|| {
    vec![
        ToolSpec {
            name: "device_info",
            description: "Describe the bound device, the active capability profile and the contract version.",
            tier: Tier::Observe,
            input_schema: obj(json!({}), &[]),
            output_schema: json!({
                "type": "object",
                "properties": {
                    "serial": { "type": "string" },
                    "session": { "type": "string" },
                    "contract_version": { "type": "string" },
                    "profile": { "type": "string" },
                    "allow_shell": { "type": "boolean" },
                    "host_root": { "type": ["string", "null"] },
                    "device_ready": { "type": "boolean" },
                },
                "required": ["serial", "contract_version", "profile", "device_ready"],
            }),
            annotations: annotations(true, false, true),
        },
        ToolSpec {
            name: "snapshot",
            description: "Read the current accessibility tree. Returns observation_id and refs. Refs are valid only with this observation_id; re-snapshot after every input. Prefer this over screenshot.",
            tier: Tier::Observe,
            input_schema: obj(
                json!({
                    "interactive_only": boolean("Keep only clickable nodes and text fields."),
                    "max_nodes": integer("Cap on returned nodes (default 200).", 1, 2000),
                    "filter": locator_schema(),
                }),
                &[],
            ),
            output_schema: snapshot_output(),
            annotations: annotations(true, false, true),
        },
        ToolSpec {
            name: "screenshot",
            description: "Capture the screen as an inline image. Use only when the tree is insufficient. max_size is best effort; the result states original and returned dimensions so coordinates can be scaled.",
            tier: Tier::Observe,
            input_schema: obj(
                json!({ "max_size": integer("Longest edge in pixels (best effort).", 128, 4096) }),
                &[],
            ),
            output_schema: json!({
                "type": "object",
                "properties": {
                    "mime_type": { "type": "string" },
                    "width": { "type": "integer" },
                    "height": { "type": "integer" },
                    "screen_width": { "type": "integer" },
                    "screen_height": { "type": "integer" },
                    "scale": { "type": "number", "description": "Multiply image coordinates by this to get device pixels." },
                },
                "required": ["mime_type", "width", "height", "scale"],
            }),
            annotations: annotations(true, false, true),
        },
        ToolSpec {
            name: "foreground_app",
            description: "Report the foreground app, activity and lock state. Also refreshes the observation.",
            tier: Tier::Observe,
            input_schema: obj(json!({}), &[]),
            output_schema: json!({
                "type": "object",
                "properties": {
                    "app_id": { "type": ["string", "null"] },
                    "activity": { "type": ["string", "null"] },
                    "locked": { "type": ["boolean", "null"] },
                    "observation_id": { "type": "string" },
                },
                "required": ["observation_id"],
            }),
            annotations: annotations(true, false, true),
        },
        ToolSpec {
            name: "list_apps",
            description: "List installed app ids. Exposes what the user has installed; third-party apps only unless include_system is true.",
            tier: Tier::Observe,
            input_schema: obj(json!({ "include_system": boolean("Include system packages.") }), &[]),
            output_schema: json!({
                "type": "object",
                "properties": { "apps": { "type": "array", "items": { "type": "string" } } },
                "required": ["apps"],
            }),
            annotations: annotations(true, false, true),
        },
        ToolSpec {
            name: "is",
            description: "Assert a boolean property (visible, enabled, checked) of a target. A false value is a normal result, not an error.",
            tier: Tier::Observe,
            input_schema: obj(
                json!({
                    "target": target_schema(),
                    "property": { "type": "string", "enum": ["visible", "enabled", "checked"] },
                }),
                &["target", "property"],
            ),
            output_schema: json!({
                "type": "object",
                "properties": { "property": { "type": "string" }, "ref": { "type": "string" }, "value": { "type": "boolean" } },
                "required": ["property", "ref", "value"],
            }),
            annotations: annotations(true, false, true),
        },
        ToolSpec {
            name: "get",
            description: "Read a field (text, role, resource_id, bounds) of a target.",
            tier: Tier::Observe,
            input_schema: obj(
                json!({
                    "target": target_schema(),
                    "field": { "type": "string", "enum": ["text", "role", "resource_id", "bounds"] },
                }),
                &["target", "field"],
            ),
            output_schema: json!({
                "type": "object",
                "properties": { "field": { "type": "string" }, "ref": { "type": "string" }, "value": {} },
                "required": ["field", "ref"],
            }),
            annotations: annotations(true, false, true),
        },
        ToolSpec {
            name: "diff_snapshot",
            description: "Compare a fresh tree against the current observation and return added, removed and changed refs. Replaces the observation.",
            tier: Tier::Observe,
            input_schema: obj(json!({}), &[]),
            output_schema: json!({
                "type": "object",
                "properties": {
                    "observation_id": { "type": "string" },
                    "added": { "type": "array", "items": { "type": "string" } },
                    "removed": { "type": "array", "items": { "type": "string" } },
                    "changed": { "type": "array", "items": { "type": "string" } },
                },
                "required": ["observation_id", "added", "removed", "changed"],
            }),
            annotations: annotations(true, false, true),
        },
        ToolSpec {
            name: "wait_for",
            description: "Poll the tree until a locator or text is present or gone, checking immediately and then every interval_ms. Observation only; never performs input. On match it returns observation_id and ref, which can be passed straight to tap/long_click/send_text without another snapshot. Fails with TIMEOUT.",
            tier: Tier::Observe,
            input_schema: obj(
                json!({
                    "locator": locator_schema(),
                    "text": string("Substring of node text, content description or aggregated label."),
                    "state": { "type": "string", "enum": ["present", "gone"], "description": "Default present." },
                    "timeout_ms": integer("Default 10000.", 100, WAIT_FOR_MAX_MS as i64),
                    "interval_ms": integer("Default 500.", 100, 5000),
                }),
                &[],
            ),
            output_schema: json!({
                "type": "object",
                "properties": {
                    "matched": { "type": "boolean" },
                    "elapsed_ms": { "type": "integer" },
                    "observation_id": { "type": "string" },
                    "ref": { "type": ["string", "null"] },
                },
                "required": ["matched", "elapsed_ms", "observation_id"],
            }),
            annotations: annotations(true, false, true),
        },
        ToolSpec {
            name: "tap",
            description: "Tap a target.",
            tier: Tier::Interact,
            input_schema: obj(json!({ "target": target_schema() }), &["target"]),
            output_schema: action_output(),
            annotations: annotations(false, false, false),
        },
        ToolSpec {
            name: "double_tap",
            description: "Tap a target twice in quick succession.",
            tier: Tier::Interact,
            input_schema: obj(json!({ "target": target_schema() }), &["target"]),
            output_schema: action_output(),
            annotations: annotations(false, false, false),
        },
        ToolSpec {
            name: "long_click",
            description: "Long press a target.",
            tier: Tier::Interact,
            input_schema: obj(
                json!({ "target": target_schema(), "duration_ms": integer("Default 500.", 100, 10_000) }),
                &["target"],
            ),
            output_schema: action_output(),
            annotations: annotations(false, false, false),
        },
        ToolSpec {
            name: "swipe",
            description: "Swipe either between explicit coordinates or inside a target in a direction. Supply {x1,y1,x2,y2} or {target,direction}.",
            tier: Tier::Interact,
            input_schema: obj(
                json!({
                    "x1": integer("Start x.", 0, 100_000),
                    "y1": integer("Start y.", 0, 100_000),
                    "x2": integer("End x.", 0, 100_000),
                    "y2": integer("End y.", 0, 100_000),
                    "target": target_schema(),
                    "direction": { "type": "string", "enum": ["up", "down", "left", "right"] },
                    "extent": { "type": "number", "minimum": 0.1, "maximum": 0.9, "description": "Fraction of the container to travel (default 0.5)." },
                    "duration_ms": integer("Default 300.", 50, 10_000),
                }),
                &[],
            ),
            output_schema: action_output(),
            annotations: annotations(false, false, false),
        },
        ToolSpec {
            name: "drag",
            description: "Drag between explicit coordinates.",
            tier: Tier::Interact,
            input_schema: obj(
                json!({
                    "x1": integer("Start x.", 0, 100_000),
                    "y1": integer("Start y.", 0, 100_000),
                    "x2": integer("End x.", 0, 100_000),
                    "y2": integer("End y.", 0, 100_000),
                    "duration_ms": integer("Default 300.", 50, 10_000),
                }),
                &["x1", "y1", "x2", "y2"],
            ),
            output_schema: action_output(),
            annotations: annotations(false, false, false),
        },
        ToolSpec {
            name: "send_text",
            description: "Type text into the focused field. With a target, existing text in that field is cleared first (clear defaults to true) and the node is read back afterwards: verified is true only when the field equals the sent text (or ends with it when clear is false). A mismatch is INDETERMINATE with the actual text and is never retried automatically. secret suppresses the text from results and logs.",
            tier: Tier::Interact,
            input_schema: obj(
                json!({
                    "text": string("Text to type (UTF-8)."),
                    "target": target_schema(),
                    "clear": boolean("Clear the target field before typing (default true; needs target)."),
                    "secret": boolean("Do not echo the text."),
                }),
                &["text"],
            ),
            output_schema: json!({
                "type": "object",
                "properties": {
                    "action_id": { "type": "string" },
                    "status": { "type": "string", "enum": ["confirmed"] },
                    "verified": { "type": ["boolean", "null"] },
                    "cleared_chars": { "type": "integer" },
                },
                "required": ["action_id", "status"],
            }),
            annotations: annotations(false, false, false),
        },
        ToolSpec {
            name: "send_key",
            description: "Press a system key.",
            tier: Tier::Interact,
            input_schema: obj(
                json!({ "key": { "type": "string", "enum": ["back", "home", "enter", "menu", "volume_up", "volume_down", "power"] } }),
                &["key"],
            ),
            output_schema: action_output(),
            annotations: annotations(false, false, false),
        },
        ToolSpec {
            name: "open_url",
            description: "Open an http(s) URL with the default handler. Other schemes require the privileged profile.",
            tier: Tier::Interact,
            input_schema: obj(json!({ "url": string("URL to open.") }), &["url"]),
            output_schema: action_output(),
            annotations: annotations(false, false, false),
        },
        ToolSpec {
            name: "start_app",
            description: "Launch an app by id.",
            tier: Tier::Interact,
            input_schema: obj(json!({ "app_id": string("Package name.") }), &["app_id"]),
            output_schema: action_output(),
            annotations: annotations(false, false, true),
        },
        ToolSpec {
            name: "stop_app",
            description: "Force-stop an app by id. Unsaved state in that app is lost.",
            tier: Tier::Interact,
            input_schema: obj(json!({ "app_id": string("Package name.") }), &["app_id"]),
            output_schema: action_output(),
            annotations: annotations(false, true, true),
        },
        ToolSpec {
            name: "set_orientation",
            description: "Lock the screen orientation.",
            tier: Tier::Interact,
            input_schema: obj(
                json!({ "orientation": { "type": "string", "enum": ["portrait", "landscape"] } }),
                &["orientation"],
            ),
            output_schema: action_output(),
            annotations: annotations(false, false, true),
        },
        ToolSpec {
            name: "batch",
            description: "Run several tool calls in order with one round-trip. Each step is authorized and validated like a direct call. Stops at the first failure by default; completed steps are not undone.",
            tier: Tier::Interact,
            input_schema: obj(
                json!({
                    "steps": {
                        "type": "array",
                        "minItems": 1,
                        "maxItems": 50,
                        "items": obj(json!({ "tool": string("Tool name."), "arguments": { "type": "object" } }), &["tool"]),
                    },
                    "stop_on_error": boolean("Default true."),
                    "observe_at_end": boolean("Append a snapshot after the last step."),
                }),
                &["steps"],
            ),
            output_schema: json!({
                "type": "object",
                "properties": {
                    "results": { "type": "array" },
                    "completed": { "type": "integer" },
                    "failed": { "type": "integer" },
                    "observation": snapshot_output(),
                },
                "required": ["results", "completed", "failed"],
            }),
            annotations: annotations(false, false, false),
        },
        ToolSpec {
            name: "logcat",
            description: "Read recent device log lines. May contain sensitive data.",
            tier: Tier::Privileged,
            input_schema: obj(
                json!({
                    "lines": integer("Default 200.", 1, LOGCAT_MAX_LINES as i64),
                    "filter": string("logcat filterspec such as MyTag:D *:S."),
                }),
                &[],
            ),
            output_schema: ok_output(json!({ "output": { "type": "string" } })),
            annotations: annotations(true, false, true),
        },
        ToolSpec {
            name: "uninstall",
            description: "Uninstall an app. Destroys its data.",
            tier: Tier::Privileged,
            input_schema: obj(json!({ "app_id": string("Package name.") }), &["app_id"]),
            output_schema: ok_output(json!({})),
            annotations: annotations(false, true, true),
        },
        ToolSpec {
            name: "install",
            description: "Install an APK from a path under --host-root. Large APKs may exceed the transport timeout and report INDETERMINATE; confirm with list_apps.",
            tier: Tier::HostFs,
            input_schema: obj(json!({ "local": string("Path relative to --host-root.") }), &["local"]),
            output_schema: ok_output(json!({})),
            annotations: annotations(false, false, true),
        },
        ToolSpec {
            name: "push",
            description: "Copy a file from --host-root to the device.",
            tier: Tier::HostFs,
            input_schema: obj(
                json!({ "local": string("Path relative to --host-root."), "remote": string("Device path.") }),
                &["local", "remote"],
            ),
            output_schema: ok_output(json!({})),
            annotations: annotations(false, false, true),
        },
        ToolSpec {
            name: "pull",
            description: "Copy a file from the device into --host-root.",
            tier: Tier::HostFs,
            input_schema: obj(
                json!({ "remote": string("Device path."), "local": string("Path relative to --host-root.") }),
                &["remote", "local"],
            ),
            output_schema: ok_output(json!({ "local": { "type": "string" } })),
            annotations: annotations(false, false, true),
        },
        ToolSpec {
            name: "shell",
            description: "Run a raw device shell command. Bypasses every other tool-level restriction; only available with --allow-shell.",
            tier: Tier::Shell,
            input_schema: obj(json!({ "command": string("Shell command line.") }), &["command"]),
            output_schema: ok_output(json!({ "output": { "type": "string" } })),
            annotations: annotations(false, true, false),
        },
    ]
});

pub fn registry() -> &'static [ToolSpec] {
    &REGISTRY
}

pub fn spec(name: &str) -> Option<&'static ToolSpec> {
    REGISTRY.iter().find(|tool| tool.name == name)
}

// ----- argument types -------------------------------------------------------

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Locator {
    pub resource_id: Option<String>,
    pub text: Option<String>,
    pub content_desc: Option<String>,
    pub role: Option<String>,
}

impl Locator {
    fn is_empty(&self) -> bool {
        self.resource_id.is_none()
            && self.text.is_none()
            && self.content_desc.is_none()
            && self.role.is_none()
    }

    fn matches(&self, node: &FlatNode) -> bool {
        let role_ok = self.role.as_deref().is_none_or(|role| {
            node.role
                .as_deref()
                .is_some_and(|actual| actual == role || actual.ends_with(&format!(".{role}")))
        });
        role_ok
            && self
                .resource_id
                .as_deref()
                .is_none_or(|v| node.resource_id.as_deref() == Some(v))
            && self
                .text
                .as_deref()
                .is_none_or(|v| node.text.as_deref() == Some(v))
            && self
                .content_desc
                .as_deref()
                .is_none_or(|v| node.content_desc.as_deref() == Some(v))
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Target {
    pub observation_id: Option<String>,
    #[serde(rename = "ref")]
    pub ref_: Option<String>,
    pub locator: Option<Locator>,
    pub x: Option<i32>,
    pub y: Option<i32>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct NoArgs {}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SnapshotArgs {
    interactive_only: Option<bool>,
    max_nodes: Option<usize>,
    filter: Option<Locator>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ScreenshotArgs {
    max_size: Option<u32>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ListAppsArgs {
    include_system: Option<bool>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct IsArgs {
    target: Target,
    property: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct GetArgs {
    target: Target,
    field: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct WaitForArgs {
    locator: Option<Locator>,
    text: Option<String>,
    state: Option<String>,
    timeout_ms: Option<u64>,
    interval_ms: Option<u64>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct TargetArgs {
    target: Target,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct LongClickArgs {
    target: Target,
    duration_ms: Option<u64>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SwipeArgs {
    x1: Option<i32>,
    y1: Option<i32>,
    x2: Option<i32>,
    y2: Option<i32>,
    target: Option<Target>,
    direction: Option<String>,
    extent: Option<f64>,
    duration_ms: Option<u64>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct DragArgs {
    x1: i32,
    y1: i32,
    x2: i32,
    y2: i32,
    duration_ms: Option<u64>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SendTextArgs {
    text: String,
    target: Option<Target>,
    clear: Option<bool>,
    secret: Option<bool>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SendKeyArgs {
    key: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct UrlArgs {
    url: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct AppArgs {
    app_id: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct OrientationArgs {
    orientation: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct BatchStep {
    tool: String,
    #[serde(default)]
    arguments: Value,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct BatchArgs {
    steps: Vec<BatchStep>,
    stop_on_error: Option<bool>,
    observe_at_end: Option<bool>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct LogcatArgs {
    lines: Option<u64>,
    filter: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct LocalArgs {
    local: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct PushArgs {
    local: String,
    remote: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct PullArgs {
    remote: String,
    local: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ShellArgs {
    command: String,
}

fn parse<T: for<'de> Deserialize<'de>>(args: &Value) -> Result<T, CallError> {
    let value = if args.is_null() {
        json!({})
    } else {
        args.clone()
    };
    serde_json::from_value(value).map_err(|error| CallError::InvalidParams(error.to_string()))
}

// ----- observation ----------------------------------------------------------

#[derive(Debug, Clone)]
pub struct FlatNode {
    pub r#ref: String,
    pub depth: usize,
    pub role: Option<String>,
    pub text: Option<String>,
    pub content_desc: Option<String>,
    pub resource_id: Option<String>,
    pub bounds: Option<crate::device::Rect>,
    pub clickable: bool,
    pub enabled: bool,
    pub checked: Option<bool>,
    /// Own name, or text/content_desc gathered from descendants when the node
    /// itself is unnamed (list rows are often unnamed clickable containers).
    pub label: Option<String>,
}

impl FlatNode {
    fn name(&self) -> Option<&str> {
        self.text.as_deref().or(self.content_desc.as_deref())
    }

    fn searchable_text(&self) -> Option<&str> {
        self.name().or(self.label.as_deref())
    }

    fn is_interactive(&self) -> bool {
        self.clickable
            || self.role.as_deref().is_some_and(|role| {
                role.ends_with("EditText") || role.ends_with("AutoCompleteTextView")
            })
    }

    fn to_json(&self) -> Value {
        json!({
            "ref": self.r#ref,
            "depth": self.depth,
            "role": self.role,
            "name": self.name(),
            "resource_id": self.resource_id,
            "content_desc": self.content_desc,
            "bounds": self.bounds,
            "clickable": self.clickable,
            "enabled": self.enabled,
            "checked": self.checked,
            "label": self.label,
        })
    }
}

const LABEL_MAX_CHARS: usize = 80;

fn node_name(node: &ControlNode) -> Option<&str> {
    node.text
        .as_deref()
        .filter(|t| !t.is_empty())
        .or(node.content_desc.as_deref().filter(|t| !t.is_empty()))
}

/// Collect descendant names in document order, joined by " / " and capped.
fn gather_label(node: &ControlNode) -> Option<String> {
    fn walk(node: &ControlNode, parts: &mut Vec<String>) {
        for child in &node.children {
            if let Some(name) = node_name(child) {
                parts.push(name.to_string());
            }
            walk(child, parts);
        }
    }
    let mut parts = Vec::new();
    walk(node, &mut parts);
    if parts.is_empty() {
        return None;
    }
    let joined = parts.join(" / ");
    Some(joined.chars().take(LABEL_MAX_CHARS).collect())
}

fn flatten(node: &ControlNode, depth: usize, out: &mut Vec<FlatNode>) {
    let label = match node_name(node) {
        Some(name) => Some(name.to_string()),
        None if node.clickable => gather_label(node),
        None => None,
    };
    out.push(FlatNode {
        r#ref: node.r#ref.clone(),
        depth,
        role: node.class.clone(),
        text: node.text.clone(),
        content_desc: node.content_desc.clone(),
        resource_id: node.resource_id.clone(),
        bounds: node.bounds,
        clickable: node.clickable,
        enabled: node.enabled,
        checked: node.checked,
        label,
    });
    for child in &node.children {
        flatten(child, depth + 1, out);
    }
}

#[derive(Debug, Clone)]
pub struct Observation {
    pub id: String,
    pub snapshot: SnapshotData,
    pub nodes: Vec<FlatNode>,
    pub foreground: Option<Value>,
}

impl Observation {
    fn node(&self, r#ref: &str) -> Option<&FlatNode> {
        let wanted = normalize_ref(r#ref);
        self.nodes.iter().find(|node| node.r#ref == wanted)
    }

    fn screen(&self) -> (i32, i32) {
        self.nodes
            .first()
            .and_then(|root| root.bounds)
            .map(|rect| (rect.w.max(1), rect.h.max(1)))
            .unwrap_or((1080, 1920))
    }
}

fn normalize_ref(value: &str) -> String {
    let trimmed = value.trim_start_matches('@');
    format!("@{trimmed}")
}

// ----- service --------------------------------------------------------------

pub struct ToolService {
    backend: Box<dyn Backend>,
    policy: Policy,
    observation: Option<Observation>,
    shots_dir: PathBuf,
    action_seq: u64,
    /// User's default IME recorded before the first text input; shared with
    /// the signal handler so it can be restored on SIGINT/SIGTERM.
    original_ime: Arc<Mutex<Option<String>>>,
}

/// Restore `original` as the default IME through any backend when it is not
/// already active. Used on exit paths and from the signal handler.
pub fn restore_ime_via(backend: &dyn Backend, original: &str) {
    if !is_safe_component(original) {
        return;
    }
    let current = backend.rpc(
        "shell",
        json!({ "command": "settings get secure default_input_method" }),
    );
    let current = current
        .get("data")
        .and_then(|data| data.get("output"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_string();
    if current != original {
        let _ = backend.rpc("shell", json!({ "command": format!("ime set {original}") }));
    }
}

impl ToolService {
    pub fn new(backend: Box<dyn Backend>, policy: Policy, shots_dir: PathBuf) -> Self {
        Self {
            backend,
            policy,
            observation: None,
            shots_dir,
            action_seq: 0,
            original_ime: Arc::new(Mutex::new(None)),
        }
    }

    /// Shared slot holding the recorded IME, for exit handlers.
    pub fn ime_slot(&self) -> Arc<Mutex<Option<String>>> {
        self.original_ime.clone()
    }

    pub fn policy(&self) -> &Policy {
        &self.policy
    }

    pub fn visible_tools(&self) -> Vec<&'static ToolSpec> {
        registry()
            .iter()
            .filter(|tool| self.policy.permits(tool.tier))
            .collect()
    }

    /// Record the user's default IME once, before the first text input, so
    /// it can be restored on exit.
    pub fn remember_ime(&mut self) {
        if self.original_ime.lock().is_some() {
            return;
        }
        if let Ok(output) = self.shell_internal("settings get secure default_input_method") {
            let ime = output.trim().to_string();
            if !ime.is_empty() && ime != "null" {
                *self.original_ime.lock() = Some(ime);
            }
        }
    }

    /// Restore the IME recorded by `remember_ime` if it changed.
    pub fn restore_ime(&mut self) {
        let original = self.original_ime.lock().clone();
        if let Some(original) = original {
            restore_ime_via(self.backend.as_ref(), &original);
        }
    }

    pub fn call(&mut self, name: &str, args: &Value) -> Result<ToolOutput, CallError> {
        let spec = spec(name).ok_or_else(|| CallError::UnknownTool(name.to_string()))?;
        if !self.policy.permits(spec.tier) {
            return Err(ToolError::denied(name).into());
        }
        match name {
            "device_info" => {
                parse::<NoArgs>(args)?;
                self.device_info()
            }
            "snapshot" => {
                let args: SnapshotArgs = parse(args)?;
                self.snapshot(args)
            }
            "screenshot" => {
                let args: ScreenshotArgs = parse(args)?;
                self.screenshot(args.max_size)
            }
            "foreground_app" => {
                parse::<NoArgs>(args)?;
                let observation = self.capture()?;
                let foreground = observation.foreground.clone().unwrap_or(Value::Null);
                Ok(ToolOutput::data(json!({
                    "app_id": foreground.get("package"),
                    "activity": foreground.get("activity"),
                    "locked": foreground.get("locked"),
                    "observation_id": observation.id,
                })))
            }
            "list_apps" => {
                let args: ListAppsArgs = parse(args)?;
                self.list_apps(args.include_system.unwrap_or(false))
            }
            "is" => {
                let args: IsArgs = parse(args)?;
                let target = self.resolve_ref_target(&args.target)?;
                let data =
                    self.rpc_read("is", json!({ "property": args.property, "target": target }))?;
                Ok(ToolOutput::data(data))
            }
            "get" => {
                let args: GetArgs = parse(args)?;
                let target = self.resolve_ref_target(&args.target)?;
                let data =
                    self.rpc_read("get", json!({ "field": args.field, "target": target }))?;
                Ok(ToolOutput::data(data))
            }
            "diff_snapshot" => {
                parse::<NoArgs>(args)?;
                self.diff_snapshot()
            }
            "wait_for" => {
                let args: WaitForArgs = parse(args)?;
                self.wait_for(args)
            }
            "tap" => {
                let args: TargetArgs = parse(args)?;
                let target = self.resolve_target(&args.target, true)?;
                let data = self.rpc_action("tap", json!({ "target": target }))?;
                Ok(self.action_result(&data))
            }
            "double_tap" => {
                let args: TargetArgs = parse(args)?;
                let target = self.resolve_target(&args.target, true)?;
                let first = self.rpc_action("tap", json!({ "target": target }))?;
                let point = match (first.get("x"), first.get("y")) {
                    (Some(x), Some(y)) => format!("{x},{y}"),
                    _ => target,
                };
                std::thread::sleep(Duration::from_millis(80));
                let data = self.rpc_action("tap", json!({ "target": point }))?;
                Ok(self.action_result(&data))
            }
            "long_click" => {
                let args: LongClickArgs = parse(args)?;
                let target = self.resolve_target(&args.target, true)?;
                let data = self.rpc_action(
                    "long_click",
                    json!({ "target": target, "duration_ms": args.duration_ms.unwrap_or(500) }),
                )?;
                Ok(self.action_result(&data))
            }
            "swipe" => {
                let args: SwipeArgs = parse(args)?;
                self.swipe(args)
            }
            "drag" => {
                let args: DragArgs = parse(args)?;
                let data = self.rpc_action(
                    "drag",
                    json!({ "x1": args.x1, "y1": args.y1, "x2": args.x2, "y2": args.y2, "duration_ms": args.duration_ms.unwrap_or(300) }),
                )?;
                Ok(self.action_result(&data))
            }
            "send_text" => {
                let args: SendTextArgs = parse(args)?;
                self.send_text(args)
            }
            "send_key" => {
                let args: SendKeyArgs = parse(args)?;
                let key = match args.key.as_str() {
                    "back" | "home" | "enter" => args.key.clone(),
                    "menu" => "82".into(),
                    "volume_up" => "24".into(),
                    "volume_down" => "25".into(),
                    "power" => "26".into(),
                    other => {
                        return Err(CallError::InvalidParams(format!("unsupported key {other}")))
                    }
                };
                let data = self.rpc_action("send_key", json!({ "key": key }))?;
                Ok(self.action_result(&data))
            }
            "open_url" => {
                let args: UrlArgs = parse(args)?;
                self.open_url(&args.url)
            }
            "start_app" => {
                let args: AppArgs = parse(args)?;
                validate_app_id(&args.app_id)?;
                let data = self.rpc_action("start_app", json!({ "package": args.app_id }))?;
                Ok(self.action_result(&data))
            }
            "stop_app" => {
                let args: AppArgs = parse(args)?;
                validate_app_id(&args.app_id)?;
                let data = self.rpc_action("stop_app", json!({ "package": args.app_id }))?;
                Ok(self.action_result(&data))
            }
            "set_orientation" => {
                let args: OrientationArgs = parse(args)?;
                let rotation = match args.orientation.as_str() {
                    "portrait" => 0,
                    "landscape" => 1,
                    other => {
                        return Err(CallError::InvalidParams(format!(
                            "unsupported orientation {other}"
                        )))
                    }
                };
                self.shell_action(&format!(
                    "settings put system accelerometer_rotation 0 && settings put system user_rotation {rotation}"
                ))?;
                Ok(self.action_result(&json!({})))
            }
            "batch" => {
                let args: BatchArgs = parse(args)?;
                self.batch(args)
            }
            "logcat" => {
                let args: LogcatArgs = parse(args)?;
                let lines = args.lines.unwrap_or(200).min(LOGCAT_MAX_LINES);
                let filter = match args.filter {
                    Some(filter) => {
                        validate_logcat_filter(&filter)?;
                        format!(" {filter}")
                    }
                    None => String::new(),
                };
                let output = self
                    .shell_internal(&format!("logcat -d -t {lines}{filter}"))
                    .map_err(|m| ToolError::new("DEVICE_UNAVAILABLE", m))?;
                Ok(ToolOutput::data(json!({ "ok": true, "output": output })))
            }
            "uninstall" => {
                let args: AppArgs = parse(args)?;
                validate_app_id(&args.app_id)?;
                self.rpc_action("uninstall", json!({ "package": args.app_id }))?;
                Ok(ToolOutput::data(json!({ "ok": true })))
            }
            "install" => {
                let args: LocalArgs = parse(args)?;
                let local = self.confine(&args.local)?;
                self.rpc_action("install", json!({ "path": local }))?;
                Ok(ToolOutput::data(json!({ "ok": true })))
            }
            "push" => {
                let args: PushArgs = parse(args)?;
                let local = self.confine(&args.local)?;
                self.rpc_action("push", json!({ "local": local, "remote": args.remote }))?;
                Ok(ToolOutput::data(json!({ "ok": true })))
            }
            "pull" => {
                let args: PullArgs = parse(args)?;
                let local = self.confine(&args.local)?;
                if let Some(parent) = std::path::Path::new(&local).parent() {
                    std::fs::create_dir_all(parent).map_err(|error| {
                        ToolError::new(
                            "POLICY_DENIED",
                            format!("cannot create {}: {error}", parent.display()),
                        )
                    })?;
                }
                self.rpc_action("pull", json!({ "remote": args.remote, "local": local }))?;
                Ok(ToolOutput::data(json!({ "ok": true, "local": local })))
            }
            "shell" => {
                let args: ShellArgs = parse(args)?;
                let data = self.rpc_action("shell", json!({ "command": args.command }))?;
                Ok(ToolOutput::data(
                    json!({ "ok": true, "output": data.get("output") }),
                ))
            }
            other => Err(CallError::UnknownTool(other.to_string())),
        }
    }

    // ----- rpc plumbing -----

    fn rpc(&self, verb: &str, params: Value, read: bool) -> Result<Value, ToolError> {
        let value = self.backend.rpc(verb, params);
        if value.get("success").and_then(Value::as_bool) == Some(true) {
            return Ok(value.get("data").cloned().unwrap_or(Value::Null));
        }
        let message = value
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or("unknown daemon failure")
            .to_string();
        Err(map_daemon_error(&message, read))
    }

    fn rpc_read(&self, verb: &str, params: Value) -> Result<Value, ToolError> {
        self.rpc(verb, params, true)
    }

    fn rpc_action(&mut self, verb: &str, params: Value) -> Result<Value, ToolError> {
        let data = self.rpc(verb, params, false)?;
        // Any input invalidates the current observation.
        self.observation = None;
        Ok(data)
    }

    fn shell_internal(&self, command: &str) -> Result<String, String> {
        let value = self.backend.rpc("shell", json!({ "command": command }));
        if value.get("success").and_then(Value::as_bool) == Some(true) {
            Ok(value
                .get("data")
                .and_then(|data| data.get("output"))
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string())
        } else {
            Err(value
                .get("error")
                .and_then(Value::as_str)
                .unwrap_or("shell failed")
                .to_string())
        }
    }

    fn shell_action(&mut self, command: &str) -> Result<String, ToolError> {
        let output = self
            .shell_internal(command)
            .map_err(|message| ToolError::new("INDETERMINATE", message))?;
        self.observation = None;
        Ok(output)
    }

    fn next_action_id(&mut self) -> String {
        self.action_seq += 1;
        format!("a{}", self.action_seq)
    }

    fn action_result(&mut self, data: &Value) -> ToolOutput {
        let mut out = json!({ "action_id": self.next_action_id(), "status": "confirmed" });
        for key in ["x", "y"] {
            if let Some(value) = data.get(key) {
                out[key] = value.clone();
            }
        }
        ToolOutput::data(out)
    }

    fn confine(&self, candidate: &str) -> Result<String, ToolError> {
        self.policy
            .confine(candidate)
            .map(|path| path.to_string_lossy().into_owned())
            .map_err(|message| ToolError::new("POLICY_DENIED", message))
    }

    // ----- observation -----

    fn capture(&mut self) -> Result<Observation, ToolError> {
        let data = self.rpc_read("snapshot", json!({}))?;
        let snapshot: SnapshotData = serde_json::from_value(data.clone()).map_err(|error| {
            ToolError::new("DEVICE_UNAVAILABLE", format!("bad snapshot: {error}"))
        })?;
        let mut nodes = Vec::new();
        flatten(&snapshot.tree, 0, &mut nodes);
        let observation = Observation {
            id: uuid::Uuid::new_v4().to_string(),
            snapshot,
            nodes,
            foreground: data.get("foreground").cloned(),
        };
        self.observation = Some(observation.clone());
        Ok(observation)
    }

    fn current(&self, observation_id: &str) -> Result<&Observation, ToolError> {
        match &self.observation {
            Some(observation) if observation.id == observation_id => Ok(observation),
            _ => Err(ToolError::new(
                "STALE_OBSERVATION",
                "observation_id is not the current observation; call snapshot again",
            )),
        }
    }

    fn observation_json(observation: &Observation, args: &SnapshotArgs) -> Value {
        let max_nodes = args.max_nodes.unwrap_or(200);
        let interactive_only = args.interactive_only.unwrap_or(false);
        let filtered: Vec<&FlatNode> = observation
            .nodes
            .iter()
            .filter(|node| !interactive_only || node.is_interactive())
            .filter(|node| {
                args.filter
                    .as_ref()
                    .is_none_or(|filter| filter.matches(node))
            })
            .collect();
        let total = filtered.len();
        let nodes: Vec<Value> = filtered
            .iter()
            .take(max_nodes)
            .map(|node| node.to_json())
            .collect();
        json!({
            "observation_id": observation.id,
            "foreground": observation.foreground,
            "node_count": total,
            "returned": nodes.len(),
            "truncated": total > nodes.len(),
            "nodes": nodes,
        })
    }

    fn snapshot(&mut self, args: SnapshotArgs) -> Result<ToolOutput, CallError> {
        if args.filter.as_ref().is_some_and(Locator::is_empty) {
            return Err(CallError::InvalidParams(
                "filter must contain at least one field".into(),
            ));
        }
        let observation = self.capture()?;
        Ok(ToolOutput::data(Self::observation_json(
            &observation,
            &args,
        )))
    }

    fn diff_snapshot(&mut self) -> Result<ToolOutput, CallError> {
        let baseline = self
            .observation
            .as_ref()
            .map(|observation| json!({ "tree": observation.snapshot.tree }));
        let data = self.rpc_read("diff_snapshot", json!({ "baseline": baseline }))?;
        let current = data.get("current").cloned().unwrap_or(Value::Null);
        let snapshot: SnapshotData = serde_json::from_value(current).map_err(|error| {
            ToolError::new("DEVICE_UNAVAILABLE", format!("bad snapshot: {error}"))
        })?;
        let mut nodes = Vec::new();
        flatten(&snapshot.tree, 0, &mut nodes);
        let observation = Observation {
            id: uuid::Uuid::new_v4().to_string(),
            snapshot,
            nodes,
            foreground: None,
        };
        let id = observation.id.clone();
        self.observation = Some(observation);
        Ok(ToolOutput::data(json!({
            "observation_id": id,
            "added": data.get("added"),
            "removed": data.get("removed"),
            "changed": data.get("changed"),
        })))
    }

    fn find_unique(observation: &Observation, locator: &Locator) -> Result<FlatNode, ToolError> {
        let matches: Vec<&FlatNode> = observation
            .nodes
            .iter()
            .filter(|node| locator.matches(node))
            .collect();
        match matches.as_slice() {
            [only] => Ok((*only).clone()),
            [] => Err(ToolError::new(
                "NOT_FOUND",
                "locator matched no node in a fresh snapshot",
            )),
            many => Err(ToolError::new(
                "AMBIGUOUS_TARGET",
                format!(
                    "locator matched {} nodes; add resource_id or text",
                    many.len()
                ),
            )),
        }
    }

    /// Resolve a target to the daemon's string form: `@eN` or `x,y`.
    /// With `for_action`, a locator resolves to the center of the matched
    /// node's bounds so the daemon does not fetch the tree a second time;
    /// refs always go through the daemon's identity re-resolution.
    fn resolve_target(&mut self, target: &Target, for_action: bool) -> Result<String, CallError> {
        let forms = usize::from(target.ref_.is_some())
            + usize::from(target.locator.is_some())
            + usize::from(target.x.is_some() || target.y.is_some());
        if forms != 1 {
            return Err(CallError::InvalidParams(
                "target must be exactly one of {observation_id, ref}, {locator} or {x, y}".into(),
            ));
        }
        if let Some(r#ref) = &target.ref_ {
            let id = target
                .observation_id
                .as_deref()
                .ok_or_else(|| CallError::InvalidParams("ref requires observation_id".into()))?;
            let observation = self.current(id)?;
            observation.node(r#ref).ok_or_else(|| {
                ToolError::new(
                    "NOT_FOUND",
                    format!("ref {ref} is not in the current observation"),
                )
            })?;
            return Ok(normalize_ref(r#ref));
        }
        if let Some(locator) = &target.locator {
            if locator.is_empty() {
                return Err(CallError::InvalidParams(
                    "locator must contain at least one field".into(),
                ));
            }
            let observation = self.capture()?;
            let node = Self::find_unique(&observation, locator)?;
            if for_action {
                if let Some(rect) = node.bounds {
                    return Ok(format!("{},{}", rect.x + rect.w / 2, rect.y + rect.h / 2));
                }
            }
            return Ok(node.r#ref);
        }
        match (target.x, target.y) {
            (Some(x), Some(y)) => Ok(format!("{x},{y}")),
            _ => Err(CallError::InvalidParams(
                "coordinates require both x and y".into(),
            )),
        }
    }

    /// Like `resolve_target` but coordinates are not allowed (read tools).
    fn resolve_ref_target(&mut self, target: &Target) -> Result<String, CallError> {
        if target.x.is_some() || target.y.is_some() {
            return Err(CallError::InvalidParams(
                "this tool needs a ref or locator target".into(),
            ));
        }
        self.resolve_target(target, false)
    }

    fn resolved_bounds(&mut self, target: &Target) -> Result<crate::device::Rect, CallError> {
        let resolved = self.resolve_target(target, false)?;
        if let Some(observation) = &self.observation {
            if let Some(node) = observation.node(&resolved) {
                if let Some(bounds) = node.bounds {
                    return Ok(bounds);
                }
            }
        }
        Err(ToolError::new("NOT_FOUND", "target has no bounds").into())
    }

    // ----- tools with logic -----

    fn device_info(&self) -> Result<ToolOutput, CallError> {
        let ready = self.rpc_read("ping", json!({})).is_ok();
        Ok(ToolOutput::data(json!({
            "serial": self.backend.serial(),
            "session": self.backend.session(),
            "contract_version": CONTRACT_VERSION,
            "profile": self.policy.profile.as_str(),
            "allow_shell": self.policy.allow_shell,
            "host_root": self.policy.host_root.as_ref().map(|p| p.to_string_lossy().into_owned()),
            "device_ready": ready,
            "error_codes": ERROR_CODES,
        })))
    }

    fn screenshot(&mut self, max_size: Option<u32>) -> Result<ToolOutput, CallError> {
        let _ = std::fs::create_dir_all(&self.shots_dir);
        let path = self
            .shots_dir
            .join(format!("shot-{}.img", uuid::Uuid::new_v4()));
        let path_text = path.to_string_lossy().into_owned();
        let data = self.rpc_read(
            "screenshot",
            json!({ "path": path_text, "max_size": max_size }),
        )?;
        let bytes = std::fs::read(&path).map_err(|error| {
            ToolError::new("DEVICE_UNAVAILABLE", format!("screenshot file: {error}"))
        })?;
        let _ = std::fs::remove_file(&path);
        let mime = if bytes.starts_with(&[0xFF, 0xD8]) {
            "image/jpeg"
        } else {
            "image/png"
        };
        let (width, height) = crate::device::image_dimensions(&bytes).unwrap_or((0, 0));
        let _ = data;
        let (screen_width, screen_height) = match max_size {
            Some(_) => self.physical_screen_size(),
            None => (Some(u64::from(width)), Some(u64::from(height))),
        };
        let scale = match (screen_width, width) {
            (Some(sw), w) if w > 0 => sw as f64 / w as f64,
            _ => 1.0,
        };
        Ok(ToolOutput {
            structured: json!({
                "mime_type": mime,
                "width": width,
                "height": height,
                "screen_width": screen_width,
                "screen_height": screen_height,
                "scale": scale,
            }),
            image: Some(ImageBlock {
                data_base64: base64::engine::general_purpose::STANDARD.encode(&bytes),
                mime_type: mime.into(),
            }),
        })
    }

    /// Physical screen size from `wm size` ("Physical size: 1080x2400").
    fn physical_screen_size(&self) -> (Option<u64>, Option<u64>) {
        let Ok(output) = self.shell_internal("wm size") else {
            return (None, None);
        };
        output
            .lines()
            .filter_map(|line| line.split(':').nth(1))
            .filter_map(|dims| {
                let (w, h) = dims.trim().split_once('x')?;
                Some((w.parse::<u64>().ok()?, h.parse::<u64>().ok()?))
            })
            .next_back()
            .map(|(w, h)| (Some(w), Some(h)))
            .unwrap_or((None, None))
    }

    fn list_apps(&self, include_system: bool) -> Result<ToolOutput, CallError> {
        let command = if include_system {
            "pm list packages"
        } else {
            "pm list packages -3"
        };
        let output = self
            .shell_internal(command)
            .map_err(|message| ToolError::new("DEVICE_UNAVAILABLE", message))?;
        let apps: Vec<&str> = output
            .lines()
            .filter_map(|line| line.trim().strip_prefix("package:"))
            .collect();
        Ok(ToolOutput::data(json!({ "apps": apps })))
    }

    fn wait_for(&mut self, args: WaitForArgs) -> Result<ToolOutput, CallError> {
        if args.locator.is_none() && args.text.is_none() {
            return Err(CallError::InvalidParams(
                "wait_for needs locator or text".into(),
            ));
        }
        if args.locator.as_ref().is_some_and(Locator::is_empty) {
            return Err(CallError::InvalidParams(
                "locator must contain at least one field".into(),
            ));
        }
        let want_present = match args.state.as_deref().unwrap_or("present") {
            "present" => true,
            "gone" => false,
            other => {
                return Err(CallError::InvalidParams(format!(
                    "unsupported state {other}"
                )))
            }
        };
        let timeout = Duration::from_millis(args.timeout_ms.unwrap_or(10_000).min(WAIT_FOR_MAX_MS));
        let interval = Duration::from_millis(args.interval_ms.unwrap_or(500).clamp(100, 5000));
        let started = Instant::now();
        loop {
            let observation = self.capture()?;
            let hit = observation.nodes.iter().find(|node| {
                args.locator.as_ref().is_none_or(|l| l.matches(node))
                    && args
                        .text
                        .as_deref()
                        .is_none_or(|t| node.searchable_text().is_some_and(|s| s.contains(t)))
            });
            let present = hit.is_some();
            if present == want_present {
                return Ok(ToolOutput::data(json!({
                    "matched": true,
                    "elapsed_ms": started.elapsed().as_millis() as u64,
                    "observation_id": observation.id,
                    "ref": hit.map(|node| node.r#ref.clone()),
                })));
            }
            if started.elapsed() >= timeout {
                return Err(ToolError::new(
                    "TIMEOUT",
                    format!(
                        "condition not met within {} ms (state {})",
                        timeout.as_millis(),
                        if want_present { "present" } else { "gone" }
                    ),
                )
                .into());
            }
            std::thread::sleep(interval);
        }
    }

    fn swipe(&mut self, args: SwipeArgs) -> Result<ToolOutput, CallError> {
        let duration_ms = args.duration_ms.unwrap_or(300);
        let explicit = [args.x1, args.y1, args.x2, args.y2];
        let (x1, y1, x2, y2) = if explicit.iter().all(Option::is_some) {
            if args.target.is_some() || args.direction.is_some() {
                return Err(CallError::InvalidParams(
                    "use coordinates or target+direction, not both".into(),
                ));
            }
            (
                args.x1.unwrap(),
                args.y1.unwrap(),
                args.x2.unwrap(),
                args.y2.unwrap(),
            )
        } else if explicit.iter().any(Option::is_some) {
            return Err(CallError::InvalidParams(
                "swipe coordinates need x1, y1, x2 and y2".into(),
            ));
        } else {
            let (Some(target), Some(direction)) = (&args.target, &args.direction) else {
                return Err(CallError::InvalidParams(
                    "swipe needs {x1,y1,x2,y2} or {target,direction}".into(),
                ));
            };
            let extent = args.extent.unwrap_or(0.5).clamp(0.1, 0.9);
            let rect = if target.x.is_some() {
                let (w, h) = self
                    .observation
                    .as_ref()
                    .map(Observation::screen)
                    .unwrap_or((1080, 1920));
                crate::device::Rect { x: 0, y: 0, w, h }
            } else {
                self.resolved_bounds(target)?
            };
            let cx = rect.x + rect.w / 2;
            let cy = rect.y + rect.h / 2;
            let dx = ((rect.w as f64) * extent / 2.0) as i32;
            let dy = ((rect.h as f64) * extent / 2.0) as i32;
            match direction.as_str() {
                "up" => (cx, cy + dy, cx, cy - dy),
                "down" => (cx, cy - dy, cx, cy + dy),
                "left" => (cx + dx, cy, cx - dx, cy),
                "right" => (cx - dx, cy, cx + dx, cy),
                other => {
                    return Err(CallError::InvalidParams(format!(
                        "unsupported direction {other}"
                    )))
                }
            }
        };
        let data = self.rpc_action(
            "swipe",
            json!({ "x1": x1, "y1": y1, "x2": x2, "y2": y2, "duration_ms": duration_ms }),
        )?;
        let mut out = self.action_result(&data);
        out.structured["x"] = json!(x1);
        out.structured["y"] = json!(y1);
        Ok(out)
    }

    fn send_text(&mut self, args: SendTextArgs) -> Result<ToolOutput, CallError> {
        let secret = args.secret.unwrap_or(false);
        let identity = match &args.target {
            Some(target) => {
                let resolved = self.resolve_ref_target(target)?;
                let node = self
                    .observation
                    .as_ref()
                    .and_then(|observation| observation.node(&resolved).cloned())
                    .ok_or_else(|| {
                        ToolError::new("NOT_FOUND", "target node is not in the current observation")
                    })?;
                Some(node)
            }
            None => None,
        };
        let clear = args.clear.unwrap_or(true);
        if args.clear == Some(true) && identity.is_none() {
            return Err(CallError::InvalidParams("clear requires a target".into()));
        }
        let mut cleared = 0usize;
        if let (true, Some(before)) = (clear, identity.as_ref()) {
            let existing = before.text.as_deref().unwrap_or("").chars().count();
            if existing > 0 {
                cleared = existing.min(CLEAR_MAX_CHARS);
                // Move the caret to the end, then delete one character per DEL.
                let dels = " 67".repeat(cleared);
                self.shell_action(&format!("input keyevent 123{dels}"))?;
            }
        }
        self.remember_ime();
        self.rpc_action("send_text", json!({ "text": args.text }))?;
        let action_id = self.next_action_id();
        let Some(before) = identity else {
            return Ok(ToolOutput::data(
                json!({ "action_id": action_id, "status": "confirmed", "verified": Value::Null }),
            ));
        };
        let after = self.capture()?;
        let same_node = after.nodes.iter().find(|node| {
            if before.resource_id.is_some() {
                node.resource_id == before.resource_id && node.role == before.role
            } else {
                node.role == before.role && node.bounds == before.bounds
            }
        });
        let actual = same_node.and_then(|node| node.text.as_deref());
        let verified = actual.is_some_and(|text| {
            if clear {
                text == args.text
            } else {
                text.ends_with(args.text.as_str())
            }
        });
        if verified {
            return Ok(ToolOutput::data(json!({
                "action_id": action_id,
                "status": "confirmed",
                "verified": true,
                "cleared_chars": cleared,
            })));
        }
        let detail = if secret {
            "text was sent but the target does not match it".to_string()
        } else {
            format!(
                "text was sent but the target shows {:?} instead of {:?}",
                actual, args.text
            )
        };
        Err(ToolError::new(
            "INDETERMINATE",
            format!("{detail}; do not resend blindly, observe first"),
        )
        .into())
    }

    fn open_url(&mut self, url: &str) -> Result<ToolOutput, CallError> {
        let scheme = url.split(':').next().unwrap_or("").to_ascii_lowercase();
        if url.chars().any(|c| c.is_control() || c.is_whitespace()) || scheme.is_empty() {
            return Err(CallError::InvalidParams(
                "url contains whitespace or control characters".into(),
            ));
        }
        let web = matches!(scheme.as_str(), "http" | "https");
        if !web && !self.policy.permits(Tier::Privileged) {
            return Err(ToolError::new(
                "POLICY_DENIED",
                format!("scheme {scheme} requires the privileged profile"),
            )
            .into());
        }
        let quoted = shell_words::quote(url).into_owned();
        self.shell_action(&format!(
            "am start -a android.intent.action.VIEW -d {quoted}"
        ))?;
        Ok(self.action_result(&json!({})))
    }

    fn batch(&mut self, args: BatchArgs) -> Result<ToolOutput, CallError> {
        let stop_on_error = args.stop_on_error.unwrap_or(true);
        let mut results = Vec::new();
        let mut failed = 0usize;
        let mut first_error: Option<ToolError> = None;
        for step in &args.steps {
            if step.tool == "batch" {
                return Err(CallError::InvalidParams("batch cannot nest batch".into()));
            }
            let entry = match self.call(&step.tool, &step.arguments) {
                Ok(output) => json!({ "tool": step.tool, "ok": true, "result": output.structured }),
                Err(error) => {
                    failed += 1;
                    let tool_error = match error {
                        CallError::Tool(error) => error,
                        CallError::InvalidParams(message) => {
                            ToolError::new("INDETERMINATE", format!("invalid arguments: {message}"))
                        }
                        CallError::UnknownTool(name) => {
                            ToolError::new("NOT_FOUND", format!("unknown tool {name}"))
                        }
                    };
                    let entry =
                        json!({ "tool": step.tool, "ok": false, "error": tool_error.to_json() });
                    first_error.get_or_insert(tool_error);
                    results.push(entry);
                    if stop_on_error {
                        break;
                    }
                    continue;
                }
            };
            results.push(entry);
        }
        let completed = results.len();
        let mut structured =
            json!({ "results": results, "completed": completed, "failed": failed });
        if args.observe_at_end.unwrap_or(false) && first_error.is_none() {
            let observation = self.capture()?;
            structured["observation"] = Self::observation_json(
                &observation,
                &SnapshotArgs {
                    interactive_only: Some(true),
                    max_nodes: None,
                    filter: None,
                },
            );
        }
        match first_error {
            Some(error) => Err(ToolError {
                code: error.code,
                message: format!("batch stopped: {}", error.message),
                details: Some(structured),
            }
            .into()),
            None => Ok(ToolOutput::data(structured)),
        }
    }
}

// ----- validation helpers ---------------------------------------------------

fn validate_app_id(app_id: &str) -> Result<(), CallError> {
    let ok = !app_id.is_empty()
        && app_id.len() <= 256
        && app_id.split('.').count() >= 2
        && app_id.split('.').all(|part| {
            part.chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
                && part.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        });
    if ok {
        Ok(())
    } else {
        Err(CallError::InvalidParams(format!(
            "invalid app_id {app_id:?}"
        )))
    }
}

fn validate_logcat_filter(filter: &str) -> Result<(), CallError> {
    let ok = !filter.is_empty()
        && filter.len() <= 200
        && filter
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | ':' | '*' | '.' | '_' | '-'));
    if ok {
        Ok(())
    } else {
        Err(CallError::InvalidParams(
            "logcat filter may only contain tags, levels and spaces".into(),
        ))
    }
}

fn is_safe_component(value: &str) -> bool {
    !value.is_empty()
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '/' | '_' | '$'))
}

pub fn map_daemon_error(message: &str, read: bool) -> ToolError {
    let lower = message.to_ascii_lowercase();
    let transport_after_send = lower.contains("timed out")
        || lower.contains("temporarily unavailable")
        || lower.contains("would block")
        || lower.contains("connection reset")
        || lower.contains("broken pipe");
    let code = if lower.contains("ambiguous") {
        "AMBIGUOUS_TARGET"
    } else if lower.contains("changed control") || lower.contains("no cached snapshot") {
        "STALE_OBSERVATION"
    } else if !read && transport_after_send {
        // The request reached the daemon; the action may have happened.
        "INDETERMINATE"
    } else if lower.contains("no longer present")
        || lower.contains("unknown ref")
        || lower.contains("not found")
    {
        "NOT_FOUND"
    } else if read
        || lower.contains("daemon")
        || lower.contains("no device")
        || lower.contains("device_not_found")
        || lower.contains("offline")
        || lower.contains("unauthorized")
    {
        "DEVICE_UNAVAILABLE"
    } else {
        "INDETERMINATE"
    };
    ToolError::new(code, message.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_names_are_unique_and_schemas_closed() {
        let mut names: Vec<&str> = registry().iter().map(|tool| tool.name).collect();
        names.sort_unstable();
        let before = names.len();
        names.dedup();
        assert_eq!(before, names.len());
        for tool in registry() {
            assert_eq!(
                tool.input_schema["additionalProperties"],
                json!(false),
                "{}",
                tool.name
            );
            assert_eq!(tool.output_schema["type"], json!("object"), "{}", tool.name);
            assert!(tool.annotations.get("readOnlyHint").is_some());
        }
    }

    #[test]
    fn app_id_validation() {
        assert!(validate_app_id("com.android.settings").is_ok());
        assert!(validate_app_id("settings").is_err());
        assert!(validate_app_id("com.x; rm -rf /").is_err());
        assert!(validate_app_id("").is_err());
    }

    #[test]
    fn daemon_error_mapping() {
        assert_eq!(
            map_daemon_error("ref @e2 is ambiguous in the current tree", false).code,
            "AMBIGUOUS_TARGET"
        );
        assert_eq!(
            map_daemon_error("ref @e2 is no longer present", false).code,
            "NOT_FOUND"
        );
        assert_eq!(
            map_daemon_error("ref @e2 belongs to a changed control", false).code,
            "STALE_OBSERVATION"
        );
        assert_eq!(
            map_daemon_error(
                "no cached snapshot for this session; run snapshot before using a ref",
                false
            )
            .code,
            "STALE_OBSERVATION"
        );
        assert_eq!(
            map_daemon_error("daemon rpc failed: Resource temporarily unavailable", false).code,
            "INDETERMINATE",
            "transport failure after an action was sent"
        );
        assert_eq!(
            map_daemon_error("daemon rpc failed: Resource temporarily unavailable", true).code,
            "DEVICE_UNAVAILABLE",
            "read timeouts never imply a side effect"
        );
        assert_eq!(
            map_daemon_error("daemon rpc failed: refused", false).code,
            "DEVICE_UNAVAILABLE"
        );
        assert_eq!(
            map_daemon_error("tap failed mid-way", false).code,
            "INDETERMINATE"
        );
        assert_eq!(
            map_daemon_error("tree dump failed", true).code,
            "DEVICE_UNAVAILABLE"
        );
    }
}
