use mirror_input::{Area, Node, Role, Tree};
use serde_json::{Value, json};

use super::super::find::{self, Target};
use super::super::sample::*;
use super::*;

const SIZE: (u32, u32) = (1080, 2400);

fn observe(tree: &Tree) -> Shown {
    Observations::after(0).observe(tree, SIZE)
}

fn labels(shown: &Shown) -> Vec<&str> {
    let elements = shown.ok["elements"].as_array().unwrap();
    elements
        .iter()
        .map(|one| one["label"].as_str().unwrap())
        .collect()
}

/// Without the head line.
fn lines(shown: &Shown) -> Vec<&str> {
    shown.text.lines().skip(1).collect()
}

fn settings() -> Page {
    let mut page = Page::new();
    page.text("Settings", 0.05);
    page.top(field("Search", "", row(0.15)));
    page.switch_row("蓝牙", "已连接", true, 0.25);
    let save = page.button("Save", 0.35);
    page.0.nodes[save].enabled = false;
    page
}

#[test]
fn the_result_has_the_shape_of_the_contract() {
    let mut page = settings();
    page.0.nodes[1].id = Some("search".into());
    let shown = observe(&page.0);
    assert_eq!(shown.ok["observation_id"], "t1");
    assert_eq!(shown.ok["source"], "tree");
    assert_eq!(shown.ok["complete"], true);
    assert_eq!(
        shown.ok["app"],
        json!({"name": "Settings", "id": "com.example.settings"})
    );
    assert_eq!(
        shown.ok["screen"],
        json!({"width": 1080, "height": 2400, "orientation": "portrait"})
    );
    let elements = shown.ok["elements"].as_array().unwrap();
    assert_eq!(
        elements[1],
        json!({"ref": "e2", "label": "Search", "role": "text_field", "id": "search",
            "box": [0.0, 0.15, 1.0, 0.21], "tap_point": [0.5, 0.18], "enabled": true})
    );
    assert_eq!(elements[2]["label"], "蓝牙, 已连接");
    assert_eq!(elements[2]["role"], "switch");
    assert_eq!(elements[2]["checked"], true);
    assert_eq!(elements[3]["enabled"], false);
    // What the phone does not say is not there.
    assert_eq!(elements[3].get("checked"), None);
    assert_eq!(elements[3].get("value"), None);
    assert_eq!(elements[3].get("id"), None);
}

#[test]
fn the_text_has_one_line_for_every_control() {
    let shown = observe(&settings().0);
    let head = shown.text.lines().next().unwrap();
    for word in [
        "t1",
        "Settings",
        "com.example.settings",
        "portrait",
        "1080",
        "complete",
        "4 controls",
    ] {
        assert!(head.contains(word), "{word} in {head}");
    }
    assert!(!head.contains("not complete"));
    assert_eq!(
        lines(&shown)[..4],
        [
            "e1 text “Settings” (0.5, 0.08)",
            "e2 text_field “Search” empty (0.5, 0.18)",
            "e3 switch “蓝牙, 已连接” on (0.5, 0.28)",
            "e4 button “Save” disabled (0.5, 0.38)",
        ]
    );
}

#[test]
fn a_field_that_is_called_what_it_holds_is_not_empty() {
    let mut page = Page::new();
    let mut display = field("", "12", row(0.1));
    display.label = "12".into();
    page.top(display);
    let shown = observe(&page.0);
    assert_eq!(lines(&shown)[..1], ["e1 text_field “12” (0.5, 0.13)"]);
}

#[test]
fn the_home_screen_and_the_other_direction() {
    let mut page = Page::new();
    page.button("Phone", 0.1);
    page.0.app = None;
    page.0.landscape = true;
    let shown = observe(&page.0);
    assert_eq!(shown.ok.get("app"), None);
    assert_eq!(shown.ok["screen"]["orientation"], "landscape");
    let head = shown.text.lines().next().unwrap();
    assert!(
        head.contains("home screen") && head.contains("landscape"),
        "{head}"
    );
}

#[test]
fn containers_and_repeated_texts_are_left_out() {
    let mut page = Page::new();
    // As an iPhone names its windows.
    let window = page.top(node(Role::Other, "Settings", Area(0.0, 0.0, 1.0, 1.0)));
    let bar = page.add(Some(window), node(Role::Other, "Settings", row(0.05)));
    page.add(
        Some(bar),
        node(Role::Text, "Settings", part(0.05, 0.4, 0.6)),
    );
    let list = page.add(Some(window), node(Role::List, "", Area(0.0, 0.1, 1.0, 0.9)));
    let wifi = page.add(Some(list), button("Wi-Fi, MyNet", row(0.1)));
    page.add(Some(wifi), node(Role::Text, "Wi-Fi", part(0.1, 0.1, 0.3)));
    page.add(Some(wifi), node(Role::Text, "MyNet", part(0.1, 0.6, 0.8)));
    let holder = page.add(Some(list), node(Role::Other, "", row(0.2)));
    page.add(Some(holder), node(Role::Image, "", part(0.2, 0.1, 0.2)));
    page.add(Some(holder), button("General", row(0.2)));
    assert_eq!(
        labels(&observe(&page.0)),
        ["Settings", "Wi-Fi, MyNet", "General"]
    );
}

#[test]
fn texts_on_a_page_that_reacts_everywhere_stay_apart() {
    let mut page = Page::new();
    let all = page.top(button("", Area(0.0, 0.0, 1.0, 1.0)));
    page.0.nodes[all].role = Role::Other;
    page.add(Some(all), node(Role::Text, "Title", row(0.1)));
    page.add(Some(all), node(Role::Text, "Body", row(0.3)));
    assert_eq!(labels(&observe(&page.0)), ["Title", "Body"]);
}

#[test]
fn a_control_without_a_name_says_what_is_next_to_it() {
    let mut page = Page::new();
    page.top(node(Role::Text, "Volume", part(0.1, 0.05, 0.3)));
    page.top(Node {
        value: Some("30%".into()),
        ..node(Role::Slider, "", part(0.1, 0.4, 0.9))
    });
    page.top(Node {
        id: Some("fab_add".into()),
        ..button("", Area(0.8, 0.8, 0.95, 0.88))
    });
    let shown = observe(&page.0);
    assert_eq!(labels(&shown), ["Volume", "", ""]);
    let lines = lines(&shown);
    assert_eq!(lines[1], "e2 slider next to “Volume” = “30%” (0.65, 0.125)");
    assert_eq!(lines[2], "e3 button id fab_add (0.875, 0.84)");
}

#[test]
fn every_label_can_be_used_to_tap_it() {
    let mut page = settings();
    page.row_with_button("Alice\n5 minutes ago", "Call Alice", 0.45);
    page.button("Wi-Fi，家里", 0.55);
    page.button("Chapter 1, 12 pages", 0.72);
    page.button(",", 0.79);
    page.button(&"A very long sentence. ".repeat(30), 0.65);
    let shown = observe(&page.0);
    for (index, label) in labels(&shown).into_iter().enumerate() {
        // As it is in the result, and as it is in the text.
        let line = lines(&shown)[index];
        let quoted = line.split_once('“').unwrap().1.rsplit_once('”').unwrap().0;
        for text in [label, quoted] {
            let target = Target::parse(&json!(text)).unwrap();
            let screen = Screen::of(&page.0);
            let node = match find::aim(&mut Observations::default(), &page.0, &target) {
                Ok(hit) => hit.node.unwrap(),
                // It is the disabled one, and that is known only after it was found.
                Err(error) if error.message.contains("disabled") => 6,
                Err(error) => panic!("{text}: {error:?}"),
            };
            assert_eq!(screen.owner(node), Some(index), "{text}");
        }
    }
}

#[test]
fn the_number_of_a_switch_is_not_a_content() {
    let mut page = Page::new();
    let knob = page.top(switch("Alarm", true, part(0.1, 0.8, 0.9)));
    page.0.nodes[knob].value = Some("1".into());
    assert_eq!(
        lines(&observe(&page.0))[0],
        "e1 switch “Alarm” on (0.85, 0.125)"
    );
}

#[test]
fn a_password_never_shows() {
    let mut page = Page::new();
    let secret = page.top(field("Password", "hunter2", row(0.1)));
    page.0.nodes[secret].password = true;
    let shown = observe(&page.0);
    assert_eq!(shown.ok["elements"][0].get("value"), None);
    assert!(!shown.text.contains("hunter2") && !shown.ok.to_string().contains("hunter2"));
    assert!(lines(&shown)[0].contains("password"), "{}", shown.text);
}

#[test]
fn the_keyboard_is_one_control() {
    let mut page = Page::new();
    page.top(Node {
        focused: true,
        ..field("Name", "Basil", row(0.1))
    });
    page.button("Under it", 0.7);
    let keys = page.top(node(Role::Keyboard, "", Area(0.0, 0.6, 1.0, 1.0)));
    for (index, key) in ["q", "w", "e"].into_iter().enumerate() {
        let left = index as f64 * 0.1;
        page.add(Some(keys), button(key, part(0.6, left, left + 0.1)));
    }
    page.button("Next keyboard", 0.9);
    let shown = observe(&page.0);
    let lines = lines(&shown);
    assert_eq!(
        lines[0],
        "e1 text_field “Name” = “Basil” focused (0.5, 0.13)"
    );
    assert!(
        lines[1].starts_with("e2 ") && lines[1].contains("under the keyboard"),
        "{}",
        lines[1]
    );
    assert_eq!(shown.ok["elements"][1].get("tap_point"), None);
    assert!(lines[2].starts_with("e3 keyboard"), "{}", lines[2]);
    assert_eq!(lines[3], "e4 button “Next keyboard” (0.5, 0.93)");
}

#[test]
fn half_a_reading_says_so() {
    let mut page = Page::new();
    page.button("One", 0.1);
    page.0.complete = false;
    let shown = observe(&page.0);
    assert_eq!(shown.ok["complete"], false);
    assert!(
        shown.text.lines().next().unwrap().contains("not complete"),
        "{}",
        shown.text
    );
}

#[test]
fn a_long_list_is_cut_and_says_how_much_is_missing() {
    let mut page = Page::new();
    for line in 0..450 {
        page.button(&format!("Item {line}"), line as f64 * 0.002);
    }
    for line in 0..7 {
        page.button(&format!("Below {line}"), 1.1 + line as f64);
    }
    let shown = observe(&page.0);
    assert_eq!(shown.ok["elements"].as_array().unwrap().len(), 400);
    assert_eq!(shown.ok["complete"], false);
    let controls = shown.text.lines().filter(|line| line.contains("“Item"));
    assert_eq!(controls.count(), 400);
    assert!(
        shown.text.contains("50 more controls were left out"),
        "{}",
        shown.text
    );
    assert!(shown.text.contains("7 more"), "{}", shown.text);
    assert!(!shown.text.contains("Below"));
}

#[test]
fn a_label_with_several_lines_stays_on_one() {
    let mut page = Page::new();
    page.button("Alice\n5 minutes ago", 0.1);
    page.button(&"long ".repeat(200), 0.2);
    let shown = observe(&page.0);
    let lines = lines(&shown);
    assert!(lines[0].contains("“Alice, 5 minutes ago”"), "{}", lines[0]);
    assert!(
        lines[1].chars().count() < 350 && lines[1].contains('…'),
        "{}",
        lines[1]
    );
}

#[test]
fn areas_without_a_control() {
    let mut page = Page::new();
    page.button("Top", 0.0);
    page.button("Bottom", 0.94);
    // A drawing says nothing about what is in it, with a name or without.
    page.top(node(Role::Image, "Canvas", Area(0.0, 0.06, 1.0, 0.5)));
    let shown = observe(&page.0);
    let areas: Vec<Area> = serde_json::from_value(shown.ok["uncovered"].clone()).unwrap();
    assert_eq!(areas.len(), 1);
    let Area(left, top, right, bottom) = areas[0];
    assert_eq!((left, right), (0.0, 1.0));
    assert!((0.06..0.09).contains(&top) && (0.91..=0.94).contains(&bottom));
    let last = shown.text.lines().last().unwrap();
    assert!(
        last.contains("No control") && last.contains(&top.to_string()),
        "{last}"
    );

    let mut full = Page::new();
    for line in 0..16 {
        full.button(&line.to_string(), line as f64 * 0.0625);
    }
    let shown = observe(&full.0);
    assert_eq!(shown.ok["uncovered"], json!([]));
    assert!(!shown.text.contains("No control"));
    // Nothing at all: the whole picture.
    let shown = observe(&Page::new().0);
    assert_eq!(shown.ok["uncovered"], json!([[0.0, 0.0, 1.0, 1.0]]));
}

#[test]
fn small_gaps_are_not_areas_and_there_are_at_most_five() {
    let mut page = Page::new();
    // Eight free columns of 8 % and more, between narrow texts.
    for column in 0..7 {
        let left = 0.12 + column as f64 * 0.125;
        page.top(node(Role::Text, "|", Area(left, 0.0, left + 0.004, 1.0)));
    }
    let areas = observe(&page.0).ok["uncovered"].as_array().unwrap().len();
    assert_eq!(areas, 5);

    let mut page = Page::new();
    for line in 0..15 {
        page.button("Row", line as f64 * 0.0665 + 0.0065);
    }
    assert_eq!(observe(&page.0).ok["uncovered"], json!([]));
}

#[test]
fn the_same_screen_keeps_its_id() {
    let mut page = settings();
    let mut seen = Observations::after(0);
    let id = |shown: Shown| shown.ok["observation_id"].clone();
    assert_eq!(id(seen.observe(&page.0, SIZE)), "t1");
    page.0.nodes[0].key.reading = 9;
    assert_eq!(id(seen.observe(&page.0, SIZE)), "t1");
    page.0.nodes[0].label = "More".into();
    assert_eq!(id(seen.observe(&page.0, SIZE)), "t2");
    // Numbers are never used again: an old ref must not fit a new screen.
    seen.forget();
    assert_eq!(id(seen.observe(&page.0, SIZE)), "t3");
}

#[test]
fn a_broken_tree_does_not_break_anything() {
    let mut page = Page::new();
    page.add(Some(7), button("Odd", Area(f64::NAN, 0.1, 1.0, 0.2)));
    page.add(Some(1), button("Self", row(0.1)));
    let shown = observe(&page.0);
    assert_eq!(labels(&shown), ["Self"]);
}

#[test]
fn five_thousand_nodes_in_no_time() {
    let tree = long(5000);
    let mut deep = Page::new();
    let mut parent = None;
    for depth in 0..5000 {
        let node = button(&format!("Level {}", depth / 2), Area(0.0, 0.0, 1.0, 1.0));
        parent = Some(deep.add(parent, node));
    }
    for tree in [&tree, &deep.0] {
        let took = quickest(|| drop(observe(tree)));
        assert!(took < LIMIT, "{took:?}");
    }
}

/// However fast an agent is, the next helper starts behind all ids of this one.
#[test]
fn a_new_helper_gives_no_id_a_second_time() {
    let begin = Duration::from_secs(1_800_000_000);
    let first = first_id(begin);
    for seconds in [1, 60, 3600] {
        let next = first_id(begin + Duration::from_secs(seconds));
        // Nobody looks at a phone more often than that.
        assert!(next >= first + 9 * seconds, "{seconds} s");
    }
}

#[test]
fn values_and_states() {
    let mut page = Page::new();
    page.top(Node {
        checked: Some(true),
        ..button("Home", row(0.1))
    });
    page.0.nodes[0].role = Role::Tab;
    page.top(Node {
        checked: Some(false),
        ..node(Role::Checkbox, "Remember me", row(0.2))
    });
    page.top(Node {
        value: Some("40%".into()),
        ..node(Role::Progress, "", row(0.3))
    });
    let shown = observe(&page.0);
    assert_eq!(
        lines(&shown)[..3],
        [
            "e1 tab “Home” selected (0.5, 0.13)",
            "e2 checkbox “Remember me” off (0.5, 0.23)",
            "e3 progress = “40%” (0.5, 0.33)",
        ]
    );
    let checked: Vec<&Value> = shown.ok["elements"]
        .as_array()
        .unwrap()
        .iter()
        .map(|one| &one["checked"])
        .collect();
    assert_eq!(checked, [&json!(true), &json!(false), &json!(null)]);
}
