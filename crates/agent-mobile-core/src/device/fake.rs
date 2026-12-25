//! Injectable FakeDevice for offline CLI / integration tests.

use super::traits::{
    ControlNode, Device, DeviceError, DeviceInfo, InputEvent, Platform, Rect, Screenshot,
};
use parking_lot::Mutex;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;

#[derive(Debug, Default, Clone)]
pub struct FakeAction {
    pub name: String,
    pub args: Vec<String>,
}

/// In-memory device used when `AGENT_MOBILE_FAKE_DEVICE=1` or injected in tests.
#[derive(Clone)]
pub struct FakeDevice {
    serial: String,
    stream_on: Arc<AtomicBool>,
    actions: Arc<Mutex<Vec<FakeAction>>>,
    tree: Arc<Mutex<ControlNode>>,
    files: Arc<Mutex<HashMap<String, Vec<u8>>>>,
    counter: Arc<AtomicU64>,
}

impl Default for FakeDevice {
    fn default() -> Self {
        Self::new("fake-device-001")
    }
}

impl FakeDevice {
    pub fn new(serial: impl Into<String>) -> Self {
        let tree = ControlNode {
            r#ref: "@e1".into(),
            class: Some("FrameLayout".into()),
            text: Some("Root".into()),
            resource_id: None,
            content_desc: None,
            bounds: Some(Rect {
                x: 0,
                y: 0,
                w: 1080,
                h: 1920,
            }),
            clickable: false,
            enabled: true,
            visible: true,
            checked: None,
            children: vec![
                ControlNode {
                    r#ref: "@e2".into(),
                    class: Some("Button".into()),
                    text: Some("Submit".into()),
                    resource_id: Some("com.example:id/submit".into()),
                    content_desc: Some("Submit button".into()),
                    bounds: Some(Rect {
                        x: 100,
                        y: 200,
                        w: 200,
                        h: 80,
                    }),
                    clickable: true,
                    enabled: true,
                    visible: true,
                    checked: None,
                    children: vec![],
                },
                ControlNode {
                    r#ref: "@e3".into(),
                    class: Some("EditText".into()),
                    text: Some("".into()),
                    resource_id: Some("com.example:id/email".into()),
                    content_desc: Some("Email".into()),
                    bounds: Some(Rect {
                        x: 100,
                        y: 320,
                        w: 400,
                        h: 80,
                    }),
                    clickable: true,
                    enabled: true,
                    visible: true,
                    checked: None,
                    children: vec![],
                },
                ControlNode {
                    r#ref: "@e4".into(),
                    class: Some("CheckBox".into()),
                    text: Some("Remember".into()),
                    resource_id: None,
                    content_desc: None,
                    bounds: Some(Rect {
                        x: 100,
                        y: 440,
                        w: 48,
                        h: 48,
                    }),
                    clickable: true,
                    enabled: true,
                    visible: true,
                    checked: Some(false),
                    children: vec![],
                },
            ],
        };
        Self {
            serial: serial.into(),
            stream_on: Arc::new(AtomicBool::new(false)),
            actions: Arc::new(Mutex::new(Vec::new())),
            tree: Arc::new(Mutex::new(tree)),
            files: Arc::new(Mutex::new(HashMap::new())),
            counter: Arc::new(AtomicU64::new(0)),
        }
    }

    pub fn actions(&self) -> Vec<FakeAction> {
        self.actions.lock().clone()
    }

    pub fn set_control_tree(&self, tree: ControlNode) {
        *self.tree.lock() = tree;
    }

    fn log(&self, name: &str, args: &[&str]) {
        self.actions.lock().push(FakeAction {
            name: name.into(),
            args: args.iter().map(|s| (*s).to_string()).collect(),
        });
        self.counter.fetch_add(1, Ordering::SeqCst);
    }

    pub fn info(&self) -> DeviceInfo {
        DeviceInfo {
            serial: self.serial.clone(),
            state: "device".into(),
            platform: Platform::Fake,
            model: Some("FakePhone".into()),
        }
    }

    /// Resolve `@eN` ref to center point of bounds.
    pub fn resolve_ref(&self, r: &str) -> Result<(i32, i32), DeviceError> {
        let key = r.trim().trim_start_matches('@');
        let key = if key.starts_with('e') {
            format!("@{}", key)
        } else {
            format!("@e{}", key)
        };
        // also accept full @eN
        let key = if r.starts_with("@e") {
            r.to_string()
        } else if r.starts_with('e') {
            format!("@{}", r)
        } else {
            key
        };
        fn find(node: &ControlNode, target: &str) -> Option<(i32, i32)> {
            if node.r#ref == target {
                if let Some(b) = node.bounds {
                    return Some((b.x + b.w / 2, b.y + b.h / 2));
                }
            }
            for c in &node.children {
                if let Some(p) = find(c, target) {
                    return Some(p);
                }
            }
            None
        }
        let tree = self.tree.lock();
        find(&tree, &key).ok_or_else(|| DeviceError::msg(format!("unknown ref {r}")))
    }

    pub fn find_node(&self, r: &str) -> Result<ControlNode, DeviceError> {
        let target = if r.starts_with('@') {
            r.to_string()
        } else {
            format!("@{r}")
        };
        fn find(node: &ControlNode, target: &str) -> Option<ControlNode> {
            if node.r#ref == target {
                return Some(node.clone());
            }
            for c in &node.children {
                if let Some(n) = find(c, target) {
                    return Some(n);
                }
            }
            None
        }
        find(&self.tree.lock(), &target).ok_or_else(|| DeviceError::msg(format!("unknown ref {r}")))
    }
}

impl Device for FakeDevice {
    fn platform(&self) -> Platform {
        Platform::Fake
    }

    fn serial(&self) -> &str {
        &self.serial
    }

    fn tap(&self, x: i32, y: i32) -> Result<(), DeviceError> {
        self.log("tap", &[&x.to_string(), &y.to_string()]);
        Ok(())
    }

    fn long_click(&self, x: i32, y: i32, duration_ms: u64) -> Result<(), DeviceError> {
        self.log(
            "long_click",
            &[&x.to_string(), &y.to_string(), &duration_ms.to_string()],
        );
        Ok(())
    }

    fn swipe(
        &self,
        x1: i32,
        y1: i32,
        x2: i32,
        y2: i32,
        duration_ms: u64,
    ) -> Result<(), DeviceError> {
        self.log(
            "swipe",
            &[
                &x1.to_string(),
                &y1.to_string(),
                &x2.to_string(),
                &y2.to_string(),
                &duration_ms.to_string(),
            ],
        );
        Ok(())
    }

    fn drag(
        &self,
        x1: i32,
        y1: i32,
        x2: i32,
        y2: i32,
        duration_ms: u64,
    ) -> Result<(), DeviceError> {
        self.log(
            "drag",
            &[
                &x1.to_string(),
                &y1.to_string(),
                &x2.to_string(),
                &y2.to_string(),
                &duration_ms.to_string(),
            ],
        );
        Ok(())
    }

    fn send_text(&self, text: &str) -> Result<(), DeviceError> {
        self.log("send_text", &[text]);
        fn update_first_edit_text(node: &mut ControlNode, text: &str) -> bool {
            if node.class.as_deref() == Some("EditText") {
                node.text = Some(text.to_string());
                return true;
            }
            node.children
                .iter_mut()
                .any(|child| update_first_edit_text(child, text))
        }
        update_first_edit_text(&mut self.tree.lock(), text);
        Ok(())
    }

    fn send_key(&self, key: &str) -> Result<(), DeviceError> {
        self.log("send_key", &[key]);
        Ok(())
    }

    fn screenshot(&self, path: &str) -> Result<Screenshot, DeviceError> {
        self.log("screenshot", &[path]);
        // minimal 1x1 PNG
        let png: &[u8] = &[
            0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48,
            0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00,
            0x00, 0x90, 0x77, 0x53, 0xDE, 0x00, 0x00, 0x00, 0x0C, 0x49, 0x44, 0x41, 0x54, 0x78,
            0x9C, 0x63, 0x90, 0x4B, 0xB9, 0x03, 0x00, 0x02, 0x02, 0x01, 0x5F, 0x47, 0x7E, 0x48,
            0x7C, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
        ];
        if let Some(parent) = std::path::Path::new(path).parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        std::fs::write(path, png).map_err(|e| DeviceError::msg(e.to_string()))?;
        Ok(Screenshot {
            path: path.into(),
            width: 1,
            height: 1,
        })
    }

    fn get_control_tree(&self) -> Result<ControlNode, DeviceError> {
        self.log("get_control_tree", &[]);
        Ok(self.tree.lock().clone())
    }

    fn start_app(&self, package: &str) -> Result<(), DeviceError> {
        self.log("start_app", &[package]);
        Ok(())
    }

    fn stop_app(&self, package: &str) -> Result<(), DeviceError> {
        self.log("stop_app", &[package]);
        Ok(())
    }

    fn install_app(&self, path: &str) -> Result<(), DeviceError> {
        self.log("install", &[path]);
        Ok(())
    }

    fn uninstall_app(&self, package: &str) -> Result<(), DeviceError> {
        self.log("uninstall", &[package]);
        Ok(())
    }

    fn shell(&self, command: &str) -> Result<String, DeviceError> {
        self.log("shell", &[command]);
        Ok(format!("fake-shell-ok: {command}"))
    }

    fn push(&self, local: &str, remote: &str) -> Result<(), DeviceError> {
        self.log("push", &[local, remote]);
        let data = std::fs::read(local).unwrap_or_default();
        self.files.lock().insert(remote.into(), data);
        Ok(())
    }

    fn pull(&self, remote: &str, local: &str) -> Result<(), DeviceError> {
        self.log("pull", &[remote, local]);
        let data = self
            .files
            .lock()
            .get(remote)
            .cloned()
            .unwrap_or_else(|| b"fake-file".to_vec());
        if let Some(parent) = std::path::Path::new(local).parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        std::fs::write(local, data).map_err(|e| DeviceError::msg(e.to_string()))?;
        Ok(())
    }

    fn stream_start(&self) -> Result<(), DeviceError> {
        self.log("stream_start", &[]);
        self.stream_on.store(true, Ordering::SeqCst);
        Ok(())
    }

    fn stream_stop(&self) -> Result<(), DeviceError> {
        self.log("stream_stop", &[]);
        self.stream_on.store(false, Ordering::SeqCst);
        Ok(())
    }

    fn stream_enabled(&self) -> bool {
        self.stream_on.load(Ordering::SeqCst)
    }

    fn inject_event(&self, event: &InputEvent) -> Result<(), DeviceError> {
        match event {
            InputEvent::Tap { point } => self.tap(point.x, point.y),
            InputEvent::LongClick { point, duration_ms } => {
                self.long_click(point.x, point.y, *duration_ms)
            }
            InputEvent::Swipe {
                from,
                to,
                duration_ms,
            } => self.swipe(from.x, from.y, to.x, to.y, *duration_ms),
            InputEvent::Drag {
                from,
                to,
                duration_ms,
            } => self.drag(from.x, from.y, to.x, to.y, *duration_ms),
            InputEvent::Text { text } => self.send_text(text),
            InputEvent::Key { key } => self.send_key(key),
        }
    }
}
