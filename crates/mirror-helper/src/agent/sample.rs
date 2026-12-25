//! Screens for tests, built by hand.

use std::time::{Duration, Instant};

use mirror_input::{Area, FrontApp, Node, NodeKey, Role, Tree};

pub struct Page(pub Tree);

impl Page {
    pub fn new() -> Self {
        Self(Tree {
            app: Some(app("Settings")),
            complete: true,
            ..Tree::default()
        })
    }

    pub fn add(&mut self, parent: Option<usize>, node: Node) -> usize {
        let index = self.0.nodes.len();
        self.0.nodes.push(Node { parent, ..node });
        index
    }

    pub fn top(&mut self, node: Node) -> usize {
        self.add(None, node)
    }

    pub fn text(&mut self, label: &str, top: f64) -> usize {
        self.top(node(Role::Text, label, row(top)))
    }

    pub fn button(&mut self, label: &str, top: f64) -> usize {
        self.top(button(label, row(top)))
    }

    /// As Android gives a row of its settings: only the row reacts, and it has no text of its own.
    pub fn switch_row(&mut self, title: &str, note: &str, on: bool, top: f64) -> usize {
        let line = self.top(Node {
            clickable: true,
            ..node(Role::Cell, "", row(top))
        });
        self.add(Some(line), node(Role::Text, title, part(top, 0.05, 0.4)));
        if !note.is_empty() {
            let below = Area(0.05, top + 0.04, 0.4, top + 0.055);
            self.add(Some(line), node(Role::Text, note, below));
        }
        let knob = node(Role::Switch, "", part(top, 0.8, 0.95));
        self.add(
            Some(line),
            Node {
                checked: Some(on),
                ..knob
            },
        );
        line
    }

    /// A row that reacts, with a button of its own at the end.
    pub fn row_with_button(&mut self, title: &str, action: &str, top: f64) -> usize {
        let line = self.top(Node {
            clickable: true,
            ..node(Role::Cell, "", row(top))
        });
        self.add(Some(line), node(Role::Text, title, part(top, 0.05, 0.4)));
        self.add(Some(line), button(action, part(top, 0.8, 0.95)))
    }
}

pub fn app(name: &str) -> FrontApp {
    FrontApp {
        name: name.into(),
        id: format!("com.example.{}", name.to_lowercase()),
    }
}

/// The height of every row here.
pub const ROW: f64 = 0.06;

pub fn row(top: f64) -> Area {
    Area(0.0, top, 1.0, top + ROW)
}

pub fn part(top: f64, left: f64, right: f64) -> Area {
    Area(left, top + 0.01, right, top + 0.04)
}

pub fn node(role: Role, label: &str, area: Area) -> Node {
    Node {
        parent: None,
        key: NodeKey {
            reading: 0,
            index: 0,
        },
        role,
        label: label.into(),
        value: None,
        hint: None,
        id: None,
        area,
        enabled: true,
        checked: None,
        focused: false,
        password: false,
        clickable: false,
        scrollable: false,
        field: None,
    }
}

pub fn button(label: &str, area: Area) -> Node {
    Node {
        clickable: true,
        ..node(Role::Button, label, area)
    }
}

pub fn switch(label: &str, on: bool, area: Area) -> Node {
    Node {
        clickable: true,
        checked: Some(on),
        ..node(Role::Switch, label, area)
    }
}

pub fn field(hint: &str, value: &str, area: Area) -> Node {
    Node {
        clickable: true,
        hint: Some(hint.into()),
        value: Some(value.into()).filter(|value: &String| !value.is_empty()),
        ..node(Role::TextField, "", area)
    }
}

/// `count` nodes: rows of a long list, each with a title, a note and a switch.
pub fn long(count: usize) -> Tree {
    let mut page = Page::new();
    let height = 4.0 / count as f64;
    for line in 0..count / 4 {
        let (title, note) = (format!("Setting {line}"), format!("Note {line}"));
        let top = line as f64 * height;
        let first = page.switch_row(&title, &note, line % 2 == 0, top);
        for node in &mut page.0.nodes[first..] {
            (node.area.1, node.area.3) = (top, top + height);
        }
    }
    page.0
}

/// A debug build is many times slower, and other work runs at the same time. This only finds
/// what grows with the square of the nodes.
pub const LIMIT: Duration = Duration::from_millis(if cfg!(debug_assertions) { 2000 } else { 50 });

pub fn quickest(work: impl Fn()) -> Duration {
    let once = |_| {
        let start = Instant::now();
        work();
        start.elapsed()
    };
    (0..5).map(once).min().unwrap()
}
