//! Turns computer commands into phone input. Owns the agent's cursor and finger.
use crate::{
    ActionName, Event, Phase, PhoneButton, PhoneError, PhoneInput,
    messages::{Command as C, Coord, Target},
};
use tokio::{
    sync::mpsc::UnboundedSender,
    time::{Duration, Instant, sleep, sleep_until, timeout},
};

/// 0..=1 of the visible frame.
pub(crate) type Point = (f64, f64);

const TOUCH_TIMEOUT: Duration = Duration::from_secs(1);
const PATH_STEP_MS: u32 = 16;
const TAP_MS: u64 = 60;
const LONG_PRESS_MS: f64 = 600.0;
const SCROLL_MS: u32 = 280;
const FLING_MS: f64 = 140.0;
const SLEEP_MS: f64 = 100.0;
const MAX_TEXT_BYTES: usize = 8192;
/// Left edge to about 70 % across, half way down.
const EDGE_SWIPE: (Point, Point, u32) = ((0.0, 0.5), (0.7, 0.5), 300);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Key {
    Home,
    AppSwitcher,
    Back,
    Usage(u16),
}

impl Key {
    fn parse(name: &str) -> Option<Self> {
        Some(match name.to_ascii_lowercase().as_str() {
            "home" => Self::Home,
            "app_switcher" | "recents" => Self::AppSwitcher,
            "back" | "swipe_back" => Self::Back,
            "return" | "enter" => Self::Usage(0x28),
            "escape" | "esc" => Self::Usage(0x29),
            "backspace" | "delete" => Self::Usage(0x2A),
            "tab" => Self::Usage(0x2B),
            "space" => Self::Usage(0x2C),
            "right" => Self::Usage(0x4F),
            "left" => Self::Usage(0x50),
            "down" => Self::Usage(0x51),
            "up" => Self::Usage(0x52),
            _ => return None,
        })
    }

    fn action(self) -> ActionName {
        match self {
            Self::Home => ActionName::Home,
            Self::AppSwitcher => ActionName::AppSwitcher,
            Self::Back => ActionName::Back,
            Self::Usage(0x28) => ActionName::Return,
            Self::Usage(0x2A) => ActionName::Delete,
            Self::Usage(_) => ActionName::Key,
        }
    }
}

/// What the user is told. None for commands with nothing to see: cursor moves, release, labels.
pub(crate) fn action_name(command: &C) -> Option<ActionName> {
    Some(match command {
        C::Move(_) | C::Release | C::Decoration => return None,
        C::Click(_) => ActionName::Tap,
        C::LongPress { .. } => ActionName::LongPress,
        C::Drag(_) => ActionName::Drag,
        C::Scroll { by, .. } => scroll_name(*by),
        C::Fling { .. } => ActionName::Swipe,
        C::Text(_) => ActionName::Type,
        C::Sleep(_) | C::Wait => ActionName::Wait,
        C::Stop => ActionName::Stop,
        C::Press(name) => Key::parse(name).map_or(ActionName::Unsupported, Key::action),
        C::Impossible(_) => ActionName::Unsupported,
    })
}

/// Named after where the content goes for the user: positive `dy` reveals what is below.
fn scroll_name((dx, dy): (f64, f64)) -> ActionName {
    match (dx.abs() > dy.abs(), dx > 0.0, dy >= 0.0) {
        (true, true, _) => ActionName::ScrollRight,
        (true, false, _) => ActionName::ScrollLeft,
        (false, _, true) => ActionName::ScrollDown,
        (false, _, false) => ActionName::ScrollUp,
    }
}

fn resolve(coord: Option<Coord>, current: f64) -> f64 {
    match coord {
        Some(Coord::At(value)) => value,
        Some(Coord::By(distance)) => current + distance,
        None => current,
    }
}

/// Evenly spaced points at display rate, both ends included, with their time offsets.
fn path(start: Point, end: Point, ms: u32) -> impl Iterator<Item = (Point, Duration)> {
    let steps = ms.div_ceil(PATH_STEP_MS).max(1);
    (0..=steps).map(move |i| {
        let t = f64::from(i) / f64::from(steps);
        let point = (
            start.0 + (end.0 - start.0) * t,
            start.1 + (end.1 - start.1) * t,
        );
        (point, Duration::from_millis(ms.into()).mul_f64(t))
    })
}

pub(crate) struct Driver<P> {
    phone: P,
    events: UnboundedSender<Event>,
    /// Encoded video size: commands use its pixels.
    size: (f64, f64),
    cursor: (f64, f64),
    /// Set before the write that lands the finger and cleared after the one that lifts it, so a
    /// future dropped between the two still leaves a finger to lift.
    contact: Option<Point>,
}

impl<P: PhoneInput> Driver<P> {
    pub fn input_wait(&self) -> std::time::Duration {
        self.phone.input_wait()
    }

    pub fn new(phone: P, size: (u32, u32), events: UnboundedSender<Event>) -> Self {
        let mut driver = Self {
            phone,
            events,
            size: (0.0, 0.0),
            cursor: (0.0, 0.0),
            contact: None,
        };
        driver.resize(size);
        driver
    }

    pub fn resize(&mut self, (w, h): (u32, u32)) {
        self.size = (w.into(), h.into());
        self.cursor = (self.size.0 / 2.0, self.size.1 / 2.0);
    }

    pub fn holding(&self) -> bool {
        self.contact.is_some()
    }

    /// Runs one command. After an error or when dropped half way the caller must `lift`.
    pub async fn apply(&mut self, command: &C) -> Result<(), PhoneError> {
        let allowed_while_holding = matches!(
            command,
            C::Move(_) | C::Release | C::Stop | C::Wait | C::Sleep(_) | C::Decoration
        );
        if self.holding() && !allowed_while_holding {
            return Err(PhoneError::Refused("finger already down"));
        }
        match command {
            C::Move(target) => {
                let point = self.point(*target)?;
                if self.holding() {
                    self.contact(point).await?;
                }
                Ok(())
            }
            C::Drag(target) => {
                let point = self.point(*target)?;
                self.contact(point).await
            }
            C::Release | C::Stop => self.lift(Phase::Up).await,
            C::Click(target) => self.press(*target, TAP_MS).await,
            C::LongPress { at, ms } => {
                let ms = ms.unwrap_or(LONG_PRESS_MS).clamp(100.0, 3000.0);
                self.press(*at, ms as u64).await
            }
            C::Scroll { from, by } => self.scroll(*from, *by, SCROLL_MS).await,
            C::Fling { from, by, ms } => {
                let ms = ms.unwrap_or(FLING_MS).clamp(40.0, 1000.0);
                self.scroll(*from, *by, ms as u32).await
            }
            C::Press(name) => {
                self.key(Key::parse(name).ok_or(PhoneError::Refused("unsupported key"))?)
                    .await
            }
            C::Text(text) if text.is_empty() || text.len() > MAX_TEXT_BYTES => {
                Err(PhoneError::Refused("invalid text length"))
            }
            C::Text(text) => self.phone.text(text).await,
            C::Sleep(ms) => {
                let ms = ms.unwrap_or(SLEEP_MS).clamp(0.0, 2000.0);
                sleep(Duration::from_millis(ms as u64)).await;
                Ok(())
            }
            C::Wait | C::Decoration => Ok(()),
            C::Impossible(reason) => Err(PhoneError::Refused(reason)),
        }
    }

    /// Ends the contact, if any. `Cancel` when it must not count as a tap.
    pub async fn lift(&mut self, phase: Phase) -> Result<(), PhoneError> {
        let Some(point) = self.contact else {
            return Ok(());
        };
        let result = self.touch(phase, point).await;
        if !matches!(result, Err(PhoneError::Fatal(_))) {
            self.contact = None;
        }
        result
    }

    /// Resolves a target in frame pixels and moves the cursor there.
    fn point(&mut self, (x, y): Target) -> Result<Point, PhoneError> {
        let (w, h) = self.size;
        let (x, y) = (resolve(x, self.cursor.0), resolve(y, self.cursor.1));
        if !(0.0..w).contains(&x) || !(0.0..h).contains(&y) {
            return Err(PhoneError::Refused("offscreen"));
        }
        self.cursor = (x, y);
        Ok(self.normalize(x, y))
    }

    /// The last pixel maps to 1, so edge gestures reach the edge.
    fn normalize(&self, x: f64, y: f64) -> Point {
        let axis = |value: f64, size: f64| (value / (size - 1.0).max(1.0)).clamp(0.0, 1.0);
        (axis(x, self.size.0), axis(y, self.size.1))
    }

    async fn touch(&mut self, phase: Phase, (x, y): Point) -> Result<(), PhoneError> {
        let limit = if matches!(phase, Phase::Down) {
            TOUCH_TIMEOUT + self.input_wait()
        } else {
            TOUCH_TIMEOUT
        };
        let result = timeout(limit, self.phone.touch(phase, x, y))
            .await
            .unwrap_or_else(|_| Err(PhoneError::Fatal("touch timed out".into())));
        // A lift is always drawn: whatever the device said, the agent's finger is gone.
        if result.is_ok() || matches!(phase, Phase::Up | Phase::Cancel) {
            let _ = self.events.send(Event::Touch { phase, x, y });
        }
        result
    }

    async fn contact(&mut self, point: Point) -> Result<(), PhoneError> {
        let phase = match self.contact.replace(point) {
            None => Phase::Down,
            Some(_) => Phase::Move,
        };
        self.touch(phase, point).await
    }

    async fn press(&mut self, target: Target, ms: u64) -> Result<(), PhoneError> {
        let point = self.point(target)?;
        self.contact(point).await?;
        sleep(Duration::from_millis(ms)).await;
        self.lift(Phase::Up).await
    }

    async fn scroll(
        &mut self,
        from: Target,
        (dx, dy): (f64, f64),
        ms: u32,
    ) -> Result<(), PhoneError> {
        let start = self.point(from)?;
        // The finger goes the other way: up reveals what is below.
        let end = self.normalize(self.cursor.0 - dx, self.cursor.1 - dy);
        if start == end {
            return Err(PhoneError::Refused("zero scroll"));
        }
        self.swipe(start, end, ms).await
    }

    async fn swipe(&mut self, start: Point, end: Point, ms: u32) -> Result<(), PhoneError> {
        let began = Instant::now();
        for (point, offset) in path(start, end, ms) {
            sleep_until(began + offset).await;
            self.contact(point).await?;
        }
        self.lift(Phase::Up).await
    }

    async fn key(&mut self, key: Key) -> Result<(), PhoneError> {
        match key {
            Key::Home => self.phone.button(PhoneButton::Home).await,
            Key::AppSwitcher => self.phone.button(PhoneButton::AppSwitcher).await,
            Key::Usage(usage) => self.phone.key(usage).await,
            Key::Back => {
                if self.phone.back().await? {
                    return Ok(());
                }
                let (start, end, ms) = EDGE_SWIPE;
                self.swipe(start, end, ms).await
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{FakePhone, Fault, Input};
    use Phase::{Cancel, Down, Move, Up};
    use serde_json::{Value, json};
    use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

    const SIZE: (u32, u32) = (488, 1056);

    fn rig(phone: &FakePhone) -> (Driver<FakePhone>, UnboundedReceiver<Event>) {
        let (events, receiver) = unbounded_channel();
        (Driver::new(phone.clone(), SIZE, events), receiver)
    }

    fn command(value: Value) -> C {
        C::read(&value)
    }

    async fn run(phone: &FakePhone, value: Value) -> Result<(), PhoneError> {
        rig(phone).0.apply(&command(value)).await
    }

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-3
    }

    fn touches(phone: &FakePhone) -> Vec<(Phase, f64, f64)> {
        let touch = |input| match input {
            Input::Touch(phase, x, y) => Some((phase, x, y)),
            _ => None,
        };
        phone.inputs().into_iter().filter_map(touch).collect()
    }

    #[test]
    fn frame_corners_map_to_screen_corners() {
        for size in [(488, 1056), (1284, 2778), (1056, 488)] {
            let mut driver = Driver::new(FakePhone::default(), size, unbounded_channel().0);
            let mut at = |x: f64, y: f64| driver.point((Some(Coord::At(x)), Some(Coord::At(y))));
            let (right, bottom) = (f64::from(size.0) - 1.0, f64::from(size.1) - 1.0);
            assert_eq!(at(0.0, 0.0), Ok((0.0, 0.0)));
            assert_eq!(at(right, bottom), Ok((1.0, 1.0)));
            assert!(at(right + 1.0, 0.0).is_err());
            assert!(at(0.0, -1.0).is_err());
        }
    }

    #[test]
    fn path_covers_both_ends_at_display_rate() {
        let points: Vec<_> = path((0.0, 1.0), (1.0, 0.0), 300).collect();
        assert_eq!(points[0], ((0.0, 1.0), Duration::ZERO));
        assert_eq!(
            *points.last().unwrap(),
            ((1.0, 0.0), Duration::from_millis(300))
        );
        for pair in points.windows(2) {
            let ((from, began), (to, ended)) = (pair[0], pair[1]);
            assert!(from.0 < to.0 && from.1 > to.1);
            assert!(ended - began <= Duration::from_millis(16));
        }
    }

    #[tokio::test(start_paused = true)]
    async fn back_is_a_button_where_there_is_one_and_a_swipe_elsewhere() {
        for key in ["back", "swipe_back"] {
            let android = FakePhone::with_back();
            let press = json!({"type": "computer.press", "key": key});
            run(&android, press.clone()).await.unwrap();
            assert_eq!(android.inputs(), [Input::Back]);

            let iphone = FakePhone::default();
            run(&iphone, press).await.unwrap();
            let swipe = touches(&iphone);
            assert_eq!(swipe[0], (Down, 0.0, 0.5));
            assert_eq!(swipe.last(), Some(&(Up, 0.7, 0.5)));
        }
    }

    #[tokio::test(start_paused = true)]
    async fn tap_and_long_press_hold_for_their_time() {
        for (value, ms) in [
            (json!({"type": "computer.click", "x": 0, "y": 0}), 60),
            (
                json!({"type": "computer.click", "button": "left", "x": 0, "y": 0}),
                60,
            ),
            (json!({"type": "computer.long_press", "x": 0, "y": 0}), 600),
            (
                json!({"type": "computer.long_press", "x": 0, "y": 0, "ms": 1}),
                100,
            ),
            (
                json!({"type": "computer.long_press", "x": 0, "y": 0, "ms": 60000}),
                3000,
            ),
        ] {
            let phone = FakePhone::default();
            run(&phone, value).await.unwrap();
            assert_eq!(touches(&phone), [(Down, 0.0, 0.0), (Up, 0.0, 0.0)]);
            let timed = phone.timed();
            assert_eq!(timed[1].0 - timed[0].0, Duration::from_millis(ms));
        }
    }

    #[tokio::test(start_paused = true)]
    async fn drag_follows_moves_and_returns() {
        let phone = FakePhone::default();
        let (mut driver, mut events) = rig(&phone);
        for value in [
            json!({"type": "computer.drag", "x": 240, "y": 680}),
            json!({"type": "computer.move", "x": {"relative": 0}, "y": {"relative": -220}}),
            json!({"type": "computer.wait"}),
            json!({"type": "computer.move", "x": {"absolute": 240}, "y": {"absolute": 680}}),
            json!({"type": "computer.release"}),
        ] {
            driver.apply(&command(value)).await.unwrap();
        }
        let t = touches(&phone);
        assert_eq!(phone.phases(), [Down, Move, Move, Up]);
        assert!(close(t[1].2, 460.0 / 1055.0) && t[2].2 == t[0].2 && t[3].2 == t[0].2);
        for (phase, x, y) in t {
            assert_eq!(events.recv().await, Some(Event::Touch { phase, x, y }));
        }
    }

    #[tokio::test(start_paused = true)]
    async fn positive_scroll_moves_the_finger_up_and_left() {
        let phone = FakePhone::default();
        run(
            &phone,
            json!({"type": "computer.scroll", "x": 244, "y": 800, "dy": 300}),
        )
        .await
        .unwrap();
        let t = touches(&phone);
        assert_eq!((t[0].0, t[t.len() - 1].0), (Down, Up));
        assert!(t[1..t.len() - 1].iter().all(|touch| touch.0 == Move));
        assert!(close(t[0].2, 800.0 / 1055.0) && close(t[t.len() - 1].2, 500.0 / 1055.0));
        assert!(t.iter().all(|touch| touch.1 == t[0].1));
        let timed = phone.timed();
        assert_eq!(
            timed[timed.len() - 1].0 - timed[0].0,
            Duration::from_millis(280)
        );

        for (delta, finger) in [
            (json!({"dx": 0, "dy": -300}), (0.0, 1.0)),
            (json!({"dx": 200, "dy": 0}), (-1.0, 0.0)),
            (json!({"dx": {"relative": -200}}), (1.0, 0.0)),
        ] {
            let phone = FakePhone::default();
            let mut value = json!({"type": "computer.scroll"});
            value
                .as_object_mut()
                .unwrap()
                .extend(delta.as_object().unwrap().clone());
            run(&phone, value).await.unwrap();
            let t = touches(&phone);
            let (dx, dy) = (t[t.len() - 1].1 - t[0].1, t[t.len() - 1].2 - t[0].2);
            assert!(
                dx * finger.0 > 0.0 || dy * finger.1 > 0.0,
                "{delta}: {dx} {dy}"
            );
        }
    }

    #[tokio::test(start_paused = true)]
    async fn scroll_stays_on_the_glass() {
        let phone = FakePhone::default();
        run(&phone, json!({"type": "computer.scroll", "dy": 5000}))
            .await
            .unwrap();
        assert_eq!(touches(&phone).last().unwrap().2, 0.0);
        let phone = FakePhone::default();
        let nothing = run(&phone, json!({"type": "computer.scroll", "dy": 0})).await;
        assert_eq!(nothing, Err(PhoneError::Refused("zero scroll")));
        assert!(phone.inputs().is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn fling_is_quick() {
        for (duration, expected) in [(Value::Null, 140), (json!(1), 40), (json!(9999), 1000)] {
            let phone = FakePhone::default();
            let value = json!({"type": "computer.fling", "dy": 400, "duration_ms": duration});
            run(&phone, value).await.unwrap();
            let timed = phone.timed();
            let took = timed[timed.len() - 1].0 - timed[0].0;
            assert_eq!(took, Duration::from_millis(expected));
        }
    }

    #[tokio::test(start_paused = true)]
    async fn keys_and_gestures() {
        use ActionName::*;
        let home = || vec![Input::Button(PhoneButton::Home)];
        let switcher = || vec![Input::Button(PhoneButton::AppSwitcher)];
        for (value, input, name) in [
            (
                json!({"type": "computer.press", "key": "home"}),
                home(),
                Home,
            ),
            (
                json!({"type": "computer.key", "name": "HOME"}),
                home(),
                Home,
            ),
            (
                json!({"type": "computer.gesture", "name": "home"}),
                home(),
                Home,
            ),
            (json!({"type": "computer.recents"}), switcher(), AppSwitcher),
            (
                json!({"type": "computer.press", "key": "app_switcher"}),
                switcher(),
                AppSwitcher,
            ),
            (
                json!({"type": "computer.press", "key": "Enter"}),
                vec![Input::Key(40)],
                Return,
            ),
            (
                json!({"type": "computer.press", "key": "return"}),
                vec![Input::Key(40)],
                Return,
            ),
            (
                json!({"type": "computer.press", "key": "backspace"}),
                vec![Input::Key(42)],
                Delete,
            ),
            (
                json!({"type": "computer.press", "key": "delete"}),
                vec![Input::Key(42)],
                Delete,
            ),
            (
                json!({"type": "computer.press", "key": "space"}),
                vec![Input::Key(44)],
                Key,
            ),
            (
                json!({"type": "computer.press", "key": "tab"}),
                vec![Input::Key(43)],
                Key,
            ),
        ] {
            let phone = FakePhone::default();
            assert_eq!(action_name(&command(value.clone())), Some(name));
            run(&phone, value).await.unwrap();
            assert_eq!(phone.inputs(), input);
        }
        for value in [
            json!({"type": "computer.press", "key": "back"}),
            json!({"type": "computer.gesture", "name": "swipe_back"}),
        ] {
            let phone = FakePhone::default();
            assert_eq!(action_name(&command(value.clone())), Some(Back));
            run(&phone, value).await.unwrap();
            let t = touches(&phone);
            assert_eq!(t[0], (Down, 0.0, 0.5));
            assert_eq!(*t.last().unwrap(), (Up, 0.7, 0.5));
        }
    }

    #[tokio::test(start_paused = true)]
    async fn refusals_touch_nothing() {
        for value in [
            json!({"type": "computer.click", "x": 488, "y": 5}),
            json!({"type": "computer.click", "x": 5, "y": {"relative": -2000}}),
            json!({"type": "computer.click", "button": "right"}),
            json!({"type": "computer.press"}),
            json!({"type": "computer.press", "key": "cmd+a"}),
            json!({"type": "computer.notifications"}),
            json!({"type": "computer.text", "text": ""}),
            json!({"type": "computer.text", "text": "x".repeat(8193)}),
            json!({"type": "computer.pinch", "scale": 2}),
            json!({"type": "computer.launch_app", "app": "demo"}),
            json!({"type": "computer.tap_text", "text": "OK"}),
        ] {
            let phone = FakePhone::default();
            let result = run(&phone, value.clone()).await;
            assert!(matches!(result, Err(PhoneError::Refused(_))), "{value}");
            assert!(phone.inputs().is_empty(), "{value}");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn text_waits_and_labels() {
        let phone = FakePhone::default();
        run(&phone, json!({"type": "computer.type", "text": "你好 👋"}))
            .await
            .unwrap();
        assert_eq!(phone.inputs(), [Input::Text("你好 👋".into())]);
        for (value, ms) in [
            (json!({"type": "computer.sleep", "ms": 250}), 250),
            (json!({"type": "computer.sleep"}), 100),
            (json!({"type": "computer.sleep", "ms": 60000}), 2000),
            (json!({"type": "computer.wait"}), 0),
            (json!({"type": "computer.label", "text": "here"}), 0),
        ] {
            let phone = FakePhone::default();
            let began = Instant::now();
            run(&phone, value).await.unwrap();
            assert_eq!(began.elapsed(), Duration::from_millis(ms));
            assert!(phone.inputs().is_empty());
        }
    }

    #[tokio::test(start_paused = true)]
    async fn one_finger_at_a_time() {
        let phone = FakePhone::default();
        let (mut driver, _events) = rig(&phone);
        driver
            .apply(&command(json!({"type": "computer.drag"})))
            .await
            .unwrap();
        for value in [
            json!({"type": "computer.click"}),
            json!({"type": "computer.drag"}),
            json!({"type": "computer.scroll", "dy": 100}),
            json!({"type": "computer.text", "text": "x"}),
            json!({"type": "computer.press", "key": "home"}),
        ] {
            let result = driver.apply(&command(value)).await;
            assert!(matches!(result, Err(PhoneError::Refused(_))));
        }
        driver
            .apply(&command(json!({"type": "computer.label"})))
            .await
            .unwrap();
        assert_eq!(phone.phases(), [Down]);
        driver
            .apply(&command(json!({"type": "computer.stop"})))
            .await
            .unwrap();
        assert_eq!(phone.phases(), [Down, Up]);
    }

    #[tokio::test(start_paused = true)]
    async fn a_cancelled_press_is_lifted_once() {
        let phone = FakePhone::default();
        let (mut driver, _events) = rig(&phone);
        let press = command(json!({"type": "computer.long_press", "ms": 2000}));
        assert!(
            timeout(Duration::from_millis(20), driver.apply(&press))
                .await
                .is_err()
        );
        driver.lift(Cancel).await.unwrap();
        driver.lift(Cancel).await.unwrap();
        assert_eq!(phone.phases(), [Down, Cancel]);
    }

    #[tokio::test(start_paused = true)]
    async fn a_down_cut_short_is_still_lifted() {
        let phone = FakePhone::failing(0, Fault::Hang);
        let (mut driver, _events) = rig(&phone);
        let press = command(json!({"type": "computer.click"}));
        assert!(
            timeout(Duration::from_millis(20), driver.apply(&press))
                .await
                .is_err()
        );
        driver.lift(Cancel).await.unwrap();
        assert_eq!(phone.phases(), [Down, Cancel]);
    }

    #[tokio::test(start_paused = true)]
    async fn only_the_initial_down_gets_the_virtual_typing_budget() {
        for (index, expected) in [(0, 21), (1, 1)] {
            let mut phone = FakePhone::failing(index, Fault::Hang);
            phone.input_wait = Duration::from_secs(20);
            let began = Instant::now();
            let result = run(&phone, json!({"type":"computer.click"})).await;
            assert!(matches!(result, Err(PhoneError::Fatal(_))));
            assert_eq!(began.elapsed().as_secs(), expected);
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_stuck_device_is_fatal_within_a_second() {
        let phone = FakePhone::failing(0, Fault::Hang);
        let began = Instant::now();
        let result = run(&phone, json!({"type": "computer.click"})).await;
        assert!(matches!(result, Err(PhoneError::Fatal(_))));
        assert_eq!(began.elapsed(), Duration::from_secs(1));
    }

    #[tokio::test(start_paused = true)]
    async fn an_unconfirmed_lift_is_tried_again_and_a_takeover_is_not() {
        let fatal = Fault::Error(PhoneError::Fatal("lost".into()));
        for (fault, expected) in [
            (fatal, vec![Down, Up, Cancel]),
            (Fault::Error(PhoneError::TakenOver), vec![Down, Up]),
        ] {
            let phone = FakePhone::failing(1, fault);
            let (mut driver, _events) = rig(&phone);
            assert!(
                driver
                    .apply(&command(json!({"type": "computer.click"})))
                    .await
                    .is_err()
            );
            driver.lift(Cancel).await.unwrap();
            assert_eq!(phone.phases(), expected);
        }
    }

    #[tokio::test(start_paused = true)]
    async fn resize_recentres_the_cursor() {
        let phone = FakePhone::default();
        let (mut driver, _events) = rig(&phone);
        driver
            .apply(&command(
                json!({"type": "computer.move", "x": 5, "y": 1000}),
            ))
            .await
            .unwrap();
        driver.resize((1056, 488));
        driver
            .apply(&command(json!({"type": "computer.click"})))
            .await
            .unwrap();
        let (_, x, y) = touches(&phone)[0];
        assert!(close(x, 0.5) && (y - 0.5).abs() < 2e-3);
    }

    #[test]
    fn names_say_what_the_user_sees() {
        use ActionName::*;
        for (value, name) in [
            (json!({"type": "computer.move", "x": 1, "y": 1}), None),
            (json!({"type": "computer.release"}), None),
            (json!({"type": "computer.label"}), None),
            (json!({"type": "computer.clear"}), None),
            (json!({"type": "computer.click"}), Some(Tap)),
            (json!({"type": "computer.long_press"}), Some(LongPress)),
            (json!({"type": "computer.drag"}), Some(Drag)),
            (
                json!({"type": "computer.scroll", "dy": 10}),
                Some(ScrollDown),
            ),
            (
                json!({"type": "computer.scroll", "dy": {"relative": -10}}),
                Some(ScrollUp),
            ),
            (
                json!({"type": "computer.scroll", "dx": 10, "dy": 1}),
                Some(ScrollRight),
            ),
            (
                json!({"type": "computer.scroll", "dx": -10}),
                Some(ScrollLeft),
            ),
            (json!({"type": "computer.fling", "dy": 10}), Some(Swipe)),
            (json!({"type": "computer.text", "text": "a"}), Some(Type)),
            (json!({"type": "computer.sleep"}), Some(Wait)),
            (json!({"type": "computer.wait"}), Some(Wait)),
            (json!({"type": "computer.stop"}), Some(Stop)),
            (
                json!({"type": "computer.press", "key": "f13"}),
                Some(Unsupported),
            ),
            (json!({"type": "computer.press"}), Some(Unsupported)),
            (json!({"type": "computer.pinch"}), Some(Unsupported)),
            (json!({"type": "computer.launch_app"}), Some(Unsupported)),
            (json!({"type": "computer.tap_text"}), Some(Unsupported)),
        ] {
            assert_eq!(action_name(&command(value.clone())), name, "{value}");
        }
    }
}
