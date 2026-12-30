//! From the name and the arguments of a call to what it does.

use std::time::Duration;

use mirror_input::{Area, Button};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use tokio::time::Instant;

use super::find::{self, Target};
use super::hands::{Hands, check_hold};
use super::observe::thousandths;
use super::path;
use super::{Done, Kit, Outcome, apps, error, flow, invalid, look, typing, words};
use crate::protocol::CallError;

const LONG_PRESS: Duration = Duration::from_millis(800);

#[derive(Deserialize)]
struct Drawing {
    path: String,
    /// x, y, width and height, in the coordinates of the path.
    view_box: [f64; 4],
    /// Where on the screen that goes.
    frame: Area,
}

impl Drawing {
    fn strokes(&self) -> Result<path::Strokes, CallError> {
        path::strokes(&self.path, self.view_box, self.frame).map_err(invalid)
    }
}

#[derive(Deserialize)]
struct Press {
    key: Key,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Key {
    Home,
    AppSwitcher,
    Back,
    Lock,
    VolumeUp,
    VolumeDown,
}

impl Key {
    fn button(self) -> Button {
        match self {
            Self::Home => Button::Home,
            Self::AppSwitcher => Button::AppSwitcher,
            Self::Back => Button::Back,
            Self::Lock => Button::Lock,
            Self::VolumeUp => Button::VolumeUp,
            Self::VolumeDown => Button::VolumeDown,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Home => "home",
            Self::AppSwitcher => "app_switcher",
            Self::Back => "back",
            Self::Lock => "lock",
            Self::VolumeUp => "volume_up",
            Self::VolumeDown => "volume_down",
        }
    }
}

/// How the finger goes from one place to another.
struct Way {
    from: Target,
    to: Target,
    /// With one, also of zero, it drags.
    hold: Option<Duration>,
}

impl Way {
    fn parse(args: &Value) -> Result<Self, CallError> {
        let (from, to) = (Target::parse(&args["from"])?, Target::parse(&args["to"])?);
        if from.is_same_place(&to) {
            return Err(invalid(
                "from and to are the same place. Use long_press to hold one place.",
            ));
        }
        let hold = hold(args)?;
        Ok(Self { from, to, hold })
    }
}

/// The tools for which a person has to allow no more than looking. Unknown ones are not.
pub fn only_looks(tool: &str) -> bool {
    matches!(
        tool,
        "observe" | "wait_for" | "list_apps" | "read_logs" | "crash_logs" | "ask_human"
    )
}

/// What is wrong with a call whatever the screen shows. `run` finds it too, but for a step of a
/// batch that is too late: the steps before it are done by then.
pub fn check(tool: &str, args: &Value, hands: &Hands) -> Result<(), CallError> {
    match tool {
        "tap_text" => Target::parse_text(args).map(drop),
        "tap" | "double_tap" => Target::parse(&args["at"]).map(drop),
        "long_press" => Target::parse(&args["at"]).and(hold(args)).map(drop),
        "swipe" => Way::parse(args).map(drop),
        // How long it takes depends on how the phone is turned then.
        "draw" => read::<Drawing>(args.clone())?.strokes().map(drop),
        "press" => hands.check_button(read::<Press>(args.clone())?.key.button()),
        "scroll" | "wait_for" => flow::check(tool, args),
        "type_text" | "set_orientation" => typing::check(tool, args),
        _ => apps::check(tool, args, hands.is_android()),
    }
}

/// One call. Its future may be dropped at any time, and then `hands.lift()` has to follow.
/// Arguments are checked before the phone is touched.
pub async fn run(tool: &str, args: Value, kit: &mut Kit) -> Outcome {
    let knows = knows_what_it_did(tool);
    if !knows {
        kit.begin();
    }
    let outcome = act(tool, args, kit).await;
    if !knows {
        kit.end(&outcome);
    }
    match outcome {
        // It may repeat what the agent looked for.
        Err(_) => kit.secrets.strike(outcome),
        done => done,
    }
}

/// Those that do nothing, and those that look at the screen before they act and after it. A batch does nothing but its
/// steps, and each of them comes to `run` too.
fn knows_what_it_did(tool: &str) -> bool {
    let acts = [
        "tap_text",
        "tap",
        "double_tap",
        "long_press",
        "swipe",
        "draw",
        "press",
        "open_app",
        "stop_app",
        "open_url",
        "inspect_app",
        "pull_file",
        "batch",
    ];
    only_looks(tool) || acts.contains(&tool)
}

async fn act(tool: &str, args: Value, kit: &mut Kit) -> Outcome {
    if kit.panel.is_some() && matches!(tool, "press" | "open_app" | "type_text" | "virtual_desktop")
    {
        return super::virtual_screen::run(tool, &args, kit).await;
    }
    match tool {
        "observe" => Ok(look::show(kit, &look::read(kit).await?)),
        "tap_text" => finger(Finger::Tap, Target::parse_text(&args)?, kit).await,
        "tap" => finger(Finger::Tap, Target::parse(&args["at"])?, kit).await,
        "double_tap" => finger(Finger::DoubleTap, Target::parse(&args["at"])?, kit).await,
        "long_press" => {
            let hold = Finger::Hold(hold(&args)?.unwrap_or(LONG_PRESS));
            finger(hold, Target::parse(&args["at"])?, kit).await
        }
        "swipe" => swipe(Way::parse(&args)?, kit).await,
        "draw" => draw(read(args)?, kit).await,
        "press" => press(read(args)?, kit).await,
        "scroll" | "wait_for" | "batch" => flow::run(tool, args, kit).await,
        "type_text" => typing::run(tool, args, kit).await,
        "set_orientation" => {
            let landscape = args["to"] == "landscape";
            let turned = typing::run(tool, args, kit).await?;
            // Also when the app did not turn: what follows in a batch was meant for this.
            kit.hands.draws_in_landscape = landscape;
            Ok(turned)
        }
        // The app of this Mac asks a person with it, who has to see the real name. It changes nothing.
        "inspect_app" => apps::run(tool, args, kit).await,
        _ => {
            if !only_looks(tool) {
                // Nobody else can say how far these got.
                kit.hands.acts();
            }
            let outcome = apps::run(tool, args, kit).await;
            // An app may write what was typed into its log.
            kit.secrets.strike(outcome)
        }
    }
}

pub fn unknown(tool: &str) -> CallError {
    let message = format!("This version of AgentMobile cannot do {tool}.");
    error("UNSUPPORTED", message)
}

enum Finger {
    Tap,
    DoubleTap,
    Hold(Duration),
}

async fn finger(how: Finger, target: Target, kit: &mut Kit) -> Outcome {
    let before = look::before(kit, &[&target]).await?;
    let hit = look::aim(kit, &before, &target)?;
    let others = find::others(&before.tree, &target);
    let (sent, done) = match how {
        Finger::Tap => (kit.hands.tap(hit.at).await, "Tapped"),
        Finger::DoubleTap => (kit.hands.double_tap(hit.at).await, "Double-tapped"),
        Finger::Hold(time) => (kit.hands.long_press(hit.at, time).await, "Held"),
    };
    let before = look::sent(kit, before, sent)?;
    let done = look::after(kit, before, done, Some(&hit)).await?;
    Ok(done.adding(others))
}

async fn swipe(Way { from, to, hold }: Way, kit: &mut Kit) -> Outcome {
    let before = look::before(kit, &[&from, &to]).await?;
    let others = [&from, &to].map(|target| find::others(&before.tree, target));
    let from = look::aim(kit, &before, &from)?;
    let to = look::aim(kit, &before, &to)?;
    let sent = kit.hands.swipe(from.at, to.at, hold).await;
    let before = look::sent(kit, before, sent)?;
    let done = words::moved(hold.is_some(), &from, &to);
    let change = look::change(kit, before, Some(&from)).await;
    let change = change.ok_or_else(|| words::unknown(&done, None))?;
    Ok(Done {
        ok: change.result(Some(&from)),
        text: words::acted(&done, None, &change),
    }
    .adding(others[0].or(others[1])))
}

async fn draw(drawing: Drawing, kit: &mut Kit) -> Outcome {
    let strokes = drawing.strokes()?;
    let Drawing {
        view_box, frame, ..
    } = drawing;
    kit.hands.check_drawing(&strokes)?;
    let before = look::before(kit, &[]).await?;
    let hint = proportions(view_box, frame, kit.hands.screen());
    let sent = match can_draw(&strokes, kit) {
        Ok(()) => kit.hands.draw(&strokes).await,
        refused => refused,
    };
    let before = look::sent(kit, before, sent)?;
    let done = match strokes.len() {
        1 => "Drew 1 stroke".into(),
        n => format!("Drew {n} strokes"),
    };
    let mut drawn = look::after(kit, before, &done, None).await?;
    drawn.text.push_str(&hint.unwrap_or_default());
    Ok(drawn)
}

/// Right before it begins: a part of a drawing cannot be taken back.
fn can_draw(strokes: &path::Strokes, kit: &Kit) -> Result<(), CallError> {
    if kit.hands.is_landscape() != kit.hands.draws_in_landscape {
        return Err(match kit.hands.has_turned() {
            true => words::turned(),
            false => error(
                "STALE_REF",
                "Nothing was drawn: the frame was meant for the direction that set_orientation \
                 asked for, and the picture does not have that one. Call observe again.",
            ),
        });
    }
    if Instant::now() + kit.hands.time_to_draw(strokes) > kit.until + flow::GRACE {
        return Err(error(
            "TIMEOUT",
            "Nothing was drawn: it took so long to read the screen that the drawing would not \
             have been finished in time. Try again, or split it into several calls.",
        ));
    }
    Ok(())
}

/// Pictures come out stretched when the view box and the frame do not match, and the agent
/// cannot see why.
fn proportions(view_box: [f64; 4], frame: Area, screen: (f64, f64)) -> Option<String> {
    let [x, y, width, height] = view_box;
    let tall = (frame.3 - frame.1) * screen.1 / ((frame.2 - frame.0) * screen.0);
    let stretched = tall * width / height;
    let exact = (0.95..=1.05).contains(&stretched);
    (!exact).then(|| {
        format!(
            " It is stretched: heights are {stretched:.2} times what they were. This frame \
             keeps the proportions of view_box [{x}, {y}, {width}, {}].",
            thousandths(width * tall)
        )
    })
}

async fn press(Press { key }: Press, kit: &mut Kit) -> Outcome {
    kit.hands.check_button(key.button())?;
    let before = look::before(kit, &[]).await?;
    let sent = kit.hands.press(key.button()).await;
    let before = look::sent(kit, before, sent)?;
    let done = format!("Pressed {}", key.name());
    let change = match key {
        Key::Home => look::change_to_home(kit, before).await,
        _ => look::change(kit, before, None).await,
    };
    let change = match key {
        // The screen may be dark, and that is what was asked for.
        Key::Lock => change.unwrap_or_else(look::unseen),
        _ => change.ok_or_else(|| words::unknown(&done, None))?,
    };
    let text = match key {
        // What went away with the screen is no news. An Android phone stays dark: it gets another key.
        Key::Lock => {
            let but = match kit.hands.is_android() {
                true => "",
                false => ", but an iPhone that was dark has woken up instead",
            };
            format!(
                "{done}. The screen of the phone is locked now{but}. Ask the person to unlock it \
                 before you go on."
            )
        }
        Key::VolumeUp | Key::VolumeDown if !change.changed => {
            format!("{done}. No control on the screen says what the volume is now.")
        }
        _ => words::acted(&done, None, &change),
    };
    Ok(Done {
        ok: change.result(None),
        text,
    })
}

/// How long the finger is busy with it at least. Nothing when the arguments are wrong: then `run`
/// says so.
pub fn finger_time(tool: &str, args: &Value, hands: &Hands) -> Duration {
    match tool {
        "draw" => {
            let drawing = read::<Drawing>(args.clone());
            let strokes = drawing.and_then(|drawing| drawing.strokes());
            strokes.map_or(Duration::ZERO, |strokes| hands.time_to_draw(&strokes))
        }
        "long_press" | "swipe" => hold(args).ok().flatten().unwrap_or_default(),
        _ => Duration::ZERO,
    }
}

fn hold(args: &Value) -> Result<Option<Duration>, CallError> {
    let hold = whole(args, "hold_ms")?.map(Duration::from_millis);
    hold.map_or(Ok(()), check_hold)?;
    Ok(hold)
}

/// 800.0 is one as well: programs write it like that. Nothing is rounded, because nobody would
/// hear of it.
pub fn whole(args: &Value, name: &str) -> Result<Option<u64>, CallError> {
    let number = &args[name];
    if number.is_null() {
        return Ok(None);
    }
    let is_whole = |number: &f64| *number >= 0.0 && number.fract() == 0.0;
    let written_with_point = || number.as_f64().filter(is_whole).map(|number| number as u64);
    let whole = number.as_u64().or_else(written_with_point);
    let wrong = || invalid(format!("{name} has to be a whole number, and not below 0."));
    whole.map(Some).ok_or_else(wrong)
}

pub fn read<T: DeserializeOwned>(args: Value) -> Result<T, CallError> {
    serde_json::from_value(args).map_err(|why| invalid(format!("The arguments are wrong: {why}.")))
}
