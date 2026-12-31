use tokio::io::{AsyncReadExt, DuplexStream};
use tokio::net::TcpListener;
use tokio::sync::mpsc::UnboundedReceiver;

use super::*;
use crate::packet::CONNECT;
use crate::session::{ControlEvent, ControlSession, InputHandle};
use crate::types::InputError;
use crate::types::TouchPhase::*;

/// The program on the phone, played by the test.
struct Rig {
    phone: DuplexStream,
    link: AndroidLink,
    session: ControlSession,
    input: InputHandle,
    events: UnboundedReceiver<ControlEvent>,
}

impl Rig {
    async fn new() -> Self {
        let (phone, near) = tokio::io::duplex(1 << 20);
        let link = AndroidLink::over(near);
        let (tx, mut events) = mpsc::unbounded_channel();
        let session = ControlSession::android(link.clone(), tx);
        assert_eq!(events.recv().await, Some(ControlEvent::Connecting));
        assert_eq!(events.recv().await, Some(ControlEvent::Ready));
        let input = session.input();
        input.set_frame(720, 1600);
        input.set_turn(7);
        input.set_agent_turn(8);
        Self {
            phone,
            link,
            session,
            input,
            events,
        }
    }

    /// The next message, pings aside.
    async fn heard(&mut self) -> Packet {
        loop {
            let packet = Packet::read(&mut self.phone).await.expect("connected");
            if packet.kind != CONNECT {
                return packet;
            }
        }
    }

    async fn heard_text(&mut self) -> (u8, String) {
        let packet = self.heard().await;
        assert_eq!(packet.kind, DEVICE);
        (
            packet.event,
            String::from_utf8(packet.body.to_vec()).unwrap(),
        )
    }

    async fn say(&mut self, kind: u8, event: u8, seq: u32, body: &[u8]) {
        let packet = Packet::new(kind, event, seq, body.to_vec());
        self.phone.write_all(&packet.encode()).await.unwrap();
    }

    async fn answer(&mut self, request: &Packet, done: bool) {
        self.say(DEVICE, request.event, request.seq, &[done as u8])
            .await;
    }

    async fn silent(&mut self) {
        let heard = timeout(Duration::from_secs(2), self.heard()).await;
        assert!(heard.is_err(), "{heard:?}");
    }
}

fn place(event: u8, text: &str) -> (u8, String) {
    (event, text.into())
}

#[tokio::test(start_paused = true)]
async fn a_human_finger_does_not_wait_for_the_phone() {
    let mut rig = Rig::new().await;
    rig.input.touch(Down, 0.0, 1.0);
    rig.input.touch(Up, 0.5, 0.25);
    let down = place(device::TOUCH_DOWN, "0.00000_1.00000_0_7");
    assert_eq!(rig.heard_text().await, down);
    let up = place(device::TOUCH_UP, "0.50001_0.25000_0");
    assert_eq!(rig.heard_text().await, up);
}

#[tokio::test(start_paused = true)]
async fn a_landscape_picture_needs_no_direction() {
    let mut rig = Rig::new().await;
    rig.input.set_frame(1600, 720);
    rig.input.set_turn(9);
    rig.input.touch(Down, 1.0, 0.0);
    rig.input.touch(Move, 0.0, 1.0);
    let down = place(device::TOUCH_DOWN, "1.00000_0.00000_0_9");
    assert_eq!(rig.heard_text().await, down);
    let moved = place(device::TOUCH_MOVE, "0.00000_1.00000_0");
    assert_eq!(rig.heard_text().await, moved);
    // Nothing asks which way the phone is turned, however long the finger stays.
    rig.silent().await;
}

#[tokio::test(start_paused = true)]
async fn a_picture_of_another_turn_cancels_the_finger() {
    let mut rig = Rig::new().await;
    rig.input.touch(Down, 0.0, 0.0);
    assert_eq!(rig.heard_text().await.0, device::TOUCH_DOWN);
    // The same size, so only the turn tells.
    rig.input.set_turn(7);
    rig.input.set_turn(8);
    assert_eq!(rig.heard_text().await, place(device::TOUCH_CANCEL, ""));
    rig.input.touch(Move, 0.5, 0.5);
    rig.silent().await;
}

#[tokio::test(start_paused = true)]
async fn the_agent_learns_that_its_touch_was_refused() {
    let mut rig = Rig::new().await;
    rig.input.grant_agent();
    for pressed in [false, true] {
        let input = rig.input.clone();
        let touch = tokio::spawn(async move { input.agent_touch(Down, 0.0, 0.0).await });
        let asked = rig.heard().await;
        assert_eq!(&asked.body[..], b"0.00000_0.00000_0_8", "its own turn");
        assert!(!touch.is_finished(), "waits for the phone");
        rig.answer(&asked, pressed).await;
        let expected = match pressed {
            true => Ok(()),
            false => Err(InputError::Refused("the screen has turned")),
        };
        assert_eq!(touch.await.unwrap(), expected);
    }
    assert_eq!(rig.input.agent_touch(Cancel, 0.0, 0.0).await, Ok(()));
    assert_eq!(rig.heard_text().await, place(device::TOUCH_CANCEL, ""));
}

#[tokio::test(start_paused = true)]
async fn an_answer_that_never_comes_ends_the_session() {
    let mut rig = Rig::new().await;
    rig.input.grant_agent();
    let touch = rig.input.agent_touch(Down, 0.0, 0.0).await;
    assert_eq!(touch, Err(InputError::Timeout));
    assert_eq!(rig.events.recv().await, Some(ControlEvent::Closed));
    assert_eq!(rig.heard_text().await.0, device::TOUCH_DOWN);
    assert_eq!(rig.heard_text().await, place(device::TOUCH_CANCEL, ""));
}

#[tokio::test(start_paused = true)]
async fn every_button_is_pressed_once() {
    let mut rig = Rig::new().await;
    rig.input.grant_agent();
    for (button, code) in [
        (Button::Back, "4"),
        (Button::Home, "3"),
        (Button::AppSwitcher, "187"),
        (Button::Lock, "223"),
        (Button::VolumeUp, "24"),
        (Button::VolumeDown, "25"),
    ] {
        assert_eq!(rig.input.agent_button(button).await, Ok(()));
        assert_eq!(rig.heard_text().await, place(device::KEYCODE, code));
    }
    let siri = rig.input.agent_button(Button::Siri).await;
    assert_eq!(
        siri,
        Err(InputError::Refused("the phone has no such button"))
    );
    rig.silent().await;
}

#[tokio::test(start_paused = true)]
async fn nine_keys_are_known_and_the_others_refused() {
    let mut rig = Rig::new().await;
    rig.input.grant_agent();
    for (usage, code) in [
        (0x28, "66"),
        (0x29, "4"),
        (0x2A, "67"),
        (0x2B, "61"),
        (0x2C, "62"),
        (0x4F, "22"),
        (0x50, "21"),
        (0x51, "20"),
        (0x52, "19"),
    ] {
        assert_eq!(rig.input.agent_key(usage).await, Ok(()));
        assert_eq!(rig.heard_text().await, place(device::KEYCODE, code));
    }
    let letter = rig.input.agent_key(0x04).await;
    assert_eq!(
        letter,
        Err(InputError::Refused("the phone has no such key"))
    );
    let nothing = rig.input.agent_key(0).await;
    assert_eq!(nothing, Err(InputError::Refused("not a keyboard key")));
    rig.silent().await;
}

#[tokio::test(start_paused = true)]
async fn a_refused_paste_is_told_to_whoever_asked() {
    let mut rig = Rig::new().await;
    rig.input.text("你好 👋\n".into());
    let asked = rig.heard().await;
    assert_eq!(asked.event, device::PASTE_TEXT);
    assert_eq!(&asked.body[..], "你好 👋\n".as_bytes());
    rig.answer(&asked, true).await;
    rig.input.text("again".into());
    let asked = rig.heard().await;
    rig.answer(&asked, false).await;
    assert_eq!(rig.events.recv().await, Some(ControlEvent::PasteRefused));

    rig.input.grant_agent();
    let input = rig.input.clone();
    let paste = tokio::spawn(async move { input.agent_text("search".into()).await });
    let asked = rig.heard().await;
    rig.answer(&asked, false).await;
    let refused = Err(InputError::Refused("the phone refused the text"));
    assert_eq!(paste.await.unwrap(), refused);
    rig.input.touch(Down, 0.0, 0.0);
    assert_eq!(rig.heard_text().await.0, device::TOUCH_DOWN, "goes on");
}

#[tokio::test(start_paused = true)]
async fn closing_cancels_the_finger_and_ends_the_program_with_the_last_link() {
    let mut rig = Rig::new().await;
    rig.input.touch(Down, 0.0, 0.0);
    assert_eq!(rig.heard_text().await.0, device::TOUCH_DOWN);
    rig.session.close().await;
    let mut phone = rig.phone;
    let cancelled = loop {
        let packet = Packet::read(&mut phone).await.unwrap();
        if packet.kind == DEVICE {
            break packet;
        }
    };
    assert_eq!(cancelled.event, device::TOUCH_CANCEL);
    drop(rig.link);
    let mut rest = Vec::new();
    let ended = timeout(Duration::from_secs(1), phone.read_to_end(&mut rest)).await;
    assert!(ended.is_ok(), "the connection is closed");
}

#[tokio::test(start_paused = true)]
async fn a_dead_program_closes_the_session() {
    let mut rig = Rig::new().await;
    assert!(!rig.link.left_a_finger());
    rig.input.touch(Down, 0.0, 0.0);
    assert_eq!(rig.heard_text().await.0, device::TOUCH_DOWN);
    drop(rig.phone);
    rig.link.lost().await;
    assert!(rig.link.left_a_finger());
    assert_eq!(rig.events.recv().await, Some(ControlEvent::Closed));
}

#[tokio::test(start_paused = true)]
async fn a_lift_counts_once_it_had_time_to_arrive() {
    let mut rig = Rig::new().await;
    rig.input.touch(Down, 0.0, 0.0);
    rig.input.touch(Up, 0.0, 0.0);
    assert_eq!(rig.heard_text().await.0, device::TOUCH_DOWN);
    assert_eq!(rig.heard_text().await.0, device::TOUCH_UP);
    sleep(Duration::from_millis(100)).await;
    assert!(rig.link.left_a_finger());
    sleep(ARRIVAL).await;
    assert!(!rig.link.left_a_finger());
}

#[tokio::test(start_paused = true)]
async fn the_phone_hears_from_us_four_times_a_second() {
    let mut rig = Rig::new().await;
    let start = Instant::now();
    let mut pings = 0;
    while start.elapsed() < Duration::from_secs(2) {
        let packet = Packet::read(&mut rig.phone).await.unwrap();
        pings += u32::from(packet.kind == CONNECT);
    }
    assert!((8..=10).contains(&pings), "{pings}");
}

const FORMAT: [u8; 32] = {
    let mut body = [0; 32];
    body[5] = 3;
    (body[9], body[10]) = (0xE0, 1);
    (body[11], body[12]) = (0x20, 4);
    body
};

fn frame(key: bool) -> Vec<u8> {
    [&[key as u8][..], &[0; 8], b"data"].concat()
}

#[tokio::test(start_paused = true)]
async fn the_two_pictures_do_not_disturb_each_other() {
    let mut rig = Rig::new().await;
    let mut window = rig.link.window();
    let packet = rig.heard().await;
    assert_eq!((packet.kind, packet.event), (SCREEN, screen::KEY_FRAME));
    let mut agent = rig.link.start_agent();
    let packet = rig.heard().await;
    assert_eq!((packet.kind, packet.event), (AGENT_SCREEN, screen::START));

    for kind in [SCREEN, AGENT_SCREEN] {
        rig.say(kind, screen::FORMAT, 0, &FORMAT).await;
        rig.say(kind, screen::FRAME, 0, &frame(true)).await;
    }
    for pictures in [&mut window, &mut agent] {
        let picture = pictures.recv().await.unwrap();
        let format = picture.format;
        assert_eq!((format.width, format.height, format.turn), (480, 1056, 3));
        assert!(picture.key);
    }

    // Skydive falls behind. The window, and the answers to touches, still arrive.
    for _ in 0..50 {
        rig.say(AGENT_SCREEN, screen::FRAME, 0, &frame(false)).await;
    }
    let packet = rig.heard().await;
    let asked = (packet.kind, packet.event);
    assert_eq!(asked, (AGENT_SCREEN, screen::KEY_FRAME), "asked once");
    rig.say(SCREEN, screen::FRAME, 0, &frame(false)).await;
    assert!(window.recv().await.is_some());

    // The phone cannot encode the second picture. Only that one ends.
    rig.say(AGENT_SCREEN, screen::ERROR, 0, b"no encoder").await;
    while agent.recv().await.is_some() {}
    rig.say(SCREEN, screen::FRAME, 0, &frame(false)).await;
    assert!(window.recv().await.is_some());
    rig.link.stop_agent();
    let packet = rig.heard().await;
    assert_eq!((packet.kind, packet.event), (AGENT_SCREEN, screen::STOP));

    drop(rig.phone);
    assert_eq!(window.recv().await, None);
}

#[tokio::test(start_paused = true)]
async fn touches_and_pictures_do_not_wait_for_a_reading() {
    let mut rig = Rig::new().await;
    let mut window = rig.link.window();
    assert_eq!(rig.heard().await.kind, SCREEN);
    let link = rig.link.clone();
    let reading = tokio::spawn(async move { link.ask(TREE, 1, "{}".into()).await });
    let question = rig.heard().await;
    assert_eq!(question.kind, TREE);

    rig.input.touch(Down, 0.0, 0.0);
    assert_eq!(rig.heard_text().await.0, device::TOUCH_DOWN);
    rig.input.touch(Up, 0.0, 0.0);
    assert_eq!(rig.heard_text().await.0, device::TOUCH_UP);
    rig.input.grant_agent();
    let input = rig.input.clone();
    let touch = tokio::spawn(async move { input.agent_touch(Down, 0.0, 0.0).await });
    let asked = rig.heard().await;
    rig.answer(&asked, true).await;
    assert_eq!(touch.await.unwrap(), Ok(()), "its own answer");
    rig.say(SCREEN, screen::FORMAT, 0, &FORMAT).await;
    rig.say(SCREEN, screen::FRAME, 0, &frame(true)).await;
    assert!(window.recv().await.is_some());

    assert!(!reading.is_finished());
    rig.say(TREE, question.event, question.seq, b"{}").await;
    assert_eq!(&reading.await.unwrap().unwrap().body[..], b"{}");
}

/// A server on this machine. Each connection first picks the phone, then asks for one service.
async fn fake_adb(answer: fn(&str) -> Result<String, &'static str>) -> (u16, Services) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let (tx, rx) = mpsc::unbounded_channel();
    tokio::spawn(async move {
        loop {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut picked = String::new();
            for step in 0..2 {
                let service = service(&mut stream).await;
                if step == 1 {
                    tx.send(service.clone()).unwrap();
                }
                match answer(&service) {
                    Ok(body) => {
                        let text = format!("OKAY{body}");
                        stream.write_all(text.as_bytes()).await.unwrap();
                        picked = service;
                    }
                    Err(why) => {
                        let text = format!("FAIL{:04x}{why}", why.len());
                        stream.write_all(text.as_bytes()).await.unwrap();
                        break;
                    }
                }
            }
            if picked == "sync:" {
                let mut file = Vec::new();
                // The time follows, in four bytes.
                while !file
                    .windows(4)
                    .rev()
                    .nth(4)
                    .is_some_and(|end| end == b"DONE")
                {
                    stream.read_buf(&mut file).await.unwrap();
                }
                stream.write_all(b"OKAY").await.unwrap();
            }
        }
    });
    (port, rx)
}

type Services = UnboundedReceiver<String>;

async fn service(stream: &mut TcpStream) -> String {
    let mut length = [0; 4];
    stream.read_exact(&mut length).await.unwrap();
    let length = usize::from_str_radix(std::str::from_utf8(&length).unwrap(), 16).unwrap();
    let mut body = vec![0; length];
    stream.read_exact(&mut body).await.unwrap();
    String::from_utf8(body).unwrap()
}

async fn started(answer: fn(&str) -> Result<String, &'static str>, stale: bool) -> Vec<String> {
    let (port, mut services) = fake_adb(answer).await;
    let adb = Adb {
        server: ("127.0.0.1", port),
        serial: "DEMO-1",
    };
    start(&adb, stale, false).await.unwrap();
    std::iter::from_fn(|| services.try_recv().ok()).collect()
}

/// Also when a file of the right size is there. An agent may have put it there.
#[tokio::test]
async fn every_start_runs_a_copy_of_its_own() {
    let here = |service: &str| match service.strip_prefix("exec:") {
        Some(_) => Ok(PROGRAM.len().to_string()),
        None => Ok(String::new()),
    };
    let mut copies = Vec::new();
    for _ in 0..2 {
        let services = started(here, false).await;
        assert_eq!(services[0], "sync:");
        let run = &services[1];
        let (_, copy) = run.split_once("CLASSPATH=").unwrap();
        let (copy, command) = copy.split_once(' ').unwrap();
        assert!(copy.starts_with("/data/local/tmp/agent-mobile-"), "{copy}");
        assert!(command.starts_with("app_process / agentmobile.Agent agent-mobile-"));
        let folder = copy.strip_suffix("/agent-mobile.jar").unwrap();
        assert!(
            run.contains(&format!("; rm -rf {folder};")),
            "and leaves nothing"
        );
        // Without this about half of the starts are killed on a real phone.
        assert!(run.contains("trap '' HUP; setsid sh -c '"));
        assert!(!run.contains("stale"));
        let socket = services[2].strip_prefix("localabstract:").unwrap();
        assert!(run.contains(socket));
        assert!(!run.contains("DEMO-1"));
        copies.push(copy.to_owned());
    }
    assert_ne!(copies[0], copies[1], "nobody can know the name before");
}

#[tokio::test]
async fn a_dead_finger_is_cancelled_by_the_next_program() {
    let services = started(|_| Ok(String::new()), true).await;
    assert!(services.iter().any(|service| service.contains(" stale; ")));
}

#[test]
fn failures_say_what_to_do_and_never_name_the_phone() {
    use std::io::{Error, ErrorKind};
    for (text, reason, transient) in [
        ("device 'X' not found", Unavailable::DeviceGone, true),
        ("device offline", Unavailable::DeviceGone, true),
        ("device unauthorized.", Unavailable::Untrusted, false),
        ("closed", Unavailable::Error, true),
    ] {
        let failure = failure(&Error::other(text));
        assert_eq!((failure.reason, failure.transient), (reason, transient));
    }
    let nobody = failure(&Error::from(ErrorKind::ConnectionRefused));
    assert!(!nobody.transient, "the server is not started from here");
}

#[tokio::test]
async fn the_servers_words_lose_the_serial() {
    let (port, _services) = fake_adb(|_| Err("device 'DEMO-1' not found")).await;
    let adb = Adb {
        server: ("127.0.0.1", port),
        serial: "DEMO-1",
    };
    let error = adb.exec("true").await.unwrap_err();
    assert_eq!(error.to_string(), "device 'X' not found");
}

#[tokio::test]
async fn a_phone_that_is_gone_is_not_waited_for() {
    let (port, _services) = fake_adb(|service| match service {
        _ if service.starts_with("localabstract:") => Err("device offline"),
        _ => Ok(String::new()),
    })
    .await;
    let adb = Adb {
        server: ("127.0.0.1", port),
        serial: "DEMO-1",
    };
    let started = tokio::time::timeout(Duration::from_secs(2), start(&adb, false, false)).await;
    let error = started.expect("at once").unwrap_err();
    assert_eq!(failure(&error).reason, Unavailable::DeviceGone);
}

#[tokio::test(start_paused = true)]
async fn a_connection_that_takes_nothing_ends_too() {
    let (_phone, near) = tokio::io::duplex(8);
    let link = AndroidLink::over(near);
    let lost = link.lost();
    drop(link);
    let limit = STUCK + LINGER * 2;
    assert!(tokio::time::timeout(limit, lost).await.is_ok());
}

#[tokio::test(start_paused = true)]
async fn virtual_actions_cannot_use_the_keyboard_or_fall_through_to_the_phone() {
    let mut rig = Rig::new().await;
    rig.input.set_turn(0x600001);
    rig.input.set_agent_turn(0x600001);
    rig.input.grant_agent();
    assert!(rig.input.agent_button(Button::Home).await.is_err());
    assert!(rig.input.agent_text("draft".into()).await.is_err());
    rig.input.text("no paste".into());
    rig.silent().await;
    rig.input.set_turn(0x040002);
    rig.input.text("plain:text".into());
    let packet = rig.heard().await;
    assert_eq!(packet.event, device::BOUND_PASTE);
    assert_eq!(&packet.body[..], b"262146:plain:text");
    rig.answer(&packet, true).await;
}

#[tokio::test(start_paused = true)]
async fn draft_requires_the_same_visible_agent_turn_and_never_falls_back_to_paste() {
    let mut rig = Rig::new().await;
    let turn = 0xd00007;
    rig.input.set_turn(turn);
    rig.input.set_agent_turn(turn - 1);
    rig.input.grant_agent();
    assert!(rig.input.agent_text("wrong turn".into()).await.is_err());
    rig.input.set_agent_turn(turn);
    assert!(rig.input.agent_key(0x28).await.is_err());
    assert!(rig.input.agent_text("no\nsubmit".into()).await.is_err());
    assert!(rig.input.agent_text("🪴".repeat(129)).await.is_err());
    rig.input.text("manual paste".into());
    rig.silent().await;
    assert!(rig.input.agent_text("revoked".into()).await.is_err());
    let grant = rig.input.grant_agent();
    for accepted in [false, true] {
        let input = grant.clone();
        let draft = tokio::spawn(async move { input.agent_text("你好:草稿".into()).await });
        let packet = timeout(Duration::from_secs(1), rig.heard()).await.unwrap();
        assert_eq!(packet.event, device::DRAFT);
        assert_eq!(&packet.body[..], format!("{turn}:你好:草稿").as_bytes());
        tokio::time::advance(Duration::from_secs(12)).await;
        rig.answer(&packet, accepted).await;
        assert_eq!(draft.await.unwrap().is_ok(), accepted);
        rig.silent().await;
    }
}

#[tokio::test(start_paused = true)]
async fn virtual_mcp_has_a_bound_finger_and_never_uses_paste() {
    let mut rig = Rig::new().await;
    assert!(!rig.link.virtual_action(1, "home").await.unwrap());
    assert!(
        !rig.link
            .virtual_action(0x600001, "write:draft")
            .await
            .unwrap()
    );
    rig.input.set_turn(0xd00001);
    rig.input.set_virtual_agent_turn(0xd00001);
    let input = rig.input.grant_agent();
    let touch = tokio::spawn(async move { input.agent_touch(Down, 0.0, 0.0).await });
    let packet = rig.heard().await;
    assert_eq!(packet.event, device::VIRTUAL_DOWN);
    assert_eq!(&packet.body[..], b"0.00000_0.00000_0_13631489");
    rig.answer(&packet, false).await;
    assert!(touch.await.unwrap().is_err());
    let link = rig.link.clone();
    let draft = tokio::spawn(async move { link.virtual_action(0xd00001, "write:draft").await });
    let packet = rig.heard().await;
    assert_eq!(packet.event, device::VIRTUAL_ACTION);
    assert_eq!(&packet.body[..], b"13631489:write:draft");
    rig.answer(&packet, true).await;
    assert_eq!(draft.await.unwrap(), Ok(true));
    rig.link.cancel_virtual_edit();
    assert_eq!(rig.heard().await.event, device::VIRTUAL_REVOKE);
}

#[tokio::test(start_paused = true)]
async fn waiting_is_not_a_touch_or_an_ack_and_never_replays_the_down() {
    for mcp in [false, true] {
        let mut rig = Rig::new().await;
        rig.input.set_turn(0xd00001);
        if mcp {
            rig.input.set_virtual_agent_turn(0xd00001);
        } else {
            rig.input.set_agent_turn(0xd00001);
        }
        let input = rig.input.grant_agent();
        let press = tokio::spawn(async move { input.agent_touch(Down, 0.35, 0.95).await });
        let packet = rig.heard().await;
        assert_eq!(
            packet.event,
            if mcp {
                device::VIRTUAL_DOWN
            } else {
                device::TOUCH_DOWN
            }
        );
        rig.say(DEVICE, device::VIRTUAL_WAIT, 0, b"13631489").await;
        assert_eq!(
            rig.events.recv().await,
            Some(ControlEvent::VirtualWait(0xd00001))
        );
        tokio::time::advance(Duration::from_secs(12)).await;
        assert!(!press.is_finished());
        rig.answer(&packet, true).await;
        press.await.unwrap().unwrap();
        rig.input.agent_touch(Up, 0.35, 0.95).await.unwrap();
        assert_eq!(rig.heard().await.event, device::TOUCH_UP);
        rig.silent().await;
    }
}

#[tokio::test(start_paused = true)]
async fn revoke_or_turn_change_aborts_virtual_input_before_a_late_answer() {
    for typing in [false, true] {
        let mut rig = Rig::new().await;
        rig.input.set_turn(0xd00001);
        rig.input.set_agent_turn(0xd00001);
        let input = rig.input.grant_agent();
        let pending = tokio::spawn(async move {
            if typing {
                input.agent_text("draft".into()).await
            } else {
                input.agent_touch(Down, 0.9, 0.95).await
            }
        });
        let packet = rig.heard().await;
        tokio::time::advance(Duration::from_secs(7)).await;
        if typing {
            rig.input.set_turn(0x600002);
        } else {
            rig.input.revoke_agent();
        }
        assert_eq!(pending.await.unwrap(), Err(InputError::Revoked));
        assert_eq!(rig.heard().await.event, device::VIRTUAL_REVOKE);
        if !typing {
            assert_eq!(rig.heard().await.event, device::TOUCH_CANCEL);
        }
        rig.answer(&packet, true).await;
        rig.silent().await;
    }
}

#[tokio::test(start_paused = true)]
async fn dropping_a_direct_virtual_write_cancels_it_on_the_phone() {
    let mut rig = Rig::new().await;
    let link = rig.link.clone();
    let write = tokio::spawn(async move { link.virtual_action(0xd00001, "write:hello").await });
    let request = rig.heard().await;
    assert_eq!(request.event, device::VIRTUAL_ACTION);
    write.abort();
    assert!(write.await.unwrap_err().is_cancelled());
    assert_eq!(rig.heard().await.event, device::VIRTUAL_REVOKE);
    rig.answer(&request, true).await;
    rig.silent().await;
}
