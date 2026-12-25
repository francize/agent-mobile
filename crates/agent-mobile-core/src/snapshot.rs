//! Snapshot helpers: control tree → `@eN` refs map (agent-browser style).

use crate::device::ControlNode;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RefInfo {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resource_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bounds: Option<crate::device::Rect>,
    pub clickable: bool,
    pub enabled: bool,
    pub visible: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub checked: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SnapshotData {
    pub tree: ControlNode,
    pub refs: BTreeMap<String, RefInfo>,
    /// Human-readable tree listing with refs (agent-browser style).
    pub snapshot: String,
}

/// Assign sequential `@eN` refs if missing and collect ref map.
pub fn build_snapshot(mut root: ControlNode) -> SnapshotData {
    let mut counter = 0u32;
    assign_refs(&mut root, &mut counter);
    let mut refs = BTreeMap::new();
    collect_refs(&root, &mut refs);
    let snapshot = format_tree(&root, 0);
    SnapshotData {
        tree: root,
        refs,
        snapshot,
    }
}

fn assign_refs(node: &mut ControlNode, counter: &mut u32) {
    if node.r#ref.is_empty() || !node.r#ref.starts_with("@e") {
        *counter += 1;
        node.r#ref = format!("@e{counter}");
    } else if let Ok(n) = node.r#ref.trim_start_matches("@e").parse::<u32>() {
        if n > *counter {
            *counter = n;
        }
    }
    for child in &mut node.children {
        assign_refs(child, counter);
    }
}

fn collect_refs(node: &ControlNode, refs: &mut BTreeMap<String, RefInfo>) {
    let key = node.r#ref.trim_start_matches('@').to_string();
    refs.insert(
        key,
        RefInfo {
            role: node.class.clone(),
            name: node.text.clone().or_else(|| node.content_desc.clone()),
            resource_id: node.resource_id.clone(),
            bounds: node.bounds,
            clickable: node.clickable,
            enabled: node.enabled,
            visible: node.visible,
            checked: node.checked,
        },
    );
    for c in &node.children {
        collect_refs(c, refs);
    }
}

fn format_tree(node: &ControlNode, depth: usize) -> String {
    let indent = "  ".repeat(depth);
    let name = node
        .text
        .as_deref()
        .or(node.content_desc.as_deref())
        .unwrap_or("");
    let role = node.class.as_deref().unwrap_or("node");
    let mut s = format!("{indent}{} {role} \"{name}\"\n", node.r#ref);
    for c in &node.children {
        s.push_str(&format_tree(c, depth + 1));
    }
    s
}

pub fn snapshot_to_json(data: &SnapshotData) -> Value {
    json!({
        "snapshot": data.snapshot,
        "refs": data.refs,
        "tree": data.tree,
    })
}

/// Flatten tree for diffing.
pub fn flatten_refs(node: &ControlNode) -> BTreeMap<String, String> {
    let mut m = BTreeMap::new();
    fn walk(n: &ControlNode, m: &mut BTreeMap<String, String>) {
        let summary = format!(
            "{}|{}|{}",
            n.class.as_deref().unwrap_or(""),
            n.text.as_deref().unwrap_or(""),
            n.resource_id.as_deref().unwrap_or("")
        );
        m.insert(n.r#ref.clone(), summary);
        for c in &n.children {
            walk(c, m);
        }
    }
    walk(node, &mut m);
    m
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::device::{ControlNode, Rect};

    #[test]
    fn snapshot_assigns_refs() {
        let root = ControlNode {
            r#ref: "@e1".into(),
            class: Some("Root".into()),
            text: Some("r".into()),
            resource_id: None,
            content_desc: None,
            bounds: None,
            clickable: false,
            enabled: true,
            visible: true,
            checked: None,
            children: vec![ControlNode {
                r#ref: "@e2".into(),
                class: Some("Button".into()),
                text: Some("OK".into()),
                resource_id: None,
                content_desc: None,
                bounds: Some(Rect {
                    x: 0,
                    y: 0,
                    w: 10,
                    h: 10,
                }),
                clickable: true,
                enabled: true,
                visible: true,
                checked: None,
                children: vec![],
            }],
        };
        let snap = build_snapshot(root);
        assert!(snap.refs.contains_key("e1"));
        assert!(snap.refs.contains_key("e2"));
        assert!(snap.snapshot.contains("@e2"));
        assert_eq!(snap.refs["e2"].name.as_deref(), Some("OK"));
    }
}
