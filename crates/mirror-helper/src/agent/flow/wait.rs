//! `wait_for`: reads the screen again and again, and gives the reading in which the control is
//! there, or is gone.

use std::time::Duration;

use mirror_input::{EyesError, Tree};
use serde::Deserialize;
use serde_json::Value;
use tokio::time::{Instant, sleep_until, timeout_at};

use super::{named, shown, wanted};
use crate::agent::find::{self, Spot, Target};
use crate::agent::{Kit, Outcome, error, invalid, look, tools, words};
use crate::protocol::CallError;

const USUALLY: f64 = 10.0;
const LONGEST: f64 = 50.0;
/// Between two readings, and twice as long as one took: most of the time the phone has nothing to
/// do for this.
const PAUSE: Duration = Duration::from_millis(250);
/// One slow reading must not hide what comes and goes, and the first one may have started a Runner.
const LONGEST_PAUSE: Duration = Duration::from_secs(1);
/// For a reading that begins when the time is over.
const LAST_LOOK: Duration = Duration::from_secs(1);
/// For the first reading, before which an iPhone may have to start its Runner.
const FIRST_LOOK: Duration = Duration::from_secs(10);

#[derive(Deserialize)]
struct Args {
    #[serde(default)]
    target: Value,
    gone: Option<bool>,
    timeout_s: Option<f64>,
}

struct Wish {
    target: Target,
    gone: bool,
    time: Duration,
}

/// Before the phone is asked anything.
pub fn check(args: &Value) -> Result<(), CallError> {
    Wish::parse(args.clone()).map(|_| ())
}

pub async fn run(args: Value, kit: &Kit) -> Outcome {
    let wish = Wish::parse(args)?;
    let began = Instant::now();
    let until = (began + wish.time).min(kit.until);
    let first = (until + LAST_LOOK).max(began + FIRST_LOOK);
    let first = timeout_at(first.min(kit.until + LAST_LOOK), kit.eyes.read()).await;
    let mut seen = first.unwrap_or(Err(EyesError::NotResponding));
    let mut took = began.elapsed();
    loop {
        match &seen {
            Ok(tree) if wish.comes_true(kit, tree)? => return Ok(look::show(kit, tree)),
            Err(why) if !passes(why) => return Err(words::phone(why)),
            _ => {}
        }
        if Instant::now() >= until {
            return Err(wish.over(kit, seen, began));
        }
        let pause = (2 * took).clamp(PAUSE, LONGEST_PAUSE);
        sleep_until(until.min(Instant::now() + pause)).await;
        let asked = Instant::now();
        // What takes longer than that says as little as no answer.
        if let Ok(read) = timeout_at(until + LAST_LOOK, kit.eyes.read()).await {
            seen = read;
        }
        took = asked.elapsed();
    }
}

/// Whether the same question may have an answer in a moment. Not when a person has to help.
fn passes(why: &EyesError) -> bool {
    use EyesError::*;
    !matches!(
        why,
        RunnerRequired | RunnerOutdated | RunnerFailed(_) | Unsupported
    )
}

impl Wish {
    fn parse(args: Value) -> Result<Self, CallError> {
        let args: Args = tools::read(args)?;
        let seconds = args.timeout_s.unwrap_or(USUALLY);
        if !(0.0..=LONGEST).contains(&seconds) {
            return Err(invalid(format!("timeout_s goes from 0 to {LONGEST}.")));
        }
        let (target, gone) = (wanted(&args.target)?, args.gone.unwrap_or(false));
        if matches!(target, Target::Spot(Spot::Ref { .. })) && !gone {
            return Err(invalid(
                "A ref is of a control that was on the screen already. Give the text or the id of \
                 the one that is to come, or set gone to wait until this one goes away.",
            ));
        }
        let time = Duration::from_secs_f64(seconds);
        Ok(Self { target, gone, time })
    }

    fn comes_true(&self, kit: &Kit, tree: &Tree) -> Result<bool, CallError> {
        let there = find::shows(&mut kit.seen.lock().unwrap(), tree, &self.target)?;
        // Between two pages the screen can be empty for a moment.
        let known = tree.complete && !tree.nodes.is_empty();
        let gone = || find::is_gone(&mut kit.seen.lock().unwrap(), tree, &self.target);
        Ok(if self.gone { known && gone()? } else { there })
    }

    /// `seen`: the last reading. When there was none, the reason says more than the time.
    fn over(&self, kit: &Kit, seen: Result<Tree, EyesError>, began: Instant) -> CallError {
        let tree = match seen {
            Ok(tree) => tree,
            Err(why) => return words::phone(&why),
        };
        let what = named(&self.target);
        let tenths = (began.elapsed().as_secs_f64() * 10.0).round() / 10.0;
        let mut time = format!("{tenths} s");
        // As a call of its own it has all the time that it can ask for.
        if kit.until + LAST_LOOK < began + self.time {
            time.push_str(
                ", which was all that the batch had left of its 50 s. Call wait_for again to go \
                 on waiting",
            );
        }
        let shows = shown(&tree);
        if self.gone {
            let why = match tree.complete {
                true => "is still on the screen",
                false => "may still be there, because the screen could not be read to its end,",
            };
            return error("TIMEOUT", format!("{what} {why} after {time}. {shows}"));
        }
        // It knows what comes close, and whether scrolling helps.
        let missed = find::aim(&mut kit.seen.lock().unwrap(), &tree, &self.target).err();
        let (why, data) = missed.map_or_else(Default::default, |miss| (miss.message, miss.data));
        CallError {
            data,
            ..error(
                "TIMEOUT",
                format!("{what} did not come within {time}. {why} {shows}"),
            )
        }
    }
}

#[cfg(test)]
#[path = "wait_tests.rs"]
mod tests;
