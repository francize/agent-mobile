//! Both sides of the wire test against docs/protocol-samples.jsonl.

use mirror_input::{
    Button, DeviceSummary, KeyboardAction, KeyboardState, Platform, SetupError, Support,
    TouchPhase, Trust, Unavailable,
};
use serde_json::{Value, json};
use skydive_session::limits::LimitWindow;
use skydive_session::{ActionName, ActionStatus, ErrorCode};

use crate::protocol::*;

const SAMPLES: &str = include_str!("../../../docs/protocol-samples.jsonl");

fn samples(dir: &str) -> Vec<Value> {
    let all = SAMPLES
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    all.filter(|s| s["dir"] == dir)
        .map(|mut s| s["json"].take())
        .collect()
}

#[test]
fn every_sample_has_a_known_direction() {
    let known = samples("command").len() + samples("event").len();
    assert_eq!(known, SAMPLES.lines().count());
}

#[test]
fn commands_parse() {
    let udid = || "X".to_owned();
    let expected = [
        Command::Connect { udid: udid() },
        Command::Disconnect,
        Command::Pair { udid: udid() },
        Command::Geometry { w: 1284, h: 2778 },
        Command::Touch {
            phase: TouchPhase::Down,
            x: 0.5,
            y: 0.25,
        },
        Command::Key {
            usage: 4,
            down: true,
        },
        Command::Button {
            name: Button::AppSwitcher,
        },
        Command::Text {
            text: "你好 👋".into(),
        },
        Command::Login,
        Command::LoginCancel,
        Command::Logout,
        Command::Limits,
        Command::Start { w: 488, h: 1056 },
        Command::Stop,
        Command::Prompt {
            text: "open Settings".into(),
        },
        Command::Mic { on: true },
        Command::Halt,
        Command::Pause,
        Command::Resume,
        Command::Resize { w: 1056, h: 488 },
        Command::Video {
            ts: 1_000_000_000,
            key: true,
            len: 5,
        },
        Command::ScreenStart { id: udid() },
        Command::ScreenVirtual { id: udid() },
        Command::ScreenTarget {
            id: udid(),
            turn: 3,
            action: "virtual".into(),
        },
        Command::ScreenTarget {
            id: "X".into(),
            turn: 4194308,
            action: "write:Test".into(),
        },
        Command::ScreenTarget {
            id: "X".into(),
            turn: 13631495,
            action: "write:草稿".into(),
        },
        Command::ScreenStop,
        Command::ScreenGeometry {
            w: 720,
            h: 1600,
            turn: 3,
        },
        Command::Button { name: Button::Back },
        Command::AgentStart {
            grant: 7,
            level: Level::Act,
        },
        Command::AgentVirtual {
            grant: 8,
            level: Level::Act,
            turn: 6291457,
        },
        Command::AgentStop,
        Command::AgentCall {
            id: 3,
            grant: 7,
            tool: "tap_text".into(),
            args: json!({ "text": "蓝牙" }),
        },
        Command::ImageInstall {
            udid: udid(),
            dir: "/tmp/example/Restore".into(),
            replace: true,
        },
        Command::DeveloperModeReveal { udid: udid() },
        Command::Keyboard {
            id: udid(),
            action: KeyboardAction::Check,
        },
        Command::Keyboard {
            id: udid(),
            action: KeyboardAction::Install,
        },
        Command::Keyboard {
            id: udid(),
            action: KeyboardAction::Remove,
        },
    ];
    let samples = samples("command");
    assert_eq!(samples.len(), expected.len());
    for (sample, expected) in samples.iter().zip(expected) {
        let parsed: Command = serde_json::from_str(&sample.to_string()).unwrap();
        assert_eq!(parsed, expected, "{sample}");
    }
}

#[test]
fn events_serialize() {
    let control = |state| Event::Control {
        state,
        reason: None,
        detail: None,
    };
    let expected = [
        Event::Hello {
            protocol: PROTOCOL,
            version: "0.1.0",
            virtual_screen: true,
        },
        Event::Devices {
            devices: vec![DeviceSummary {
                id: "X".into(),
                platform: Platform::Ios,
                name: "Demo iPhone".into(),
                model: "iPhone 14 Plus".into(),
                product_type: "iPhone14,8".into(),
                os_version: "27.3".into(),
                support: Support::Supported,
                trust: Trust::Trusted,
            }],
        },
        control(ControlState::Connecting),
        control(ControlState::Ready),
        Event::Control {
            state: ControlState::Unavailable,
            reason: Some(Unavailable::DdiMissing),
            detail: Some("no HID service".into()),
        },
        Event::Account {
            signed_in: true,
            email: Some("a@example.com".into()),
            plan: Some("pro".into()),
        },
        Event::Account {
            signed_in: false,
            email: None,
            plan: None,
        },
        Event::Limits {
            windows: Some(vec![
                LimitWindow {
                    seconds: 18_000,
                    used: 36.5,
                    resets_at: Some(1_800_000_000),
                },
                LimitWindow {
                    seconds: 604_800,
                    used: 88.0,
                    resets_at: None,
                },
            ]),
        },
        Event::Limits { windows: None },
        Event::Login {
            state: LoginState::Waiting,
            url: Some("https://example.com/auth".into()),
            error: None,
        },
        Event::Session {
            state: SessionState::Streaming,
            code: None,
            error: None,
        },
        Event::Session {
            state: SessionState::Ready,
            code: None,
            error: None,
        },
        Event::Session {
            state: SessionState::Closed,
            code: Some(ErrorCode::NotAllowed),
            error: Some("HTTP 403".into()),
        },
        Event::Accepted,
        Event::Action {
            name: ActionName::ScrollDown,
            status: ActionStatus::Started,
        },
        Event::Safety { active: true },
        Event::AgentTouch {
            phase: TouchPhase::Move,
            x: 0.5,
            y: 0.5,
        },
        Event::Keyframe,
        Event::Mic {
            on: false,
            error: Some("no input device".into()),
        },
        Event::Level { rms: 0.5 },
        Event::Screen {
            state: ScreenState::Connecting,
            socket: None,
            reason: None,
            detail: None,
        },
        Event::Screen {
            state: ScreenState::Ready,
            socket: Some("/tmp/example/screen".into()),
            reason: None,
            detail: None,
        },
        Event::Screen {
            state: ScreenState::Unavailable,
            socket: None,
            reason: Some(Unavailable::DeviceGone),
            detail: Some("device offline".into()),
        },
        Event::PasteRefused,
        Event::VirtualWait { turn: 13631489 },
        Event::AgentResult {
            id: 3,
            grant: 7,
            ok: Some(json!({ "sent": true, "changed": true })),
            text: Some("Tapped “蓝牙” (switch). It is on.".into()),
            error: None,
        },
        Event::AgentResult {
            id: 4,
            grant: 7,
            ok: None,
            text: None,
            error: Some(CallError {
                code: "NOT_FOUND".into(),
                message: "Nothing on the screen says that.".into(),
                data: Some(json!({ "candidates": [] })),
            }),
        },
        Event::AgentRevoked { grant: 7 },
        Event::OutsideTouch {
            grant: 7,
            phase: TouchPhase::Down,
            x: 0.5,
            y: 0.25,
        },
        Event::ImageInstall {
            udid: "X".into(),
            error: None,
        },
        Event::ImageInstall {
            udid: "X".into(),
            error: Some(SetupError::DeviceGone),
        },
        Event::DeveloperModeReveal {
            udid: "X".into(),
            error: None,
        },
        Event::Keyboard {
            id: "X".into(),
            state: Some(KeyboardState::Missing),
            error: None,
        },
        Event::Keyboard {
            id: "X".into(),
            state: None,
            error: Some(SetupError::Other),
        },
    ];
    let samples = samples("event");
    assert_eq!(samples.len(), expected.len());
    for (sample, expected) in samples.iter().zip(expected) {
        let line = serde_json::to_string(&expected).unwrap();
        assert_eq!(serde_json::from_str::<Value>(&line).unwrap(), *sample);
    }
}
