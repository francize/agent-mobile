use super::*;

fn dictionary(entries: &[(&str, Value)]) -> Value {
    let entries = entries.iter();
    let all: Dictionary = entries
        .map(|(key, value)| ((*key).to_owned(), value.clone()))
        .collect();
    all.into()
}

fn app(id: &str, name: &str, kind: &str, more: &[(&str, Value)]) -> Value {
    let mut entries = vec![
        (ID, id.into()),
        ("CFBundleDisplayName", name.into()),
        ("ApplicationType", kind.into()),
    ];
    entries.extend_from_slice(more);
    dictionary(&entries)
}

fn names(entries: &[Value], home: &[(&str, &str)]) -> Vec<String> {
    let home = home.iter().map(|(id, name)| ((*id).into(), (*name).into()));
    let apps = with_icon(entries, &home.collect());
    apps.into_iter().map(|app| app.name).collect()
}

/// An App Clip has no icon, but its id is enough to name it.
#[test]
fn an_app_can_be_found_with_or_without_an_icon() {
    let clip = app(
        "com.example.clip",
        "Clip",
        "User",
        &[("IsAppClip", true.into())],
    );
    let maps = app("com.example.maps", "Maps", "System", &[]);
    let home = HashMap::from([("com.example.maps".to_owned(), "地图".to_owned())]);
    let name = |entry: &Value| {
        let found = read_entry(entry.as_dictionary().unwrap()).ok_or(AppsError::NoSuchApp);
        let app = if_installed(found, &home).unwrap().unwrap();
        app.name
    };
    assert_eq!(with_icon(std::slice::from_ref(&clip), &home), []);
    assert_eq!(name(&clip), "Clip");
    assert_eq!(name(&maps), "地图");
    assert_eq!(if_installed(Err(AppsError::NoSuchApp), &home), Ok(None));
    let lost = if_installed(Err(AppsError::NotConnected), &home);
    assert_eq!(lost, Err(AppsError::NotConnected));
}

#[test]
fn apps_have_their_name_id_version_and_origin() {
    let entries = [
        app(
            "com.example.basil",
            "Basil",
            "User",
            &[
                ("CFBundleShortVersionString", "1.2".into()),
                ("CFBundleVersion", "77".into()),
            ],
        ),
        app(
            "com.example.settings",
            "Settings",
            "System",
            &[("CFBundleVersion", "9".into())],
        ),
    ];
    let found = with_icon(&entries, &HashMap::new());
    let expected = [
        ("Basil", "com.example.basil", "1.2", false),
        ("Settings", "com.example.settings", "9", true),
    ];
    let expected = expected.map(|(name, id, version, system)| AppInfo {
        name: name.into(),
        id: id.into(),
        version: Some(version.into()),
        system,
    });
    assert_eq!(found, expected);
}

#[test]
fn the_list_is_sorted_like_a_person_would() {
    let entries = ["b", "Zoo", "apple", "Basil"].map(|name| app(name, name, "User", &[]));
    assert_eq!(names(&entries, &[]), ["apple", "b", "Basil", "Zoo"]);
}

#[test]
fn apps_without_an_icon_are_left_out() {
    let hidden = Value::Array(vec!["other".into(), "hidden".into()]);
    let visible = Value::Array(vec!["other".into()]);
    let entries = [
        app("1", "Maps", "System", &[("SBAppTags", visible)]),
        app("2", "Daemon", "System", &[("SBAppTags", hidden)]),
        app("3", "Lab", "Internal", &[]),
        app("4", "Clip", "User", &[("IsAppClip", true.into())]),
    ];
    assert_eq!(names(&entries, &[]), ["Maps"]);
    // Whatever is on the home screen has an icon.
    assert_eq!(names(&entries, &[("2", "Daemon")]), ["Daemon", "Maps"]);
}

#[test]
fn the_home_screen_knows_the_translated_name() {
    let entries = [
        app("com.example.settings", "Settings", "System", &[]),
        app("com.example.basil", "Basil", "User", &[]),
    ];
    let home = [
        ("com.example.settings", "设置"),
        ("com.example.gone", "Gone"),
    ];
    assert_eq!(names(&entries, &home), ["Basil", "设置"]);
}

#[test]
fn names_come_from_pages_folders_and_the_dock() {
    let icon = |id: &str, name: &str| {
        dictionary(&[
            ("bundleIdentifier", id.into()),
            ("displayName", name.into()),
        ])
    };
    let folder = dictionary(&[
        ("listType", "folder".into()),
        ("displayName", "Tools".into()),
        (
            "iconLists",
            Value::Array(vec![Value::Array(vec![icon("c", "Clock")])]),
        ),
    ]);
    let old_kind = dictionary(&[
        ("displayIdentifier", "d".into()),
        ("displayName", "Dates".into()),
    ]);
    let widget = dictionary(&[("iconType", "custom".into()), ("gridSize", "small".into())]);
    let layout = Value::Array(vec![
        Value::Array(vec![icon("a", "Alarm")]),
        Value::Array(vec![widget, folder, old_kind]),
    ]);
    let found = names_in(&layout);
    let expected = [("a", "Alarm"), ("c", "Clock"), ("d", "Dates")];
    let expected = expected.map(|(id, name)| (id.to_owned(), name.to_owned()));
    assert_eq!(found, HashMap::from(expected));
    assert!(names_in(&Value::Boolean(false)).is_empty());
}

#[test]
fn a_poor_entry_gets_the_best_name_there_is() {
    let cases = [
        (
            vec![("CFBundleDisplayName", "Shown"), ("CFBundleName", "Short")],
            "Shown",
        ),
        (
            vec![("CFBundleDisplayName", ""), ("CFBundleName", "Short")],
            "Short",
        ),
        (vec![("CFBundleExecutable", "program")], "program"),
        (vec![], "com.example.basil"),
        // An invisible mark in front.
        (vec![("CFBundleDisplayName", "\u{200e}Basil ")], "Basil"),
    ];
    for (keys, expected) in cases {
        let mut entries = vec![(ID, Value::from("com.example.basil"))];
        entries.extend(keys.into_iter().map(|(key, value)| (key, value.into())));
        assert_eq!(names(&[dictionary(&entries)], &[]), [expected]);
    }
}

#[test]
fn entries_that_are_no_apps_are_skipped() {
    let nameless = dictionary(&[("CFBundleDisplayName", "Nobody".into())]);
    let entries = [Value::Boolean(true), dictionary(&[]), nameless];
    assert!(names(&entries, &[]).is_empty());
}
