//! What every action has around it: read the screen, find the target on it, and afterwards wait
//! until the screen is still and say what changed.
//!
//! ```text
//! let before = look::before(kit, &[&target]).await?;
//! let hit = look::aim(kit, &before, &target)?;
//! let sent = kit.hands.tap(hit.at).await;
//! let before = look::sent(kit, before, sent)?;
//! look::after(kit, before, "Tapped", Some(&hit)).await
//! ```
//!
//! `scroll` and `type_text` read and aim in their own way. What they share with the others is here too: `upright` for
//! a reading, `may_touch` right before a finger, and `known`, `keep` and `compare` for what changes by itself.

use std::time::Duration;

use mirror_input::{Area, Eyes, EyesError, FrontApp, Mark, Tree};
use tokio::time::{Instant, sleep};

use super::change::{self, Change, Known};
use super::find::{self, Hit, Miss, Spot, Target};
use super::observe::Shown;
use super::{Done, Kit, Outcome, words};
use crate::protocol::CallError;

/// For a screen that cannot tell when it is still.
const BLIND: Duration = Duration::from_millis(800);
/// For the app in front to go away.
const LEAVES: Duration = Duration::from_secs(2);
/// For the app below a question to come back.
const RETURNS: Duration = Duration::from_secs(1);
/// Until the picture shows a turn that the phone has made already, or the other way round.
const TURN: Duration = Duration::from_secs(1);
/// How long one of them is waited for before the other is read again.
const LOOK_AGAIN: Duration = Duration::from_millis(200);

/// The screen right before an action.
#[derive(Clone)]
pub struct Before {
    /// Empty when nothing could be read. Then everything on the screen is `uncovered`.
    pub tree: Tree,
    /// `None`: nothing could be read.
    pub mark: Option<Mark>,
    at: Instant,
    /// A reading since which nothing was done to the phone. What differs changes by itself.
    earlier: Option<Known>,
}

impl Before {
    /// The last reading goes into this one. Whoever makes one does something then, or calls `undone`.
    pub fn new(kit: &Kit, tree: Tree, mark: Mark, at: Instant) -> Self {
        Self {
            tree,
            mark: Some(mark),
            at,
            earlier: last(kit),
        }
    }

    /// As long as nothing is done.
    fn known(self) -> Option<Known> {
        match self.mark {
            Some(_) => Some(self.read()),
            None => self.earlier,
        }
    }

    fn read(self) -> Known {
        Known::later(self.earlier.as_ref(), self.tree, self.at)
    }

    /// What is different on a screen that was read later, for whoever waits and looks again.
    pub fn against(&self, now: &Tree) -> Change {
        match self.clone().known() {
            Some(known) if self.mark.is_some() => {
                known.after_an_action(now.clone(), None, Instant::now()).0
            }
            _ => change::between(&self.tree, now, None, None),
        }
    }

    #[cfg(test)]
    pub fn of(tree: Tree, mark: Option<Mark>) -> Self {
        Self {
            tree,
            mark,
            at: Instant::now(),
            earlier: None,
        }
    }
}

pub async fn read(kit: &Kit) -> Result<Tree, CallError> {
    let tree = kit.eyes.read().await;
    tree.map_err(|why| words::phone(&why))
}

/// The answer of `observe`. The agent may name the controls of this tree by their refs from now on.
pub fn show(kit: &Kit, tree: &Tree) -> Done {
    keep(kit, Some(known(kit, tree)));
    let (short, long) = kit.hands.sides();
    let size = match tree.landscape {
        true => (long, short),
        false => (short, long),
    };
    let Shown { ok, text } = kit.seen.lock().unwrap().observe(tree, size);
    Done { ok, text }
}

/// With nothing but coordinates among the targets, a screen that cannot be read is no obstacle:
/// the agent has them from a picture.
pub async fn before(kit: &Kit, targets: &[&Target]) -> Result<Before, CallError> {
    let is_point = |target: &&Target| matches!(target, Target::Spot(Spot::Point { .. }));
    let read = async {
        let tree = upright(kit, &*kit.eyes).await?;
        let at = Instant::now();
        Ok((tree, at, kit.eyes.mark().await?))
    };
    match read.await {
        Ok((tree, at, mark)) => Ok(Before::new(kit, tree, mark, at)),
        Err(why) if targets.iter().all(is_point) && may_be_blind(&why) => Ok(Before {
            // Coordinates of an observation have to fit the picture then.
            tree: Tree {
                landscape: kit.hands.is_landscape(),
                ..Tree::default()
            },
            mark: None,
            at: Instant::now(),
            earlier: last(kit),
        }),
        Err(why) => Err(words::phone(&why)),
    }
}

/// The screen, once the picture has its direction. After a turn, the picture and the controls hear of it one after the
/// other, and until then the same coordinates are two places. When it takes too long, `aim` decides what may be done.
pub async fn upright(kit: &Kit, eyes: &dyn Eyes) -> Result<Tree, EyesError> {
    let tree = eyes.read().await?;
    still_upright(kit, eyes, tree).await
}

/// The same for a reading that is there already. Gives a later one when it had to wait.
pub async fn still_upright(kit: &Kit, eyes: &dyn Eyes, mut tree: Tree) -> Result<Tree, EyesError> {
    let limit = Instant::now() + TURN;
    loop {
        kit.hands.saw(tree.landscape);
        let is_turned = kit.hands.is_turned(tree.landscape, Duration::ZERO).await;
        if is_turned || Instant::now() >= limit {
            return Ok(tree);
        }
        kit.hands.is_turned(tree.landscape, LOOK_AGAIN).await;
        tree = eyes.read().await?;
    }
}

/// This reading, with what the ones before it have shown. Nothing was done since the last one.
pub fn known(kit: &Kit, tree: &Tree) -> Known {
    let last = last(kit);
    Known::later(last.as_ref(), tree.clone(), Instant::now())
}

/// The last reading, of this call or else from before it. Whoever takes it does something, or keeps what is known.
fn last(kit: &Kit) -> Option<Known> {
    let still = kit.still.lock().unwrap().take();
    still.or_else(|| kit.earlier.lock().unwrap().take())
}

/// Until something is done to the phone. After an action that did not go through `change`, `Known` starts anew.
pub fn keep(kit: &Kit, known: Option<Known>) {
    *kit.still.lock().unwrap() = known;
}

/// The last reading, if nothing was done to the phone since.
pub fn still(kit: &Kit) -> Option<Tree> {
    let still = kit.still.lock().unwrap();
    still.as_ref().map(|known| known.tree().clone())
}

/// Not when the person has to do something about the Runner first.
fn may_be_blind(why: &EyesError) -> bool {
    use EyesError::*;
    matches!(why, Busy | NotResponding | Unsupported | Failed(_))
}

/// Refuses when the target is not there, or not the only one.
pub fn aim(kit: &Kit, before: &Before, target: &Target) -> Result<Hit, CallError> {
    let is_free = match find::picture_of(target) {
        // A finger goes by the picture, whatever the controls say.
        Some(_) => Ok(()),
        None => may_touch(kit, &before.tree),
    };
    let hit = is_free.and_then(|()| locate(kit, &before.tree, target));
    if hit.is_err() {
        undone(kit, before.clone());
    }
    hit
}

/// Right before a finger goes to where a control is on this reading. Every one of them has to come by here.
pub fn may_touch(kit: &Kit, tree: &Tree) -> Result<(), CallError> {
    // An Android phone refuses a finger for an old picture, but not one for a control that was read before the turn.
    match is_askew(kit, tree) {
        true => Err(words::turning()),
        false => Ok(()),
    }
}

/// Whether the picture has another direction than the controls. Then the same coordinates are two places.
pub fn is_askew(kit: &Kit, tree: &Tree) -> bool {
    kit.hands.is_landscape() != tree.landscape
}

/// What the target means on this reading, for whoever may not need a finger. A point of a picture that is askew lies
/// on no control: another one is there than the tree says.
pub fn locate(kit: &Kit, tree: &Tree, target: &Target) -> Result<Hit, CallError> {
    let unread = Tree::default();
    let tree = match find::picture_of(target) {
        Some(picture) if kit.hands.has_turned() => return Err(Miss::Turned(picture.into()).into()),
        Some(_) if is_askew(kit, tree) => &unread,
        _ => tree,
    };
    find::aim(&mut kit.seen.lock().unwrap(), tree, target)
}

/// Nothing was done to the phone after all, so this is still its screen.
pub fn undone(kit: &Kit, before: Before) {
    keep(kit, before.known());
}

/// Passes on what the hands say. When they did not get to the phone, the screen is still the one from before.
pub fn sent(
    kit: &Kit,
    before: Before,
    written: Result<(), CallError>,
) -> Result<Before, CallError> {
    match written {
        Ok(()) => Ok(before),
        Err(why) => {
            if why.code != "UNKNOWN_OUTCOME" {
                undone(kit, before);
            }
            Err(why)
        }
    }
}

/// Once the phone has heard of the action. `done`: "Tapped", or a whole phrase without a hit.
pub async fn after(kit: &Kit, before: Before, done: &str, hit: Option<&Hit>) -> Outcome {
    let change = change(kit, before, hit).await;
    let change = change.ok_or_else(|| words::unknown(done, hit))?;
    Ok(Done {
        ok: change.result(hit),
        text: words::acted(done, hit, &change),
    })
}

/// What is different once the screen is still. `None`: it could not be read any more.
pub async fn change(kit: &Kit, before: Before, hit: Option<&Hit>) -> Option<Change> {
    let Some(mark) = before.mark else {
        sleep(BLIND).await;
        return Some(unseen());
    };
    // Between a question of iOS and the app below it, an iPhone shows neither.
    let had_question = (before.tree.app.as_ref()).is_some_and(FrontApp::is_question_of_ios);
    let is_there = |now: &Tree| !had_question || now.app.is_some();
    let now = settled_once(kit, mark, RETURNS, is_there).await?;
    Some(compare(kit, before, now, hit))
}

/// The same for the home key. An iPhone waits for a second press first, longer than a first effect takes elsewhere,
/// and the app may go on loading until then.
pub async fn change_to_home(kit: &Kit, before: Before) -> Option<Change> {
    let Some(mark) = before.mark else {
        return change(kit, before, None).await;
    };
    let now = settled_once(kit, mark, LEAVES, |now| now.app.is_none()).await?;
    Some(compare(kit, before, now, None))
}

/// The still screen once it is what is waited for, or the last one within the time.
async fn settled_once(
    kit: &Kit,
    mark: Mark,
    limit: Duration,
    is_it: impl Fn(&Tree) -> bool,
) -> Option<Tree> {
    let deadline = Instant::now() + limit;
    loop {
        let now = kit.eyes.settled(mark).await.ok()?;
        if is_it(&now) || Instant::now() >= deadline {
            return Some(now);
        }
    }
}

/// The same when both screens were read already.
pub fn compare(kit: &Kit, before: Before, now: Tree, hit: Option<&Hit>) -> Change {
    let (change, known) = before.read().after_an_action(now, hit, Instant::now());
    keep(kit, Some(known));
    change
}

/// Only a picture can tell.
pub fn unseen() -> Change {
    Change {
        uncovered: vec![Area(0.0, 0.0, 1.0, 1.0)],
        unread: true,
        ..Change::default()
    }
}
