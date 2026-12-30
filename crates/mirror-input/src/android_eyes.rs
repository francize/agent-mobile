//! Reading, typing and turning on an Android phone, through the program that also carries its
//! picture. The other side of this is android/src/agentmobile/TreeMessage.java.

use std::time::Duration;

use futures_util::future::BoxFuture;
use serde::Deserialize;
use serde::de::{DeserializeOwned, IgnoredAny};
use serde_json::{Value, json};
use tokio::time::timeout;

use crate::android::AndroidLink;
use crate::packet::{LONGEST_REQUEST, TREE, tree};
use crate::tree::*;

/// The phone ends every answer after two seconds. When nothing comes, an app holds it up.
const PATIENCE: Duration = Duration::from_millis(2500);
const TOO_LONG: EyesError = EyesError::FieldRefused(
    "the text is too long: with what is in the field already, about 60 KB is the most",
);
const NOT_TAKEN: EyesError = EyesError::FieldRefused("the app did not take it");

/// Keeps the connection to the phone open, like every clone of the link.
pub struct AndroidEyes(
    AndroidLink,
    Option<std::sync::Arc<std::sync::atomic::AtomicU32>>,
);

impl AndroidEyes {
    pub fn new(link: AndroidLink) -> Self {
        Self(link, None)
    }

    pub fn virtual_display(
        link: AndroidLink,
        turn: std::sync::Arc<std::sync::atomic::AtomicU32>,
    ) -> Self {
        Self(link, Some(turn))
    }

    pub async fn fill_empty(&self, text: &str) -> Result<(), EyesError> {
        if self.1.is_none() {
            return Err(EyesError::Unsupported);
        }
        self.ask::<IgnoredAny>(tree::SET_TEXT, json!({"text":text}))
            .await
            .map(drop)
    }

    /// When this gives up, the connection goes on, and an answer that still comes is dropped.
    /// No error repeats anything of the question or of the answer.
    async fn ask<T: DeserializeOwned>(&self, event: u8, with: Value) -> Result<T, EyesError> {
        let mut with = with;
        if let Some(turn) = &self.1 {
            if !matches!(
                event,
                tree::READ | tree::MARK | tree::SETTLED | tree::SET_TEXT
            ) {
                return Err(EyesError::Unsupported);
            }
            let visible = turn.load(std::sync::atomic::Ordering::Acquire);
            if visible & 0x400000 == 0 {
                return Err(EyesError::NotConnected);
            }
            with["virtualTurn"] = json!(visible);
        }
        let body = with.to_string();
        if body.len() > LONGEST_REQUEST {
            return Err(TOO_LONG);
        }
        let answer = timeout(PATIENCE, self.0.ask(TREE, event, body))
            .await
            .map_err(|_| EyesError::NotResponding)?
            .map_err(|_| EyesError::NotConnected)?;
        if answer.event == tree::ERROR {
            return Err(problem(&answer.body));
        }
        serde_json::from_slice(&answer.body).map_err(|_| nonsense())
    }

    async fn tree(&self, event: u8, with: Value) -> Result<Tree, EyesError> {
        let reading: Reading = self.ask(event, with).await?;
        reading.tree().ok_or_else(nonsense)
    }
}

impl Eyes for AndroidEyes {
    fn open(&self) -> Seen<'_, ()> {
        Box::pin(async { self.mark().await.map(|_| ()) })
    }

    fn read(&self) -> Seen<'_, Tree> {
        Box::pin(self.tree(tree::READ, json!({})))
    }

    fn mark(&self) -> Seen<'_, Mark> {
        Box::pin(async {
            let clock: Clock = self.ask(tree::MARK, json!({})).await?;
            Ok(Mark(clock.now))
        })
    }

    fn settled(&self, since: Mark) -> Seen<'_, Tree> {
        Box::pin(self.tree(tree::SETTLED, json!({ "since": since.0 })))
    }

    fn set_text<'a>(&'a self, field: NodeKey, text: &'a str) -> Seen<'a, Typed> {
        Box::pin(async move {
            let with = json!({ "reading": field.reading, "index": field.index, "text": text });
            let content: Content = self.ask(tree::SET_TEXT, with).await?;
            Ok(match content.held {
                None => Typed::Unknown,
                Some(held) if held == text => Typed::Same,
                Some(held) => Typed::Differs(held),
            })
        })
    }

    fn type_text<'a>(&'a self, _: NodeKey, _: &'a str) -> Seen<'a, Typed> {
        Box::pin(async { Err(EyesError::Unsupported) })
    }

    fn select(&self, field: NodeKey, all: bool) -> Seen<'_, bool> {
        Box::pin(async move {
            let with = json!({ "reading": field.reading, "index": field.index, "all": all });
            let done: Result<IgnoredAny, _> = self.ask(tree::SELECT, with).await;
            match done {
                Err(why) if why == NOT_TAKEN => Ok(false),
                done => done.map(|_| true),
            }
        })
    }

    fn submit(&self, field: Option<NodeKey>) -> Seen<'_, ()> {
        let with = match field {
            Some(field) => json!({ "reading": field.reading, "index": field.index }),
            None => json!({}),
        };
        Box::pin(async {
            let done: Result<IgnoredAny, _> = self.ask(tree::SUBMIT, with).await;
            done.map(|_| ())
        })
    }

    fn turn(&self, landscape: bool) -> Seen<'_, bool> {
        Box::pin(async move {
            let with = json!({ "landscape": landscape });
            let shown: Shown = self.ask(tree::TURN, with).await?;
            Ok(shown.landscape)
        })
    }

    fn rest(&self) -> BoxFuture<'_, ()> {
        Box::pin(async {
            let _: Result<IgnoredAny, _> = self.ask(tree::REST, json!({})).await;
        })
    }

    /// The program itself goes on: it carries the picture.
    fn close(&self) -> BoxFuture<'_, ()> {
        self.rest()
    }
}

#[derive(Deserialize)]
struct Clock {
    now: u64,
}

#[derive(Deserialize)]
struct Content {
    held: Option<String>,
}

#[derive(Deserialize)]
struct Shown {
    landscape: bool,
}

/// android/test/reading.json is an example.
#[derive(Deserialize)]
struct Reading {
    reading: u64,
    width: u32,
    height: u32,
    app: Option<FrontApp>,
    nodes: Vec<Control>,
    complete: bool,
}

#[derive(Deserialize)]
#[serde(default)]
struct Control {
    parent: Option<usize>,
    role: Role,
    label: String,
    value: Option<String>,
    hint: Option<String>,
    id: Option<String>,
    field: Option<String>,
    checked: Option<bool>,
    password: bool,
    disabled: bool,
    focused: bool,
    clickable: bool,
    scrollable: bool,
    /// Pixels: left, top, right, bottom. May reach over the edges of the screen.
    #[serde(rename = "box")]
    area: [f64; 4],
}

impl Default for Control {
    fn default() -> Self {
        Self {
            parent: None,
            role: Role::Other,
            label: String::new(),
            value: None,
            hint: None,
            id: None,
            field: None,
            checked: None,
            password: false,
            disabled: false,
            focused: false,
            clickable: false,
            scrollable: false,
            area: [0.0; 4],
        }
    }
}

impl Reading {
    /// `None`: it contradicts itself.
    fn tree(self) -> Option<Tree> {
        let size = (f64::from(self.width), f64::from(self.height));
        if self.width == 0 || self.height == 0 {
            return None;
        }
        let reading = self.reading;
        let nodes = self.nodes.into_iter().enumerate();
        Some(Tree {
            nodes: nodes
                .map(|(index, control)| control.node(reading, index, size))
                .collect::<Option<_>>()?,
            complete: self.complete,
            app: self.app,
            landscape: self.width > self.height,
        })
    }
}

impl Control {
    fn node(self, reading: u64, index: usize, (width, height): (f64, f64)) -> Option<Node> {
        if self.parent.is_some_and(|parent| parent >= index) {
            return None;
        }
        let [left, top, right, bottom] = self.area;
        let part = |pixels: f64, all: f64| (pixels / all).clamp(0.0, 1.0);
        Some(Node {
            parent: self.parent,
            key: NodeKey {
                reading,
                index: index as u32,
            },
            role: self.role,
            label: self.label,
            value: self.value,
            hint: self.hint,
            id: self.id,
            area: Area(
                part(left, width),
                part(top, height),
                part(right, width),
                part(bottom, height),
            ),
            enabled: !self.disabled,
            checked: self.checked,
            focused: self.focused,
            password: self.password,
            clickable: self.clickable,
            scrollable: self.scrollable,
            field: self.field.as_deref().and_then(field),
        })
    }
}

/// As in Field.java.
fn field(name: &str) -> Option<Field> {
    match name {
        "set" => Some(Field::Set),
        "set_number" => Some(Field::SetNumber),
        "paste" => Some(Field::Paste),
        _ => None,
    }
}

#[derive(Deserialize)]
struct Problem {
    error: String,
    #[serde(default)]
    detail: String,
}

/// As in TreeError.java.
fn problem(body: &[u8]) -> EyesError {
    let Ok(problem) = serde_json::from_slice::<Problem>(body) else {
        return nonsense();
    };
    match problem.error.as_str() {
        "busy" => EyesError::Busy,
        "stuck" => EyesError::NotResponding,
        "gone" => EyesError::Gone,
        "no_field" => EyesError::FieldRefused("this is not a text field"),
        "no_focus" => EyesError::FieldRefused("the field does not have the focus"),
        "disabled" => EyesError::FieldRefused("the field is disabled"),
        "numbers_only" => EyesError::FieldRefused("the field takes only numbers"),
        "paste_only" => EyesError::FieldRefused("the field takes only pasted text"),
        "refused" => NOT_TAKEN,
        "no_window" => EyesError::Failed("the phone shows no window".into()),
        _ => EyesError::Failed(format!("the phone cannot do that: {}", problem.detail)),
    }
}

fn nonsense() -> EyesError {
    EyesError::Failed("the answer of the phone makes no sense".into())
}

#[cfg(test)]
#[path = "android_eyes_tests.rs"]
mod tests;
