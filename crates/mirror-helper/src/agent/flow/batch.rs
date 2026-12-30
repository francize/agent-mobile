//! `batch`: several calls in one. Each step is what a call of its own would be.

use std::time::Duration;

use serde_json::{Map, Value, json};
use tokio::time::{Instant, timeout, timeout_at};

use super::{GRACE, shown};
use crate::agent::find::{self, Spot, Target, is_of_picture};
use crate::agent::typing::typing_time;
use crate::agent::{
    Done, HUMAN_TAKEOVER, Kit, Outcome, cancelled, error, invalid, look, permit, tools, words,
};
use crate::protocol::CallError;

/// Of what a step did. The screen at the end says the rest.
const LETTERS: usize = 160;
/// For what most steps need: read, touch, and wait until the screen is still.
const STEP: Duration = Duration::from_secs(3);
/// For those that the phone may think about for longer.
const SLOW: Duration = Duration::from_secs(10);
/// A phone that does not answer at the end takes nothing back of what was done.
const LAST_LOOK: Duration = Duration::from_secs(3);

struct Step {
    tool: String,
    args: Value,
}

/// How far a batch is. The desk reads it too: when a person or a lost phone ends the batch,
/// nobody else is left to say so. Empty for any other call.
#[derive(Default)]
pub struct Progress {
    tools: Vec<String>,
    /// A line for each step that is done.
    lines: Vec<String>,
}

impl Progress {
    /// The error of whatever ended the batch, with how far it was.
    pub fn stopped(&self, why: CallError) -> CallError {
        if self.tools.is_empty() || why == cancelled() {
            return why;
        }
        let (done, all) = (self.lines.len(), self.tools.len());
        let mut data = why.data.unwrap_or_else(|| Map::new().into());
        data["step"] = (done + 1).min(all).into();
        data["steps"] = all.into();
        let message = match why.code.as_str() {
            // The screen is not for the agent any more, and the app has its own words for this.
            HUMAN_TAKEOVER => why.message,
            _ => self.told(&why.message),
        };
        CallError {
            code: why.code,
            message,
            data: Some(data),
        }
    }

    fn told(&self, why: &str) -> String {
        let (number, all) = (self.lines.len() + 1, self.tools.len());
        let place = match self.tools.get(self.lines.len()) {
            Some(tool) => format!("at step {number} of {all}, {tool}"),
            None => format!("after the last of its {all} steps"),
        };
        let mut message = format!("The batch stopped {place}. {why}");
        match self.lines.is_empty() {
            true => message.push_str("\nNothing was done before it."),
            false => {
                message.push_str("\nDone before it:\n");
                message.push_str(&self.lines.join("\n"));
            }
        }
        if number < all {
            message.push_str("\nWhat comes after it was not started.");
        }
        message
    }
}

pub async fn run(args: Value, kit: &mut Kit) -> Outcome {
    let steps = read(&args, kit)?;
    *kit.progress.lock().unwrap() = Progress {
        tools: steps.iter().map(|step| step.tool.clone()).collect(),
        lines: Vec::new(),
    };
    let mut done: Vec<Done> = Vec::new();
    for (step, number) in steps.iter().zip(1..) {
        match step.run(kit).await {
            Ok(one) => {
                let line = step.told(number, &one);
                kit.progress.lock().unwrap().lines.push(line);
                done.push(one);
            }
            Err(why) => return Err(stopped(&steps, &done, why, kit).await),
        }
    }
    Ok(finished(&steps, done, kit).await)
}

/// All of them, before the first one is done.
fn read(args: &Value, kit: &Kit) -> Result<Vec<Step>, CallError> {
    let steps = args["steps"].as_array().filter(|steps| !steps.is_empty());
    let steps = steps.ok_or_else(|| invalid("steps has to be a list with at least one step."))?;
    let steps = steps.iter().zip(1..);
    steps
        .map(|(step, number)| read_step(step, number, kit))
        .collect()
}

fn read_step(step: &Value, number: usize, kit: &Kit) -> Result<Step, CallError> {
    let wrong = |why: &str| invalid(format!("Step {number} {why} Nothing was done."));
    let tool = step["tool"].as_str();
    let tool = tool.ok_or_else(|| wrong("has to be an object with tool and args."))?;
    let args = match &step["args"] {
        Value::Null => json!({}),
        args => args.clone(),
    };
    let name = words::short(tool);
    if let Some(why) = obstacle(tool, &args) {
        return Err(wrong(&format!("cannot be {name}: {why}")));
    }
    let checked = check_targets(&args, kit).and_then(|()| tools::check(tool, &args, &kit.hands));
    checked.map_err(|why| wrong(&format!("is wrong, {name}: {}", why.message)))?;
    let tool = tool.into();
    Ok(Step { tool, args })
}

/// Whether a control is there turns out in its turn, but not whether the agent ever got to know the
/// screen that it names.
fn check_targets(args: &Value, kit: &Kit) -> Result<(), CallError> {
    const TARGETS: [&str; 6] = ["at", "from", "to", "into", "until", "target"];
    // What cannot be read as a target is told by `tools::check`.
    let given = TARGETS.iter().map(|name| Target::parse(&args[*name]));
    for target in given.flatten() {
        if is_word(&target) {
            return Err(invalid(
                "A ref that came from ocr does not work in a batch. Use its x and y instead, or \
                 make it a call of its own.",
            ));
        }
        find::check(&kit.seen.lock().unwrap(), &target)?;
    }
    Ok(())
}

/// Only the app knows the words that it read in a picture.
fn is_word(target: &Target) -> bool {
    match target {
        Target::Spot(Spot::Ref { observation_id, .. }) => is_of_picture(observation_id),
        _ => false,
    }
}

/// Why this cannot be a step. Whatever is not known to go through the helper alone cannot:
/// the app would not get to ask the person, or to look at its settings.
fn obstacle(tool: &str, args: &Value) -> Option<&'static str> {
    match tool {
        "observe" if args["image"] == true || args["source"] == "ocr" => {
            Some("a step only reads the controls. Ask for the picture or for ocr after the batch.")
        }
        "observe" | "wait_for" | "tap_text" | "tap" | "double_tap" | "long_press" | "scroll"
        | "swipe" | "draw" | "type_text" | "press" | "set_orientation" | "list_apps"
        | "open_app" | "read_logs" | "crash_logs" => None,
        // `batch` is declared as harmless as its steps, and some clients refuse what is not.
        "stop_app" | "open_url" => {
            Some("whoever runs you may want to be asked before that. Make it a call of its own.")
        }
        "batch" => Some("a batch holds no other batch. Put those steps into this one."),
        "ask_human" | "install_app" | "uninstall_app" => {
            Some("it waits for a person. Make it a call of its own.")
        }
        "list_phones" | "phone_status" | "virtual_desktop" | "record_screen" | "push_file"
        | "pull_file" | "shell" => {
            Some("AgentMobile itself takes care of it. Make it a call of its own.")
        }
        _ => Some("there is no such tool."),
    }
}

impl Step {
    async fn run(&self, kit: &mut Kit) -> Outcome {
        permit(&self.tool, kit.level)?;
        if Instant::now() + self.takes(kit) > kit.until {
            return Err(error(
                "TIMEOUT",
                "It was not started: a batch may take 50 s in all, and what is left is not enough \
                 for it. Go on with a new call.",
            ));
        }
        let limit = kit.until + GRACE;
        let call = Box::pin(tools::run(&self.tool, self.args.clone(), kit));
        if let Ok(outcome) = timeout_at(limit, call).await {
            return outcome;
        }
        kit.hands.lift().await;
        let (code, more) = match tools::only_looks(&self.tool) {
            true => ("TIMEOUT", ""),
            false => ("UNKNOWN_OUTCOME", " Part of it may have happened."),
        };
        Err(error(
            code,
            format!("It was cut off, because a batch may take 50 s in all.{more}"),
        ))
    }

    /// When it goes well. What waits or looks for something ends in time by itself.
    fn takes(&self, kit: &Kit) -> Duration {
        match self.tool.as_str() {
            "type_text" => SLOW.max(STEP + typing_time(&self.args, kit.hands.is_android())),
            "list_apps" | "open_app" | "read_logs" | "crash_logs" => SLOW,
            _ => STEP + tools::finger_time(&self.tool, &self.args, &kit.hands),
        }
    }

    /// Its line in the answer.
    fn told(&self, number: usize, done: &Done) -> String {
        let told = match self.tool.as_str() {
            "observe" => "Read the screen.".into(),
            "wait_for" if self.args["gone"] == true => "It is gone.".into(),
            "wait_for" => "It is there.".into(),
            // They were asked for what they say.
            "list_apps" | "read_logs" | "crash_logs" => done.text.clone(),
            // Where there are more lines, they list controls, and the screen at the end does too.
            _ => words::cut(done.text.lines().next().unwrap_or_default(), LETTERS),
        };
        format!("{number}. {}: {told}", self.tool)
    }

    fn shows_the_screen(&self) -> bool {
        matches!(self.tool.as_str(), "observe" | "wait_for")
    }

    /// Whether it read the screen last of all. After a secret that reading hides more fields than an agent has to miss.
    fn has_read_the_screen(&self) -> bool {
        !tools::only_looks(&self.tool) && self.args["secret"] != true
    }
}

/// The screen as it is now is what the next call builds on.
async fn finished(steps: &[Step], done: Vec<Done>, kit: &Kit) -> Done {
    let mut lines = kit.progress.lock().unwrap().lines.clone();
    let screen = match (steps.last(), done.last()) {
        (Some(last), Some(screen)) if last.shows_the_screen() => Some(screen.clone()),
        (Some(last), _) if last.has_read_the_screen() => match look::still(kit) {
            Some(tree) => Some(look::show(kit, &tree)),
            None => now(kit).await,
        },
        _ => now(kit).await,
    };
    let steps = steps.iter().zip(done);
    let steps: Vec<Value> = steps
        .map(|(step, done)| json!({"tool": step.tool, "ok": done.ok}))
        .collect();
    let mut ok = json!({ "steps": steps });
    match screen {
        Some(screen) => {
            lines.push(screen.text);
            ok["screen"] = screen.ok;
        }
        None => lines.push("The screen cannot be read right now.".into()),
    }
    Done {
        ok,
        text: lines.join("\n"),
    }
}

async fn now(kit: &Kit) -> Option<Done> {
    let tree = timeout(LAST_LOOK, look::read(kit)).await.ok()?.ok()?;
    Some(look::show(kit, &tree))
}

async fn stopped(steps: &[Step], done: &[Done], why: CallError, kit: &Kit) -> CallError {
    let is_gone = words::is_gone(&why);
    let mut why = kit.progress.lock().unwrap().stopped(why);
    if why.code == HUMAN_TAKEOVER {
        return why;
    }
    // A step that touched the phone did happen, whatever the reason to stop says of its own step.
    let acted = steps[..done.len()]
        .iter()
        .any(|step| !tools::only_looks(&step.tool));
    if why.code == "PHONE_NOT_READY" && acted {
        why.message.push_str(
            "\nWhat was done before it did happen, so do not send the whole batch again.",
        );
        if is_gone {
            why.code = "UNKNOWN_OUTCOME".into();
        }
    }
    if let Ok(Ok(tree)) = timeout(LAST_LOOK, kit.eyes.read()).await {
        why.message = format!("{}\n{}", why.message, shown(&tree));
    }
    let left_open = left_to_the_picture(done);
    if let Some(data) = why.data.as_mut().filter(|_| !left_open.is_empty()) {
        data["done"] = left_open.into();
    }
    why
}

/// The results for which the app still has to compare pictures. The lines say the rest.
fn left_to_the_picture(done: &[Done]) -> Vec<Value> {
    let results = done.iter().map(|done| &done.ok);
    results
        .filter(|ok| !ok["sent"].is_null() && !ok["uncovered"].is_null())
        .map(|ok| json!({"sent": true, "changed": ok["changed"], "uncovered": ok["uncovered"]}))
        .collect()
}

#[cfg(test)]
#[path = "batch_tests.rs"]
mod tests;
