//! Every report here is made up.

use super::*;
use serde_json::json;

const APP: &str = "com.example.basil";

fn report(body: Value) -> String {
    let head = json!({
        "app_name": "Basil", "bundleID": APP, "bug_type": "309",
        "timestamp": "2026-01-02 03:04:06.00 +0800",
    });
    let mut whole = json!({
        "captureTime": "2026-01-02 03:04:05.6789 +0800",
        "faultingThread": 1,
        "usedImages": [
            {"name": "Basil", "base": 0x1_0000_0000_u64},
            {"name": "libsystem_kernel.dylib", "base": 0x1_8000_0000_u64},
        ],
        "threads": [
            {"id": 1, "frames": [{"imageIndex": 1, "imageOffset": 8, "symbol": "waiting", "symbolLocation": 4}]},
            {"id": 2, "triggered": true, "frames": [
                {"imageIndex": 1, "imageOffset": 16, "symbol": "__pthread_kill", "symbolLocation": 8},
                {"imageIndex": 0, "imageOffset": 4660, "symbol": "Basket.pay()", "symbolLocation": 120,
                 "sourceFile": "Basket.swift", "sourceLine": 42},
                {"imageIndex": 0, "imageOffset": 256},
            ]},
        ],
    });
    let all = whole.as_object_mut().unwrap();
    all.extend(body.as_object().unwrap().clone());
    format!("{head}\n{}", serde_json::to_string_pretty(&whole).unwrap())
}

fn parsed(body: Value) -> CrashReport {
    parse_crash_report(&report(body)).expect("a report")
}

#[test]
fn a_bad_access_has_its_reason_and_the_stack_of_the_failed_thread() {
    let crash = parsed(json!({
        "exception": {"type": "EXC_BAD_ACCESS", "signal": "SIGSEGV", "subtype": "KERN_INVALID_ADDRESS at 0x0000000000000010"},
        "termination": {"namespace": "SIGNAL", "code": 11, "indicator": "Segmentation fault: 11"},
    }));
    assert_eq!(crash.bundle_id, APP);
    assert_eq!(crash.time, "2026-01-02 03:04:05.6789 +0800");
    assert_eq!(
        crash.reason,
        "EXC_BAD_ACCESS (SIGSEGV) KERN_INVALID_ADDRESS at 0x0000000000000010"
    );
    assert_eq!(
        crash.stack,
        [
            "libsystem_kernel.dylib __pthread_kill + 8",
            "Basil Basket.pay() (Basket.swift:42)",
            "Basil 0x100000100 (0x100000000 + 256)",
        ]
    );
}

#[test]
fn an_exception_tells_what_was_thrown_and_where() {
    let crash = parsed(json!({
        "exception": {"type": "EXC_CRASH", "signal": "SIGABRT"},
        "termination": {"namespace": "SIGNAL", "code": 6, "indicator": "Abort trap: 6"},
        "asi": {"libsystem_c.dylib": ["abort() called"]},
        "exceptionReason": {"name": "NSRangeException", "composed_message": "index 3 beyond bounds"},
        "lastExceptionBacktrace": [
            {"imageIndex": 0, "imageOffset": 512, "symbol": "-[Basket itemAt:]", "symbolLocation": 12},
        ],
    }));
    assert_eq!(
        crash.reason,
        "NSRangeException: index 3 beyond bounds; EXC_CRASH (SIGABRT)"
    );
    assert_eq!(crash.stack, ["Basil -[Basket itemAt:] + 12"]);
}

#[test]
fn the_last_words_of_the_app_come_before_the_signal() {
    let crash = parsed(json!({
        "exception": {"type": "EXC_BREAKPOINT", "signal": "SIGTRAP"},
        "asi": {"libswiftCore.dylib": ["Basil/Basket.swift:42: Fatal error: the basket is empty\n"]},
    }));
    assert_eq!(
        crash.reason,
        "Basil/Basket.swift:42: Fatal error: the basket is empty; EXC_BREAKPOINT (SIGTRAP)"
    );
}

#[test]
fn an_app_that_the_system_ended_says_why() {
    let crash = parsed(json!({
        "exception": {"type": "EXC_CRASH", "signal": "SIGKILL"},
        "termination": {"namespace": "FRONTBOARD", "code": 0x8BADF00D_u32,
            "reasons": ["scene-update watchdog transgression: exhausted 10 s"]},
    }));
    assert_eq!(
        crash.reason,
        "ended by FRONTBOARD, code 0x8badf00d: scene-update watchdog transgression: \
         exhausted 10 s; EXC_CRASH (SIGKILL)"
    );
}

#[test]
fn the_failed_thread_is_found_without_its_number() {
    for number in [json!(null), json!(99), json!(-1)] {
        let crash = parsed(json!({"exception": {"type": "EXC_CRASH"}, "faultingThread": number}));
        assert_eq!(crash.stack.len(), 3);
    }
}

#[test]
fn a_report_without_threads_still_has_its_reason() {
    let crash = parsed(json!({"exception": {"type": "EXC_CRASH"}, "threads": null}));
    assert_eq!((crash.reason.as_str(), crash.stack.len()), ("EXC_CRASH", 0));
}

#[test]
fn a_call_into_an_unknown_image_is_kept() {
    let frames = json!([{"imageIndex": 7, "imageOffset": 16}, {}]);
    let crash =
        parsed(json!({"exception": {"type": "EXC_CRASH"}, "lastExceptionBacktrace": frames}));
    assert_eq!(crash.stack, ["??? 0x10 (0x0 + 16)", "??? 0x0 (0x0 + 0)"]);
}

#[test]
fn long_reports_are_cut_and_say_so() {
    let call = json!({"imageIndex": 0, "imageOffset": 1, "symbol": "again()", "symbolLocation": 1});
    let crash = parsed(json!({
        "exceptionReason": {"name": "Long", "composed_message": "长".repeat(5000)},
        "lastExceptionBacktrace": vec![call; 500],
    }));
    assert_eq!(crash.stack.len(), 65);
    assert_eq!(crash.stack[64], "... 436 more");
    assert_eq!(crash.reason.chars().count(), 2003);
    assert!(crash.reason.ends_with("..."));
}

#[test]
fn anything_but_a_whole_crash_report_is_nothing() {
    let whole = report(json!({"exception": {"type": "EXC_CRASH"}}));
    let head = whole.lines().next().unwrap();
    let cases = [
        String::new(),
        "no json at all".into(),
        head.to_owned(),
        whole[..whole.len() / 2].to_owned(),
        // Too much of the processor: the report is plain text.
        format!("{head}\nDate/Time: 2026-01-02\nEvent: cpu usage\n"),
        // Neither an exception nor an end.
        report(json!({})),
        format!("{head}\n[]"),
        "[]\n{}".into(),
    ];
    for text in cases {
        assert_eq!(parse_crash_report(&text), None, "{text}");
    }
}

#[test]
fn a_report_without_its_end_is_cut_off_unless_it_is_of_another_app() {
    let whole = report(json!({"exception": {"type": "EXC_CRASH"}, "note": "长"}));
    let head = whole.find('\n').unwrap();
    for length in 1..whole.len() {
        let start = String::from_utf8_lossy(&whole.as_bytes()[..length]);
        assert!(is_cut_off(&start, APP), "{length}");
        // The first line says whose it is.
        let of_other = is_cut_off(&start, "com.example.other");
        assert_eq!(of_other, length < head, "{length}");
    }
    let plain_text = format!("{}\nEvent: cpu usage\n", &whole[..head]);
    for text in [&*whole, &*plain_text, "no json at all"] {
        assert!(!is_cut_off(text, APP), "{text}");
    }
}
