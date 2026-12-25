//! What an outside agent can see of a phone, and the text it can put there. One shape for every
//! kind of phone: Android answers through the program that also carries its picture, an iPhone
//! through the Runner, a test through a simulated screen.

use futures_util::future::BoxFuture;
use serde::{Deserialize, Serialize};

/// Fractions of the visible picture, like every other point: left, top, right, bottom.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Area(pub f64, pub f64, pub f64, pub f64);

impl Area {
    pub fn center(self) -> (f64, f64) {
        ((self.0 + self.2) / 2.0, (self.1 + self.3) / 2.0)
    }

    pub fn is_empty(self) -> bool {
        self.2 <= self.0 || self.3 <= self.1
    }
}

/// The same names for both kinds of phones. `Other` never reaches the agent as a role.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    Button,
    Switch,
    Checkbox,
    Radio,
    Tab,
    Link,
    TextField,
    Text,
    Image,
    Slider,
    Progress,
    List,
    /// One row of a list, also when the phone gives it one label for all it shows.
    Cell,
    WebView,
    Keyboard,
    Other,
}

/// How text gets into a field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    /// The phone takes the text as a value.
    Set,
    /// The same, but only digits belong there.
    SetNumber,
    /// The app does not hear of a value that was set, so the text has to be pasted.
    Paste,
}

/// A node of one reading. The phone may know it for a while after that.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct NodeKey {
    pub reading: u64,
    pub index: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Node {
    /// Its place in `Tree::nodes`, always before its children.
    pub parent: Option<usize>,
    pub key: NodeKey,
    pub role: Role,
    /// What a person reads there, or hears. Empty when the phone says nothing.
    pub label: String,
    /// Content of a field, position of a slider. Never of a password.
    pub value: Option<String>,
    /// What an empty field asks for.
    pub hint: Option<String>,
    /// Given by the developer of the app.
    pub id: Option<String>,
    pub area: Area,
    pub enabled: bool,
    /// `None`: it is not a thing that can be on or off.
    pub checked: Option<bool>,
    pub focused: bool,
    pub password: bool,
    pub clickable: bool,
    pub scrollable: bool,
    pub field: Option<Field>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FrontApp {
    pub name: String,
    pub id: String,
}

impl FrontApp {
    /// The home screen of an iPhone draws the questions of iOS too, such as for a permission.
    pub(crate) const SPRINGBOARD: &str = "com.apple.springboard";

    pub(crate) fn question_of_ios() -> Self {
        Self {
            name: "a question of iOS".into(),
            id: Self::SPRINGBOARD.into(),
        }
    }

    pub fn is_question_of_ios(&self) -> bool {
        self.id == Self::SPRINGBOARD
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Tree {
    /// What lies on top of another node comes after it. Also what the keyboard hides is here.
    pub nodes: Vec<Node>,
    /// False: the limit of nodes or of time ended the reading.
    pub complete: bool,
    /// `None`: the home screen.
    pub app: Option<FrontApp>,
    pub landscape: bool,
}

/// A moment before an action, to tell its effect from what was there already.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Mark(pub u64);

/// What was read back after typing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Typed {
    Same,
    /// One letter in each box of a code, from this field on.
    InBoxes,
    /// The app shortened or rewrote it.
    Differs(String),
    /// A password, or a field that cannot be read.
    Unknown,
}

#[derive(Debug, thiserror::Error, Clone, PartialEq, Eq)]
pub enum EyesError {
    #[error("another automation tool is reading the screen of the phone")]
    Busy,
    #[error("the app on the phone does not answer")]
    NotResponding,
    #[error("the Runner is not installed on this iPhone")]
    RunnerRequired,
    #[error("the Runner on this iPhone is too old")]
    RunnerOutdated,
    /// Installed, but it does not start. The text says why.
    #[error("the Runner does not start: {0}")]
    RunnerFailed(String),
    /// Nothing was typed.
    #[error("{0}")]
    FieldRefused(&'static str),
    /// Nothing was typed, but a part of what was in the field may be gone.
    #[error("the field could not be emptied")]
    NotEmptied,
    /// It was sent to the phone, and must not be sent again without looking first.
    #[error("the phone did not say whether it was done")]
    Unknown,
    /// It is not on the screen any more.
    #[error("the control is gone")]
    Gone,
    #[error("this phone cannot do that")]
    Unsupported,
    #[error("no connection to the phone")]
    NotConnected,
    #[error("{0}")]
    Failed(String),
}

pub type Seen<'a, T> = BoxFuture<'a, Result<T, EyesError>>;

/// Every method ends by itself within a few seconds, for a long text within fifty, and dropping its future is always
/// safe.
/// None of them touches the screen: taps go through `InputHandle`, where a person can stop them.
pub trait Eyes: Send + Sync + 'static {
    /// What can be said before anything starts on the phone: nothing is missing, too old or expired. For the
    /// question that comes before a person is asked for permission.
    fn check(&self) -> Seen<'_, ()> {
        Box::pin(async { Ok(()) })
    }
    /// Gets ready. The Runner of an iPhone starts here, and the app that was in front is in
    /// front again afterwards. Safe to repeat.
    fn open(&self) -> Seen<'_, ()>;
    fn read(&self) -> Seen<'_, Tree>;
    /// Taken right before an action.
    fn mark(&self) -> Seen<'_, Mark>;
    /// The screen after an action, once it stopped changing. At most two seconds, or as long as a
    /// slow screen takes to be read twice. `NotResponding` when what could be read may still be the
    /// screen from before, which says nothing about the action.
    /// A clock that ticks on the screen must not keep it from ending.
    fn settled(&self, since: Mark) -> Seen<'_, Tree>;
    /// Replaces the content of a field of `Field::Set` or `Field::SetNumber`, and reads it back.
    fn set_text<'a>(&'a self, field: NodeKey, text: &'a str) -> Seen<'a, Typed>;
    /// Types at the cursor of this field, which must have the focus, without the clipboard.
    /// `Unsupported` where only pasting works.
    fn type_text<'a>(&'a self, field: NodeKey, text: &'a str) -> Seen<'a, Typed>;
    /// Where a paste goes in this field, which must have the focus: behind its text, or in the
    /// place of all of it. False: it has the focus, but the app keeps the cursor where it is.
    /// `Unsupported` where nobody has to paste.
    fn select(&self, _field: NodeKey, _all: bool) -> Seen<'_, bool> {
        Box::pin(async { Err(EyesError::Unsupported) })
    }
    /// The Return key of the keyboard on the screen.
    fn submit(&self, field: Option<NodeKey>) -> Seen<'_, ()>;
    /// True: landscape. Gives what the phone really shows afterwards.
    fn turn(&self, landscape: bool) -> Seen<'_, bool>;
    /// Lets others read the screen while nobody asks. The next reading starts again by itself.
    fn rest(&self) -> BoxFuture<'_, ()>;
    /// Ends everything that was started on the phone.
    fn close(&self) -> BoxFuture<'_, ()>;
}
