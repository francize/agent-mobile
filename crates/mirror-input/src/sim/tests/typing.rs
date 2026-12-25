//! Text on its way into the fields.

use super::*;
use crate::tree::{EyesError, Field, NodeKey, Typed};
use crate::types::InputError;

fn differs(text: &str) -> Typed {
    Typed::Differs(text.into())
}

#[tokio::test(start_paused = true)]
async fn fields_say_what_they_are() {
    let rig = Rig::on("", "Fields").await;
    assert_eq!(rig.node("notes").await.field, Some(Field::Set));
    let rig = Rig::on("platform=android", "Fields").await;
    let name = rig.node("name").await;
    assert_eq!(name.value.as_deref(), Some(""));
    assert_eq!(name.hint.as_deref(), Some("Name"));
    for (field, kind) in [
        ("name", Field::Set),
        ("password", Field::Set),
        ("amount", Field::SetNumber),
        ("notes", Field::Paste),
    ] {
        let node = rig.node(field).await;
        assert_eq!(node.field, Some(kind), "{field}");
        assert_eq!(node.password, field == "password");
        assert!(node.enabled && !node.focused);
    }
    assert!(!rig.node("account").await.enabled);
}

#[tokio::test(start_paused = true)]
async fn a_tap_moves_the_focus_but_not_into_a_disabled_field() {
    let rig = Rig::on("platform=android", "Fields").await;
    rig.tap("name").await;
    assert!(rig.node("name").await.focused);
    rig.tap("code").await;
    assert!(rig.node("code").await.focused && !rig.node("name").await.focused);
    rig.tap("account").await;
    assert!(rig.node("code").await.focused && !rig.node("account").await.focused);
}

#[tokio::test(start_paused = true)]
async fn each_field_treats_a_text_in_its_own_way() {
    for words in ["", "platform=android"] {
        let rig = Rig::on(words, "Fields").await;
        let cases = [
            ("name", "你好 👋 https://example.com", Typed::Same),
            ("name", "again", Typed::Same),
            ("password", "secret", Typed::Unknown),
            ("amount", "42", Typed::Same),
            ("nickname", "short", Typed::Same),
            ("nickname", "a very long nickname", differs("a very lon")),
            ("code", "abc1", differs("ABC1")),
        ];
        for (field, text, typed) in cases {
            rig.tap(field).await;
            let key = rig.node(field).await.key;
            assert_eq!(rig.eyes.set_text(key, text).await, Ok(typed.clone()));
            let shown = match typed {
                Typed::Same => Some(text.into()),
                Typed::Differs(text) => Some(text),
                Typed::InBoxes | Typed::Unknown => None,
            };
            assert_eq!(rig.value(field).await, shown);
        }
    }
}

#[tokio::test(start_paused = true)]
async fn a_refused_text_leaves_the_field_alone() {
    let rig = Rig::on("", "Fields").await;
    let name = rig.node("name").await.key;
    for answer in [
        rig.eyes.set_text(name, "x").await.map(drop),
        rig.eyes.submit(Some(name)).await,
    ] {
        assert!(
            matches!(answer, Err(EyesError::FieldRefused(_))),
            "no focus"
        );
    }
    let rig = Rig::on("platform=android", "Fields").await;
    for (field, text) in [("amount", "4a"), ("notes", "x"), ("account", "x")] {
        let key = rig.node(field).await.key;
        let answer = rig.eyes.set_text(key, text).await;
        assert!(matches!(answer, Err(EyesError::FieldRefused(_))), "{field}");
        assert_eq!(rig.value(field).await.as_deref(), Some(""));
    }
    let button = rig.node("Back").await.key;
    let answer = rig.eyes.set_text(button, "x").await;
    assert!(matches!(answer, Err(EyesError::FieldRefused(_))));
}

#[tokio::test(start_paused = true)]
async fn a_field_that_left_the_screen_is_gone() {
    let rig = Rig::on("platform=android", "Fields").await;
    let key = rig.node("name").await.key;
    let unknown = NodeKey {
        reading: key.reading + 100,
        ..key
    };
    assert_eq!(rig.eyes.set_text(unknown, "x").await, Err(EyesError::Gone));
    // The phone knows it for a few more readings, whatever they show.
    rig.see().await;
    assert_eq!(rig.eyes.set_text(key, "x").await, Ok(Typed::Same));
    rig.tap("Back").await;
    assert_eq!(rig.eyes.set_text(key, "y").await, Err(EyesError::Gone));
    for _ in 0..10 {
        rig.see().await;
    }
    assert_eq!(rig.eyes.set_text(key, "y").await, Err(EyesError::Gone));
}

#[tokio::test(start_paused = true)]
async fn an_iphone_types_at_the_cursor() {
    let rig = Rig::on("", "Fields").await;
    let types = async |field: &str, text: &str| {
        let key = rig.node(field).await.key;
        rig.eyes.type_text(key, text).await
    };
    let refused = types("name", "x").await;
    assert!(matches!(refused, Err(EyesError::FieldRefused(_))));
    rig.tap("name").await;
    assert_eq!(types("name", "你好").await, Ok(Typed::Same));
    assert_eq!(types("name", " 👋").await, Ok(Typed::Same));
    assert_eq!(rig.value("name").await.as_deref(), Some("你好 👋"));
    // Never into another field than the one that was meant.
    let refused = types("code", "x").await;
    assert!(matches!(refused, Err(EyesError::FieldRefused(_))));
    rig.tap("code").await;
    assert_eq!(types("code", "ab").await, Ok(differs("AB")));
    rig.tap("password").await;
    assert_eq!(types("password", "ab").await, Ok(Typed::Unknown));
    rig.tap("notes").await;
    assert_eq!(types("notes", "ab").await, Ok(Typed::Same));
    let notes = rig.node("notes").await.key;
    assert_eq!(
        rig.eyes.select(notes, true).await,
        Err(EyesError::Unsupported)
    );

    let rig = Rig::on("platform=android", "Fields").await;
    rig.tap("name").await;
    let name = rig.node("name").await.key;
    assert_eq!(
        rig.eyes.type_text(name, "x").await,
        Err(EyesError::Unsupported)
    );
}

#[tokio::test(start_paused = true)]
async fn a_paste_replaces_what_is_selected() {
    let rig = Rig::on("platform=android", "Fields").await;
    let notes = rig.node("notes").await.key;
    let refused = rig.eyes.select(notes, true).await;
    assert!(matches!(refused, Err(EyesError::FieldRefused(_))));
    rig.tap("notes").await;
    for (all, text, shown) in [
        (false, "one", "one"),
        (true, "two", "two"),
        (false, " three", "two three"),
    ] {
        let notes = rig.node("notes").await.key;
        rig.eyes.select(notes, all).await.unwrap();
        rig.input.agent_text(text.into()).await.unwrap();
        assert_eq!(rig.value("notes").await.as_deref(), Some(shown));
    }
    let notes = rig.node("notes").await.key;
    rig.eyes.select(notes, true).await.unwrap();
    rig.input.agent_key(0x2A).await.unwrap();
    assert_eq!(rig.value("notes").await.as_deref(), Some(""));
}

#[tokio::test(start_paused = true)]
async fn a_paste_goes_to_the_focus() {
    let rig = Rig::on("platform=android", "Fields").await;
    let paste = |text: &str| rig.input.agent_text(text.into());
    let refused = InputError::Refused("the phone refused the text");
    assert_eq!(paste("lost").await, Err(refused));
    for (field, text, shown) in [
        ("notes", "你好", "你好"),
        ("notes", " again", "你好 again"),
        ("amount", "a1b2", "12"),
    ] {
        rig.tap(field).await;
        paste(text).await.unwrap();
        assert_eq!(rig.value(field).await.as_deref(), Some(shown));
    }

    let rig = Rig::on("", "Fields").await;
    rig.input.agent_text("lost".into()).await.unwrap();
    rig.tap("notes").await;
    rig.input.agent_text("你好".into()).await.unwrap();
    assert_eq!(rig.value("notes").await.as_deref(), Some("你好"));
}

#[tokio::test(start_paused = true)]
async fn a_person_types_with_the_keyboard_of_the_mac() {
    let rig = Rig::on("", "Fields").await;
    rig.tap("name").await;
    let key = |usage| {
        rig.input.key(usage, true);
        rig.input.key(usage, false);
    };
    rig.input.key(0xE1, true);
    key(0x04);
    rig.input.key(0xE1, false);
    for usage in [0x07, 0x04, 0x2C, 0x1E, 0x27, 0x05, 0x2A] {
        key(usage);
    }
    // A shortcut writes nothing.
    rig.input.key(0xE3, true);
    key(0x04);
    rig.input.key(0xE3, false);
    sleep(millis(100)).await;
    assert_eq!(rig.value("name").await.as_deref(), Some("Ada 10"));
}

#[tokio::test(start_paused = true)]
async fn return_submits_once() {
    let rig = Rig::on("platform=android", "Fields").await;
    let refused = rig.eyes.submit(None).await;
    assert!(matches!(refused, Err(EyesError::FieldRefused(_))));
    let name = rig.node("name").await.key;
    assert_eq!(rig.eyes.submit(Some(name)).await, Ok(()));
    assert!(rig.shows("Submits: 1").await);
    assert!(rig.node("name").await.focused);
    assert_eq!(rig.eyes.submit(None).await, Ok(()));
    rig.input.agent_key(0x28).await.unwrap();
    assert!(rig.shows("Submits: 3").await);

    let rig = Rig::on("", "Sign up").await;
    rig.tap("Email").await;
    let email = rig.node("Email").await.key;
    rig.eyes.set_text(email, "ada@example.com").await.unwrap();
    rig.eyes.submit(Some(email)).await.unwrap();
    assert!(rig.shows("Your profile").await);
}
