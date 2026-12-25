//! Parse Android `uiautomator dump` XML into a platform-neutral control tree.

use super::traits::{ControlNode, Rect};
use std::collections::VecDeque;

/// Parse uiautomator hierarchy XML into a root ControlNode with nested children.
/// Refs are assigned later by `snapshot::build_snapshot` (`@eN`).
pub fn parse_uiautomator_xml(xml: &str) -> Result<ControlNode, String> {
    let nodes = extract_nodes(xml);
    if nodes.is_empty() {
        return Err("no <node> elements in uiautomator xml".into());
    }
    // Build tree by nesting: uiautomator is depth-first; each open node may contain nested nodes.
    // We parse with a stack based on sequential open/close tags.
    build_tree_from_xml(xml)
}

#[derive(Debug, Clone)]
struct RawNode {
    class: Option<String>,
    text: Option<String>,
    resource_id: Option<String>,
    content_desc: Option<String>,
    bounds: Option<Rect>,
    clickable: bool,
    enabled: bool,
    checked: Option<bool>,
    package: Option<String>,
}

fn attr<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let key = format!("{name}=");
    let i = tag.find(&key)?;
    let rest = tag[i + key.len()..].trim_start();
    let quote = rest.chars().next()?;
    if quote != '"' && quote != '\'' {
        return None;
    }
    let rest = &rest[1..];
    let end = rest.find(quote)?;
    Some(&rest[..end])
}

fn parse_bool(s: Option<&str>) -> bool {
    matches!(s, Some("true") | Some("1") | Some("True"))
}

fn parse_bounds(s: Option<&str>) -> Option<Rect> {
    // [x1,y1][x2,y2]
    let s = s?;
    let s = s.trim();
    if !s.starts_with('[') {
        return None;
    }
    let parts: Vec<&str> = s.split("][").collect();
    if parts.len() != 2 {
        return None;
    }
    let a = parts[0].trim_start_matches('[');
    let b = parts[1].trim_end_matches(']');
    let mut a = a.split(',');
    let mut b = b.split(',');
    let x1: i32 = a.next()?.trim().parse().ok()?;
    let y1: i32 = a.next()?.trim().parse().ok()?;
    let x2: i32 = b.next()?.trim().parse().ok()?;
    let y2: i32 = b.next()?.trim().parse().ok()?;
    Some(Rect {
        x: x1,
        y: y1,
        w: (x2 - x1).max(0),
        h: (y2 - y1).max(0),
    })
}

fn parse_node_tag(tag: &str) -> RawNode {
    let text = attr(tag, "text")
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let content_desc = attr(tag, "content-desc")
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let checked = attr(tag, "checked").map(|s| parse_bool(Some(s)));
    RawNode {
        class: attr(tag, "class").map(str::to_string),
        text,
        resource_id: attr(tag, "resource-id")
            .filter(|s| !s.is_empty())
            .map(str::to_string),
        content_desc,
        bounds: parse_bounds(attr(tag, "bounds")),
        clickable: parse_bool(attr(tag, "clickable")),
        enabled: attr(tag, "enabled")
            .map(|s| parse_bool(Some(s)))
            .unwrap_or(true),
        checked,
        package: attr(tag, "package").map(str::to_string),
    }
}

fn extract_nodes(xml: &str) -> Vec<RawNode> {
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some(start) = rest.find("<node") {
        let from = &rest[start..];
        let end = from.find('>').unwrap_or(from.len());
        let tag = &from[..end];
        out.push(parse_node_tag(tag));
        rest = &from[end + 1..];
    }
    out
}

/// Stack-based tree build: walk XML tokens for `<node ...>` / `</node>` / `/>`.
fn build_tree_from_xml(xml: &str) -> Result<ControlNode, String> {
    #[derive(Debug)]
    struct Frame {
        node: ControlNode,
    }
    let mut stack: Vec<Frame> = Vec::new();
    let mut roots: Vec<ControlNode> = Vec::new();
    let bytes = xml.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'<' {
            i += 1;
            continue;
        }
        // find end of tag
        let mut j = i + 1;
        while j < bytes.len() && bytes[j] != b'>' {
            j += 1;
        }
        if j >= bytes.len() {
            break;
        }
        let tag = &xml[i + 1..j];
        let self_closing = tag.ends_with('/');
        let tag_body = tag.trim_end_matches('/').trim();

        if tag_body.starts_with("node") && !tag_body.starts_with("/node") {
            let raw = parse_node_tag(tag_body);
            let cn = ControlNode {
                r#ref: String::new(), // filled by build_snapshot
                class: raw.class.or(raw.package),
                text: raw.text,
                resource_id: raw.resource_id,
                content_desc: raw.content_desc,
                bounds: raw.bounds,
                clickable: raw.clickable,
                enabled: raw.enabled,
                visible: true,
                checked: raw.checked,
                children: vec![],
            };
            if self_closing {
                if let Some(parent) = stack.last_mut() {
                    parent.node.children.push(cn);
                } else {
                    roots.push(cn);
                }
            } else {
                stack.push(Frame { node: cn });
            }
        } else if tag_body.starts_with("/node") {
            if let Some(frame) = stack.pop() {
                if let Some(parent) = stack.last_mut() {
                    parent.node.children.push(frame.node);
                } else {
                    roots.push(frame.node);
                }
            }
        }
        i = j + 1;
    }
    // Unclosed nodes (malformed) — flush stack bottom-up
    while let Some(frame) = stack.pop() {
        if let Some(parent) = stack.last_mut() {
            parent.node.children.push(frame.node);
        } else {
            roots.push(frame.node);
        }
    }
    if roots.is_empty() {
        return Err("empty control tree from xml".into());
    }
    if roots.len() == 1 {
        return Ok(roots.remove(0));
    }
    // Multiple roots — wrap
    Ok(ControlNode {
        r#ref: String::new(),
        class: Some("hierarchy".into()),
        text: None,
        resource_id: None,
        content_desc: None,
        bounds: None,
        clickable: false,
        enabled: true,
        visible: true,
        checked: None,
        children: roots,
    })
}

/// Count all nodes in the tree (for tests / diagnostics).
pub fn count_nodes(node: &ControlNode) -> usize {
    1 + node.children.iter().map(count_nodes).sum::<usize>()
}

/// Find first clickable node with text or content-desc (agent helper).
#[allow(dead_code)]
pub fn find_clickable_by_text<'a>(node: &'a ControlNode, needle: &str) -> Option<&'a ControlNode> {
    let mut q = VecDeque::from([node]);
    while let Some(n) = q.pop_front() {
        let label = n
            .text
            .as_deref()
            .or(n.content_desc.as_deref())
            .unwrap_or("");
        if n.clickable && label.contains(needle) {
            return Some(n);
        }
        for c in &n.children {
            q.push_back(c);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::snapshot::build_snapshot;

    const SAMPLE: &str = r#"<?xml version='1.0' encoding='UTF-8' standalone='yes' ?>
<hierarchy rotation="0">
  <node index="0" text="" resource-id="" class="android.widget.FrameLayout" package="com.example" content-desc="" checkable="false" checked="false" clickable="false" enabled="true" bounds="[0,0][1080,1920]">
    <node index="0" text="Hello" resource-id="com.example:id/title" class="android.widget.TextView" package="com.example" content-desc="" checkable="false" checked="false" clickable="false" enabled="true" bounds="[100,200][500,280]"/>
    <node index="1" text="Submit" resource-id="com.example:id/btn" class="android.widget.Button" package="com.example" content-desc="Submit button" checkable="false" checked="false" clickable="true" enabled="true" bounds="[100,400][400,480]"/>
    <node index="2" text="" resource-id="" class="android.widget.CheckBox" package="com.example" content-desc="Remember" checkable="true" checked="true" clickable="true" enabled="true" bounds="[100,500][148,548]"/>
  </node>
</hierarchy>"#;

    #[test]
    fn parse_bounds_rect() {
        let r = parse_bounds(Some("[0,0][1080,1920]")).unwrap();
        assert_eq!(r.w, 1080);
        assert_eq!(r.h, 1920);
    }

    #[test]
    fn parse_sample_tree_with_refs() {
        let root = parse_uiautomator_xml(SAMPLE).unwrap();
        assert!(count_nodes(&root) >= 4);
        let snap = build_snapshot(root);
        assert!(snap.refs.len() >= 4);
        assert!(snap.snapshot.contains("@e"));
        // Submit button should be findable
        let has_submit = snap.refs.values().any(|r| {
            r.name.as_deref() == Some("Submit") || r.name.as_deref() == Some("Submit button")
        });
        assert!(has_submit, "refs={:?}", snap.refs);
        // clickable center for button
        let btn = snap
            .refs
            .values()
            .find(|r| {
                r.name.as_deref() == Some("Submit") || r.name.as_deref() == Some("Submit button")
            })
            .unwrap();
        let b = btn.bounds.unwrap();
        assert_eq!(b.x + b.w / 2, 250);
        assert_eq!(b.y + b.h / 2, 440);
    }

    #[test]
    fn real_device_like_minified_xml() {
        let xml = r#"<?xml version='1.0' encoding='UTF-8' standalone='yes' ?><hierarchy rotation="0"><node index="0" text="" resource-id="" class="android.widget.FrameLayout" package="com.android.deskclock" content-desc="" checkable="false" checked="false" clickable="false" enabled="true" focusable="false" focused="false" scrollable="false" long-clickable="false" password="false" selected="false" bounds="[0,0][1080,1794]"><node index="0" text="Alarm" resource-id="com.android.deskclock:id/tab" class="android.widget.TextView" package="com.android.deskclock" content-desc="Alarm" checkable="false" checked="false" clickable="true" enabled="true" bounds="[0,72][270,216]"/></node></hierarchy>"#;
        let root = parse_uiautomator_xml(xml).unwrap();
        assert!(count_nodes(&root) >= 2);
        let snap = build_snapshot(root);
        assert!(snap.refs.len() >= 2);
        assert!(
            snap.refs
                .values()
                .any(|r| r.name.as_deref() == Some("Alarm")),
            "{:?}",
            snap.refs
        );
    }

    #[test]
    fn empty_xml_errors() {
        assert!(parse_uiautomator_xml("<hierarchy/>").is_err());
    }
}
