//! The finger and the buttons of an outside agent: whole gestures, in the time a person takes.
//!
//! A person always wins, see `InputHandle`: from then on every gesture ends with
//! `HUMAN_TAKEOVER`. Whatever ends a gesture also lifts the finger and lets go of the button.
//! Only a future that was dropped half way cannot, so whoever drops one calls `Hands::lift` next.

use std::ops::RangeInclusive;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use mirror_input::{Button, EyesError, InputError, InputHandle, TURNING, TouchPhase};
use tokio::sync::mpsc::UnboundedSender;
use tokio::sync::watch;
use tokio::time::{Instant, sleep, sleep_until, timeout};

use super::path::Point;
use super::{Update, error, invalid, not_connected, taken_over, unknown_outcome, words};
use crate::protocol::CallError;

/// About 60 Hz.
const STEP: Duration = Duration::from_millis(16);
const TAP: Duration = Duration::from_millis(60);
const BETWEEN_TAPS: Duration = Duration::from_millis(100);
const MAX_HOLD: Duration = Duration::from_secs(10);
/// A finger that says nothing for 5 s is taken for lost.
const STILL_HERE: Duration = Duration::from_secs(2);

// Speeds are in screen widths per second. The width is the shorter side, also in landscape.

/// Fast enough that a list runs on after the finger has lifted.
const SWIPE_SPEED: f64 = 4.0;
const SWIPE_TIME: RangeInclusive<f64> = 0.15..=0.6;
const DRAG_SPEED: f64 = 1.5;
const DRAG_TIME: RangeInclusive<f64> = 0.3..=3.0;
/// Before a dragged thing is let go, or it would be thrown.
const DROP: Duration = Duration::from_millis(150);

const DRAW_SPEED: f64 = 1.5;
/// In screen widths, as is what a drawing may be off by: 1 to 2 pixels.
const DRAW_STEP: f64 = DRAW_SPEED * 0.016;
const DETAIL: f64 = 0.0015;
const MAX_DRAWING: Duration = Duration::from_secs(45);
/// Before a stroke moves on, and between two strokes.
const LAND: Duration = Duration::from_millis(30);
const APART: Duration = Duration::from_millis(80);
/// Cosine of the angle from which a bend of a line is a corner: 20 degrees.
const CORNER: f64 = 0.94;

/// The app sends the size of the turned picture after a new frame of it has arrived.
const PICTURE_TURNS: Duration = Duration::from_secs(3);
/// How long an iPhone may take to say how it is turned.
const LOOKUP: Duration = Duration::from_secs(1);
/// USB HID.
const DELETE: u16 = 0x2A;

/// What the hands have to know about a phone.
#[derive(Clone)]
pub struct Phone {
    pub input: InputHandle,
    pub view: watch::Sender<View>,
    pub android: bool,
}

/// The visible picture, as the app told it last. Every point is a part of it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct View {
    /// Its size. Only the proportions matter here.
    frame: (u32, u32),
    /// Which turn of an Android phone it shows.
    turn: u32,
    /// The phone was turned and the picture was not yet. True: to landscape. And since when.
    awaits: Option<(bool, Instant)>,
}

impl View {
    pub fn new(frame: (u32, u32)) -> Self {
        Self {
            frame,
            turn: 0,
            awaits: None,
        }
    }

    pub fn set_frame(&mut self, frame: (u32, u32)) {
        self.frame = frame;
        self.awaits = self.awaits.filter(|(to, _)| *to != self.is_landscape());
    }

    pub fn set_turn(&mut self, turn: u32) {
        self.turn = turn;
    }

    pub fn turn(&self) -> u32 {
        self.turn
    }

    pub fn expect(&mut self, landscape: Option<bool>) {
        let news = landscape.filter(|&landscape| landscape != self.is_landscape());
        self.awaits = news.map(|landscape| (landscape, Instant::now()));
    }

    /// The phone says that it is turned like this. When that is what the picture shows, there is
    /// nothing to wait for, unless the phone was told to turn only a moment ago.
    fn compare(&mut self, landscape: bool) {
        if landscape == self.is_landscape() {
            self.forget_old_turn();
        }
    }

    /// A person may have turned the phone in the meantime. But a new permission also follows
    /// right after a call that was cancelled, and then the picture may still be on its way.
    pub fn forget_old_turn(&mut self) {
        let is_new = |since: &Instant| since.elapsed() < PICTURE_TURNS;
        self.awaits = self.awaits.filter(|(_, since)| is_new(since));
    }

    pub fn is_landscape(&self) -> bool {
        self.frame.0 > self.frame.1
    }
}

/// Where the finger is when, counted from its first movement.
type Stamp = (Duration, Point);

pub struct Hands {
    phone: Phone,
    updates: UnboundedSender<Update>,
    /// Set before the write that lands the finger and cleared after the one that lifts it, so
    /// that a future dropped between the two still leaves a finger to lift.
    finger: Option<Point>,
    /// The same for a button.
    pressing: bool,
    /// Whether the phone has heard of the current gesture.
    wrote: bool,
    /// Whether the picture lay on its side when that began. Its points are of that picture.
    landscape: bool,
    /// The same for when the app sent this call.
    pub sent_in_landscape: bool,
    /// The direction that the frame of a drawing is meant for: the same one, or what the agent
    /// asked for since.
    pub draws_in_landscape: bool,
    /// Whether it may have heard of anything in this call.
    pub did: Arc<AtomicBool>,
}

/// `Ok`: written to the phone, which is no proof that it did anything.
type Written = Result<(), CallError>;

/// Points are 0..=1 of the visible picture. Others are refused before the phone is touched.
impl Hands {
    pub fn new(phone: Phone, updates: UnboundedSender<Update>) -> Self {
        let landscape = phone.view.borrow().is_landscape();
        Self {
            phone,
            updates,
            finger: None,
            pressing: false,
            wrote: false,
            landscape,
            sent_in_landscape: landscape,
            draws_in_landscape: landscape,
            did: Arc::default(),
        }
    }

    pub async fn tap(&mut self, at: Point) -> Written {
        self.begin(&[at]).await?;
        self.stroke(&[(Duration::ZERO, at)], TAP, Duration::ZERO)
            .await
    }

    pub async fn double_tap(&mut self, at: Point) -> Written {
        self.tap(at).await?;
        sleep(BETWEEN_TAPS).await;
        self.stroke(&[(Duration::ZERO, at)], TAP, Duration::ZERO)
            .await
    }

    pub async fn long_press(&mut self, at: Point, hold: Duration) -> Written {
        self.begin(&[at]).await?;
        check_hold(hold)?;
        self.stroke(&[(Duration::ZERO, at)], hold, Duration::ZERO)
            .await
    }

    /// With a `hold`, also of zero, it is a drag: the finger stays that long where it landed,
    /// moves slowly, and rests before it lifts. Without one a list keeps rolling afterwards.
    pub async fn swipe(&mut self, from: Point, to: Point, hold: Option<Duration>) -> Written {
        self.begin(&[from, to]).await?;
        if from == to {
            return Err(invalid(
                "The swipe ends where it starts. Use long_press to hold one place.",
            ));
        }
        let distance = distance(from, to, self.screen());
        let Some(hold) = hold else {
            let time = clamp(distance / SWIPE_SPEED, SWIPE_TIME);
            let line = glide(from, to, time, |t| t);
            return self.stroke(&line, Duration::ZERO, Duration::ZERO).await;
        };
        check_hold(hold)?;
        let time = clamp(distance / DRAG_SPEED, DRAG_TIME);
        let line = glide(from, to, time, |t| t * t * (3.0 - 2.0 * t));
        self.stroke(&line, hold, DROP).await
    }

    /// One finger along every line, see `path::strokes`. A line without a length is a dot.
    pub async fn draw(&mut self, lines: &[Vec<Point>]) -> Written {
        self.check_drawing(lines)?;
        let ends: Vec<Point> = lines.iter().flatten().copied().collect();
        self.begin(&ends).await?;
        let screen = self.screen();
        for (i, line) in lines.iter().enumerate() {
            if i > 0 {
                sleep(APART).await;
            }
            let hold = if length(line, screen) > 0.0 {
                LAND
            } else {
                TAP
            };
            self.stroke(&pace(line, screen), hold, Duration::ZERO)
                .await?;
        }
        Ok(())
    }

    pub fn time_to_draw(&self, lines: &[Vec<Point>]) -> Duration {
        let screen = self.screen();
        lines.iter().map(|line| drawing_time(line, screen)).sum()
    }

    /// Whether `draw` would take it.
    pub fn check_drawing(&self, lines: &[Vec<Point>]) -> Written {
        check_points(lines.iter().flatten())?;
        let time = self.time_to_draw(lines);
        match time <= MAX_DRAWING {
            true => Ok(()),
            false => Err(invalid(format!(
                "This drawing takes {} s, and one call may take {}. Split it into several calls.",
                time.as_secs_f64().ceil(),
                MAX_DRAWING.as_secs()
            ))),
        }
    }

    /// Whether the phone has it.
    pub fn check_button(&self, button: Button) -> Written {
        match button == Button::Back && !self.phone.android {
            false => Ok(()),
            true => Err(error(
                "UNSUPPORTED",
                "An iPhone has no Back button. Tap the back button on the screen instead, \
                 mostly at the top left.",
            )),
        }
    }

    /// Returns after the release of the button.
    pub async fn press(&mut self, button: Button) -> Written {
        self.check_button(button)?;
        self.wrote = false;
        self.pressing = true;
        let did = self.did.swap(true, Ordering::SeqCst);
        let pressed = self.phone.input.agent_button(button).await;
        self.pressing = false;
        if matches!(pressed, Err(InputError::Refused(_))) {
            self.did.store(did, Ordering::SeqCst);
        }
        match pressed {
            // It may have been pressed already.
            Err(InputError::NotConnected) => Err(unknown_outcome()),
            result => result.map_err(|error| self.failure(error)),
        }
    }

    /// For what is written to the phone past these hands: from now on it may have heard of it.
    pub fn acts(&self) {
        self.did.store(true, Ordering::SeqCst);
    }

    /// Where the cursor is. The clipboard of the phone has this text then.
    pub async fn paste(&mut self, text: &str) -> Written {
        self.acts();
        let pasted = self.phone.input.agent_text(text.into()).await;
        self.typed(pasted)
    }

    /// What is selected, or the letter before the cursor. Only an Android phone has this key.
    pub async fn erase(&mut self) -> Written {
        self.acts();
        let erased = self.phone.input.agent_key(DELETE).await;
        self.typed(erased)
    }

    fn typed(&self, result: Result<(), InputError>) -> Written {
        match result {
            Err(InputError::Refused(why)) => Err(words::phone(&EyesError::FieldRefused(why))),
            // It may have been typed already.
            Err(InputError::NotConnected) => Err(unknown_outcome()),
            result => result.map_err(|error| self.failure(error)),
        }
    }

    pub fn view(&self) -> View {
        *self.phone.view.borrow()
    }

    /// From now on nothing is touched before the picture is turned like this.
    pub fn expect_turn(&self, landscape: Option<bool>) {
        self.phone.view.send_modify(|view| view.expect(landscape));
    }

    /// For every reading of the screen that comes before a touch.
    pub fn saw(&self, landscape: bool) {
        self.phone.view.send_modify(|view| view.compare(landscape));
    }

    /// Waits until the picture is not the `old` one any more. False: it takes too long.
    pub async fn picture_turned(&self, landscape: bool, old: View) -> bool {
        // An Android phone counts its turns, and refuses a finger that is aimed at an old one.
        let is_new = |view: &View| {
            view.is_landscape() == landscape && (!self.phone.android || view.turn != old.turn)
        };
        let mut view = self.phone.view.subscribe();
        let _ = timeout(PICTURE_TURNS, view.wait_for(is_new)).await;
        self.view().is_landscape() == landscape
    }

    /// Takes the finger away without a tap, and drops what is left of a press. Does nothing
    /// when there is neither.
    pub async fn lift(&mut self) {
        if std::mem::take(&mut self.pressing) {
            self.phone.input.agent_lets_go();
        }
        if let Some(at) = self.finger {
            let _ = self.touch(TouchPhase::Cancel, at).await;
            self.finger = None;
        }
    }

    /// Of the picture in pixels, the shorter one first.
    pub fn sides(&self) -> (u32, u32) {
        let (w, h) = self.view().frame;
        (w.min(h), w.max(h))
    }

    pub fn is_android(&self) -> bool {
        self.phone.android
    }

    /// Whether the picture has this direction, or gets it within `limit`: it is the last to hear of a turn.
    pub async fn is_turned(&self, landscape: bool, limit: Duration) -> bool {
        let mut view = self.phone.view.subscribe();
        let turned = view.wait_for(|view| view.is_landscape() == landscape);
        matches!(timeout(limit, turned).await, Ok(Ok(_)))
    }

    pub fn is_landscape(&self) -> bool {
        self.view().is_landscape()
    }

    /// Since the app sent this call, which is when it knew what the picture looked like.
    pub fn has_turned(&self) -> bool {
        self.is_landscape() != self.sent_in_landscape
    }

    /// Width and height of the visible picture in screen widths.
    pub fn screen(&self) -> (f64, f64) {
        let (w, h) = self.view().frame;
        let width = f64::from(w.min(h).max(1));
        (f64::from(w) / width, f64::from(h) / width)
    }

    async fn begin(&mut self, points: &[Point]) -> Written {
        self.wrote = false;
        // Before the wait: a gesture whose picture turns meanwhile is not sent.
        self.landscape = self.is_landscape();
        check_points(points)?;
        self.wait_for_picture().await
    }

    /// An iPhone does not notice a finger that is aimed at the picture before it was turned.
    async fn wait_for_picture(&self) -> Written {
        let mut view = self.phone.view.subscribe();
        let waited = timeout(PICTURE_TURNS, view.wait_for(|view| view.awaits.is_none())).await;
        waited.map(drop).map_err(|_| words::turning())
    }

    /// Lands on the first point, stays for `hold`, follows the others and lifts after `rest`.
    async fn stroke(&mut self, line: &[Stamp], hold: Duration, rest: Duration) -> Written {
        let followed = self.follow(line, hold, rest).await;
        if followed.is_err() {
            self.lift().await;
        }
        followed
    }

    async fn follow(&mut self, line: &[Stamp], hold: Duration, rest: Duration) -> Written {
        let [(_, first), others @ ..] = line else {
            return Ok(());
        };
        self.land(*first).await?;
        self.stay(hold).await?;
        let (mut due, mut before) = (Instant::now(), Duration::ZERO);
        for (at, point) in others {
            due += *at - before;
            before = *at;
            sleep_until(due).await;
            self.go(*point).await?;
            // One that was late moves those after it. Sent in a rush to make up for it, several
            // would reach an app in one frame, and it would never see a corner among them.
            due = due.max(Instant::now() - STEP / 2);
        }
        self.stay(rest).await?;
        let last = others.last().map_or(*first, |(_, point)| *point);
        let lifted = self.touch(TouchPhase::Up, last).await;
        self.finger = None;
        lifted
    }

    async fn land(&mut self, at: Point) -> Written {
        let limit = Instant::now() + LOOKUP;
        loop {
            if self.is_landscape() != self.landscape {
                return Err(self.turned());
            }
            let did = self.did.swap(true, Ordering::SeqCst);
            self.finger = Some(at);
            let landed = self.write(TouchPhase::Down, at).await;
            if self.wrote {
                return landed.map_err(|error| self.failure(error));
            }
            self.finger = None;
            self.did.store(did, Ordering::SeqCst);
            let turns = landed == Err(InputError::Refused(TURNING));
            if !turns || Instant::now() >= limit {
                return landed.map_err(|error| self.failure(error));
            }
            sleep(STEP).await;
        }
    }

    /// The points that are left are somewhere else now.
    fn turned(&self) -> CallError {
        match self.wrote {
            true => unknown_outcome(),
            false => words::turning(),
        }
    }

    async fn go(&mut self, to: Point) -> Written {
        self.finger = Some(to);
        self.touch(TouchPhase::Move, to).await
    }

    async fn stay(&mut self, time: Duration) -> Written {
        let until = Instant::now() + time;
        while let Some(at) = self.finger.filter(|_| Instant::now() + STILL_HERE < until) {
            sleep(STILL_HERE).await;
            self.go(at).await?;
        }
        sleep_until(until).await;
        Ok(())
    }

    async fn touch(&mut self, phase: TouchPhase, at: Point) -> Written {
        let written = self.write(phase, at).await;
        written.map_err(|error| self.failure(error))
    }

    async fn write(&mut self, phase: TouchPhase, (x, y): Point) -> Result<(), InputError> {
        let result = self.phone.input.agent_touch(phase, x, y).await;
        // Without an answer it may have arrived.
        self.wrote |= matches!(
            result,
            Ok(()) | Err(InputError::Device(_) | InputError::Timeout)
        );
        // A lift is always drawn: whatever the phone said, this finger is gone.
        if result.is_ok() || matches!(phase, TouchPhase::Up | TouchPhase::Cancel) {
            let _ = self.updates.send(Update::Touch { phase, x, y });
        }
        result
    }

    fn failure(&self, failure: InputError) -> CallError {
        match failure {
            InputError::Revoked => taken_over(),
            InputError::Device(_) | InputError::Timeout => unknown_outcome(),
            _ if self.wrote => unknown_outcome(),
            InputError::NotConnected if self.did.load(Ordering::SeqCst) => unknown_outcome(),
            InputError::NotConnected => not_connected(),
            InputError::Refused(why) => error(
                "PHONE_NOT_READY",
                format!(
                    "The phone was not touched: {why}. Look at the screen, then try once more."
                ),
            ),
        }
    }
}

fn check_points<'a>(points: impl IntoIterator<Item = &'a Point>) -> Written {
    let inside = |n: f64| (0.0..=1.0).contains(&n);
    match points.into_iter().all(|&(x, y)| inside(x) && inside(y)) {
        true => Ok(()),
        false => Err(invalid(
            "A point is outside the screen. x and y go from 0 to 1, from the top left.",
        )),
    }
}

pub fn check_hold(hold: Duration) -> Written {
    match hold <= MAX_HOLD {
        true => Ok(()),
        false => Err(invalid(format!(
            "hold_ms is at most {}.",
            MAX_HOLD.as_millis()
        ))),
    }
}

fn clamp(seconds: f64, to: RangeInclusive<f64>) -> Duration {
    Duration::from_secs_f64(seconds.clamp(*to.start(), *to.end()))
}

fn between(from: Point, to: Point, t: f64) -> Point {
    (from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t)
}

/// In screen widths, like `length`.
fn distance(a: Point, b: Point, screen: (f64, f64)) -> f64 {
    f64::hypot((b.0 - a.0) * screen.0, (b.1 - a.1) * screen.1)
}

fn length(line: &[Point], screen: (f64, f64)) -> f64 {
    line.windows(2).map(|p| distance(p[0], p[1], screen)).sum()
}

/// Of one line, with what comes before and after it.
fn drawing_time(line: &[Point], screen: (f64, f64)) -> Duration {
    let moving = pace(line, screen)
        .last()
        .map_or(Duration::ZERO, |(at, _)| *at);
    moving + TAP + APART
}

/// A straight way with a point every `STEP`. `ease` turns the part of the time that has passed
/// into the part of the way.
fn glide(from: Point, to: Point, time: Duration, ease: fn(f64) -> f64) -> Vec<Stamp> {
    let steps = time.div_duration_f64(STEP).ceil().max(1.0) as u32;
    let stamp = |i| {
        let t = f64::from(i) / f64::from(steps);
        (time.mul_f64(t), between(from, to, ease(t)))
    };
    (0..=steps).map(stamp).collect()
}

/// A point every `STEP`, at most as far apart as the speed of drawing allows, and closer
/// where the line bends.
///
/// A finger comes to a corner a step later, and stays there a step longer. Android guesses
/// where it is by now from its last two points, and shows it past the corner, unless more than
/// 20 ms lie between the two. And an app may look at it once per frame, which is longer than
/// a step: of two points in one frame it only sees the second.
fn pace(line: &[Point], screen: (f64, f64)) -> Vec<Stamp> {
    let line = outline(line, screen);
    let mut at = Duration::ZERO;
    let mut stamps: Vec<Stamp> = line.first().map(|&point| (at, point)).into_iter().collect();
    let mut at_corner = false;
    for (i, piece) in line.windows(2).enumerate() {
        let (from, to) = (piece[0], piece[1]);
        let steps = (distance(from, to, screen) / DRAW_STEP).ceil().max(1.0) as u32;
        let next = line.get(i + 2);
        let corner = next.is_none_or(|&next| is_corner(from, to, next, screen));
        for step in 1..=steps {
            let to_corner = corner && step == steps;
            at += STEP * if at_corner || to_corner { 2 } else { 1 };
            at_corner = to_corner;
            stamps.push((at, between(from, to, f64::from(step) / f64::from(steps))));
        }
    }
    stamps
}

/// The points of a line that its shape needs: without the others it is nowhere further than
/// `DETAIL` from where it was. What is left is far enough apart to be said one by one.
fn outline(line: &[Point], screen: (f64, f64)) -> Vec<Point> {
    let [first, .., last] = line else {
        return line.to_vec();
    };
    let mut apart = vec![*first];
    for &point in line {
        if distance(apart[apart.len() - 1], point, screen) >= DETAIL / 2.0 {
            apart.push(point);
        }
    }
    if apart[apart.len() - 1] != *last {
        apart.push(*last);
    }
    let mut kept = vec![apart[0]];
    let mut from = 0;
    while from + 1 < apart.len() {
        let mut to = from + 1;
        while to + 1 < apart.len() && is_straight(&apart[from..=to + 1], screen) {
            to += 1;
        }
        kept.push(apart[to]);
        from = to;
    }
    kept
}

/// Whether one step of the finger can stand for all of it.
fn is_straight(line: &[Point], screen: (f64, f64)) -> bool {
    let (from, to) = (line[0], line[line.len() - 1]);
    length(line, screen) <= DRAW_STEP
        && line
            .iter()
            .all(|&point| from_piece(point, from, to, screen) <= DETAIL)
}

/// How far a point is from a straight piece.
fn from_piece(point: Point, from: Point, to: Point, screen: (f64, f64)) -> f64 {
    let way = |a: Point, b: Point| ((b.0 - a.0) * screen.0, (b.1 - a.1) * screen.1);
    let (along, off) = (way(from, to), way(from, point));
    let size = along.0 * along.0 + along.1 * along.1;
    let part = match size > 0.0 {
        true => ((off.0 * along.0 + off.1 * along.1) / size).clamp(0.0, 1.0),
        false => 0.0,
    };
    distance(point, between(from, to, part), screen)
}

fn is_corner(a: Point, b: Point, c: Point, screen: (f64, f64)) -> bool {
    let way = |a: Point, b: Point| ((b.0 - a.0) * screen.0, (b.1 - a.1) * screen.1);
    let (u, v) = (way(a, b), way(b, c));
    let size = f64::hypot(u.0, u.1) * f64::hypot(v.0, v.1);
    // A piece without a length has no direction, so the point is kept.
    size == 0.0 || u.0 * v.0 + u.1 * v.1 < CORNER * size
}

#[cfg(test)]
#[path = "hands_tests.rs"]
mod tests;
