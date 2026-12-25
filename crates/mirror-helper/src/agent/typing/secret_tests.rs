use super::super::super::observe::Observations;
use super::super::super::sample::{Page, button, field, node, row};
use super::super::super::{Done, error};
use super::*;

use serde_json::json;

fn knowing(texts: &[&str]) -> Secrets {
    let secrets = Secrets::default();
    texts.iter().for_each(|text| secrets.add(text));
    secrets
}

/// What fields with these contents show. `None`: that is hidden.
fn shown(secrets: &Secrets, contents: &[&str]) -> Vec<Option<String>> {
    let mut page = Page::new();
    for (at, content) in contents.iter().enumerate() {
        page.top(field("", content, row(0.1 * at as f64)));
    }
    secrets.hide(&mut page.0);
    let nodes = page.0.nodes.into_iter();
    nodes
        .map(|node| {
            assert_eq!(
                node.password,
                node.value.is_none(),
                "it looks like a password"
            );
            node.value
        })
        .collect()
}

#[test]
fn a_field_hides_it_whatever_the_app_made_of_it() {
    let secrets = knowing(&["hunter2-Zebra"]);
    let hidden = [
        "hunter2-Zebra",
        "HUNTER2-ZEBRA",
        "hunter2-Ze",
        "mr hunter2-Zebra",
    ];
    assert_eq!(shown(&secrets, &hidden), vec![None; 4]);
    assert!(hidden.iter().all(|content| secrets.are_in(content)));
    let others = ["Ada", "hunter", "2-", "z"];
    let others: Vec<_> = others.map(|text| Some(text.to_owned())).into();
    assert_eq!(
        shown(&secrets, &["Ada", "2-", "z"]),
        [&others[..1], &others[2..]].concat()
    );
    // As short as it is, it is the whole of it.
    assert_eq!(
        shown(&knowing(&["7"]), &["7", "17"]),
        [None, Some("17".into())]
    );
}

#[test]
fn a_short_secret_is_hidden_as_well() {
    let two = knowing(&["42", "张三"]);
    let hidden = ["42", "PIN 42", "我叫张三", "验证码42", "4 2", "张 三"];
    assert_eq!(shown(&two, &hidden), vec![None; 6]);
    // By chance, and nobody can tell from it.
    let others = ["420", "PIN42", "14 2"];
    let kept: Vec<_> = others.map(|text| Some(text.to_owned())).into();
    assert_eq!(shown(&two, &others), kept);
}

/// It stands behind another text, and there it is too short to be found.
#[test]
fn all_that_a_field_said_is_hidden_but_not_what_was_there_before() {
    let secrets = knowing(&["42"]);
    secrets.add_mixed("PIN42");
    let hidden = ["PIN42", "pin42", "PIN42 and more"];
    assert_eq!(shown(&secrets, &hidden), vec![None; 3]);
    assert_eq!(shown(&secrets, &["PIN"]), [Some("PIN".to_owned())]);
    let mut page = Page::new();
    page.text("Saved PIN42", 0.1);
    secrets.hide(&mut page.0);
    assert_eq!(page.0.nodes[0].label, "Saved •••");
}

#[test]
fn a_code_in_one_box_for_each_digit_is_hidden() {
    let secrets = knowing(&["482913"]);
    assert_eq!(
        shown(&secrets, &["4", "8", "2", "9", "1", "3"]),
        vec![None; 6]
    );
    assert_eq!(shown(&secrets, &["4", "8", "2"]), vec![None; 3]);
    let count = Some("2".to_owned());
    assert_eq!(shown(&secrets, &["2", "2", "2"]), vec![count; 3]);
    assert_eq!(shown(&secrets, &["2", "9"]).iter().flatten().count(), 2);
}

#[test]
fn the_texts_of_the_app_lose_it() {
    let secrets = knowing(&["two words\nand a line\n}", "ab", "张三", "İzmir-7", "  "]);
    for (label, says) in [
        ("Welcome, two words\nand a line\n}!", "Welcome, •••!"),
        ("Welcome, two words, and a line, }!", "Welcome, •••!"),
        (
            r"The field says “two words\nand a line\n}”",
            "The field says “•••”",
        ),
        ("TWO WORDS, 你好", "•••, 你好"),
        ("你好，张三！", "你好，•••！"),
        ("Room AB, 2", "Room •••, 2"),
        ("验证码ab已过期", "验证码•••已过期"),
        ("Straße in İZMIR-7 (İzmir-7)", "Straße in ••• (•••)"),
        ("a  {b}", "a  {b}"),
        ("You wrote “and a line”", "You wrote “•••”"),
        ("two words", "•••"),
        ("about", "about"),
    ] {
        let mut page = Page::new();
        page.top(node(Role::Text, label, row(0.1)));
        secrets.hide(&mut page.0);
        assert_eq!(page.0.nodes[0].label, says);
    }
}

/// SecretWords.swift does the same with the words in a picture.
#[test]
fn an_app_may_write_it_with_other_spaces_and_wide_letters() {
    let secrets = knowing(&["4111111111111111", "correct horse", "hunter2", "12"]);
    for (label, says) in [
        ("Card 4111 1111 1111 1111 ok", "Card ••• ok"),
        ("Card 4111\u{a0}1111\u{2009}1111\u{200b}1111", "Card •••"),
        ("Card ４１１１１１１１１１１１１１１１", "Card •••"),
        ("It is CorrectHorse.", "It is •••."),
        ("correct\n horse", "•••"),
        ("hunter2 hunter2hunter2", "•••"),
        ("Step 1 2 of 112", "Step ••• of 112"),
        ("4111 1111", "4111 1111"),
        ("Card  ends in 1111", "Card  ends in 1111"),
    ] {
        let mut page = Page::new();
        page.top(node(Role::Text, label, row(0.1)));
        secrets.hide(&mut page.0);
        assert_eq!(page.0.nodes[0].label, says);
        let struck = secrets.strike(Err(error("NOT_FOUND", label))).unwrap_err();
        assert_eq!(struck.message, says);
    }
    let shown = shown(&secrets, &["4111 1111 1111 1111", "4111 1111", "4111 2"]);
    assert_eq!(shown, [None, None, Some("4111 2".into())]);
    // Nothing is left of these, so they hide nothing.
    assert!(!knowing(&[" ", "\n", ""]).are_in("a b"));
}

/// An agent finds a control by its id, so that stays as it is.
#[test]
fn an_id_that_repeats_it_is_not_told() {
    let named = |id: &str, node: Node| Node {
        id: Some(id.into()),
        ..node
    };
    let number = "4111111111111111";
    let secrets = knowing(&[number]);
    let id = format!("item-{number}");
    let mut page = Page::new();
    page.text("Basket", 0.0);
    page.top(named(&id, button("", row(0.2))));
    page.top(named(&id, button("Pay", row(0.4))));
    page.top(named("other", button("", row(0.6))));
    // No control, and it does not become one.
    page.top(named(&id, node(Role::Other, "", row(0.8))));
    secrets.hide(&mut page.0);
    let text = Observations::after(0).observe(&page.0, (100, 200)).text;
    let lines: Vec<&str> = text.lines().skip(1).take(4).collect();
    assert_eq!(
        lines,
        [
            "e1 text “Basket” (0.5, 0.03)",
            "e2 button “item-•••” (0.5, 0.23)",
            "e3 button “Pay” (0.5, 0.43)",
            "e4 button id other (0.5, 0.63)",
        ]
    );
    assert!(!text.contains(number), "{text}");
    assert_eq!(page.0.nodes[1].id.as_deref(), Some(&*id));
}

#[test]
fn a_part_of_another_secret_does_not_leave_the_rest() {
    let secrets = knowing(&["hunter2", "hunter2-Zebra"]);
    let mut page = Page::new();
    page.text("hunter2 and Hunter2-zebra", 0.1);
    secrets.hide(&mut page.0);
    assert_eq!(page.0.nodes[0].label, "••• and •••");
}

#[test]
fn an_answer_loses_it_but_keeps_its_ids() {
    let secrets = knowing(&["1234"]);
    let done = secrets.strike(Ok(Done {
        ok: json!({"what": ["“Code” says “1234”"], "hit": {"label": "1234"}, "sent": true}),
        text: "It says 1234.".into(),
    }));
    let Done { ok, text } = done.unwrap();
    assert_eq!(text, "It says •••.");
    let struck = json!({"what": ["“Code” says “•••”"], "hit": {"label": "•••"}, "sent": true});
    assert_eq!(ok, struck);

    let mut refused = error("NOT_FOUND", "No 1234.");
    let data = |label: &str| json!({"observation_id": "t1234", "candidates": [{"ref": "1234", "label": label}]});
    refused.data = Some(data("1234"));
    let refused = secrets.strike(Err(refused)).unwrap_err();
    assert_eq!(refused.message, "No •••.");
    assert_eq!(refused.data, Some(data("•••")));
}

#[test]
fn only_the_last_ones_are_kept() {
    let secrets = Secrets::default();
    (0..=KEPT).for_each(|n| secrets.add(&format!("secret {n:02}")));
    let last = format!("secret {KEPT}");
    let first = Some("secret 00".to_owned());
    assert_eq!(
        shown(&secrets, &["secret 00", "secret 01", &last]),
        [first, None, None]
    );
    // One that is typed again is a new one.
    secrets.add("Secret 01");
    secrets.add("another");
    let second = Some("secret 02".to_owned());
    assert_eq!(
        shown(&secrets, &["secret 01", "secret 02", "secret 03"]),
        [None, second, None]
    );
    assert_eq!(secrets.0.lock().unwrap().len(), KEPT);
}
