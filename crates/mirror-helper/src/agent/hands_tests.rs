//! What the phone hears of each gesture, and when. Time is simulated.

use mirror_input::{Area, ControlEvent, SimPhone};
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
use tokio::time::timeout;

use super::super::path::strokes;
use super::super::rig::Heard::{Cancel, Down, Key, Move, Up};
use super::super::rig::{FRAME, Heard, Rig};
use super::*;

const MIDDLE: Point = (0.5, 0.5);
const ZERO: Duration = Duration::ZERO;

async fn granted() -> (Rig, Hands, UnboundedReceiver<Update>) {
    let rig = Rig::new().await;
    rig.session.input().grant_agent();
    let (tx, updates) = unbounded_channel();
    let hands = Hands::new(rig.phone(), tx);
    (rig, hands, updates)
}

fn ms(ms: u64) -> Duration {
    Duration::from_millis(ms)
}

/// The phone hears it a little later than we write it.
async fn arrive() {
    sleep(ms(1)).await;
}

fn code(result: Written) -> String {
    result.expect_err("must fail").code
}

#[tokio::test(start_paused = true)]
async fn a_gesture_waits_until_an_iphone_has_said_how_it_was_turned() {
    let phone = SimPhone::new("turned=right".parse().unwrap());
    let (tx, mut events) = unbounded_channel();
    let session = phone.control(tx);
    while events.recv().await != Some(ControlEvent::Ready) {}
    let input = session.input();
    input.set_frame(2000, 1000);
    let mut hands = Hands::new(
        Phone {
            input: input.grant_agent(),
            view: watch::Sender::new(View::new((2000, 1000))),
            android: false,
        },
        unbounded_channel().0,
    );
    assert_eq!(hands.tap(MIDDLE).await, Ok(()));
    assert!(hands.did.load(Ordering::SeqCst));
}

/// The points that are left are somewhere else in the picture then.
#[tokio::test(start_paused = true)]
async fn no_finger_lands_again_after_the_picture_was_turned() {
    let line = vec![(0.1, 0.5), (0.2, 0.5)];
    let lines = [line.clone(), line];
    for draws in [true, false] {
        let rig = Rig::new().await;
        rig.session.input().grant_agent();
        let picture = watch::Sender::new(View::new(FRAME));
        let phone = Phone {
            view: picture.clone(),
            ..rig.phone()
        };
        let (tx, mut updates) = unbounded_channel();
        let mut hands = Hands::new(phone, tx);
        let turn = async {
            while !matches!(
                updates.recv().await,
                Some(Update::Touch {
                    phase: TouchPhase::Up,
                    ..
                })
            ) {}
            picture.send_modify(|view| view.set_frame((FRAME.1, FRAME.0)));
        };
        let gesture = async {
            match draws {
                true => hands.draw(&lines).await,
                false => hands.double_tap(MIDDLE).await,
            }
        };
        let (ended, ()) = tokio::join!(gesture, turn);
        assert_eq!(code(ended), "UNKNOWN_OUTCOME", "draws: {draws}");
        arrive().await;
        let heard = rig.droid.heard();
        let landed = heard.iter().filter(|h| matches!(h, Down(..))).count();
        assert_eq!(landed, 1, "draws: {draws}, {heard:?}");
        assert!(matches!(heard.last(), Some(Up(_))), "{heard:?}");
        // The next one is for the picture as it is now.
        hands.tap(MIDDLE).await.unwrap();
    }
}

/// An iPhone does not say at once how it was turned, and meanwhile it is turned back.
#[tokio::test(start_paused = true)]
async fn a_finger_that_waits_to_land_does_not_land_in_another_picture() {
    let phone = SimPhone::new("turned=right".parse().unwrap());
    let (tx, mut events) = unbounded_channel();
    let session = phone.control(tx);
    while events.recv().await != Some(ControlEvent::Ready) {}
    session.input().set_frame(2000, 1000);
    let picture = watch::Sender::new(View::new((2000, 1000)));
    let (tx, mut updates) = unbounded_channel();
    let phone = Phone {
        input: session.input().grant_agent(),
        view: picture.clone(),
        android: false,
    };
    let mut hands = Hands::new(phone, tx);
    let (ended, ()) = tokio::join!(hands.tap(MIDDLE), async {
        sleep(ms(5)).await;
        picture.send_modify(|view| view.set_frame((1000, 2000)));
    });
    assert_eq!(code(ended), "PHONE_NOT_READY");
    assert!(updates.try_recv().is_err(), "no finger was down");
    assert!(!hands.did.load(Ordering::SeqCst));
}

#[tokio::test(start_paused = true)]
async fn only_what_may_have_reached_the_phone_counts_as_done() {
    let (rig, mut hands, _updates) = granted().await;
    assert_eq!(code(hands.tap((2.0, 0.5)).await), "INVALID_ARGUMENT");
    rig.droid.refuse_touches();
    assert_eq!(code(hands.tap(MIDDLE).await), "PHONE_NOT_READY");
    assert!(!hands.did.load(Ordering::SeqCst));
    rig.droid.unplug();
    arrive().await;
    assert_eq!(code(hands.tap(MIDDLE).await), "PHONE_NOT_READY");

    let (rig, mut hands, _updates) = granted().await;
    hands.tap(MIDDLE).await.unwrap();
    assert!(hands.did.load(Ordering::SeqCst));
    rig.droid.unplug();
    arrive().await;
    let second = code(hands.tap(MIDDLE).await);
    assert_eq!(second, "UNKNOWN_OUTCOME", "the first one was done");
}

fn moves(timeline: &[(u128, Heard)]) -> Vec<(u128, Point)> {
    let only_moves = timeline.iter().filter_map(|(at, heard)| match heard {
        Move(point) => Some((*at, *point)),
        _ => None,
    });
    only_moves.collect()
}

#[tokio::test(start_paused = true)]
async fn taps_and_presses_hold_as_long_as_they_should() {
    let (rig, mut hands, mut updates) = granted().await;
    hands.tap((0.25, 0.75)).await.unwrap();
    let mut drawn = Vec::new();
    while let Ok(Update::Touch { phase, x, y }) = updates.try_recv() {
        drawn.push((phase, x, y));
    }
    assert_eq!(
        drawn,
        [(TouchPhase::Down, 0.25, 0.75), (TouchPhase::Up, 0.25, 0.75)]
    );
    hands.double_tap(MIDDLE).await.unwrap();
    hands.long_press(MIDDLE, ms(800)).await.unwrap();
    arrive().await;
    let (down, up) = (Down(MIDDLE, 0), Up(MIDDLE));
    assert_eq!(
        rig.droid.timeline(),
        [
            (0, Down((0.25, 0.75), 0)),
            (60, Up((0.25, 0.75))),
            (60, down),
            (120, up),
            (220, down),
            (280, up),
            (280, down),
            (1080, up),
        ]
    );
}

#[tokio::test(start_paused = true)]
async fn a_long_hold_is_not_taken_for_a_lost_finger() {
    let (rig, mut hands, _updates) = granted().await;
    hands.long_press(MIDDLE, MAX_HOLD).await.unwrap();
    arrive().await;
    let timeline = rig.droid.timeline();
    assert_eq!(timeline.first(), Some(&(0, Down(MIDDLE, 0))));
    assert_eq!(timeline.last(), Some(&(10_000, Up(MIDDLE))));
    let between = &timeline[1..timeline.len() - 1];
    assert!(between.iter().all(|(_, heard)| *heard == Move(MIDDLE)));

    let too_long = hands.long_press(MIDDLE, MAX_HOLD + ms(1)).await;
    assert_eq!(code(too_long), "INVALID_ARGUMENT");
}

#[tokio::test(start_paused = true)]
async fn a_swipe_is_quick_even_and_still_moving_when_it_lifts() {
    // Half the height of this phone is one screen width.
    for (to, least, most) in [
        ((0.5, 0.0), 240, 260),
        ((0.5, 0.49), 140, 160),
        ((0.0, 0.0), 260, 290),
    ] {
        let (rig, mut hands, _updates) = granted().await;
        hands.swipe(MIDDLE, to, None).await.unwrap();
        arrive().await;
        let timeline = rig.droid.timeline();
        assert_eq!(timeline[0], (0, Down(MIDDLE, 0)));
        let (end, last) = timeline[timeline.len() - 1];
        assert_eq!(last, Up(to));
        assert!((least..=most).contains(&end), "{to:?}: {end} ms");
        let moves = moves(&timeline);
        assert_eq!(moves.last().unwrap(), &(end, to));
        for pair in moves.windows(2) {
            let step = pair[1].0 - pair[0].0;
            assert!((14..=17).contains(&step), "{to:?}: {step} ms");
        }
        let y = |i: usize| moves[i].1.1;
        let (first, final_step) = (y(0) - y(1), y(moves.len() - 2) - y(moves.len() - 1));
        assert!((first - final_step).abs() < 0.003, "{first} {final_step}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_drag_waits_moves_slowly_and_rests() {
    for hold in [ZERO, ms(700)] {
        let (rig, mut hands, _updates) = granted().await;
        hands.swipe(MIDDLE, (0.5, 0.2), Some(hold)).await.unwrap();
        arrive().await;
        let timeline = rig.droid.timeline();
        let moves = moves(&timeline);
        let hold = hold.as_millis();
        assert_eq!(moves[0].0, hold + STEP.as_millis());
        // 0.6 widths at 1.5 per second.
        let (stopped, at) = moves[moves.len() - 1];
        assert!((hold + 390..=hold + 410).contains(&stopped), "{stopped}");
        assert_eq!(at, (0.5, 0.2));
        assert_eq!(timeline.last(), Some(&(stopped + 150, Up((0.5, 0.2)))));
        let step = |i: usize| moves[i].1.1 - moves[i + 1].1.1;
        let middle = moves.len() / 2;
        assert!(step(0) < step(middle) && step(moves.len() - 2) < step(middle));
    }
}

#[tokio::test(start_paused = true)]
async fn a_drawing_follows_its_lines_at_one_speed() {
    let (rig, mut hands, _updates) = granted().await;
    // A square of half a width, and a dot.
    let lines = strokes(
        "M0 0 H1 V1 H0 Z M2 2 Z",
        [0.0, 0.0, 2.0, 2.0],
        Area(0.0, 0.0, 1.0, 0.5),
    );
    hands.draw(&lines.unwrap()).await.unwrap();
    arrive().await;
    let timeline = rig.droid.timeline();
    let (up, _) = timeline.iter().find(|(_, h)| *h == Up((0.0, 0.0))).unwrap();
    assert!(
        (1400..=1500).contains(up),
        "2 widths at 1.5 per second, and 4 corners: {up}"
    );
    let first: Vec<_> = timeline
        .iter()
        .copied()
        .take_while(|(at, _)| at < up)
        .collect();
    let moves = moves(&first);
    let corners = [(0.5, 0.0), (0.5, 0.25), (0.0, 0.25)];
    for corner in corners {
        assert!(moves.iter().any(|(_, at)| *at == corner), "{corner:?}");
    }
    for pair in moves.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        // Android draws past a point that comes within 20 ms of the one before it. An app that
        // looks once per frame misses one that the next follows within 17 ms.
        let took = if corners.contains(&a.1) || corners.contains(&b.1) {
            31..=33
        } else {
            15..=17
        };
        assert!(took.contains(&(b.0 - a.0)), "{a:?} {b:?}");
        assert!(
            distance(a.1, b.1, (1.0, 2.0)) <= DRAW_STEP * 1.001,
            "{a:?} {b:?}"
        );
    }
    let (end, at) = ((1.0, 0.5), up + APART.as_millis());
    let dot = [(at, Down(end, 0)), (at + TAP.as_millis(), Up(end))];
    assert_eq!(timeline[timeline.len() - 2..], dot);
}

/// Sent in a rush to make up for the time, they would reach the app in one frame, and a corner
/// among them would be gone.
#[tokio::test(start_paused = true)]
async fn points_after_a_late_one_are_late_too() {
    let (rig, mut hands, _updates) = granted().await;
    let line = [vec![(0.1, 0.1), (0.5, 0.1), (0.5, 0.3)]];
    let hiccup = tokio::spawn(async {
        sleep(ms(100)).await;
        tokio::time::advance(ms(70)).await;
    });
    hands.draw(&line).await.unwrap();
    hiccup.await.unwrap();
    arrive().await;
    let moves = moves(&rig.droid.timeline());
    let gaps: Vec<_> = moves.windows(2).map(|m| m[1].0 - m[0].0).collect();
    assert!(gaps.iter().any(|&gap| gap > 60), "{gaps:?}");
    assert!(gaps.iter().all(|&gap| gap >= 8), "{gaps:?}");
    assert!(moves.iter().any(|(_, at)| *at == (0.5, 0.1)));
}

/// Points closer together than the finger can say them.
#[tokio::test(start_paused = true)]
async fn a_jagged_drawing_does_not_flood_the_phone() {
    let zigzag = |points: usize| {
        let pairs = (1..points).map(|i| format!(" {} {}", i % 100, i % 7));
        format!("M0 0 L{}", pairs.collect::<String>())
    };
    // A curve as a program writes it down, in whole numbers.
    let round = |i: usize| {
        let angle = i as f64 / 378.0 * std::f64::consts::TAU;
        let whole = |n: f64| (50.0 + 50.0 * n).round();
        format!(" {} {}", whole(angle.cos()), whole(angle.sin()))
    };
    let circle = format!("M100 50 L{}", (1..=378).map(round).collect::<String>());
    let small = Area(0.3, 0.3, 0.32, 0.32);
    for (path, frame, least) in [
        (circle, Area(0.3, 0.3, 0.7, 0.5), 800),
        (zigzag(3_000), small, 2_000),
        // On one place, and all beyond the same corner.
        (format!("M0 0 L50 50{}", " 50 50".repeat(9_000)), small, 5),
        (
            format!("M0 0 L500 500{}", " 900 700".repeat(9_000)),
            small,
            5,
        ),
    ] {
        let (rig, mut hands, _updates) = granted().await;
        let lines = strokes(&path, [0.0, 0.0, 100.0, 100.0], frame).unwrap();
        hands.draw(&lines).await.unwrap();
        arrive().await;
        let timeline = rig.droid.timeline();
        let (end, last) = timeline[timeline.len() - 1];
        assert!(end >= least, "{end} ms");
        assert!(matches!(last, Up(_)));
        let moves = moves(&timeline);
        for pair in moves.windows(2) {
            let step = pair[1].0 - pair[0].0;
            assert!((15..=33).contains(&step), "{step} ms");
        }
    }
}

#[test]
fn a_curve_keeps_its_shape_and_its_time() {
    let circle = "M50 0 C77.6 0 100 22.4 100 50 C100 77.6 77.6 100 50 100 \
                  C22.4 100 0 77.6 0 50 C0 22.4 22.4 0 50 0";
    let lines = strokes(circle, [0.0, 0.0, 100.0, 100.0], Area(0.0, 0.0, 1.0, 0.5)).unwrap();
    let stamps = pace(&lines[0], (1.0, 2.0));
    let time = stamps.last().unwrap().0.as_secs_f64();
    let round = std::f64::consts::PI / DRAW_SPEED;
    assert!((round..round * 1.2).contains(&time), "{time} for {round}");
    for (_, (x, y)) in &stamps {
        let radius = f64::hypot(x - 0.5, (y - 0.25) * 2.0);
        assert!((radius - 0.5).abs() < 0.002, "{radius}");
    }
}

/// The knob of a door, an eye, a loop of a signature: a few pixels wide.
#[test]
fn a_small_circle_is_no_triangle() {
    let circle = "M50 0 C77.6 0 100 22.4 100 50 C100 77.6 77.6 100 50 100 \
                  C22.4 100 0 77.6 0 50 C0 22.4 22.4 0 50 0";
    let frame = Area(0.5, 0.5, 0.53, 0.515);
    let lines = strokes(circle, [0.0, 0.0, 100.0, 100.0], frame).unwrap();
    let stamps = pace(&lines[0], (1.0, 2.0));
    assert!((8..=24).contains(&stamps.len()), "{}", stamps.len());
    for pair in stamps.windows(2) {
        let (x, y) = between(pair[0].1, pair[1].1, 0.5);
        let radius = f64::hypot(x - 0.515, (y - 0.5075) * 2.0);
        assert!((0.0128..=0.0152).contains(&radius), "{radius}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_drawing_over_the_limit_is_not_begun() {
    let (rig, mut hands, _updates) = granted().await;
    let across = |times: usize| vec![[(0.0, 0.5), (1.0, 0.5)].repeat(times)];
    let refused = hands.draw(&across(35)).await.unwrap_err();
    assert_eq!(refused.code, "INVALID_ARGUMENT");
    assert!(refused.message.contains("Split it"), "{}", refused.message);
    arrive().await;
    assert_eq!(rig.droid.heard(), []);
    let began = Instant::now();
    hands.draw(&across(32)).await.unwrap();
    assert!((ms(42_000)..MAX_DRAWING).contains(&began.elapsed()));
}

#[tokio::test(start_paused = true)]
async fn points_outside_the_screen_never_reach_it() {
    let (rig, mut hands, _updates) = granted().await;
    for at in [(1.01, 0.5), (0.5, -0.01), (f64::NAN, 0.5)] {
        assert_eq!(code(hands.tap(at).await), "INVALID_ARGUMENT");
        assert_eq!(code(hands.double_tap(at).await), "INVALID_ARGUMENT");
        assert_eq!(code(hands.long_press(at, ms(1)).await), "INVALID_ARGUMENT");
        assert_eq!(
            code(hands.swipe(MIDDLE, at, None).await),
            "INVALID_ARGUMENT"
        );
        let line = vec![vec![MIDDLE, at]];
        assert_eq!(code(hands.draw(&line).await), "INVALID_ARGUMENT");
    }
    arrive().await;
    assert_eq!(rig.droid.heard(), []);
}

#[tokio::test(start_paused = true)]
async fn only_an_android_phone_goes_back() {
    let (rig, mut hands, _updates) = granted().await;
    hands.press(Button::Back).await.unwrap();
    hands.press(Button::Home).await.unwrap();
    hands.phone.android = false;
    assert_eq!(code(hands.press(Button::Back).await), "UNSUPPORTED");
    arrive().await;
    assert_eq!(rig.droid.heard(), [Key(4), Key(3)]);
}

/// Each case ends a swipe about half way.
#[tokio::test(start_paused = true)]
async fn whatever_ends_a_gesture_lifts_the_finger_and_says_why() {
    type End = fn(&Rig);
    let cases: [(End, &str); 4] = [
        (
            |rig| rig.session.input().touch(TouchPhase::Down, 0.1, 0.1),
            "HUMAN_TAKEOVER",
        ),
        (|rig| rig.session.input().revoke_agent(), "HUMAN_TAKEOVER"),
        (
            |rig| rig.session.input().set_frame(FRAME.1, FRAME.0),
            "UNKNOWN_OUTCOME",
        ),
        (|rig| rig.droid.unplug(), "UNKNOWN_OUTCOME"),
    ];
    for (i, (end, expected)) in cases.into_iter().enumerate() {
        let (rig, mut hands, mut updates) = granted().await;
        let swipe = hands.swipe(MIDDLE, (0.5, 0.1), None);
        let (ended, ()) = tokio::join!(swipe, async {
            sleep(ms(90)).await;
            end(&rig);
        });
        assert_eq!(code(ended), expected, "case {i}");
        assert!(hands.finger.is_none());
        arrive().await;
        let mut last = None;
        while let Ok(Update::Touch { phase, .. }) = updates.try_recv() {
            last = Some(phase);
        }
        assert_eq!(last, Some(TouchPhase::Cancel), "case {i}");
        let heard = rig.droid.heard();
        let last_move = heard.iter().rposition(|h| matches!(h, Move(_))).unwrap();
        let after = &heard[last_move + 1..];
        match i {
            0 => assert_eq!(after, [Cancel, Down((0.1, 0.1), 0)]),
            3 => assert_eq!(after, []),
            _ => assert_eq!(after, [Cancel]),
        }
    }
}

#[tokio::test(start_paused = true)]
async fn a_touch_that_was_not_taken_may_be_tried_again() {
    let (rig, mut hands, mut updates) = granted().await;
    rig.droid.refuse_touches();
    let refused = hands.tap(MIDDLE).await.unwrap_err();
    assert_eq!(refused.code, "PHONE_NOT_READY");
    assert!(
        refused.message.contains("not touched"),
        "{}",
        refused.message
    );
    assert!(updates.try_recv().is_err(), "there is no finger to draw");

    rig.session.close().await;
    assert_eq!(code(hands.tap(MIDDLE).await), "PHONE_NOT_READY");
}

#[tokio::test(start_paused = true)]
async fn a_gesture_dropped_half_way_leaves_a_finger_to_lift() {
    let (rig, mut hands, _updates) = granted().await;
    // Also while the phone has not answered yet.
    for patience in [ms(0), ms(100)] {
        let dropped = timeout(patience, hands.long_press(MIDDLE, ms(800))).await;
        assert!(dropped.is_err());
        hands.lift().await;
        hands.lift().await;
        arrive().await;
    }
    let down = Down(MIDDLE, 0);
    assert_eq!(rig.droid.heard(), [down, Cancel, down, Cancel]);
}
