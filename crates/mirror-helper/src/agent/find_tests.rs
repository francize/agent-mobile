use mirror_input::{Area, Node, Role, Tree};
use serde_json::{Value, json};

use super::super::sample::*;
use super::*;

fn tap(tree: &Tree, target: Value) -> Result<Hit, CallError> {
    let target = Target::parse(&target).expect("a target");
    aim(&mut Observations::default(), tree, &target)
}

fn code(result: Result<Hit, CallError>) -> String {
    result.expect_err("an error").code
}

fn candidates(error: &CallError) -> Vec<Value> {
    let data = error.data.as_ref().expect("data");
    data["candidates"].as_array().expect("a list").clone()
}

fn near(at: (f64, f64), expected: (f64, f64)) -> bool {
    (at.0 - expected.0).abs() < 0.001 && (at.1 - expected.1).abs() < 0.001
}

#[test]
fn a_target_is_read_from_what_the_agent_wrote() {
    let label = |text: &str, role, row: Option<&str>| {
        Target::Label(Label {
            text: text.into(),
            role,
            same_row_as: row.map(Into::into),
            or_longer_number: false,
        })
    };
    let read = |value| Target::parse(&value).unwrap();
    assert_eq!(read(json!("蓝牙")), label("蓝牙", None, None));
    assert_eq!(read(json!({"label": "Edit"})), label("Edit", None, None));
    assert_eq!(
        read(json!({"label": "Edit", "role": "button", "same_row_as": "Sound"})),
        label("Edit", Some(Role::Button), Some("Sound"))
    );
    assert_eq!(
        read(json!({"label": "Mail", "role": "Text Field"})),
        label("Mail", Some(Role::TextField), None)
    );
    assert_eq!(
        read(json!({"id": "save"})),
        Target::Spot(Spot::Id("save".into()))
    );
    assert_eq!(
        read(json!({"observation_id": "t2", "ref": "e7"})),
        Target::Spot(Spot::Ref {
            observation_id: "t2".into(),
            reference: "e7".into()
        })
    );
    assert_eq!(
        read(json!({"observation_id": "t2", "x": 0.5, "y": 1})),
        Target::Spot(Spot::Point {
            observation_id: "t2".into(),
            x: 0.5,
            y: 1.0
        })
    );
    assert_eq!(
        Target::parse_text(&json!({"text": "Edit", "same_row_as": "Sound"})).unwrap(),
        label("Edit", None, Some("Sound"))
    );
}

#[test]
fn two_targets_are_one_place_only_if_every_screen_has_them_together() {
    let same = |one: Value, other: Value| {
        let [one, other] = [one, other].map(|value| Target::parse(&value).unwrap());
        one.is_same_place(&other)
    };
    let edit = |row: &str| json!({"label": "Edit", "same_row_as": row});
    let point = |id: &str, y: f64| json!({"observation_id": id, "x": 0.5, "y": y});
    let e = |id: &str, name: &str| json!({"observation_id": id, "ref": name});
    assert!(same(json!("Edit"), json!({"label": "ｅｄｉｔ "})));
    assert!(same(edit("Sound"), edit("sound")));
    assert!(same(json!({"id": "save"}), json!({"id": "save"})));
    assert!(same(e("t1", "e2"), e("t1", "e2")));
    assert!(same(point("t1", 0.2), point("t2", 0.2)));
    for (one, other) in [
        (edit("Sound"), edit("Alarm")),
        (json!("Edit"), edit("Sound")),
        (json!("Edit"), json!({"label": "Edit", "role": "button"})),
        (json!("save"), json!({"id": "save"})),
        (json!({"id": "save"}), json!({"id": "Save"})),
        (e("t1", "e2"), e("t1", "e3")),
        (e("t1", "e2"), e("t2", "e2")),
        (point("t1", 0.2), point("t1", 0.3)),
    ] {
        assert!(!same(one.clone(), other.clone()), "{one} {other}");
    }
}

#[test]
fn a_target_that_makes_no_sense_is_refused() {
    let wrong = [
        json!(null),
        json!(5),
        json!(""),
        json!({}),
        json!({"label": " "}),
        json!({"label": "Edit", "id": "edit"}),
        json!({"label": "Edit", "role": "knob"}),
        json!({"label": "Edit", "role": "other"}),
        json!({"label": "Edit", "same_row_as": ""}),
        json!({"ref": "e7"}),
        json!({"observation_id": "t2"}),
        json!({"observation_id": "t2", "ref": 7}),
        json!({"observation_id": "t2", "x": 0.5}),
        json!({"observation_id": "t2", "x": 540, "y": 1200}),
        json!({"x": 0.5, "y": 0.5}),
    ];
    for value in wrong {
        let error = Target::parse(&value).expect_err(&value.to_string());
        assert_eq!(error.code, "INVALID_ARGUMENT", "{value}");
    }
}

#[test]
fn the_same_text_comes_before_one_that_only_contains_it() {
    let mut page = Page::new();
    page.button("Bluetooth devices", 0.1);
    let exact = page.button("Bluetooth", 0.2);
    let hit = tap(&page.0, json!("Bluetooth")).unwrap();
    assert_eq!(hit.node, Some(exact));
    assert_eq!((hit.label.as_str(), hit.role), ("Bluetooth", Role::Button));
    assert!(near(hit.at, (0.5, 0.23)));
}

#[test]
fn a_part_of_a_long_label_is_enough() {
    let mut page = Page::new();
    page.button("Terms", 0.1);
    let long = page.button("Agree to the privacy statement", 0.2);
    let chinese = page.button("同意并继续使用", 0.3);
    assert_eq!(tap(&page.0, json!("privacy")).unwrap().node, Some(long));
    assert_eq!(tap(&page.0, json!("继续")).unwrap().node, Some(chinese));
}

#[test]
fn spelling_of_the_same_text_does_not_matter() {
    let mut page = Page::new();
    let labels = [
        ("  Sign In ", "sign in"),
        ("Ｗｉ－Ｆｉ", "wi-fi"),
        ("Don’t Allow", "Don't allow"),
        ("Loading…", "Loading..."),
        ("设置（全部）", "设置(全部)"),
        ("Auto\u{2011}Lock", "auto-lock"),
        ("\u{200e}Name\u{a0}and  photo", "name and photo"),
        ("Alice\n5 minutes", "Alice, 5 minutes"),
    ];
    for (line, (label, _)) in labels.iter().enumerate() {
        page.button(label, line as f64 * 0.1);
    }
    for (index, (_, wanted)) in labels.iter().enumerate() {
        let hit = tap(&page.0, json!(wanted)).expect(wanted);
        assert_eq!(hit.node, Some(index), "{wanted}");
    }
}

#[test]
fn one_segment_of_a_label_that_joins_several() {
    let mut page = Page::new();
    let wifi = page.button("Wi-Fi, MyNet", 0.1);
    page.button("Wi-Fi Calling", 0.2);
    let chinese = page.button("无线局域网，家里", 0.3);
    page.button("无线局域网助理", 0.4);
    page.button("1,234", 0.5);
    assert_eq!(tap(&page.0, json!("Wi-Fi")).unwrap().node, Some(wifi));
    assert_eq!(tap(&page.0, json!("MyNet")).unwrap().node, Some(wifi));
    let hit = tap(&page.0, json!("无线局域网")).unwrap();
    assert_eq!(hit.node, Some(chinese));
    let mut page = Page::new();
    page.button("1,234", 0.1);
    page.button("Page 1 of 3", 0.2);
    // A number is not a list of things.
    assert_eq!(tap(&page.0, json!("1")).unwrap().node, Some(1));
}

#[test]
fn a_piece_of_a_number_is_not_what_a_control_says() {
    for (there, wanted) in [
        ("27封未读电子邮件", "7"),
        ("Mail, 27 unread", "2"),
        ("Total 1,234", "234"),
        ("Version 2.10", "2.1"),
    ] {
        let mut page = Page::new();
        page.button(there, 0.1);
        let error = tap(&page.0, json!(wanted)).unwrap_err();
        assert_eq!(error.code, "NOT_FOUND", "{wanted}");
        let why = format!("Nothing on the screen says “{wanted}”");
        assert!(error.message.starts_with(&why), "{}", error.message);
        page.button(&format!("Take {wanted} of them"), 0.2);
        let hit = tap(&page.0, json!(wanted)).expect(wanted);
        assert_eq!(hit.node, Some(1), "{wanted}");
    }
    // Where a label was cut for the agent, the number may go on.
    let mut page = Page::new();
    page.button("Invoice 12345 is due", 0.1);
    assert!(tap(&page.0, json!("Invoice 123…")).is_ok());
}

#[test]
fn a_field_answers_to_its_hint_and_its_content() {
    let mut page = Page::new();
    let mail = page.top(field("Email address", "", row(0.1)));
    let name = page.top(field("Name", "Basil", row(0.2)));
    assert_eq!(
        tap(&page.0, json!("Email address")).unwrap().node,
        Some(mail)
    );
    assert_eq!(tap(&page.0, json!("name")).unwrap().node, Some(name));
    assert_eq!(tap(&page.0, json!("Basil")).unwrap().node, Some(name));
}

#[test]
fn the_text_of_a_row_and_the_row_are_one_match() {
    let mut page = Page::new();
    let line = page.switch_row("蓝牙", "已连接", true, 0.2);
    page.switch_row("蓝牙共享", "", false, 0.3);
    let hit = tap(&page.0, json!("蓝牙")).unwrap();
    assert_eq!(hit.node, Some(line));
    assert_eq!((hit.label.as_str(), hit.role), ("蓝牙", Role::Switch));
    // On the text, so inside whatever reacts.
    assert!(near(hit.at, (0.225, 0.225)));
    // And as `observe` calls the whole of it.
    let hit = tap(&page.0, json!("蓝牙, 已连接")).unwrap();
    assert_eq!(hit.node, Some(line));
}

#[test]
fn of_nested_controls_with_the_same_text_the_inner_one_is_meant() {
    // As an iPhone gives a row of its settings.
    let mut page = Page::new();
    let cell = page.top(button("", row(0.2)));
    page.0.nodes[cell].role = Role::Cell;
    page.add(
        Some(cell),
        node(Role::Text, "Airplane Mode", part(0.2, 0.1, 0.5)),
    );
    let knob = page.add(
        Some(cell),
        switch("Airplane Mode", false, part(0.2, 0.8, 0.9)),
    );
    let hit = tap(&page.0, json!("Airplane Mode")).unwrap();
    assert_eq!((hit.node, hit.role), (Some(knob), Role::Switch));
    assert!(near(hit.at, (0.85, 0.225)));

    let mut page = Page::new();
    let outer = page.top(button("Continue", row(0.2)));
    let inner = page.add(Some(outer), button("Continue", row(0.2)));
    page.add(
        Some(inner),
        node(Role::Text, "Continue", part(0.2, 0.4, 0.6)),
    );
    assert_eq!(tap(&page.0, json!("Continue")).unwrap().node, Some(inner));
}

#[test]
fn a_button_inside_a_row_is_a_control_of_its_own() {
    let mut page = Page::new();
    let edit = page.row_with_button("Alice", "Call Alice", 0.2);
    let hit = tap(&page.0, json!("Alice")).unwrap();
    assert_eq!(hit.node, Some(0));
    assert_eq!(tap(&page.0, json!("Call")).unwrap().node, Some(edit));
    let error = tap(&page.0, json!("Ali")).unwrap_err();
    assert_eq!(
        (error.code.as_str(), candidates(&error).len()),
        ("AMBIGUOUS", 2)
    );
}

#[test]
fn a_row_that_repeats_its_button_is_not_a_second_match() {
    // An iPhone gives a row one label for all it shows.
    let mut page = Page::new();
    let line = page.top(button("Alice, Call back", row(0.2)));
    let call = page.add(Some(line), button("Call back", part(0.2, 0.8, 0.95)));
    assert_eq!(tap(&page.0, json!("Call")).unwrap().node, Some(call));
    assert_eq!(tap(&page.0, json!("Alic")).unwrap().node, Some(line));
}

#[test]
fn the_same_text_in_several_rows_is_ambiguous_and_taps_nothing() {
    let mut page = Page::new();
    for (line, title) in ["Sound", "Notifications", "Battery"].iter().enumerate() {
        page.row_with_button(title, "Edit", 0.1 + 0.1 * line as f64);
    }
    let error = tap(&page.0, json!("Edit")).unwrap_err();
    assert_eq!(error.code, "AMBIGUOUS");
    assert!(error.message.contains("3"), "{}", error.message);
    let list = candidates(&error);
    let beside: Vec<_> = list.iter().map(|one| &one["beside"]).collect();
    assert_eq!(beside, ["Sound", "Notifications", "Battery"]);
    assert_eq!(list[1]["label"], "Edit");
    assert_eq!(list[1]["role"], "button");
    assert_eq!(list[1]["box"], json!([0.8, 0.21, 0.95, 0.24]));
    assert!(list[1]["ref"].as_str().unwrap().starts_with('e'));
}

#[test]
fn a_candidate_can_be_tapped_by_its_ref() {
    let mut page = Page::new();
    page.row_with_button("Sound", "Edit", 0.1);
    let second = page.row_with_button("Battery", "Edit", 0.2);
    let mut seen = Observations::after(0);
    let edit = Target::parse(&json!("Edit")).unwrap();
    let error = aim(&mut seen, &page.0, &edit).unwrap_err();
    let data = error.data.unwrap();
    let chosen = Target::parse(&json!({
        "observation_id": data["observation_id"],
        "ref": data["candidates"][1]["ref"],
    }));
    let hit = aim(&mut seen, &page.0, &chosen.unwrap()).unwrap();
    assert_eq!(hit.node, Some(second));
}

#[test]
fn at_most_ten_candidates_but_the_whole_number() {
    let mut page = Page::new();
    for line in 0..14 {
        page.button("Delete", line as f64 * 0.065);
    }
    let error = tap(&page.0, json!("Delete")).unwrap_err();
    assert_eq!(candidates(&error).len(), 10);
    assert!(error.message.contains("14"), "{}", error.message);
}

#[test]
fn the_row_narrows_it_down() {
    let mut page = Page::new();
    page.row_with_button("Sound", "Edit", 0.1);
    let wanted = page.row_with_button("通知", "Edit", 0.2);
    page.row_with_button("Battery", "Edit", 0.3);
    let edit = json!({"label": "Edit", "same_row_as": "通知"});
    assert_eq!(tap(&page.0, edit).unwrap().node, Some(wanted));

    let error = tap(&page.0, json!({"label": "Edit", "same_row_as": "Display"})).unwrap_err();
    assert_eq!(error.code, "NOT_FOUND");
    assert!(error.message.contains("Display"), "{}", error.message);

    let error = tap(&page.0, json!({"label": "Sound", "same_row_as": "Battery"})).unwrap_err();
    assert_eq!(error.code, "NOT_FOUND");
    assert!(error.message.contains("same row"), "{}", error.message);
    assert_eq!(candidates(&error)[0]["label"], "Sound");
}

#[test]
fn the_row_by_its_place_when_there_is_no_list() {
    let mut page = Page::new();
    page.top(node(Role::Text, "First", Area(0.0, 0.10, 0.4, 0.14)));
    page.top(button("Open", Area(0.6, 0.06, 0.9, 0.11)));
    let first = page.top(button("Open", Area(0.6, 0.11, 0.9, 0.16)));
    page.top(button("Open", Area(0.6, 0.16, 0.9, 0.21)));
    let open = json!({"label": "Open", "same_row_as": "First"});
    assert_eq!(tap(&page.0, open).unwrap().node, Some(first));
}

#[test]
fn a_shared_cell_counts_more_than_the_place() {
    // Two cells side by side, each with a title above its button.
    let mut page = Page::new();
    let mut open = Vec::new();
    for (title, left) in [("Tea", 0.0), ("Coffee", 0.5)] {
        let area = Area(left, 0.2, left + 0.5, 0.5);
        let cell = page.top(node(Role::Cell, "", area));
        let title_area = Area(left, 0.2, left + 0.4, 0.45);
        page.add(Some(cell), node(Role::Text, title, title_area));
        let below = Area(left, 0.3, left + 0.4, 0.35);
        open.push(page.add(Some(cell), button("Buy", below)));
    }
    let buy = json!({"label": "Buy", "same_row_as": "Coffee"});
    assert_eq!(tap(&page.0, buy).unwrap().node, Some(open[1]));
}

#[test]
fn the_role_narrows_it_down() {
    let mut page = Page::new();
    page.text("Email", 0.1);
    let mail = page.top(field("Email", "", row(0.2)));
    page.button("Email me", 0.3);
    assert_eq!(code(tap(&page.0, json!("Email"))), "AMBIGUOUS");
    let hit = tap(&page.0, json!({"label": "Email", "role": "text_field"})).unwrap();
    assert_eq!(hit.node, Some(mail));

    let error = tap(&page.0, json!({"label": "Email me", "role": "switch"})).unwrap_err();
    assert_eq!(error.code, "NOT_FOUND");
    assert!(error.message.contains("switch"), "{}", error.message);
    assert_eq!(candidates(&error)[0]["role"], "button");
}

#[test]
fn a_control_without_text_answers_to_what_stands_next_to_it() {
    let mut page = Page::new();
    for (title, top) in [("Dark mode", 0.1), ("Night light", 0.2)] {
        let line = page.top(button("", row(top)));
        page.0.nodes[line].role = Role::Cell;
        page.add(Some(line), node(Role::Text, title, part(top, 0.05, 0.4)));
        page.add(Some(line), switch("", false, part(top, 0.8, 0.95)));
    }
    let row_only = tap(&page.0, json!("Night light")).unwrap();
    assert_eq!((row_only.node, row_only.role), (Some(3), Role::Cell));
    let hit = tap(&page.0, json!({"label": "Night light", "role": "switch"})).unwrap();
    assert_eq!((hit.node, hit.role), (Some(5), Role::Switch));
    assert!(hit.called.contains("Night light"), "{}", hit.called);
}

#[test]
fn nothing_like_it_gives_what_comes_close() {
    let mut page = Page::new();
    page.button("Bluetooth", 0.1);
    page.button("Battery", 0.2);
    page.button("登录", 0.3);
    let error = tap(&page.0, json!("Bluetoth")).unwrap_err();
    assert_eq!(error.code, "NOT_FOUND");
    let list = candidates(&error);
    assert_eq!(list.len(), 1);
    assert_eq!(list[0]["label"], "Bluetooth");
    let error = tap(&page.0, json!("登陆")).unwrap_err();
    assert_eq!(candidates(&error)[0]["label"], "登录");

    let mut page = Page::new();
    for line in 0..9 {
        page.button(&format!("Chapter {line}"), line as f64 * 0.1);
    }
    let error = tap(&page.0, json!("Chapters")).unwrap_err();
    assert_eq!(candidates(&error).len(), 5);
    let error = tap(&page.0, json!("zzz")).unwrap_err();
    assert_eq!(error.data, None);
}

#[test]
fn nothing_is_tapped_on_a_disabled_control() {
    let mut page = Page::new();
    let save = page.button("Save", 0.1);
    page.0.nodes[save].enabled = false;
    let error = tap(&page.0, json!("Save")).unwrap_err();
    assert_eq!(error.code, "INVALID_ARGUMENT");
    assert!(error.message.contains("disabled"), "{}", error.message);

    // Not the card around it either.
    let mut page = Page::new();
    let card = page.top(button("", Area(0.0, 0.1, 1.0, 0.4)));
    page.0.nodes[card].role = Role::Other;
    page.add(Some(card), node(Role::Text, "Tea", part(0.1, 0.1, 0.5)));
    let buy = Node {
        enabled: false,
        ..node(Role::Button, "Buy", part(0.3, 0.1, 0.5))
    };
    page.add(Some(card), buy);
    let error = tap(&page.0, json!("Buy")).unwrap_err();
    assert!(error.message.contains("disabled"), "{}", error.message);

    let mut page = Page::new();
    let mail = page.top(field("Email", "", row(0.1)));
    page.0.nodes[mail].enabled = false;
    assert_eq!(code(tap(&page.0, json!("Email"))), "FIELD_REFUSED");
}

#[test]
fn nothing_is_tapped_outside_the_picture() {
    let mut page = Page::new();
    page.button("Privacy", 1.2);
    page.button("Empty", 0.1);
    page.0.nodes[1].area = Area(0.2, 0.2, 0.2, 0.2);
    let error = tap(&page.0, json!("Privacy")).unwrap_err();
    assert_eq!(error.code, "NOT_FOUND");
    assert!(error.message.contains("below"), "{}", error.message);
    let error = tap(&page.0, json!("Empty")).unwrap_err();
    assert_eq!(error.code, "NOT_FOUND");
}

#[test]
fn what_is_outside_the_picture_does_not_make_it_ambiguous() {
    let mut page = Page::new();
    let here = page.button("Edit", 0.5);
    page.button("Edit", 1.5);
    let cut = page.button("Last", 0.97);
    assert_eq!(tap(&page.0, json!("Edit")).unwrap().node, Some(here));
    // The middle of the part that can be seen.
    let hit = tap(&page.0, json!("Last")).unwrap();
    assert_eq!(hit.node, Some(cut));
    assert!(near(hit.at, (0.5, 0.985)));
}

#[test]
fn the_point_moves_when_another_control_lies_on_the_middle() {
    let mut page = Page::new();
    let card = page.top(button("Card", Area(0.0, 0.2, 1.0, 0.4)));
    let inner = page.add(Some(card), button("Play", Area(0.4, 0.25, 0.6, 0.35)));
    let hit = tap(&page.0, json!("Card")).unwrap();
    assert_eq!(hit.node, Some(card));
    assert!(!(0.4..=0.6).contains(&hit.at.0), "{:?}", hit.at);
    assert!((0.2..=0.4).contains(&hit.at.1));
    let hit = tap(&page.0, json!("Play")).unwrap();
    assert_eq!(hit.node, Some(inner));
    assert!(near(hit.at, (0.5, 0.3)));

    // A button that floats over the end of a row.
    let mut page = Page::new();
    page.button("Row", 0.8);
    page.top(button("+", Area(0.45, 0.78, 0.99, 0.9)));
    let hit = tap(&page.0, json!("Row")).unwrap();
    assert!(hit.at.0 < 0.45, "{:?}", hit.at);
}

#[test]
fn a_wide_switch_is_tapped_where_its_knob_is() {
    let mut page = Page::new();
    page.top(switch("Alarm", true, row(0.2)));
    let hit = tap(&page.0, json!("Alarm")).unwrap();
    assert!(hit.at.0 > 0.85, "{:?}", hit.at);

    // Where the phone says which part is the knob.
    let mut page = Page::new();
    let whole = page.top(switch("Alarm", true, row(0.2)));
    page.add(Some(whole), switch("", true, part(0.2, 0.7, 0.8)));
    let hit = tap(&page.0, json!("Alarm")).unwrap();
    assert_eq!(hit.node, Some(whole));
    assert!(near(hit.at, (0.75, 0.225)));
    page.0.nodes[whole].label = String::new();
    page.add(Some(whole), node(Role::Text, "Alarm", part(0.2, 0.1, 0.3)));
    let hit = tap(&page.0, json!("Alarm")).unwrap();
    assert!(near(hit.at, (0.75, 0.225)));
}

#[test]
fn a_control_under_the_keyboard_is_not_tapped() {
    let mut page = Page::new();
    page.button("Sign up", 0.8);
    page.button("Name", 0.62);
    let keys = page.top(node(Role::Keyboard, "", Area(0.0, 0.65, 1.0, 1.0)));
    page.add(Some(keys), button("q", part(0.7, 0.0, 0.1)));
    let error = tap(&page.0, json!("Sign up")).unwrap_err();
    assert_eq!(error.code, "NOT_FOUND");
    assert!(error.message.contains("keyboard"), "{}", error.message);
    let hit = tap(&page.0, json!("Name")).unwrap();
    assert!(hit.at.1 < 0.65, "{:?}", hit.at);
    // A key is not something that the page says.
    assert_eq!(code(tap(&page.0, json!("q"))), "NOT_FOUND");
}

#[test]
fn a_row_under_the_tab_bar_is_not_tapped() {
    let mut page = Page::new();
    page.button("Row 9", 0.92);
    for (index, tab) in ["Home", "Search", "Me"].into_iter().enumerate() {
        let left = index as f64 / 3.0;
        page.top(button(tab, Area(left, 0.9, left + 1.0 / 3.0, 1.0)));
    }
    let error = tap(&page.0, json!("Row 9")).unwrap_err();
    assert_eq!(error.code, "NOT_FOUND");
    assert!(
        error.message.contains("under “Search”"),
        "{}",
        error.message
    );

    // The part of it that can be seen is fine.
    page.0.nodes[0].area.1 = 0.86;
    let hit = tap(&page.0, json!("Row 9")).unwrap();
    assert!(hit.at.1 < 0.9, "{:?}", hit.at);

    // Something that may be a page of its own is no reason to refuse.
    let mut page = Page::new();
    page.button("Row 9", 0.5);
    page.top(button("", Area(0.0, 0.0, 1.0, 1.0)));
    assert!(tap(&page.0, json!("Row 9")).is_ok());

    // A button that fills its row is the row.
    let mut page = Page::new();
    let line = page.top(button("Alice, 5 minutes ago", row(0.2)));
    page.add(Some(line), button("Open", row(0.2)));
    assert!(tap(&page.0, json!("Alice")).is_ok());
}

#[test]
fn five_thousand_nodes_in_no_time() {
    let tree = long(5000);
    for wanted in [
        "Setting 1249",
        "Setting",
        "Seting 77",
        "A text that is nowhere",
    ] {
        let took = quickest(|| drop(tap(&tree, json!(wanted))));
        assert!(took < LIMIT, "{wanted}: {took:?}");
    }
}

#[test]
fn by_the_id_of_the_developer() {
    let mut page = Page::new();
    let line = page.switch_row("Bluetooth", "", true, 0.1);
    let canvas = page.top(node(Role::Other, "", Area(0.0, 0.3, 1.0, 0.7)));
    page.0.nodes[line + 2].id = Some("bt_switch".into());
    page.0.nodes[canvas].id = Some("canvas".into());
    let hit = tap(&page.0, json!({"id": "bt_switch"})).unwrap();
    assert_eq!((hit.node, hit.role), (Some(line), Role::Switch));
    let hit = tap(&page.0, json!({"id": "canvas"})).unwrap();
    assert!(near(hit.at, (0.5, 0.5)));
    assert_eq!(code(tap(&page.0, json!({"id": "nothing"}))), "NOT_FOUND");

    page.button("A", 0.8);
    page.button("B", 0.9);
    for node in page.0.nodes.iter_mut().rev().take(2) {
        node.id = Some("row".into());
    }
    let error = tap(&page.0, json!({"id": "row"})).unwrap_err();
    assert_eq!(error.code, "AMBIGUOUS");
    assert_eq!(candidates(&error).len(), 2);
}

#[test]
fn a_ref_is_good_until_any_control_differs() {
    let mut page = Page::new();
    page.button("One", 0.1);
    let two = page.button("Two", 0.2);
    let mut seen = Observations::after(0);
    let shown = seen.observe(&page.0, (1080, 2400));
    let id = shown.ok["observation_id"].clone();
    let reference = shown.ok["elements"][1]["ref"].clone();
    let target = Target::parse(&json!({"observation_id": id, "ref": reference})).unwrap();

    // The same screen, read again.
    for node in &mut page.0.nodes {
        node.key.reading += 1;
    }
    let hit = aim(&mut seen, &page.0, &target).unwrap();
    assert_eq!((hit.node, hit.label.as_str()), (Some(two), "Two"));

    page.0.nodes[0].label = "Uno".into();
    let error = aim(&mut seen, &page.0, &target).unwrap_err();
    assert_eq!(error.code, "STALE_REF");
    assert!(error.message.contains("observe"), "{}", error.message);
}

#[test]
fn coordinates_are_good_until_the_phone_turns() {
    let mut page = Page::new();
    page.button("One", 0.1);
    let mut seen = Observations::after(0);
    seen.observe(&page.0, (1080, 2400));
    let point = Target::parse(&json!({"observation_id": "t1", "x": 0.25, "y": 0.13})).unwrap();
    page.0.nodes[0].label = "Uno".into();
    let hit = aim(&mut seen, &page.0, &point).unwrap();
    assert_eq!((hit.at, hit.label.as_str()), ((0.25, 0.13), "Uno"));

    page.0.landscape = true;
    let error = aim(&mut seen, &page.0, &point).unwrap_err();
    assert_eq!(error.code, "STALE_REF");

    // Found in a picture. Only the app knows which way that was.
    let point = Target::parse(&json!({"observation_id": "o3", "x": 0.5, "y": 0.9})).unwrap();
    let hit = aim(&mut seen, &page.0, &point).unwrap();
    assert_eq!((hit.at, hit.node), ((0.5, 0.9), None));
}

#[test]
fn an_observation_that_is_too_old_or_never_was() {
    let mut page = Page::new();
    page.button("0", 0.1);
    let mut seen = Observations::after(0);
    for count in 0..20 {
        page.0.nodes[0].label = count.to_string();
        seen.observe(&page.0, (1080, 2400));
    }
    let mut ask = |id: &str, reference: &str| {
        let target = json!({"observation_id": id, "ref": reference});
        aim(&mut seen, &page.0, &Target::parse(&target).unwrap())
    };
    assert_eq!(code(ask("t1", "e1")), "STALE_REF");
    assert_eq!(code(ask("t99", "e1")), "INVALID_ARGUMENT");
    assert_eq!(code(ask("t20", "e9")), "INVALID_ARGUMENT");
    assert_eq!(code(ask("t20", "7")), "INVALID_ARGUMENT");
    assert!(ask("t20", "e1").is_ok());
}

#[test]
fn whether_it_is_there_does_not_ask_for_one() {
    let mut page = Page::new();
    page.button("Edit", 0.1);
    page.button("Edit", 0.2);
    let save = page.button("Save", 0.3);
    page.0.nodes[save].enabled = false;
    page.button("Below", 1.3);
    let mut seen = Observations::after(0);
    seen.observe(&page.0, (1080, 2400));
    let mut there = |target: Value| {
        let target = Target::parse(&target).unwrap();
        shows(&mut seen, &page.0, &target).unwrap()
    };
    assert!(there(json!("Edit")));
    assert!(there(json!("Save")));
    assert!(!there(json!("Below")));
    assert!(!there(json!("Cancel")));
    assert!(!there(json!({"label": "Edit", "same_row_as": "Cancel"})));
    assert!(!there(json!({"id": "nothing"})));
    assert!(there(json!({"observation_id": "t1", "ref": "e3"})));

    page.0.nodes.remove(save);
    let save = Target::parse(&json!({"observation_id": "t1", "ref": "e3"})).unwrap();
    assert!(!shows(&mut seen, &page.0, &save).unwrap());
    let point = Target::parse(&json!({"observation_id": "t1", "x": 0.5, "y": 0.5})).unwrap();
    assert!(shows(&mut seen, &page.0, &point).is_err());
}

#[test]
fn a_password_is_never_a_candidate_text() {
    let mut page = Page::new();
    let secret = page.top(field("Password", "hunter2", row(0.1)));
    page.0.nodes[secret].password = true;
    let error = tap(&page.0, json!("hunter2")).unwrap_err();
    assert_eq!(error.code, "NOT_FOUND");
    assert_eq!(error.data, None);
}

#[test]
fn a_number_at_the_edge_of_a_segment_does_not_join_two() {
    // As an iPhone names its cells.
    let mut page = Page::new();
    page.button("Chapter 1, 12 pages", 0.1);
    page.button("Chapter 1, notes", 0.2);
    let error = tap(&page.0, json!("Chapter 1")).unwrap_err();
    assert_eq!(error.code, "AMBIGUOUS");
    assert_eq!(candidates(&error).len(), 2);

    let mut page = Page::new();
    let first = page.button("Room 1, 2 people", 0.1);
    page.button("Room 10, 4 people", 0.2);
    let chinese = page.button("第1，2人", 0.3);
    page.button("第1，2人间", 0.4);
    let two_lines = page.button("Gate 7\n8 minutes", 0.5);
    page.button("Gate 78", 0.6);
    for (wanted, node) in [
        ("Room 1", first),
        ("2 people", first),
        ("Room 1, 2 people", first),
        ("Room 1 ， 2 people", first),
        ("2人", chinese),
        ("Gate 7", two_lines),
        ("Gate 7, 8 minutes", two_lines),
    ] {
        assert_eq!(
            tap(&page.0, json!(wanted)).unwrap().node,
            Some(node),
            "{wanted}"
        );
    }

    // The comma of a number has nothing after it.
    let mut page = Page::new();
    let price = page.button("Total 1,234", 0.1);
    page.button("Total 1", 0.2);
    assert_eq!(
        tap(&page.0, json!("Total 1,234")).unwrap().node,
        Some(price)
    );
    assert_eq!(tap(&page.0, json!("Total 1")).unwrap().node, Some(1));
}

#[test]
fn a_card_with_several_lines_is_not_one_row() {
    let mut page = Page::new();
    let card = page.top(node(Role::Cell, "", Area(0.0, 0.1, 1.0, 0.4)));
    let mut edits = Vec::new();
    for (line, title) in ["Notifications", "Sounds", "Privacy"].iter().enumerate() {
        let top = 0.1 + 0.1 * line as f64;
        page.add(Some(card), node(Role::Text, title, part(top, 0.05, 0.4)));
        edits.push(page.add(Some(card), button("Edit", part(top, 0.8, 0.95))));
    }
    let clear = page.add(Some(card), button("Clear", Area(0.8, 0.37, 0.95, 0.4)));
    // The same line of another card does not matter.
    let other = page.top(node(Role::Cell, "", Area(0.0, 0.5, 1.0, 0.6)));
    page.add(Some(other), button("Edit", part(0.5, 0.8, 0.95)));

    let edit = json!({"label": "Edit", "same_row_as": "Sounds"});
    assert_eq!(tap(&page.0, edit).unwrap().node, Some(edits[1]));
    // On no line of its own, but still in the card.
    let target = json!({"label": "Clear", "same_row_as": "Sounds"});
    assert_eq!(tap(&page.0, target).unwrap().node, Some(clear));
}

#[test]
fn coordinates_outlive_the_refs_of_their_observation() {
    let mut page = Page::new();
    page.button("0", 0.1);
    let mut seen = Observations::after(0);
    seen.observe(&page.0, (1080, 2400));
    for count in 1..20 {
        page.0.nodes[0].label = count.to_string();
        seen.observe(&page.0, (1080, 2400));
    }
    let point = json!({"observation_id": "t1", "x": 0.5, "y": 0.13});
    let point = Target::parse(&point).unwrap();
    assert_eq!(aim(&mut seen, &page.0, &point).unwrap().at, (0.5, 0.13));

    page.0.landscape = true;
    let error = aim(&mut seen, &page.0, &point).unwrap_err();
    assert_eq!(error.code, "STALE_REF");
    assert!(error.message.contains("turned"), "{}", error.message);
    page.0.landscape = false;

    // Somebody else had the phone in between.
    seen.forget();
    seen.observe(&page.0, (1080, 2400));
    let error = aim(&mut seen, &page.0, &point).unwrap_err();
    assert_eq!(error.code, "STALE_REF");
    assert!(!error.message.contains("refs"), "{}", error.message);
}

#[test]
fn a_ref_from_before_a_restart_hits_nothing() {
    let page = |labels: [&str; 2]| {
        let mut page = Page::new();
        page.button(labels[0], 0.1);
        page.button(labels[1], 0.2);
        page.0
    };
    let old = Observations::after(100).observe(&page(["Cancel", "Save"]), (1080, 2400));
    let now = page(["Keep", "Delete all"]);
    // Every one starts further on than the last one ended.
    let mut seen = Observations::after(103);
    seen.observe(&now, (1080, 2400));
    let target = json!({"observation_id": old.ok["observation_id"], "ref": "e2"});
    let error = aim(&mut seen, &now, &Target::parse(&target).unwrap()).unwrap_err();
    assert_eq!(error.code, "STALE_REF");
    assert_ne!(Observations::default().keep(&now), "t1");
}

#[test]
fn a_key_that_is_only_a_comma() {
    let mut page = Page::new();
    let comma = page.button(",", 0.1);
    page.button("1", 0.2);
    page.button("Terms, conditions", 0.3);
    for wanted in [",", "，", " , "] {
        assert_eq!(
            tap(&page.0, json!(wanted)).unwrap().node,
            Some(comma),
            "{wanted}"
        );
    }
    // Nothing a person could see is still nothing.
    assert!(Target::parse(&json!("\u{200b}")).is_err());
    assert!(Target::parse(&json!("\n")).is_err());
}

#[test]
fn a_control_without_a_name_in_a_sentence() {
    let mut page = Page::new();
    page.top(node(Role::Text, "Volume", part(0.1, 0.05, 0.3)));
    let knob = page.top(switch("", true, part(0.1, 0.8, 0.95)));
    let target = json!({"label": "Volume", "role": "switch"});
    let hit = tap(&page.0, target.clone()).unwrap();
    assert_eq!(hit.called, "the switch next to “Volume”");
    page.0.nodes[knob].enabled = false;
    let error = tap(&page.0, target).unwrap_err();
    let start = "The switch next to “Volume” is disabled";
    assert!(error.message.starts_with(start), "{}", error.message);
}

/// Whatever is behind something that covers the page, a finger there is on what lies on top of it.
#[test]
fn a_button_on_top_of_a_backdrop_is_not_taken_for_the_row_under_it() {
    let sheet = |buttons: &[&str]| {
        let mut page = Page::new();
        page.button("Row 6", 0.5);
        page.top(button("", Area(0.0, 0.0, 1.0, 1.0)));
        page.top(button("", Area(0.0, 0.46, 1.0, 0.8)));
        for (line, label) in buttons.iter().enumerate() {
            let top = 0.48 + 0.12 * line as f64;
            page.top(button(label, Area(0.2, top, 0.8, top + 0.1)));
        }
        page.0
    };
    let error = tap(&sheet(&["Delete all", "Cancel"]), json!("Row 6")).unwrap_err();
    assert_eq!(error.code, "NOT_FOUND");
    let under = "is under “Delete all” (button)";
    assert!(error.message.contains(under), "{}", error.message);
    // Such a row has no place to tap in the list either.
    let shown = Observations::after(0).observe(&sheet(&["Delete all"]), (1080, 2400));
    let line = shown.text.lines().find(|line| line.contains("“Row 6”"));
    assert!(line.unwrap().ends_with("under another control"), "{line:?}");
}

/// Rows with a name and a button that is the same in each of them.
fn people(names: &[&str], action: &str) -> Page {
    let mut page = Page::new();
    for (line, name) in names.iter().enumerate() {
        page.row_with_button(name, action, 0.1 + 0.1 * line as f64);
    }
    page
}

#[test]
fn a_row_with_a_longer_number_is_another_row() {
    let delete = |row: &str| json!({"label": "Delete", "same_row_as": row});
    for (there, wanted) in [
        ("Item 12", "Item 1"),
        ("Item 12", "2"),
        ("Total 1,234", "Total 1"),
        ("Version 2.10", "Version 2"),
        ("第12章", "第1"),
    ] {
        let page = people(&["Welcome", there], "Delete");
        let error = tap(&page.0, delete(wanted)).unwrap_err();
        assert_eq!(error.code, "NOT_FOUND", "{wanted}");
        let why = format!("Nothing on the screen says “{wanted}”");
        assert!(error.message.starts_with(&why), "{}", error.message);
    }
    // What it may have been meant is told, and the right one is found next to it.
    let page = people(&["Item 12", "Item 1"], "Delete");
    let hit = tap(&page.0, delete("Item 1")).unwrap();
    assert!(near(hit.at, (0.875, 0.225)), "{:?}", hit.at);
    let error = tap(&people(&["Item 12"], "Delete").0, delete("Item 1")).unwrap_err();
    assert_eq!(candidates(&error)[0]["label"], "Item 12");
    // The end of a sentence is no number.
    let page = people(&["This is step 1.", "Step 12"], "Delete");
    assert!(tap(&page.0, delete("step 1")).is_ok());
}

/// “Sam” is in “Samantha” too, and nobody but the agent knows whether she was meant.
#[test]
fn a_row_that_says_more_than_that_is_named() {
    let delete = |row: &str| json!({"label": "Delete", "same_row_as": row});
    let page = people(&["Samantha", "Bert, 5 minutes ago"], "Delete");
    let hit = tap(&page.0, delete("Sam")).unwrap();
    let row = "“Delete” (button) in the row of “Samantha” (cell)";
    assert_eq!((hit.called.as_str(), hit.label.as_str()), (row, "Delete"));
    for exactly in ["samantha", "Bert", "Bert, 5 minutes ago"] {
        let hit = tap(&page.0, delete(exactly)).unwrap();
        assert_eq!(hit.called, "“Delete” (button)", "{exactly}");
    }
    // Of several the one that is next to it.
    let page = people(&["Samuel", "Samantha"], "Delete");
    let mut page = page.0;
    page.nodes.truncate(5);
    let hit = tap(&page, delete("Sam")).unwrap();
    assert!(hit.called.ends_with("“Samuel” (cell)"), "{}", hit.called);
    // It is told with a refusal too.
    page.nodes[2].enabled = false;
    let error = tap(&page, delete("Sam")).unwrap_err();
    let start = "“Delete” (button) in the row of “Samuel” (cell) is disabled";
    assert!(error.message.starts_with(start), "{}", error.message);
}

/// A card with a title, a line below it and a button at its end.
fn card(role: Role, title: &str, note: &str, action: &str) -> (Tree, usize) {
    let mut page = Page::new();
    let card = page.top(Node {
        clickable: role == Role::Cell,
        ..node(role, "", Area(0.0, 0.1, 1.0, 0.4))
    });
    page.add(Some(card), node(Role::Text, title, part(0.1, 0.05, 0.4)));
    page.add(Some(card), node(Role::Text, note, part(0.1, 0.5, 0.9)));
    let button = page.add(Some(card), button(action, part(0.3, 0.6, 0.9)));
    (page.0, button)
}

#[test]
fn in_a_row_the_same_text_comes_first_too() {
    let (page, open) = card(Role::Cell, "OpenTable", "Restaurants", "Open");
    let target = json!({"label": "Open", "same_row_as": "OpenTable"});
    assert_eq!(tap(&page, target).unwrap().node, Some(open));
    let (page, edit) = card(Role::Cell, "Report", "Edited 2h ago", "Edit");
    let target = json!({"label": "Edit", "same_row_as": "Report"});
    assert_eq!(tap(&page, target).unwrap().node, Some(edit));

    // But not that of the cell beside it.
    let mut page = Page::new();
    let mut buy = Vec::new();
    for (title, action, left) in [("Tea", "Buy now", 0.0), ("Coffee", "Buy", 0.5)] {
        let cell = page.top(node(Role::Cell, "", Area(left, 0.2, left + 0.5, 0.3)));
        let below = |top: f64| Area(left, top, left + 0.4, top + 0.04);
        page.add(Some(cell), node(Role::Text, title, below(0.2)));
        buy.push(page.add(Some(cell), button(action, below(0.25))));
    }
    let target = json!({"label": "Buy", "same_row_as": "Tea"});
    assert_eq!(tap(&page.0, target).unwrap().node, Some(buy[0]));
}

/// The agent said “OpenTable” to tell the row, so “Open” is something else in it.
#[test]
fn what_names_the_row_is_not_what_is_looked_for_in_it() {
    // Without cells only what stands on one line is known to be a row.
    let (page, _) = card(Role::Other, "OpenTable", "Restaurants", "Open");
    let target = json!({"label": "Open", "same_row_as": "OpenTable"});
    let error = tap(&page, target).unwrap_err();
    assert_eq!(error.code, "NOT_FOUND");
    assert_eq!(candidates(&error)[0]["label"], "Open");

    let mut page = Page::new();
    page.text("Alice", 0.1);
    let call = page.button("Call Alice", 0.2);
    let target = json!({"label": "Call", "same_row_as": "Call Alice"});
    assert_eq!(code(tap(&page.0, target)), "NOT_FOUND");
    // A button that names the row by itself is in it.
    page.0.nodes.remove(0);
    let target = json!({"label": "Call", "same_row_as": "Alice"});
    assert_eq!(tap(&page.0, target).unwrap().node, Some(call - 1));
    let target = json!({"label": "Call Alice", "same_row_as": "Call Alice"});
    assert!(tap(&page.0, target).is_ok());
}

fn into(caption: &str) -> Value {
    json!({"label": caption, "role": "text_field"})
}

#[test]
fn a_caption_means_the_field_next_to_it_whatever_else_is_there() {
    let caption = |page: &mut Page| page.top(node(Role::Text, "Email", Area(0.05, 0.1, 0.3, 0.13)));
    let below = Area(0.05, 0.14, 0.7, 0.19);
    // What the field asks for is an example.
    let mut page = Page::new();
    caption(&mut page);
    let mail = page.top(field("you@example.com", "", below));
    assert_eq!(tap(&page.0, into("Email")).unwrap().node, Some(mail));
    // As some apps give it.
    page.0.nodes[mail].label = "you@example.com".into();
    assert_eq!(tap(&page.0, into("Email")).unwrap().node, Some(mail));
    // A button on its line is no caption.
    let mut page = Page::new();
    caption(&mut page);
    let mail = page.top(field("", "", below));
    page.top(button("Clear", Area(0.75, 0.14, 0.95, 0.19)));
    assert_eq!(tap(&page.0, into("Email")).unwrap().node, Some(mail));
    page.0.nodes[mail].hint = Some("you@example.com".into());
    assert_eq!(tap(&page.0, into("Email")).unwrap().node, Some(mail));
    assert_eq!(code(tap(&page.0, into("Clear"))), "NOT_FOUND");
}

#[test]
fn a_field_with_a_name_does_not_answer_to_its_neighbours() {
    let mut page = Page::new();
    page.text("We never share your email", 0.1);
    let named = Node {
        label: "Password".into(),
        ..field("", "", row(0.17))
    };
    page.top(named);
    assert_eq!(code(tap(&page.0, into("email"))), "NOT_FOUND");
    // Two that a person could mean are two.
    let mut page = Page::new();
    page.text("Email", 0.1);
    page.top(field("you@example.com", "", row(0.17)));
    page.top(field("Email", "", row(0.5)));
    assert_eq!(code(tap(&page.0, into("Email"))), "AMBIGUOUS");
}

/// What is typed there may be a secret, so a word in a sentence above a field that says something else is not enough.
#[test]
fn a_sentence_above_a_field_is_not_its_caption() {
    let under = |text: &str, hint: &str| {
        let mut page = Page::new();
        page.text(text, 0.1);
        page.top(field(hint, "", row(0.17)));
        page.0
    };
    let reset = "Enter your email and we will send you a link to reset your password";
    let wrong = "Please enter a valid email";
    for (page, wanted) in [
        (under(reset, "Email or phone"), "password"),
        (under(wrong, "Password"), "valid email"),
        (under("Email address", "you@example.com"), "address"),
    ] {
        let error = tap(&page, into(wanted)).unwrap_err();
        assert_eq!(error.code, "NOT_FOUND", "{wanted}: {}", error.message);
    }
    // Signs around a caption are not a part of it, and a whole sentence can be one.
    for (caption, wanted) in [
        ("Password *", "Password"),
        ("Password:", "password"),
        ("Password:", "Password:"),
        ("What is your name?", "What is your name?"),
        ("Password, required", "Password"),
    ] {
        let page = under(caption, "8 characters or more");
        let hit = tap(&page, into(wanted));
        assert!(hit.is_ok_and(|hit| hit.node == Some(1)), "{caption}");
    }
}

/// Whether `reference` of `before` is gone from `now`.
fn gone(before: &Tree, reference: &str, now: &Tree) -> bool {
    let mut seen = Observations::after(0);
    seen.observe(before, (1080, 2400));
    let target = json!({"observation_id": "t1", "ref": reference});
    is_gone(&mut seen, now, &Target::parse(&target).unwrap()).unwrap()
}

#[test]
fn a_control_that_counts_on_is_not_gone() {
    let upload = |texts: &[&str]| {
        let mut page = Page::new();
        page.text("Files", 0.0);
        for (line, text) in texts.iter().enumerate() {
            page.text(text, 0.1 + 0.1 * line as f64);
        }
        page.button("Cancel", 0.9);
        page.0
    };
    let before = upload(&["Uploading 12%"]);
    assert!(!gone(&before, "e2", &upload(&["Uploading 13%"])));
    assert!(!gone(&before, "e2", &upload(&["Photo", "Uploading 100%"])));
    assert!(gone(&before, "e2", &upload(&[])));
    // Something else in its place is not what the agent waits for.
    assert!(gone(&before, "e2", &upload(&["Done"])));
    // What is counted may change along with the number.
    for (was, is) in [
        ("900 KB of 3 MB", "1.2 MB of 3 MB"),
        ("2 minutes left", "1 minute left"),
        ("Uploading, 59 sec", "Uploading, 1 min"),
        ("1 h 2 min left", "59 min left"),
        ("(12 MB/s)", "(900 kB/s)"),
        ("3 files left", "1 file left"),
        ("剩余59秒", "剩余 2 分钟"),
    ] {
        assert!(!gone(&upload(&[was]), "e2", &upload(&[is])), "{is}");
    }
    // Other words are the end of it, whatever they count.
    for (was, is) in [
        ("Uploading 100%", "Uploaded 3 files"),
        ("Uploading 3 photos", "3 photos uploaded"),
        ("2 min left", "Finished at 12:31"),
        ("2 eggs", "3 tomatoes"),
        ("Step 1 Address", "Step 2 Payment"),
    ] {
        assert!(gone(&upload(&[was]), "e2", &upload(&[is])), "{is}");
    }
    let many = |done: usize| {
        let texts: Vec<String> = (0..7).map(|n| format!("{n}{n} {done}%")).collect();
        upload(&texts.iter().map(String::as_str).collect::<Vec<&str>>())
    };
    assert!(!gone(&many(12), "e4", &many(13)));
    let mut elsewhere = before.clone();
    elsewhere.app = Some(app("Mail"));
    assert!(gone(&before, "e2", &elsewhere));
}

#[test]
fn a_twin_that_stays_does_not_stand_in_for_the_one_that_went() {
    let before = people(&["Alice", "Bert"], "Remove").0;
    let without = |name: &str| {
        let names: Vec<&str> = ["Alice", "Bert"]
            .into_iter()
            .filter(|one| *one != name)
            .collect();
        people(&names, "Remove").0
    };
    assert!(gone(&before, "e4", &without("Bert")));
    assert!(!gone(&before, "e4", &without("Alice")));
    assert!(!gone(&before, "e2", &without("Bert")));
    assert!(gone(&before, "e2", &without("Alice")));
    // The next row of a longer list has come in its place.
    assert!(gone(&before, "e4", &people(&["Alice", "Carl"], "Remove").0));
    // There a number is the name of a row, and here it counts.
    let items = people(&["Item 1", "Item 2", "Item 3"], "Remove").0;
    let now = people(&["Item 1", "Item 3", "Item 4"], "Remove").0;
    assert!(gone(&items, "e4", &now) && gone(&items, "e3", &now));
    assert!(!gone(&items, "e6", &now) && !gone(&items, "e5", &now));
    let before = people(&["a.jpg, 12%", "b.jpg, 40%"], "Cancel").0;
    let now = people(&["b.jpg, 41%"], "Cancel").0;
    assert!(gone(&before, "e2", &now) && !gone(&before, "e4", &now));
    // Nothing tells which of these went, so nobody says that it was this one.
    let twins = |count: usize| {
        let mut page = Page::new();
        for line in 0..count {
            page.button("Remove", 0.1 * line as f64);
        }
        page.0
    };
    assert!(!gone(&twins(3), "e3", &twins(2)));
    assert!(gone(&twins(3), "e3", &twins(0)));
}

/// `scroll` stops at the place of a ref, so that must not be the one in another row.
#[test]
fn a_ref_of_one_of_several_is_found_by_its_row() {
    let mut seen = Observations::after(0);
    seen.observe(&people(&["Alice", "Bert"], "Remove").0, (1080, 2400));
    let target = json!({"observation_id": "t1", "ref": "e4"});
    let target = Target::parse(&target).unwrap();
    let now = people(&["Alice", "Carl"], "Remove").0;
    assert!(!shows(&mut seen, &now, &target).unwrap());
    assert!(places(&seen, &now, &target).is_empty());
    let now = people(&["Alice", "Carl", "Bert"], "Remove").0;
    assert!(shows(&mut seen, &now, &target).unwrap());
    let places = places(&seen, &now, &target);
    assert_eq!(places.len(), 1);
    assert!(near(places[0].at, (0.875, 0.325)), "{places:?}");
}
