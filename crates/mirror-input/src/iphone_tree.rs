//! What the Runner of an iPhone sees, in the shape both kinds of phones share.

use std::collections::HashMap;

use agent_mobile_core::device::{RunnerElement, RunnerElementInfo, RunnerField, RunnerScreen};

use crate::tree::{Area, Field, FrontApp, Node, NodeKey, Role, Tree};

pub(crate) struct Reading {
    pub tree: Tree,
    /// By `NodeKey::index`: how the Runner finds the text fields again.
    pub fields: HashMap<u32, RunnerField>,
}

/// `None`: the app has no size, so it is just coming or going.
pub(crate) fn read(screen: &RunnerScreen, reading: u64) -> Option<Reading> {
    let whole = points(&screen.root.info);
    if whole.is_empty() {
        return None;
    }
    let mut walk = Walk {
        whole,
        reading,
        nodes: Vec::new(),
        all_fields: Vec::new(),
        fields: HashMap::new(),
    };
    let top = Place {
        parent: None,
        clip: whole,
        inside: "",
    };
    walk.children(&screen.root, top);
    let front = &screen.app;
    let app = match front.id.as_str() {
        "" => None,
        FrontApp::SPRINGBOARD => asks(&screen.root).then(FrontApp::question_of_ios),
        _ => Some(FrontApp {
            name: front.name.clone(),
            id: front.id.clone(),
        }),
    };
    let tree = Tree {
        nodes: walk.nodes,
        complete: true,
        app,
        landscape: whole.2 - whole.0 > whole.3 - whole.1,
    };
    Some(Reading {
        tree,
        fields: walk.fields,
    })
}

fn asks(element: &RunnerElement) -> bool {
    element.info.kind == "Alert" || element.children.iter().any(asks)
}

struct Walk {
    whole: Area,
    reading: u64,
    nodes: Vec<Node>,
    /// Also those that cannot be seen, because the Runner counts them too.
    all_fields: Vec<RunnerField>,
    fields: HashMap<u32, RunnerField>,
}

#[derive(Clone, Copy)]
struct Place<'a> {
    parent: Option<usize>,
    /// What can be seen there, in points.
    clip: Area,
    inside: &'a str,
}

impl Walk {
    fn children(&mut self, element: &RunnerElement, place: Place) {
        for child in &element.children {
            if !(scrolls(&element.info.kind) && is_scroll_bar(child)) {
                self.add(child, place);
            }
        }
    }

    fn add(&mut self, element: &RunnerElement, mut place: Place) {
        let info = &element.info;
        let mut own = points(info);
        let role = role(&info.kind, place.inside);
        if role == Role::Keyboard {
            // iOS leaves out the strip below the keys, with the globe. A finger there is not on the page either.
            own.3 = own.3.max(self.whole.3);
        }
        let field = (role == Role::TextField).then(|| self.field(info));
        // The outer one of two switches is the whole row, and a tap in its middle does nothing.
        let knob = element
            .children
            .iter()
            .find(|child| role == Role::Switch && child.info.kind == info.kind);
        let seen = overlap(knob.map_or(own, |knob| points(&knob.info)), place.clip);
        let scrollable = scrolls(&info.kind);
        let says_something = role != Role::Other
            || scrollable
            || !info.label.is_empty()
            || !info.identifier.is_empty();
        if says_something && !seen.is_empty() {
            let index = self.nodes.len();
            let key = NodeKey {
                reading: self.reading,
                index: index as u32,
            };
            self.nodes.push(Node {
                parent: place.parent,
                key,
                scrollable,
                area: self.share(seen),
                ..node(info, role, key)
            });
            self.fields.extend(field.map(|field| (key.index, field)));
            place.parent = Some(index);
        }
        if role == Role::Keyboard || knob.is_some() {
            return;
        }
        // iOS says that what is in a row below the screen is at its top.
        let is_row_elsewhere = role == Role::Cell && seen.is_empty();
        if (scrollable || is_row_elsewhere) && !own.is_empty() {
            place.clip = overlap(own, place.clip);
        }
        self.children(
            element,
            Place {
                inside: &info.kind,
                ..place
            },
        );
    }

    fn field(&mut self, info: &RunnerElementInfo) -> RunnerField {
        let mut field = RunnerField {
            identifier: info.identifier.clone(),
            label: info.label.clone(),
            placeholder: info.placeholder.clone(),
            password: is_password(info),
            place: 0,
            index: 0,
        };
        let is_same = |other: &&RunnerField| **other == field;
        let place = self.all_fields.iter().filter(is_same).count();
        self.all_fields.push(field.clone());
        (field.place, field.index) = (place, self.all_fields.len() - 1);
        field
    }

    fn share(&self, Area(left, top, right, bottom): Area) -> Area {
        let Area(x, y, end_x, end_y) = self.whole;
        let (width, height) = (end_x - x, end_y - y);
        Area(
            (left - x) / width,
            (top - y) / height,
            (right - x) / width,
            (bottom - y) / height,
        )
    }
}

/// Without its place on the screen.
fn node(info: &RunnerElementInfo, role: Role, key: NodeKey) -> Node {
    let is_field = role == Role::TextField;
    let password = is_password(info);
    let checked = match role {
        Role::Switch | Role::Checkbox | Role::Radio => Some(
            info.checked.unwrap_or(false)
                || info.selected
                || matches!(&*info.value, "1" | "true" | "on"),
        ),
        Role::Tab => Some(info.selected),
        // Said only of something that is chosen: nothing tells whether the others could be.
        _ => info.selected.then_some(true),
    };
    let is_hint = is_field && info.value == info.placeholder;
    let is_state = matches!(role, Role::Switch | Role::Checkbox | Role::Radio);
    // Whoever types has to know what is in a field, also when that is its name.
    let is_label = !is_field && info.value == info.label;
    let value = Some(&info.value)
        .filter(|value| !value.is_empty() && !password && !is_hint && !is_state && !is_label);
    // Some texts have only a value.
    let (label, value) = match value {
        Some(text) if role == Role::Text && info.label.is_empty() => (text, None),
        value => (&info.label, value),
    };
    Node {
        parent: None,
        key,
        role,
        label: label.clone(),
        value: value.cloned(),
        hint: some(&info.placeholder),
        id: some(&info.identifier),
        area: Area(0.0, 0.0, 0.0, 0.0),
        enabled: info.enabled,
        checked,
        focused: info.focused,
        password,
        clickable: !matches!(
            role,
            Role::Text
                | Role::Image
                | Role::Progress
                | Role::List
                | Role::WebView
                | Role::Keyboard
                | Role::Other
        ),
        scrollable: false,
        field: is_field.then_some(Field::Set),
    }
}

fn is_password(info: &RunnerElementInfo) -> bool {
    info.kind == "SecureTextField"
}

/// The names are those of `XCUIElement.ElementType`.
fn role(kind: &str, inside: &str) -> Role {
    match kind {
        "Button" if matches!(inside, "TabBar" | "SegmentedControl" | "TabGroup") => Role::Tab,
        "Button" | "MenuButton" | "PopUpButton" | "ToolbarButton" | "DisclosureTriangle"
        | "Icon" | "MenuItem" | "MenuBarItem" | "IncrementArrow" | "DecrementArrow" | "Key" => {
            Role::Button
        }
        "Switch" | "Toggle" => Role::Switch,
        "CheckBox" => Role::Checkbox,
        "RadioButton" => Role::Radio,
        "Tab" => Role::Tab,
        "Link" => Role::Link,
        "TextField" | "SecureTextField" | "SearchField" | "TextView" | "ComboBox" => {
            Role::TextField
        }
        "StaticText" => Role::Text,
        "Image" => Role::Image,
        "Slider" | "PickerWheel" => Role::Slider,
        "ProgressIndicator" | "ActivityIndicator" | "RatingIndicator" | "LevelIndicator" => {
            Role::Progress
        }
        "Table" | "CollectionView" | "Outline" | "Grid" => Role::List,
        "Cell" | "TableRow" | "OutlineRow" => Role::Cell,
        "WebView" => Role::WebView,
        "Keyboard" => Role::Keyboard,
        _ => Role::Other,
    }
}

fn scrolls(kind: &str) -> bool {
    matches!(
        kind,
        "ScrollView" | "Table" | "CollectionView" | "Outline" | "WebView"
    )
}

/// It says how far the page is scrolled, as “40%”, and holds only a thumb of 3 points without a name.
/// Its label is in the language of the phone.
fn is_scroll_bar(element: &RunnerElement) -> bool {
    let (info, [thumb]) = (&element.info, &*element.children) else {
        return false;
    };
    let share = info.value.strip_suffix('%').map(str::trim_end);
    let is_share = share.is_some_and(|share| share.parse::<f64>().is_ok());
    let rect = thumb.info.rect;
    info.kind == "Other"
        && is_share
        && thumb.info.label.is_empty()
        && thumb.children.is_empty()
        && rect.width.min(rect.height) < 10.0
}

fn some(text: &str) -> Option<String> {
    (!text.is_empty()).then(|| text.to_owned())
}

fn points(info: &RunnerElementInfo) -> Area {
    let rect = info.rect;
    Area(
        rect.left,
        rect.top,
        rect.left + rect.width,
        rect.top + rect.height,
    )
}

fn overlap(one: Area, other: Area) -> Area {
    Area(
        one.0.max(other.0),
        one.1.max(other.1),
        one.2.min(other.2),
        one.3.min(other.3),
    )
}
