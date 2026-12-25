//! How every page of the simulated phone looks.

use super::fields::Input;
use super::screen::{Act, Point, Screen, item};
use super::world::{DEMO, Front, Question, SETTINGS, SHOP, World};
use crate::tree::{Area, FrontApp, Role};

/// Of the app "Demo".
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum Page {
    #[default]
    Main,
    Fields,
    List,
    Stopwatch,
    Drawing,
    Strokes,
    Gestures,
    SignUp,
    Profile,
}

impl Page {
    /// Where Back leads. `None`: out of the app.
    pub fn parent(self) -> Option<Self> {
        match self {
            Self::Main => None,
            Self::Strokes => Some(Self::Drawing),
            Self::Profile => Some(Self::SignUp),
            _ => Some(Self::Main),
        }
    }
}

pub(super) const ROWS: usize = 60;
const ROW: f64 = 0.08;
pub(super) const LIST: Area = Area(0.0, 0.15, 1.0, 0.95);
/// How far the list can be scrolled.
pub(super) const LIST_END: f64 = ROWS as f64 * ROW - 0.8;
/// Nothing in the tree says that this can be drawn on.
pub(super) const PAPER: Area = Area(0.05, 0.2, 0.95, 0.95);

const FULL: (f64, f64) = (0.05, 0.95);
const LEFT: (f64, f64) = (0.05, 0.45);
const RIGHT: (f64, f64) = (0.55, 0.95);

/// Pages are made of lines, and this many fit.
const LINES: usize = 10;

fn line(index: usize, (left, right): (f64, f64)) -> Area {
    debug_assert!(index < LINES);
    let top = 0.11 + 0.086 * index as f64;
    Area(left, top, right, top + 0.07)
}

impl World {
    pub fn screen(&self) -> Screen {
        let mut screen = Screen::new(self.front_app(), self.landscape());
        if self.locked {
            screen.add(item(Role::Text, "Locked", line(4, FULL)));
            return screen;
        }
        if let Some(Question { id, name, .. }) = self.question() {
            screen.add(item(Role::Text, format!("Install {name}?"), line(4, FULL)));
            let cancel = item(Role::Button, "Cancel", line(5, LEFT));
            screen.add(cancel.does(Act::Answer(*id, false)));
            let install = item(Role::Button, "Install", line(5, RIGHT));
            screen.add(install.does(Act::Answer(*id, true)));
            return screen;
        }
        match &self.front {
            Front::Home => self.draw_home(&mut screen),
            Front::Switcher => self.draw_switcher(&mut screen),
            Front::App(id) => match id.as_str() {
                DEMO => self.draw_demo(&mut screen),
                SETTINGS => self.draw_settings(&mut screen),
                SHOP => self.draw_shop(&mut screen),
                id => self.draw_other(&mut screen, id),
            },
        }
        screen
    }

    fn front_app(&self) -> Option<FrontApp> {
        let Front::App(id) = &self.front else {
            return None;
        };
        let app = self.app(id).filter(|_| !self.locked)?;
        Some(FrontApp {
            name: app.info.name.clone(),
            id: id.clone(),
        })
    }

    fn draw_home(&self, screen: &mut Screen) {
        for (index, app) in self.installed.iter().take(24).enumerate() {
            let (left, top) = (0.24 * (index % 4) as f64, 0.13 * (index / 4) as f64);
            let area = Area(0.04 + left, 0.08 + top, 0.24 + left, 0.18 + top);
            let launch = Act::Launch(app.info.id.clone());
            screen.add(item(Role::Button, &app.info.name, area).does(launch));
        }
    }

    fn draw_switcher(&self, screen: &mut Screen) {
        let running = self.running.iter().filter_map(|id| self.app(id));
        for (index, app) in running.take(LINES).enumerate() {
            let launch = Act::Launch(app.info.id.clone());
            screen.add(item(Role::Button, &app.info.name, line(index, FULL)).does(launch));
        }
    }

    fn draw_settings(&self, screen: &mut Screen) {
        title(screen, "设置");
        let bluetooth = item(Role::Switch, "蓝牙", line(0, FULL)).checked(self.bluetooth);
        screen.add(bluetooth.id("bluetooth").does(Act::Bluetooth));
        // One label for all that the row shows.
        screen.add(item(Role::Cell, "WLAN，MyNet", line(1, FULL)).does(Act::Wlan));
        if self.wlan {
            screen.add(item(Role::Text, "已连接", line(2, FULL)));
        }
    }

    fn draw_shop(&self, screen: &mut Screen) {
        title(screen, "Shop");
        screen.add(item(Role::Button, "Crash", line(0, LEFT)).does(Act::Crash));
        screen.add(item(Role::Button, "Freeze", line(0, RIGHT)).does(Act::Freeze));
        if let Some(link) = &self.link {
            screen.add(item(Role::Text, format!("Link: {link}"), line(1, FULL)));
        }
    }

    fn draw_other(&self, screen: &mut Screen, id: &str) {
        let Some(app) = self.app(id) else { return };
        title(screen, &app.info.name);
        let version = app.info.version.as_deref().unwrap_or("unknown");
        let version = format!("Version {version}");
        screen.add(item(Role::Text, version, line(0, FULL)));
    }

    fn draw_demo(&self, screen: &mut Screen) {
        let page = self.demo.page;
        if page.parent().is_some() {
            let area = Area(0.02, 0.03, 0.2, 0.09);
            screen.add(item(Role::Button, "Back", area).does(Act::Back));
        }
        match page {
            Page::Main => self.demo_main(screen),
            Page::Fields => self.demo_fields(screen),
            Page::List => self.demo_list(screen),
            Page::Stopwatch => self.demo_stopwatch(screen),
            Page::Drawing => demo_drawing(screen),
            Page::Strokes => self.demo_strokes(screen),
            Page::Gestures => self.demo_gestures(screen),
            Page::SignUp => self.demo_sign_up(screen),
            Page::Profile => self.demo_profile(screen),
        }
    }

    fn demo_main(&self, screen: &mut Screen) {
        let demo = &self.demo;
        title(screen, "Demo");
        let count = item(Role::Button, "Count", line(0, LEFT)).id("count");
        screen.add(count.does(Act::Count));
        let count = item(Role::Text, format!("Count: {}", demo.count), line(0, RIGHT));
        screen.add(count.id("count_text"));
        screen.add(item(Role::Button, "Load", line(1, LEFT)).does(Act::Load));
        if demo.loaded > 0 {
            let loaded = format!("Loaded: {}", demo.loaded);
            screen.add(item(Role::Text, loaded, line(1, RIGHT)));
        }
        screen.add(item(Role::Button, "Unavailable", line(2, LEFT)).enabled(false));
        screen.add(item(Role::Button, "Nothing", line(2, RIGHT)).does(Act::Nothing));
        self.wifi_row(screen);
        for (index, name) in ["Notifications", "Sounds", "Privacy"].iter().enumerate() {
            let row = screen.add(item(Role::Other, "", line(4 + index, (0.0, 1.0))));
            let area = line(4 + index, (0.05, 0.6));
            screen.add(item(Role::Text, *name, area).inside(row));
            let edit = item(Role::Button, "Edit", line(4 + index, (0.7, 0.95)));
            screen.add(edit.inside(row).does(Act::Edit(name)));
        }
        let editing = format!("Editing: {}", demo.editing.unwrap_or("nothing"));
        screen.add(item(Role::Text, editing, line(7, FULL)).id("editing"));
        let links = [
            ("Fields", Page::Fields),
            ("List", Page::List),
            ("Stopwatch", Page::Stopwatch),
            ("Drawing", Page::Drawing),
            ("Gestures", Page::Gestures),
            ("Sign up", Page::SignUp),
        ];
        for (index, (name, page)) in links.into_iter().enumerate() {
            let left = 0.05 + 0.31 * (index % 3) as f64;
            let area = line(8 + index / 3, (left, left + 0.28));
            screen.add(item(Role::Button, name, area).does(Act::Go(page)));
        }
    }

    /// The switch has no label of its own. On Android the whole row can be tapped.
    fn wifi_row(&self, screen: &mut Screen) {
        let mut row = item(Role::Cell, "", line(3, (0.0, 1.0)));
        if self.android {
            row = row.does(Act::WiFi);
        }
        let row = screen.add(row);
        screen.add(item(Role::Text, "Wi-Fi", line(3, (0.05, 0.6))).inside(row));
        let switch = item(Role::Switch, "", line(3, (0.8, 0.95))).inside(row);
        let switch = switch.id("wifi").checked(self.demo.wifi);
        screen.add(switch.does(Act::WiFi));
    }

    fn demo_fields(&self, screen: &mut Screen) {
        title(screen, "Fields");
        for (index, input) in Input::SHOWN.into_iter().enumerate() {
            self.text_field(screen, input, index);
        }
        let submits = format!("Submits: {}", self.demo.submits);
        screen.add(item(Role::Text, submits, line(7, FULL)));
    }

    fn text_field(&self, screen: &mut Screen, input: Input, index: usize) {
        let mut field = item(Role::TextField, "", line(index, FULL)).id(input.id());
        field.input = Some(input);
        field.node.hint = Some(input.hint().into());
        field.node.value = (!input.secret()).then(|| self.demo.text(input).into());
        field.node.password = input.secret();
        field.node.focused = self.focus == Some(input);
        field.node.field = Some(self.kind(input));
        screen.add(field.does(Act::Focus(input)).enabled(input.enabled()));
    }

    fn demo_list(&self, screen: &mut Screen) {
        let chosen = match self.demo.chosen {
            Some(row) => format!("Chosen: Row {row}"),
            None => "Chosen: nothing".into(),
        };
        title(screen, &chosen);
        let mut list = item(Role::List, "", LIST);
        list.node.scrollable = true;
        let list = screen.add(list);
        for row in 1..=ROWS {
            let top = LIST.1 + ROW * (row - 1) as f64 - self.demo.scroll;
            let area = Area(0.0, top.max(LIST.1), 1.0, (top + ROW).min(LIST.3));
            // A sliver could not be tapped.
            if area.3 - area.1 > 0.001 {
                let cell = item(Role::Cell, format!("Row {row}"), area);
                screen.add(cell.inside(list).does(Act::Choose(row)));
            }
        }
    }

    fn demo_stopwatch(&self, screen: &mut Screen) {
        title(screen, "Stopwatch");
        let tenths = (self.now - self.born).as_millis() / 100;
        let elapsed = format!("{}.{} s", tenths / 10, tenths % 10);
        screen.add(item(Role::Text, elapsed, Area(0.05, 0.15, 0.95, 0.55)).id("elapsed"));
        let nothing = item(Role::Button, "Nothing", Area(0.05, 0.6, 0.95, 0.9));
        screen.add(nothing.does(Act::Nothing));
    }

    fn demo_strokes(&self, screen: &mut Screen) {
        title(screen, "Strokes");
        for (index, path) in self.demo.strokes.iter().enumerate() {
            let number = index + 1;
            let label = format!("Stroke {number}: {}", describe(path));
            let top = 0.11 + 0.042 * index as f64;
            let area = Area(0.02, top, 0.98, top + 0.04);
            screen.add(item(Role::Text, label, area));
        }
    }

    fn demo_gestures(&self, screen: &mut Screen) {
        let demo = &self.demo;
        title(screen, "Gestures");
        let area = Area(0.05, 0.12, 0.95, 0.3);
        screen.add(item(Role::Image, "Double tap here", area).does(Act::DoubleTap));
        let taps = format!("Double taps: {}", demo.double_taps);
        screen.add(item(Role::Text, taps, Area(0.05, 0.32, 0.95, 0.38)));
        let area = Area(0.05, 0.42, 0.45, 0.62);
        screen.add(item(Role::Image, "Photo", area).does(Act::Photo));
        let photo = format!("Photo: {}", demo.photo.unwrap_or("untouched"));
        screen.add(item(Role::Text, photo, Area(0.05, 0.64, 0.45, 0.7)).id("photo"));
        if !demo.delivered {
            let area = Area(0.55, 0.42, 0.95, 0.52);
            screen.add(item(Role::Image, "Parcel", area).does(Act::Parcel));
        }
        let inside = if demo.delivered { "parcel" } else { "empty" };
        let area = Area(0.55, 0.58, 0.95, 0.7);
        screen.add(item(Role::Text, format!("Box: {inside}"), area).id("box"));
        if demo.menu {
            for (label, done, left) in [("Copy", "copied", 0.05), ("Delete", "deleted", 0.55)] {
                let area = Area(left, 0.75, left + 0.4, 0.82);
                screen.add(item(Role::Button, label, area).does(Act::Menu(done)));
            }
        }
    }

    fn demo_sign_up(&self, screen: &mut Screen) {
        title(screen, "Your account");
        self.text_field(screen, Input::Email, 0);
        self.text_field(screen, Input::NewPassword, 1);
        screen.add(item(Role::Button, "Next", line(2, FULL)).does(Act::Next));
        if self.demo.complains {
            screen.add(item(Role::Text, "Enter an email", line(3, FULL)));
        }
    }

    fn demo_profile(&self, screen: &mut Screen) {
        let demo = &self.demo;
        title(screen, "Your profile");
        self.text_field(screen, Input::DisplayName, 0);
        let agree = item(Role::Checkbox, "I agree", line(1, FULL)).checked(demo.agreed);
        screen.add(agree.does(Act::Agree));
        let create = item(Role::Button, "Create account", line(2, FULL));
        screen.add(create.does(Act::Create).enabled(demo.agreed));
        if let Some(name) = &demo.welcome {
            screen.add(item(Role::Text, format!("Welcome, {name}"), line(3, FULL)));
        }
    }
}

/// The paper below the button is missing in the tree, like the picture of a game.
fn demo_drawing(screen: &mut Screen) {
    title(screen, "Drawing");
    let show = item(Role::Button, "Show strokes", line(0, FULL));
    screen.add(show.does(Act::Go(Page::Strokes)));
}

fn title(screen: &mut Screen, text: &str) {
    screen.add(item(Role::Text, text, Area(0.25, 0.03, 0.95, 0.09)));
}

/// Enough to tell a line from a curve, and one stroke from the next.
fn describe(path: &[Point]) -> String {
    let (Some(first), Some(last)) = (path.first(), path.last()) else {
        return "nothing".into();
    };
    let range = |part: fn(&Point) -> f64| {
        path.iter().map(part).fold((1.0_f64, 0.0_f64), |all, next| {
            (all.0.min(next), all.1.max(next))
        })
    };
    let ((left, right), (top, bottom)) = (range(|p| p.0), range(|p| p.1));
    format!(
        "{:.2} {:.2} to {:.2} {:.2}, within {left:.2} {top:.2} {right:.2} {bottom:.2}, {} points",
        first.0,
        first.1,
        last.0,
        last.1,
        path.len()
    )
}
