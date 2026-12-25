//! The field that a text is for: where it is, and whether it has the focus.

use std::time::Duration;

use mirror_input::{Area, EyesError, Field, Mark, Node, NodeKey, Role, Tree};
use serde_json::Value;
use tokio::time::{Instant, sleep};

use super::super::change;
use super::super::find::{self, Hit, Miss, Spot, Target};
use super::super::look::{self, Before};
use super::super::observe::{Screen, round, visible};
use super::super::{Kit, error, words};
use crate::protocol::CallError;

/// The fields of a web page come a moment after its first picture, and the focus a moment after
/// a tap.
const MOMENT: Duration = Duration::from_secs(1);
const AGAIN: Duration = Duration::from_millis(100);

/// A control in one reading, as the phone gave it.
#[derive(Clone)]
pub struct Place {
    tree: Tree,
    pub node: usize,
}

impl Place {
    fn node(&self) -> &Node {
        &self.tree.nodes[self.node]
    }

    pub fn key(&self) -> NodeKey {
        self.node().key
    }

    /// Going by its name.
    pub fn may_be(&self, earlier: &Self) -> bool {
        may_be(earlier.node(), self.node())
    }

    pub fn is_password(&self) -> bool {
        self.node().password
    }

    pub fn area(&self) -> Area {
        round(visible(self.node().area))
    }

    /// `None`: an editor that the app draws itself.
    pub fn kind(&self) -> Option<Field> {
        self.node().field
    }

    /// What an empty field asks for is no content. `None`: nobody can read it.
    pub fn content(&self) -> Option<&str> {
        let node = self.node();
        let is_readable = node.field.is_some() && !node.password;
        is_readable.then(|| node.value.as_deref().unwrap_or_default())
    }
}

/// Before anything was done.
pub struct Found {
    /// `None`: no control is there, only a place that a finger can tap.
    pub place: Option<Place>,
    pub hit: Hit,
    /// The whole reading, as an agent may see it.
    pub before: Before,
    pub mark: Mark,
    raw: Tree,
}

impl Found {
    /// For what the phone says before anything is typed into `place`, which `ready` or `focus` gave.
    pub fn not_ready(&self, place: &Place, why: &EyesError) -> CallError {
        match self.is_tapped(place) {
            true => after_the_tap(&self.hit, why),
            false => words::phone(why),
        }
    }

    /// The same for what the hands say.
    pub fn not_pasted(&self, place: &Place, why: CallError) -> CallError {
        match self.is_tapped(place) {
            true => with_the_tap(&self.hit, why),
            false => why,
        }
    }

    /// Then `place` is from a later reading.
    fn is_tapped(&self, place: &Place) -> bool {
        let reading = |place: &Place| place.key().reading;
        self.place.as_ref().map(reading) != Some(reading(place))
    }
}

/// The text of a caption is not a field, so a text alone means the field next to it.
pub fn parse(into: &Value) -> Result<Target, CallError> {
    let mut target = Target::parse(into)?;
    if let Target::Label(label) = &mut target {
        label.role.get_or_insert(Role::TextField);
    }
    Ok(target)
}

/// Without `into` it is the one with the focus.
pub async fn find(kit: &Kit, into: Option<&Target>) -> Result<Found, CallError> {
    let deadline = Instant::now() + MOMENT;
    loop {
        let raw = look::upright(kit, &*kit.bare).await;
        let raw = raw.map_err(|why| words::phone(&why))?;
        let at = Instant::now();
        let mark = kit.bare.mark().await.map_err(|why| words::phone(&why))?;
        let mut seen = raw.clone();
        kit.secrets.hide(&mut seen);
        let is_there = match into {
            None => with_focus(&raw, kit.hands.is_android()).is_some(),
            // An error is told below.
            Some(target) => {
                find::shows(&mut kit.seen.lock().unwrap(), &seen, target).unwrap_or(true)
            }
        };
        if !is_there && Instant::now() < deadline {
            sleep(AGAIN).await;
            continue;
        }
        let meant = match into {
            None => the_focused(&raw, &seen, kit.hands.is_android()),
            Some(target) => named(kit, &raw, &seen, target),
        };
        let before = Before::new(kit, seen, mark, at);
        let (hit, node) = match meant {
            Ok(meant) => meant,
            Err(why) => {
                look::undone(kit, before);
                return Err(why);
            }
        };
        let place = node.map(|node| Place {
            tree: raw.clone(),
            node,
        });
        return Ok(Found {
            place,
            hit,
            before,
            mark,
            raw,
        });
    }
}

fn the_focused(raw: &Tree, seen: &Tree, android: bool) -> Result<(Hit, Option<usize>), CallError> {
    let node = with_focus(raw, android).ok_or_else(|| {
        error(
            "FIELD_REFUSED",
            "Nothing was typed: no text field has the focus. Name the field with into, or tap \
             it first.",
        )
    })?;
    let hit = describe(seen, node);
    check(raw, node, &hit)?;
    Ok((hit, Some(node)))
}

/// The innermost one. An editor that an Android app draws itself does not say that it is a field,
/// but it brings up the keyboard.
fn with_focus(tree: &Tree, android: bool) -> Option<usize> {
    let last = |fits: &dyn Fn(&Node) -> bool| {
        let fits = |node: &Node| node.focused && fits(node);
        tree.nodes.iter().rposition(fits)
    };
    let has_keyboard = || tree.nodes.iter().any(|node| node.role == Role::Keyboard);
    last(&|node| node.field.is_some())
        .or_else(|| last(&|_| true).filter(|_| android && has_keyboard()))
}

fn describe(tree: &Tree, node: usize) -> Hit {
    let screen = Screen::of(tree);
    let role = tree.nodes[node].role;
    let at = visible(tree.nodes[node].area).center();
    match screen.owner(node) {
        Some(control) => {
            let label = words::short(&screen.controls[control].label);
            Hit {
                node: Some(node),
                role,
                at,
                called: words::called(&screen, control, &label),
                label,
            }
        }
        None => Hit {
            node: Some(node),
            role,
            at,
            called: "what has the focus".into(),
            label: String::new(),
        },
    }
}

fn named(
    kit: &Kit,
    raw: &Tree,
    seen: &Tree,
    target: &Target,
) -> Result<(Hit, Option<usize>), CallError> {
    let hit = look::locate(kit, seen, target)?;
    // Only the controls tell which field is there.
    if find::picture_of(target).is_some() && look::is_askew(kit, seen) {
        return Err(words::turning());
    }
    let is_place = matches!(target, Target::Spot(Spot::Point { .. }));
    if let Some(field) = field_at(raw, &hit, is_place) {
        check(raw, field, &hit)?;
        return Ok((hit, Some(field)));
    }
    let is_button = hit.node.is_some_and(|node| is_on_a_field(raw, node));
    if kit.hands.is_android() && may_be_editor(hit.role) && !is_button {
        return Ok((hit.clone(), hit.node));
    }
    let message = format!(
        "Nothing was typed: {} is not a text field. Call observe to see which ones are there.",
        hit.called
    );
    Err(error("FIELD_REFUSED", message))
}

/// The hit itself, the only field in it, or the one that a finger meets there. `is_place`: only the place was named,
/// and a page around it has nothing to do with that.
fn field_at(tree: &Tree, hit: &Hit, is_place: bool) -> Option<usize> {
    let is_field = |&node: &usize| tree.nodes[node].field.is_some();
    let all = || (0..tree.nodes.len()).filter(is_field);
    let is_page = |node: usize| is_place && tree.nodes[node].role == Role::WebView;
    if let Some(node) = hit.node.filter(|&node| !is_page(node)) {
        let inside: Vec<usize> = all().filter(|&field| is_in(tree, field, node)).collect();
        if let Some(&one) = inside.iter().find(|&&field| field == node) {
            return Some(one);
        }
        if let [one] = inside[..] {
            return Some(one);
        }
        // It gets the finger itself.
        if !lets_through(&tree.nodes[node]) {
            return None;
        }
    }
    all().rfind(|&field| contains(&tree.nodes[field], hit.at))
}

/// A caption or a picture, for example.
fn lets_through(node: &Node) -> bool {
    !node.clickable && may_be_editor(node.role)
}

/// Others do something when they are tapped.
fn may_be_editor(role: Role) -> bool {
    matches!(role, Role::Other | Role::WebView | Role::Text | Role::Image)
}

/// Something small on a field, such as what clears it, does not always say that it is a button. An editor that lies
/// over a field is no smaller than that.
fn is_on_a_field(tree: &Tree, node: usize) -> bool {
    let own = visible(tree.nodes[node].area);
    let is_around = |field: &Node| {
        let area = visible(field.area);
        let holds = area.0 <= own.0 && area.1 <= own.1 && area.2 >= own.2 && area.3 >= own.3;
        field.field.is_some() && holds && area != own
    };
    tree.nodes.iter().any(is_around)
}

fn check(tree: &Tree, field: usize, hit: &Hit) -> Result<(), CallError> {
    match tree.nodes[field].enabled {
        true => Ok(()),
        false => Err(Miss::Disabled(hit.called.clone(), Role::TextField).into()),
    }
}

/// For Return. An Android phone moves the focus itself.
pub async fn ready(kit: &mut Kit, found: &Found) -> Result<Place, CallError> {
    let field = found.place.as_ref().filter(|place| place.kind().is_some());
    match field.filter(|_| kit.hands.is_android()) {
        Some(field) => Ok(field.clone()),
        None => focus(kit, found).await,
    }
}

/// Taps the field once, unless it has the focus. Gives it from a new reading that shows the focus
/// there: whoever types without that may type into another field.
pub async fn focus(kit: &mut Kit, found: &Found) -> Result<Place, CallError> {
    let (at, android) = (found.hit.at, kit.hands.is_android());
    let place = found.place.as_ref();
    if let Some(Place { tree, node }) = place
        && let Some(node) = with_the_focus(tree, Some(*node), at, android)
    {
        let tree = tree.clone();
        return Ok(Place { tree, node });
    }
    let tapped = match look::may_touch(kit, &found.raw) {
        Ok(()) => kit.hands.tap(at).await,
        refused => refused,
    };
    look::sent(kit, found.before.clone(), tapped)?;
    let mut tree = kit.bare.settled(found.mark).await;
    let deadline = Instant::now() + MOMENT;
    loop {
        let now = tree.map_err(|why| after_the_tap(&found.hit, &why))?;
        let same = place.and_then(|place| change::same(&found.raw, &now, place.node));
        let is_it = |&node: &usize| {
            let there = &now.nodes[same.unwrap_or(node)];
            place.is_none_or(|old| may_be(old.node(), there))
        };
        if let Some(node) = with_the_focus(&now, same, at, android).filter(is_it) {
            return Ok(Place { tree: now, node });
        }
        if Instant::now() >= deadline {
            return Err(without_focus(kit, now, &found.hit));
        }
        sleep(AGAIN).await;
        tree = kit.bare.read().await;
    }
}

/// A search field often opens another one, which only the agent can tell from a wrong one.
fn without_focus(kit: &Kit, mut now: Tree, hit: &Hit) -> CallError {
    kit.secrets.hide(&mut now);
    let other = with_focus(&now, false).map(|node| describe(&now, node).called);
    let (other, next) = match other {
        Some(other) => (
            format!(" Now {other} has it."),
            "If the text belongs there, call type_text again without into.",
        ),
        None => (String::new(), "Call observe to see what the tap did."),
    };
    let message = format!(
        "Nothing was typed: {} was tapped, but it did not get the focus.{other} {next}",
        hit.called
    );
    error("FIELD_REFUSED", message)
}

/// The reason alone would say that nothing was done.
fn after_the_tap(hit: &Hit, why: &EyesError) -> CallError {
    match is_refusal(why) {
        true => with_the_tap(hit, words::phone(why)),
        false => words::unknown("Nothing was typed. Tapped", Some(hit)),
    }
}

fn with_the_tap(hit: &Hit, why: CallError) -> CallError {
    let tapped = format!("Before that, {} was tapped", hit.called);
    words::with_notes(why, &[&tapped])
}

/// The phone said why it did not do it.
pub fn is_refusal(why: &EyesError) -> bool {
    use EyesError::*;
    matches!(
        why,
        FieldRefused(_)
            | NotEmptied
            | Gone
            | Busy
            | Unsupported
            | RunnerRequired
            | RunnerOutdated
            | RunnerFailed(_)
    )
}

/// What has the focus, if a text for `meant` belongs there. A page has the focus as well as the
/// field in it, so only the innermost one tells where a text would go. `None` for `meant`: only
/// the place is known.
fn with_the_focus(
    tree: &Tree,
    meant: Option<usize>,
    at: (f64, f64),
    android: bool,
) -> Option<usize> {
    let focused = with_focus(tree, android)?;
    let is_it = match meant.filter(|&meant| meant == focused || tree.nodes[meant].field.is_some()) {
        Some(meant) => is_in(tree, focused, meant),
        // The rest of a page that was meant is another place on it.
        None => contains(&tree.nodes[focused], at),
    };
    is_it.then_some(focused)
}

/// Whether the field in the same place can be the one from before. On another page it has another name.
fn may_be(old: &Node, new: &Node) -> bool {
    let names = |node: &Node| -> Vec<String> {
        let all = [Some(&node.label), node.hint.as_ref()]
            .into_iter()
            .flatten();
        let all = all.map(|name| find::fold(name));
        all.filter(|name| !name.is_empty()).collect()
    };
    let (was, is) = (names(old), names(new));
    old.field.is_none()
        || old.id.is_some() && old.id == new.id
        || was.is_empty()
        || is.is_empty()
        || was.iter().any(|name| is.contains(name))
}

/// The same control in a later reading. `None`: it is not there, or nobody can tell.
pub fn again(tree: Tree, place: &Place) -> Option<Place> {
    let node = change::same(&place.tree, &tree, place.node)?;
    let is_same_app = tree.app == place.tree.app;
    is_same_app.then_some(Place { tree, node })
}

/// The same after a paste, which goes to where the focus is. The text can make so much appear that only the focus tells
/// which one it was.
pub fn after_a_paste(tree: Tree, place: &Place) -> Option<Place> {
    let at = visible(place.node().area).center();
    let is_it = |&node: &usize| {
        let now = &tree.nodes[node];
        // An editor that the app draws itself has no name to go by, but it does not turn into a field.
        now.field.is_some() == place.kind().is_some() && may_be(place.node(), now)
    };
    let focused = with_the_focus(&tree, None, at, true).filter(is_it);
    let node = change::same(&place.tree, &tree, place.node).or(focused)?;
    let is_same_app = tree.app == place.tree.app;
    is_same_app.then_some(Place { tree, node })
}

/// Also when it is the same one.
fn is_in(tree: &Tree, inner: usize, outer: usize) -> bool {
    let parent = |&node: &usize| tree.nodes[node].parent;
    std::iter::successors(Some(inner), parent).any(|node| node == outer)
}

fn contains(node: &Node, (x, y): (f64, f64)) -> bool {
    let area = visible(node.area);
    !area.is_empty() && (area.0..=area.2).contains(&x) && (area.1..=area.3).contains(&y)
}
