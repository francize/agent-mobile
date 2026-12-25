//! `scroll`: about one screen further, or on until a control is there.

use std::iter;
use std::time::Duration;

use mirror_input::{Area, EyesError, Mark, Tree};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::time::Instant;

use super::track::{ASIDE, MIDDLE, Show, Sight, Track};
use super::went::{Went, is_quiet};
use super::{in_time, named, shown, wanted};
use crate::agent::change::{Change, Known};
use crate::agent::find::{self, Hit, Place, Target};
use crate::agent::observe::{Screen, content, round};
use crate::agent::{Done, Kit, Outcome, error, look, tools, words};
use crate::protocol::CallError;

/// The time is over long before, unless something goes wrong.
const MOST: u32 = 60;
/// One finger and the look at what it did, on a phone that answers quickly.
const STEP: Duration = Duration::from_secs(3);

#[derive(Deserialize)]
struct Args {
    show: Show,
    until: Option<Value>,
}

fn parse(args: Value) -> Result<(Show, Option<Target>), CallError> {
    let Args { show, until } = tools::read(args)?;
    let mut until = until.as_ref().map(wanted).transpose()?;
    if let Some(Target::Label(label)) = &mut until {
        label.or_longer_number = true;
    }
    Ok((show, until))
}

/// Before the phone is asked anything.
pub fn check(args: &Value) -> Result<(), CallError> {
    parse(args.clone()).map(|_| ())
}

pub async fn run(args: Value, kit: &mut Kit) -> Outcome {
    let (show, until) = parse(args)?;
    let now = in_time(kit, Box::pin(look::upright(kit, &*kit.eyes))).await;
    let now = now.map_err(|why| words::phone(&why))?;
    let mut walk = Walk {
        first: look::known(kit, &now),
        is_seen: true,
        kit,
        show,
        now,
        fingers: 0,
        screens: 0,
        last: Went::AllTheWay,
        took: STEP,
        passed: None,
    };
    let outcome = match until {
        Some(target) => walk.until(&target).await,
        None => walk.one_screen().await,
    };
    walk.remember();
    outcome
}

struct Walk<'a> {
    kit: &'a mut Kit,
    show: Show,
    /// Before the first finger, and as it is now.
    first: Known,
    now: Tree,
    /// Nothing was done since `now`.
    is_seen: bool,
    /// How often a finger was on the phone, and how often that moved something, or may have.
    fingers: u32,
    screens: u32,
    /// What the last finger did, and how long that and the look at it took.
    last: Went,
    took: Duration,
    /// The first control on the way with the text of the target only in a longer number.
    passed: Option<String>,
}

impl Walk<'_> {
    async fn one_screen(&mut self) -> Outcome {
        let before = self.now.clone();
        let went = self.on().await?;
        // The next card can look like this one but for its number.
        let has_moved = matches!(went, Went::ALittle | Went::AllTheWay);
        if !has_moved && is_quiet(&before, &self.now) {
            return Ok(self.nothing_moved(went));
        }
        let obstacle = self.obstacle().filter(|_| went == Went::Nowhere);
        let (done, end) = match (went, &obstacle) {
            (Went::Nowhere, Some(what)) => (format!("Nothing moved. {}", in_the_way(what)), None),
            (Went::Nowhere, None) => ("Nothing moved, so this is the end".into(), Some(true)),
            (Went::ALittle, _) => {
                let little = "Scrolled less than a screen, so this may be the end";
                (little.into(), None)
            }
            (Went::AllTheWay, _) => ("Scrolled".into(), Some(false)),
            (Went::Unclear, _) => {
                let unclear = "It may have scrolled, or something changed by itself";
                (unclear.into(), None)
            }
        };
        let mut change = self.change().0;
        if has_moved && !change.changed {
            // Pictures without a name are no controls.
            change.changed = true;
            change.uncovered.clear();
        }
        let mut ok = change.result(None);
        if let Some(end) = end {
            ok["end"] = end.into();
        }
        Ok(Done {
            ok,
            text: words::acted(&done, None, &change),
        })
    }

    /// Since the first finger.
    fn change(&self) -> (Change, Known) {
        let now = self.now.clone();
        self.first.after_an_action(now, None, Instant::now())
    }

    /// What changes by itself, for the next call.
    fn remember(self) {
        if !self.is_seen {
            return;
        }
        let known = match self.fingers {
            0 => self.first,
            _ => self.change().1,
        };
        look::keep(self.kit, Some(known));
    }

    /// The screen says the same as before. In a map or in a long text that is no proof, so there
    /// the app compares the picture.
    fn nothing_moved(&self, went: Went) -> Done {
        if let Some(what) = self.obstacle().filter(|_| went == Went::Nowhere) {
            return Done {
                ok: json!({"sent": true, "changed": false}),
                text: format!("Nothing moved. {}.", in_the_way(&what)),
            };
        }
        let track = Track::find(&self.now, self.show, MIDDLE);
        let scrolls = track.map(|track| track.area);
        let gaps = Screen::of(&self.now).uncovered().into_iter();
        let is_in_it = |gap: &Area| scrolls.is_some_and(|area| overlaps(*gap, area));
        let unsure: Vec<Area> = match went {
            Went::Nowhere => gaps.filter(is_in_it).collect(),
            _ => scrolls.into_iter().collect(),
        };
        if unsure.is_empty() {
            return Done {
                ok: json!({"sent": true, "changed": false, "end": true}),
                text: "Nothing moved, so this is the end.".into(),
            };
        }
        let unsure: Vec<Area> = unsure.into_iter().map(round).collect();
        Done {
            ok: json!({"sent": true, "changed": false, "uncovered": unsure}),
            text: "No control moved. If the picture did not change either, this is the end.".into(),
        }
    }

    async fn until(&mut self, target: &Target) -> Outcome {
        let mut at_the_end = false;
        loop {
            let sight = self.sight(target)?;
            // Also when it scrolled before: a dialog can have come up.
            at_the_end |= !self.scrolls();
            match sight {
                Some(Sight::Free) => return Ok(self.found(target, at_the_end)),
                Some(Sight::Sliver | Sight::InNumber) if at_the_end => {
                    return Ok(self.found(target, at_the_end));
                }
                _ if at_the_end => return Err(self.missed(target, sight)),
                _ => {}
            }
            if self.fingers >= MOST || !self.has_time() {
                return Err(self.gave_up(target));
            }
            at_the_end = self.on().await? == Went::Nowhere;
        }
    }

    /// `None`: it is not there. Of several the one that is easiest to get at counts.
    fn sight(&mut self, target: &Target) -> Result<Option<Sight>, CallError> {
        let mut seen = self.kit.seen.lock().unwrap();
        if !find::shows(&mut seen, &self.now, target)? {
            return Ok(None);
        }
        let track = Track::find(&self.now, self.show, MIDDLE);
        let of = |place| {
            let track = track.as_ref();
            track.map_or(Sight::Free, |track| track.sight(&self.now, place))
        };
        let places = find::places(&seen, &self.now, target);
        let screen = Screen::of(&self.now);
        let is_in_number = |place: &&Place| fit(&screen, place, target) == Fit::InNumber;
        let (in_number, places): (Vec<&Place>, Vec<&Place>) = places.iter().partition(is_in_number);
        if let (Some(place), true) = (in_number.first(), places.is_empty()) {
            let name = place.control.map(|control| words::name(&screen, control));
            self.passed = self.passed.take().or(name);
            // What was looked for is not there, so nothing is in the way of it either.
            let is_free = in_number
                .into_iter()
                .any(|place| of(place) != Sight::UnderBar);
            return Ok(is_free.then_some(Sight::InNumber));
        }
        let sights: Vec<Sight> = places.into_iter().map(of).collect();
        let best = [Sight::Free, Sight::Sliver];
        let best = best.into_iter().find(|sight| sights.contains(sight));
        Ok(Some(best.unwrap_or(Sight::UnderBar)))
    }

    /// One screen further. `Nowhere` is the end for sure: a second finger in another place moved
    /// nothing either. A map or a slider can take the first one for itself, and a long list
    /// loads more when it gets to its end.
    async fn on(&mut self) -> Result<Went, CallError> {
        let went = self.push(MIDDLE).await?;
        if went != Went::Nowhere {
            return Ok(went);
        }
        match self.has_time() {
            true => self.push(ASIDE).await,
            false => Ok(Went::Unclear),
        }
    }

    async fn push(&mut self, lane: f64) -> Result<Went, CallError> {
        let track = Track::find(&self.now, self.show, lane).ok_or_else(nothing_scrolls)?;
        let began = Instant::now();
        let mark = in_time(self.kit, self.kit.eyes.mark()).await;
        let mark = mark.map_err(|why| self.lost(&why))?;
        let swiped = self.swipe(&track).await;
        // A finger that did not land did nothing.
        self.is_seen = swiped
            .as_ref()
            .is_err_and(|why| why.code != "UNKNOWN_OUTCOME");
        swiped.map_err(|why| self.stopped(why))?;
        self.fingers += 1;
        let after = in_time(self.kit, Box::pin(self.settled(mark))).await;
        let after = after.map_err(|why| self.lost(&why))?;
        self.last = track.went(&self.now, &after);
        self.now = after;
        self.is_seen = true;
        self.screens += u32::from(self.last != Went::Nowhere);
        self.took = began.elapsed();
        Ok(self.last)
    }

    async fn swipe(&mut self, track: &Track) -> Result<(), CallError> {
        look::may_touch(self.kit, &self.now)?;
        // As a drag it rests before it lifts, and nothing runs on.
        let rests = Some(Duration::ZERO);
        self.kit.hands.swipe(track.from, track.to, rests).await
    }

    /// For the next finger, so the picture has to be as far as this.
    async fn settled(&self, since: Mark) -> Result<Tree, EyesError> {
        let eyes = &*self.kit.eyes;
        let tree = eyes.settled(since).await?;
        look::still_upright(self.kit, eyes, tree).await
    }

    fn scrolls(&self) -> bool {
        Track::find(&self.now, self.show, MIDDLE).is_some()
    }

    /// The next finger takes about as long as the last one.
    fn has_time(&self) -> bool {
        Instant::now() + self.took.max(STEP) <= self.kit.until
    }

    /// What lay in the way of both fingers, so that their standstill proves nothing.
    fn obstacle(&self) -> Option<String> {
        let screen = Screen::of(&self.now);
        let of = |lane| Track::find(&self.now, self.show, lane)?.obstacle(&screen);
        let (first, _) = of(MIDDLE).zip(of(ASIDE))?;
        Some(words::name(&screen, first))
    }

    fn lost(&self, why: &EyesError) -> CallError {
        match self.fingers {
            0 => words::phone(why),
            _ => words::unknown("Scrolled", None),
        }
    }

    /// A finger was refused, which says nothing of those before it.
    fn stopped(&self, why: CallError) -> CallError {
        if self.fingers == 0 || why.code != "PHONE_NOT_READY" {
            return why;
        }
        let message = format!(
            "{}, and stopped before the next finger. {}",
            self.done(),
            why.message
        );
        CallError { message, ..why }
    }

    /// "Scrolled 3 times"
    fn done(&self) -> String {
        match self.screens {
            0 if self.fingers > 0 => "Nothing moved".into(),
            0 => "Nothing was scrolled".into(),
            1 => "Scrolled once".into(),
            times => format!("Scrolled {times} times"),
        }
    }

    /// With the place of all that fit, because a part of a text is enough to do so.
    fn found(&self, target: &Target, at_the_end: bool) -> Done {
        let mut ok = json!({"sent": self.fingers > 0, "changed": self.screens > 0});
        let mut seen = self.kit.seen.lock().unwrap();
        let hit = find::aim(&mut seen, &self.now, target);
        let screen = Screen::of(&self.now);
        let places = find::places(&seen, &self.now, target);
        let is_part = |place| fit(&screen, place, target) != Fit::Whole;
        let only_parts = !places.is_empty() && places.iter().all(is_part);
        let there = match (hit, &places[..]) {
            (Ok(hit), _) if only_parts => format!(
                "{} It says more than {}. {}.",
                is_there(&hit, &mut ok),
                named(target),
                self.elsewhere(at_the_end)
            ),
            (Ok(hit), _) => is_there(&hit, &mut ok),
            // An old ref does not work any more, and a control that is disabled is there too.
            (Err(_), [place]) => match hit_at(&screen, place) {
                Some(hit) => is_there(&hit, &mut ok),
                None => format!("{} is on the screen.", named(target)),
            },
            (Err(_), []) => format!("{} is on the screen.", named(target)),
            (Err(why), several) => {
                let data = why.data.unwrap_or_default();
                for key in ["observation_id", "candidates"] {
                    ok[key] = data[key].clone();
                }
                let id = data["observation_id"].as_str().unwrap_or_default();
                let more = match only_parts {
                    true => {
                        let elsewhere = self.elsewhere(at_the_end);
                        format!(". All of them say more than that. {elsewhere}")
                    }
                    false => String::new(),
                };
                let what = named(target);
                let head = format!("Several controls fit {what}, in observation {id}{more}:");
                [vec![head], lines(&screen, several)].concat().join("\n")
            }
        };
        Done {
            ok,
            text: format!("{}. {there}", self.done()),
        }
    }

    /// How to get to another one than what is on the screen.
    fn elsewhere(&self, at_the_end: bool) -> String {
        match (at_the_end, self.scrolls(), self.obstacle()) {
            (false, ..) => "If another one is meant, scroll on without until".into(),
            (true, false, _) => format!("No other one is on the screen, and {NOTHING_SCROLLS}"),
            (true, true, Some(over)) => in_the_way(&over),
            (true, true, None) => format!(
                "This is the end. If another one is meant, it is the other way, with show set to {}",
                self.show.opposite()
            ),
        }
    }

    /// There is no further to go. `sight`: it is there, but no finger gets to it.
    fn missed(&self, target: &Target, sight: Option<Sight>) -> CallError {
        let (what, done, shows) = (named(target), self.done(), shown(&self.now));
        let why = match (sight, self.scrolls(), self.obstacle()) {
            (Some(_), ..) => format!(
                "{done}, and this is the end, but something lies on top of {what}. Close that \
                 first, such as the keyboard."
            ),
            (None, false, _) => {
                format!("{done}: {what} is not on the screen, and {NOTHING_SCROLLS}.")
            }
            (None, true, Some(over)) => {
                format!("{done} in the end, without {what}. {}.", in_the_way(&over))
            }
            (None, true, None) => format!(
                "{done}, and this is the end without {what}. If it is on this page, it is the \
                 other way, with show set to {}.",
                self.show.opposite()
            ),
        };
        let why = why + &self.on_the_way(&what);
        // With what comes close to it.
        let missed = find::aim(&mut self.kit.seen.lock().unwrap(), &self.now, target).err();
        CallError {
            data: missed.and_then(|miss| miss.data),
            ..error("NOT_FOUND", format!("{why} {shows}"))
        }
    }

    fn gave_up(&self, target: &Target) -> CallError {
        let (what, done, shows) = (named(target), self.done(), shown(&self.now));
        let next = match self.last {
            Went::Unclear => {
                "The controls do not tell whether it still moves. Look at a picture before you \
                 call scroll again to go on from here."
            }
            _ => "Call scroll again to go on from here.",
        };
        error(
            "TIMEOUT",
            format!(
                "{done} without {what}, and found no end.{} {next} {shows}",
                self.on_the_way(&what)
            ),
        )
    }

    /// What may have been meant after all, or nothing.
    fn on_the_way(&self, what: &str) -> String {
        self.passed.as_ref().map_or_else(String::new, |passed| {
            format!(
                " On the way there was {passed}, which has {what} in a longer number. If that is \
                 meant, give its whole text."
            )
        })
    }
}

fn in_the_way(what: &str) -> String {
    format!(
        "{what} lies over what scrolls and may have taken the finger. Close it first. If it \
         always stays there, this is the end"
    )
}

fn hit_at(screen: &Screen, place: &Place) -> Option<Hit> {
    let control = place.control?;
    let label = words::short(&screen.controls[control].label);
    Some(Hit {
        node: Some(place.node),
        role: screen.controls[control].role,
        at: place.at,
        called: words::called(screen, control, &label),
        label,
    })
}

/// How much of what a control says the agent has named.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fit {
    Whole,
    Part,
    /// “Row 1” in “Row 17”. A part of a word can be a short form of it, but another number is always another one.
    InNumber,
}

fn fit(screen: &Screen, place: &Place, target: &Target) -> Fit {
    let (Target::Label(label), Some(control)) = (target, place.control) else {
        return Fit::Whole;
    };
    let wanted = find::fold(&label.text);
    let control = &screen.controls[control];
    let nodes = iter::once(&control.node).chain(&control.parts);
    let nodes = nodes.map(|&node| &screen.tree.nodes[node]);
    let texts = nodes.flat_map(|node| [Some(&*node.label), node.hint.as_deref(), content(node)]);
    let texts = texts.flatten().chain([&*control.label]).map(find::fold);
    let holding: Vec<String> = texts.filter(|text| text.contains(&wanted)).collect();
    // A label can join several things. None at all: the text next to it was meant.
    let is_whole = |text: &String| find::has_segment(text, &wanted);
    if holding.is_empty() || holding.iter().any(is_whole) {
        return Fit::Whole;
    }
    match holding.iter().all(|text| find::is_in_number(text, &wanted)) {
        true => Fit::InNumber,
        false => Fit::Part,
    }
}

fn is_there(hit: &Hit, ok: &mut Value) -> String {
    ok["found"] = hit.json();
    let at = words::point(hit.at);
    format!("{} is on the screen, at {at}.", hit.called)
}

/// As `observe` lists them, with what tells them apart.
fn lines(screen: &Screen, places: &[Place]) -> Vec<String> {
    const TOLD: usize = 5;
    let line = |control: usize| {
        let line = words::line(screen, control);
        match screen
            .beside(control)
            .filter(|_| !screen.is_unnamed(control))
        {
            Some(beside) => format!("{line}, next to {}", words::quoted(&beside)),
            None => line,
        }
    };
    let controls = places.iter().filter_map(|place| place.control);
    let mut lines: Vec<String> = controls.take(TOLD).map(line).collect();
    if places.len() > TOLD {
        lines.push("And more.".into());
    }
    lines
}

const NOTHING_SCROLLS: &str = "nothing there says that it scrolls. Use swipe if a picture shows \
                               something that does";

fn nothing_scrolls() -> CallError {
    error(
        "NOT_FOUND",
        format!("Nothing was scrolled: {NOTHING_SCROLLS}."),
    )
}

fn overlaps(a: Area, b: Area) -> bool {
    a.0 < b.2 && b.0 < a.2 && a.1 < b.3 && b.1 < a.3
}

#[cfg(test)]
#[path = "scroll_tests.rs"]
mod tests;
