//! What is on the screen at one moment: the nodes that a reading gives, and what a finger does
//! to each of them.

use super::fields::Input;
use super::pages::Page;
use crate::tree::{Area, FrontApp, Node, NodeKey, Role};

/// Of the visible picture, like every point that an agent sees.
pub(super) type Point = (f64, f64);

#[derive(Debug, Clone, PartialEq)]
pub(super) enum Act {
    Launch(String),
    /// The person's answer to this question of the installer.
    Answer(u64, bool),
    Go(Page),
    Back,
    Count,
    Load,
    WiFi,
    Edit(&'static str),
    Choose(usize),
    Focus(Input),
    DoubleTap,
    Photo,
    Menu(&'static str),
    Parcel,
    Next,
    Agree,
    Create,
    Bluetooth,
    Wlan,
    Crash,
    Freeze,
    /// It can be tapped, and nothing happens.
    Nothing,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Item {
    pub node: Node,
    pub act: Option<Act>,
    pub input: Option<Input>,
}

pub(super) fn item(role: Role, label: impl Into<String>, area: Area) -> Item {
    let node = Node {
        parent: Some(0),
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
    };
    Item {
        node,
        act: None,
        input: None,
    }
}

impl Item {
    pub fn does(mut self, act: Act) -> Self {
        self.node.clickable = true;
        self.act = Some(act);
        self
    }

    pub fn id(mut self, id: impl Into<String>) -> Self {
        self.node.id = Some(id.into());
        self
    }

    pub fn inside(mut self, parent: usize) -> Self {
        self.node.parent = Some(parent);
        self
    }

    pub fn checked(mut self, on: bool) -> Self {
        self.node.checked = Some(on);
        self
    }

    /// Keeps its look and does nothing.
    pub fn enabled(mut self, enabled: bool) -> Self {
        self.node.enabled = enabled;
        if !enabled {
            self.act = None;
        }
        self
    }

    fn covers(&self, at: Point) -> bool {
        covers(self.node.area, at)
    }
}

pub(super) fn covers(Area(left, top, right, bottom): Area, (x, y): Point) -> bool {
    (left..=right).contains(&x) && (top..=bottom).contains(&y)
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Screen {
    pub items: Vec<Item>,
    pub app: Option<FrontApp>,
    pub landscape: bool,
}

impl Screen {
    /// Nothing but the window that holds the rest.
    pub fn new(app: Option<FrontApp>, landscape: bool) -> Self {
        let mut window = item(Role::Other, "", Area(0.0, 0.0, 1.0, 1.0));
        window.node.parent = None;
        Self {
            items: vec![window],
            app,
            landscape,
        }
    }

    pub fn add(&mut self, item: Item) -> usize {
        self.items.push(item);
        self.items.len() - 1
    }

    /// What a tap there does. The topmost thing decides, or else what it is a part of.
    pub fn act(&self, at: Point) -> Option<Act> {
        let mut index = self.items.iter().rposition(|item| item.covers(at));
        while let Some(item) = index.map(|index| &self.items[index]) {
            if item.act.is_some() || !item.node.enabled {
                return item.act.clone();
            }
            index = item.node.parent;
        }
        None
    }

    /// Whether the thing with this id is there.
    pub fn is_over(&self, id: &str, at: Point) -> bool {
        let wanted = |item: &Item| item.node.id.as_deref() == Some(id) && item.covers(at);
        self.items.iter().any(wanted)
    }
}
