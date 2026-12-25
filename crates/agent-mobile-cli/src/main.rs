//! agent-mobile CLI entry: verbs + JSON/WebSocket sidecar (client-daemon).

use agent_mobile_core::cli::{
    default_session_store, run_session_id, run_session_info, run_session_list, run_state_load,
    run_state_save, run_via_daemon,
};
use agent_mobile_core::device::{default_ios_host, IosSigningConfig};
use agent_mobile_core::doctor::run_doctor;
use agent_mobile_core::ios_runner::{build_runner, RunnerBuildOptions};
use agent_mobile_core::json_out::{json_device_err, json_err, json_ok, print_json};
use agent_mobile_core::serve::{
    close_daemon, daemon_base_url, ensure_daemon, http_get_json,
    run_serve_for_session_with_credentials_and_owner,
};
use clap::{Parser, Subcommand};
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::path::PathBuf;

mod mcp;

#[derive(Parser, Debug)]
#[command(
    name = "agent-mobile",
    version,
    about = "AI Agent driven Android and iOS automation (CLI + device sidecar)",
    long_about = "Action verbs for mobile automation with agent-browser-style JSON, snapshot refs, batch, and sessions.\n\
Daemon: `agent-mobile serve` hosts a JSON API and video/control WebSockets.\n\
CLI verbs auto-start the daemon and reuse its device connection (client-daemon)."
)]
struct Cli {
    /// Emit JSON envelope {"success":true,"data":{...}}
    #[arg(long, global = true)]
    json: bool,

    /// Session name for isolation
    #[arg(long, global = true, env = "AGENT_MOBILE_SESSION")]
    session: Option<String>,

    /// Device serial (transport)
    #[arg(long, global = true, env = "AGENT_MOBILE_SERIAL")]
    serial: Option<String>,

    /// Restore state key before command
    #[arg(long, global = true, num_args = 0..=1, default_missing_value = "default")]
    restore: Option<String>,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand, Debug)]
#[command(rename_all = "snake_case")]
enum Commands {
    /// List connected devices
    Devices,
    /// Snapshot control tree with @eN refs
    Snapshot,
    /// Alias: control tree snapshot
    #[command(name = "get_control_tree", alias = "get-control-tree")]
    ControlTree,
    /// Tap by @eN ref or x,y
    Tap { target: String },
    /// Long click
    #[command(alias = "long-click")]
    LongClick {
        target: String,
        #[arg(long, default_value_t = 500)]
        duration_ms: u64,
    },
    /// Swipe from x1 y1 to x2 y2
    Swipe {
        x1: i32,
        y1: i32,
        x2: i32,
        y2: i32,
        #[arg(long, default_value_t = 300)]
        duration_ms: u64,
    },
    /// Drag from x1 y1 to x2 y2
    Drag {
        x1: i32,
        y1: i32,
        x2: i32,
        y2: i32,
        #[arg(long, default_value_t = 300)]
        duration_ms: u64,
    },
    /// Send text input
    #[command(alias = "send-text")]
    SendText { text: String },
    /// Send key (back|home|enter|keycode)
    #[command(alias = "send-key")]
    SendKey { key: String },
    /// Capture screenshot to path
    Screenshot { path: PathBuf },
    /// Start app by package
    #[command(alias = "start-app")]
    StartApp { package: String },
    /// Stop app by package
    #[command(alias = "stop-app")]
    StopApp { package: String },
    /// Install apk
    Install { path: PathBuf },
    /// Uninstall package
    Uninstall { package: String },
    /// Run shell command on device
    Shell { command: Vec<String> },
    /// Push local file to device
    Push { local: PathBuf, remote: String },
    /// Pull remote file from device
    Pull { remote: String, local: PathBuf },
    /// Assert property: visible|enabled|checked
    Is { property: String, target: String },
    /// Get field: text|role|resource_id|bounds
    Get { field: String, target: String },
    /// Diff snapshot against last/baseline
    Diff {
        #[command(subcommand)]
        what: DiffCmd,
    },
    /// Batch commands (`batch "tap @e1" "snapshot"` or `batch --stdin-json`)
    Batch {
        commands: Vec<String>,
        #[arg(long = "stdin-json", alias = "json-stdin")]
        stdin_json: bool,
        #[arg(long)]
        bail: bool,
    },
    /// Stream enable|disable|status
    Stream {
        #[command(subcommand)]
        action: StreamCmd,
    },
    /// Session list|id|info
    Session {
        #[command(subcommand)]
        action: SessionCmd,
    },
    /// State save|load
    State {
        #[command(subcommand)]
        action: StateCmd,
    },
    /// Environment self-check
    Doctor,
    /// iOS Runner lifecycle and diagnostics
    Ios {
        #[command(subcommand)]
        action: IosCmd,
    },
    /// Close this session's daemon
    Close,
    /// MCP server on stdio, for agents that use the phone in the AgentMobile app
    Mcp,
    /// Start local device sidecar (JSON API + WS + shared device)
    Serve {
        #[arg(long, default_value = "127.0.0.1")]
        host: String,
        #[arg(long, default_value_t = 0)]
        port: u16,
        #[arg(long)]
        serial: Option<String>,
        /// Protect /api/* and /ws/* for an client-owned sidecar
        #[arg(
            long = "auth-token",
            env = "AGENT_MOBILE_AUTH_TOKEN",
            hide_env_values = true
        )]
        auth_token: Option<String>,
        /// Least-privilege credential for /ws/video (requires --auth-token)
        #[arg(
            long = "video-auth-token",
            env = "AGENT_MOBILE_VIDEO_AUTH_TOKEN",
            hide_env_values = true
        )]
        video_auth_token: Option<String>,
        /// Stop this client-owned sidecar when its stdin owner pipe reaches EOF.
        #[arg(long = "owner-stdin")]
        owner_stdin: bool,
    },
}

#[derive(Subcommand, Debug)]
enum DiffCmd {
    Snapshot,
}

#[derive(Subcommand, Debug)]
enum StreamCmd {
    Enable,
    Disable,
    Status,
}

#[derive(Subcommand, Debug)]
enum SessionCmd {
    List,
    Id,
    Info,
}

#[derive(Subcommand, Debug)]
enum StateCmd {
    Save { key: String },
    Load { key: String },
}

#[derive(Subcommand, Debug)]
enum IosCmd {
    /// Build, install, or launch the XCTest Runner
    Runner {
        #[command(subcommand)]
        action: IosRunnerCmd,
    },
    /// Check pairing, Developer Mode, profile and transport
    Doctor,
}

#[derive(Subcommand, Debug)]
enum IosRunnerCmd {
    /// Build the owned XCTest Runner with BYO signing
    Build {
        #[arg(long)]
        project: Option<PathBuf>,
        #[arg(long)]
        scheme: Option<String>,
        #[arg(long)]
        derived_data: Option<PathBuf>,
        #[arg(long, env = "AGENT_MOBILE_IOS_TEAM_ID")]
        team_id: Option<String>,
        #[arg(long)]
        signing_identity: Option<String>,
        #[arg(long)]
        provisioning_profile: Option<PathBuf>,
        #[arg(long)]
        p12: Option<PathBuf>,
        #[arg(long, default_value = "AGENT_MOBILE_P12_PASSWORD")]
        p12_password_env: String,
        #[arg(long)]
        dry_run: bool,
    },
    /// Install a signed *-Runner.app and its sibling target host app
    Install {
        #[arg(env = "AGENT_MOBILE_IOS_RUNNER_PATH")]
        path: PathBuf,
    },
    /// Launch the installed Runner and create the host forward
    Launch,
}

fn main() {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::from_default_env()
                .add_directive("agent_mobile=info".parse().unwrap_or_default()),
        )
        .with_writer(std::io::stderr)
        // It would report a broken stderr on stderr, and that panics. A daemon whose log nobody
        // reads any more must still come to its end.
        .log_internal_errors(false)
        .try_init();

    let cli = Cli::parse();
    if matches!(cli.command, Commands::Mcp) {
        std::process::exit(mcp::run());
    }
    let as_json = cli.json;

    let code = match run(cli, as_json) {
        Ok(c) => c,
        Err(e) => {
            if as_json {
                print_json(&json_err(e.to_string()));
            } else {
                eprintln!("error: {e}");
            }
            1
        }
    };
    std::process::exit(code);
}

fn rpc_for_session(serial: Option<&str>, session: &str, verb: &str, params: Value) -> Value {
    run_via_daemon(verb, params, serial, session)
}

fn sync_session_from_daemon(store: &agent_mobile_core::session::SessionStore, session: &str) {
    let status = daemon_base_url(session)
        .and_then(|url| http_get_json(&format!("{url}/status")).ok())
        .filter(|status| {
            status.get("service").and_then(Value::as_str) == Some("agent-mobile")
                && status.get("session").and_then(Value::as_str) == Some(session)
        });
    let Ok(Some(mut info)) = store.get(session) else {
        return;
    };
    let Some(status) = status else {
        info.stream_enabled = false;
        let _ = store.save(&info);
        return;
    };
    info.device_serial = status
        .get("serial")
        .and_then(Value::as_str)
        .map(str::to_owned);
    info.stream_enabled = status
        .get("stream_enabled")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let _ = store.save(&info);
}

fn run(cli: Cli, prefer_json: bool) -> anyhow::Result<i32> {
    let session_name = cli.session.clone().unwrap_or_else(|| "default".into());
    let serial = cli.serial.clone();
    let serial_ref = serial.as_deref();
    let want_json = prefer_json || cli.json;
    let store = default_session_store();
    let metadata_needed = cli.restore.is_some()
        || !matches!(
            &cli.command,
            Commands::Session {
                action: SessionCmd::List
            } | Commands::Close
        );
    if metadata_needed {
        store.get_or_create(&session_name)?;
    }

    if let Some(key) = &cli.restore {
        let restored = store
            .load_state(&session_name, key)
            .map_err(|error| anyhow::anyhow!("restore state {key}: {error}"))?;
        store
            .save_state(&session_name, "last_snapshot", &restored)
            .map_err(|error| anyhow::anyhow!("restore state {key}: {error}"))?;
    }

    let rpc = |serial: Option<&str>, verb: &str, params: Value| {
        let value = rpc_for_session(serial, &session_name, verb, params);
        if value.get("success").and_then(Value::as_bool) == Some(true) {
            sync_session_from_daemon(&store, &session_name);
        }
        value
    };

    let emit = |v: Value, human: String| -> i32 {
        if want_json {
            print_json(&v);
        } else if let Some(err) = v.get("error").and_then(|e| e.as_str()) {
            eprintln!("{err}");
        } else if let Some(data) = v.get("data") {
            if let Some(s) = data.as_str() {
                println!("{s}");
            } else if human.is_empty() {
                println!("{}", serde_json::to_string_pretty(data).unwrap_or_default());
            } else {
                println!("{human}");
            }
        } else {
            println!("{human}");
        }
        if v.get("success").and_then(|s| s.as_bool()) == Some(false) {
            1
        } else {
            0
        }
    };

    match cli.command {
        Commands::Serve {
            host,
            port,
            serial,
            auth_token,
            video_auth_token,
            owner_stdin,
        } => {
            let serial = serial.or(cli.serial.clone());
            let serve_session = session_name.clone();
            let owner_shutdown = owner_stdin.then(|| {
                let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel();
                std::thread::spawn(move || {
                    let mut input = std::io::stdin().lock();
                    let mut buffer = [0_u8; 1024];
                    loop {
                        match input.read(&mut buffer) {
                            Ok(0) | Err(_) => break,
                            Ok(_) => {}
                        }
                    }
                    let _ = shutdown_tx.send(());
                });
                shutdown_rx
            });
            let rt = tokio::runtime::Runtime::new()?;
            rt.block_on(async move {
                let actual = run_serve_for_session_with_credentials_and_owner(
                    &host,
                    port,
                    serial,
                    &serve_session,
                    auth_token,
                    video_auth_token,
                    owner_shutdown,
                )
                .await?;
                // Not `eprintln!`, which panics when nobody reads it any more.
                let _ = writeln!(
                    std::io::stderr(),
                    "agent-mobile serve on http://{host}:{actual}/"
                );
                Ok::<(), anyhow::Error>(())
            })?;
            Ok(0)
        }
        Commands::Ios { action } => match action {
            IosCmd::Runner {
                action:
                    IosRunnerCmd::Build {
                        project,
                        scheme,
                        derived_data,
                        team_id,
                        signing_identity,
                        provisioning_profile,
                        p12,
                        p12_password_env,
                        dry_run,
                    },
            } => {
                let data = build_runner(&RunnerBuildOptions {
                    project,
                    scheme,
                    derived_data,
                    team_id,
                    signing_identity,
                    provisioning_profile,
                    p12_path: p12,
                    p12_password_env: Some(p12_password_env),
                    dry_run,
                })?;
                // Without words, the plan itself is printed.
                let done = if dry_run { "" } else { "iOS Runner built" };
                Ok(emit(json_ok(data), done.into()))
            }
            IosCmd::Runner {
                action: IosRunnerCmd::Install { path },
            } => {
                let (host, ios_serial) = selected_ios_host(serial_ref)?;
                let result = host.install_runner(
                    &ios_serial,
                    path.to_string_lossy().as_ref(),
                    &IosSigningConfig::default(),
                );
                let value = match result {
                    Ok(()) => json_ok(json!({
                        "installed": path,
                        "serial": ios_serial,
                    })),
                    Err(error) => json_device_err(&error),
                };
                Ok(emit(value, "iOS Runner installed".into()))
            }
            IosCmd::Runner {
                action: IosRunnerCmd::Launch,
            } => {
                let (_host, ios_serial) = selected_ios_host(serial_ref)?;
                // The daemon must own the host stack: a Runner launched by this
                // short-lived CLI process would otherwise be torn down as soon
                // as the command returns. `ping` forces lazy attachment without
                // issuing an application gesture.
                let mut value = rpc(Some(&ios_serial), "ping", json!({}));
                if let Some(data) = value.get_mut("data").and_then(Value::as_object_mut) {
                    data.insert("runner".into(), json!("launched"));
                    data.insert("session".into(), json!(&session_name));
                    if let Some(url) = daemon_base_url(&session_name) {
                        data.insert("daemon_url".into(), json!(url));
                    }
                }
                Ok(emit(value, "iOS Runner launched".into()))
            }
            IosCmd::Doctor => {
                let (host, ios_serial) = selected_ios_host(serial_ref)?;
                let value = match host.doctor(&ios_serial) {
                    Ok(report) => json_ok(report),
                    Err(error) => json_device_err(&error),
                };
                Ok(emit(value, String::new()))
            }
        },
        Commands::Doctor => {
            let mut report = run_doctor();
            // Include daemon status when available
            if let Ok(url) = ensure_daemon(cli.serial.as_deref(), &session_name) {
                if let Ok(st) = http_get_json(&format!("{url}/status")) {
                    report.notes.push(format!(
                        "daemon up port={} command_count={}",
                        st.get("port").and_then(|v| v.as_u64()).unwrap_or(0),
                        st.get("command_count")
                            .and_then(|v| v.as_u64())
                            .unwrap_or(0)
                    ));
                }
            }
            let ok = report.ok;
            if prefer_json || cli.json {
                print_json(&json!({ "success": true, "data": report }));
            } else {
                println!(
                    "adb_on_path={} server_up={} devices={} fake={}",
                    report.adb_on_path,
                    report.adb_server_up,
                    report.device_count,
                    report.fake_device_mode
                );
                for n in &report.notes {
                    println!("note: {n}");
                }
            }
            Ok(if ok { 0 } else { 1 })
        }
        Commands::Close => {
            let value = close_daemon(&session_name).unwrap_or_else(json_err);
            if value.get("success").and_then(Value::as_bool) == Some(true) {
                sync_session_from_daemon(&store, &session_name);
            }
            Ok(emit(value, format!("closed session {session_name}")))
        }
        Commands::Devices => {
            let v = rpc(serial_ref, "devices", json!({}));
            Ok(emit(v, "devices listed".into()))
        }
        Commands::Snapshot => {
            let v = rpc(serial_ref, "snapshot", json!({}));
            if let Some(data) = v.get("data") {
                let _ = store.save_state(&session_name, "last_snapshot", data);
            }
            Ok(emit(v, "snapshot ok".into()))
        }
        Commands::ControlTree => {
            let v = rpc(serial_ref, "get_control_tree", json!({}));
            if let Some(data) = v.get("data") {
                let _ = store.save_state(&session_name, "last_snapshot", data);
            }
            Ok(emit(v, "control tree ok".into()))
        }
        Commands::Tap { target } => {
            let v = rpc(serial_ref, "tap", json!({ "target": target }));
            Ok(emit(v, "tap ok".into()))
        }
        Commands::LongClick {
            target,
            duration_ms,
        } => {
            let v = rpc(
                serial_ref,
                "long_click",
                json!({ "target": target, "duration_ms": duration_ms }),
            );
            Ok(emit(v, "long_click ok".into()))
        }
        Commands::Swipe {
            x1,
            y1,
            x2,
            y2,
            duration_ms,
        } => {
            let v = rpc(
                serial_ref,
                "swipe",
                json!({ "x1": x1, "y1": y1, "x2": x2, "y2": y2, "duration_ms": duration_ms }),
            );
            Ok(emit(v, "swipe ok".into()))
        }
        Commands::Drag {
            x1,
            y1,
            x2,
            y2,
            duration_ms,
        } => {
            let v = rpc(
                serial_ref,
                "drag",
                json!({ "x1": x1, "y1": y1, "x2": x2, "y2": y2, "duration_ms": duration_ms }),
            );
            Ok(emit(v, "drag ok".into()))
        }
        Commands::SendText { text } => {
            let v = rpc(serial_ref, "send_text", json!({ "text": text }));
            Ok(emit(v, "sent text".into()))
        }
        Commands::SendKey { key } => {
            let v = rpc(serial_ref, "send_key", json!({ "key": key }));
            Ok(emit(v, format!("key {key}")))
        }
        Commands::Screenshot { path } => {
            let v = rpc(
                serial_ref,
                "screenshot",
                json!({ "path": path.to_string_lossy() }),
            );
            Ok(emit(v, format!("screenshot {}", path.display())))
        }
        Commands::StartApp { package } => {
            let v = rpc(serial_ref, "start_app", json!({ "package": package }));
            Ok(emit(v, format!("start {package}")))
        }
        Commands::StopApp { package } => {
            let v = rpc(serial_ref, "stop_app", json!({ "package": package }));
            Ok(emit(v, format!("stop {package}")))
        }
        Commands::Install { path } => {
            let v = rpc(
                serial_ref,
                "install",
                json!({ "path": path.to_string_lossy() }),
            );
            Ok(emit(v, "install ok".into()))
        }
        Commands::Uninstall { package } => {
            let v = rpc(serial_ref, "uninstall", json!({ "package": package }));
            Ok(emit(v, format!("uninstall {package}")))
        }
        Commands::Shell { command } => {
            let cmd = shell_words::join(command);
            let v = rpc(serial_ref, "shell", json!({ "command": cmd }));
            Ok(emit(v, "shell ok".into()))
        }
        Commands::Push { local, remote } => {
            let v = rpc(
                serial_ref,
                "push",
                json!({ "local": local.to_string_lossy(), "remote": remote }),
            );
            Ok(emit(v, "push ok".into()))
        }
        Commands::Pull { remote, local } => {
            let v = rpc(
                serial_ref,
                "pull",
                json!({ "remote": remote, "local": local.to_string_lossy() }),
            );
            Ok(emit(v, "pull ok".into()))
        }
        Commands::Is { property, target } => {
            let v = rpc(
                serial_ref,
                "is",
                json!({ "property": property, "target": target }),
            );
            Ok(emit(v, format!("is {property} {target}")))
        }
        Commands::Get { field, target } => {
            let v = rpc(
                serial_ref,
                "get",
                json!({ "field": field, "target": target }),
            );
            Ok(emit(v, format!("get {field} {target}")))
        }
        Commands::Diff {
            what: DiffCmd::Snapshot,
        } => {
            let baseline = store.load_state(&session_name, "last_snapshot").ok();
            let v = rpc(serial_ref, "diff_snapshot", json!({ "baseline": baseline }));
            Ok(emit(v, "diff ok".into()))
        }
        Commands::Batch {
            commands,
            stdin_json,
            bail,
        } => {
            let use_stdin = stdin_json || commands.is_empty();
            let parsed: Vec<Vec<String>> = if use_stdin {
                let mut buf = String::new();
                std::io::stdin().read_to_string(&mut buf)?;
                serde_json::from_str(buf.trim()).map_err(|e| anyhow::anyhow!("batch json: {e}"))?
            } else {
                commands
                    .into_iter()
                    .map(|command| {
                        shell_words::split(&command)
                            .map_err(|error| anyhow::anyhow!("batch command {command:?}: {error}"))
                    })
                    .collect::<anyhow::Result<Vec<_>>>()?
            };
            let v = rpc(
                serial_ref,
                "batch",
                json!({ "commands": parsed, "bail": bail }),
            );
            if let Some(snapshot) = v
                .get("data")
                .and_then(|data| data.get("results"))
                .and_then(Value::as_array)
                .and_then(|results| {
                    results.iter().rev().find_map(|result| {
                        result.get("data").filter(|data| {
                            data.get("tree").is_some()
                                && data.get("refs").is_some()
                                && data.get("snapshot").is_some()
                        })
                    })
                })
            {
                let _ = store.save_state(&session_name, "last_snapshot", snapshot);
            }
            Ok(emit(v, "batch ok".into()))
        }
        Commands::Stream { action } => {
            let a = match action {
                StreamCmd::Enable => "enable",
                StreamCmd::Disable => "disable",
                StreamCmd::Status => "status",
            };
            let v = rpc(serial_ref, "stream", json!({ "action": a }));
            Ok(emit(v, format!("stream {a}")))
        }
        Commands::Session { action } => {
            let v = match action {
                SessionCmd::List => run_session_list(&store),
                SessionCmd::Id => run_session_id(&store, &session_name),
                SessionCmd::Info => {
                    sync_session_from_daemon(&store, &session_name);
                    run_session_info(&store, &session_name)
                }
            };
            Ok(emit(v, "session ok".into()))
        }
        Commands::State { action } => {
            let v = match action {
                StateCmd::Save { key } => {
                    let val = store
                        .load_state(&session_name, "last_snapshot")
                        .unwrap_or(json!({}));
                    run_state_save(&store, &session_name, &key, val)
                }
                StateCmd::Load { key } => run_state_load(&store, &session_name, &key),
            };
            Ok(emit(v, "state ok".into()))
        }
        Commands::Mcp => unreachable!("main serves it, without a session"),
    }
}

fn selected_ios_host(
    requested_serial: Option<&str>,
) -> anyhow::Result<(
    std::sync::Arc<dyn agent_mobile_core::device::IosHostStack>,
    String,
)> {
    let host = default_ios_host()?;
    let devices = host.list_devices()?;
    let serial = match requested_serial {
        Some(serial) => devices
            .iter()
            .find(|device| device.serial == serial)
            .map(|device| device.serial.clone())
            .ok_or_else(|| anyhow::anyhow!("iOS device not found: {serial}"))?,
        None => devices
            .first()
            .map(|device| device.serial.clone())
            .ok_or_else(|| anyhow::anyhow!("no iOS device connected"))?,
    };
    Ok((host, serial))
}
