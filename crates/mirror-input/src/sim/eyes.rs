//! What an agent reads on the simulated phone, and the text it puts there.

use std::collections::HashMap;
use std::time::Duration;

use futures_util::future::BoxFuture;
use tokio::time::{Instant, sleep};

use super::SimPhone;
use super::fields::Input;
use super::screen::Item;
use super::world::{EYES_OPEN, World};
use crate::iphone_tree::Reading;
use crate::tree::{Eyes, EyesError, Field, Mark, NodeKey, Seen, Tree, Typed};

/// How long this Mac waits for an app that does not answer.
const ANSWER: Duration = Duration::from_millis(2500);
/// Until a slow Runner is there.
const START: Duration = Duration::from_secs(1);
/// The screen is taken as it is then.
const SETTLED: Duration = Duration::from_secs(2);
/// How long nothing may change on an Android phone, once something did and before anything does.
const QUIET: Duration = Duration::from_millis(250);
const NO_CHANGE: Duration = Duration::from_millis(800);
const PAUSE: Duration = Duration::from_millis(25);
/// What the Runner needs to read the screen. On a phone it is twice as long.
const READING: Duration = Duration::from_millis(100);
/// How much of a tree fits when it is cut off.
const CUT: usize = 12;
/// Readings whose nodes the phone still knows.
const READINGS: usize = 8;

const NO_FOCUS: EyesError = EyesError::FieldRefused("no text field has the focus");

impl SimPhone {
    fn check(&self) -> Result<(), EyesError> {
        if self.is_gone() {
            return Err(EyesError::NotConnected);
        }
        match &self.0.options.blind {
            Some(why) => Err(why.clone()),
            None => Ok(()),
        }
    }

    /// The same, and the app in front answers.
    async fn wake(&self, limit: Duration) -> Result<(), EyesError> {
        self.check()?;
        if self.with(|world| world.is_frozen()) {
            sleep(limit).await;
            return Err(EyesError::NotResponding);
        }
        Ok(())
    }

    fn look(&self) -> Tree {
        let limit = self.limit();
        let tree = self.with(|world| {
            world.set_eyes(EYES_OPEN);
            world.read(limit)
        });
        self.0.calm.shows(&tree);
        tree
    }

    fn limit(&self) -> usize {
        if self.0.options.cut { CUT } else { usize::MAX }
    }

    /// Nobody can ask for these nodes later.
    async fn glimpse(&self) -> Result<Reading, EyesError> {
        let limit = self.limit();
        let tree = self.with(|world| world.tree(limit, 0).0);
        sleep(READING).await;
        self.check()?;
        Ok(Reading {
            tree,
            fields: HashMap::new(),
        })
    }

    async fn settle(&self, since: Mark) -> Result<Tree, EyesError> {
        self.wake(SETTLED).await?;
        if self.0.options.android {
            self.quiet_down(since).await;
        } else {
            self.0.calm.settled(since, || self.glimpse()).await?;
        }
        self.check().map(|()| self.look())
    }

    async fn quiet_down(&self, since: Mark) {
        let start = Instant::now();
        while start.elapsed() < SETTLED {
            sleep(PAUSE).await;
            let (changes, at) = self.with(|world| (world.changes, world.changed_at));
            let is_quiet = match changes == since.0 {
                true => start.elapsed() >= NO_CHANGE,
                false => at.elapsed() >= QUIET,
            };
            if is_quiet {
                break;
            }
        }
    }
}

impl World {
    fn read(&mut self, limit: usize) -> Tree {
        let reading = self.readings.back().map_or(1, |last| last.0 + 1);
        let (tree, inputs) = self.tree(limit, reading);
        self.readings.push_back((reading, inputs));
        if self.readings.len() > READINGS {
            self.readings.pop_front();
        }
        tree
    }

    fn tree(&self, limit: usize, reading: u64) -> (Tree, Vec<Option<Input>>) {
        let mut screen = self.screen();
        let complete = limit == usize::MAX;
        screen.items.truncate(limit);
        let inputs = screen.items.iter().map(|item| item.input).collect();
        let keyed = |(index, item): (usize, Item)| {
            let mut node = item.node;
            let index = index as u32;
            node.key = NodeKey { reading, index };
            node
        };
        let tree = Tree {
            nodes: screen.items.into_iter().enumerate().map(keyed).collect(),
            complete,
            app: screen.app,
            landscape: screen.landscape,
        };
        (tree, inputs)
    }

    /// The text field that a reading showed, if it is still there.
    fn input(&self, key: NodeKey) -> Result<Input, EyesError> {
        let mut readings = self.readings.iter();
        let inputs = readings.find(|(reading, _)| *reading == key.reading);
        let node = inputs.and_then(|(_, inputs)| inputs.get(key.index as usize));
        let input = node.ok_or(EyesError::Gone)?;
        let input = input.ok_or(EyesError::FieldRefused("this is not a text field"))?;
        let now = self.screen();
        match now.items.iter().any(|item| item.input == Some(input)) {
            false => Err(EyesError::Gone),
            true if !input.enabled() => Err(EyesError::FieldRefused("the field is disabled")),
            true => Ok(input),
        }
    }

    fn set_text(&mut self, key: NodeKey, text: &str) -> Result<Typed, EyesError> {
        let input = self.reachable(key)?;
        let digits = text.chars().all(|char| char.is_ascii_digit());
        match self.kind(input) {
            Field::Paste => return Err(EyesError::FieldRefused("the field only takes a paste")),
            Field::SetNumber if !digits => {
                return Err(EyesError::FieldRefused("the field only takes digits"));
            }
            Field::Set | Field::SetNumber => {}
        }
        self.demo.texts.insert(input, input.keeps(text));
        Ok(self.typed(input, text))
    }

    fn type_text(&mut self, key: NodeKey, text: &str) -> Result<Typed, EyesError> {
        if self.android {
            return Err(EyesError::Unsupported);
        }
        let input = self.focused(key)?;
        let wanted = format!("{}{text}", self.demo.text(input));
        self.insert(text);
        Ok(self.typed(input, &wanted))
    }

    fn select(&mut self, key: NodeKey, all: bool) -> Result<bool, EyesError> {
        if !self.android {
            return Err(EyesError::Unsupported);
        }
        self.focused(key)?;
        self.all_selected = all;
        Ok(true)
    }

    /// The Runner types with the keyboard, so on an iPhone the field needs the focus.
    fn reachable(&self, key: NodeKey) -> Result<Input, EyesError> {
        match self.android {
            true => self.input(key),
            false => self.focused(key),
        }
    }

    fn focused(&self, key: NodeKey) -> Result<Input, EyesError> {
        let input = self.input(key)?;
        (self.focus == Some(input)).then_some(input).ok_or(NO_FOCUS)
    }

    /// What can be read back.
    fn typed(&self, input: Input, wanted: &str) -> Typed {
        match self.demo.text(input) {
            _ if input.secret() => Typed::Unknown,
            text if text == wanted => Typed::Same,
            text => Typed::Differs(text.into()),
        }
    }

    fn press_return(&mut self, key: Option<NodeKey>) -> Result<(), EyesError> {
        if let Some(key) = key {
            self.focus = Some(self.reachable(key)?);
        }
        self.submit().then_some(()).ok_or(NO_FOCUS)
    }
}

impl Eyes for SimPhone {
    fn check(&self) -> Seen<'_, ()> {
        Box::pin(async {
            match SimPhone::check(self) {
                // Only reading would show that.
                Err(EyesError::Busy) => Ok(()),
                other => other,
            }
        })
    }

    fn open(&self) -> Seen<'_, ()> {
        Box::pin(async {
            self.check()?;
            let closings = self.with(|world| world.closings);
            if self.0.options.slow && self.with(|world| world.are_eyes_closed()) {
                sleep(START).await;
            }
            self.with(|world| {
                if world.closings != closings {
                    return Err(EyesError::NotConnected);
                }
                world.set_eyes(EYES_OPEN);
                Ok(())
            })
        })
    }

    fn read(&self) -> Seen<'_, Tree> {
        Box::pin(async {
            self.wake(ANSWER).await?;
            Ok(self.look())
        })
    }

    fn mark(&self) -> Seen<'_, Mark> {
        Box::pin(async {
            self.check()?;
            Ok(match self.0.options.android {
                true => Mark(self.with(|world| world.changes)),
                false => self.0.calm.mark(|| self.glimpse()).await,
            })
        })
    }

    fn settled(&self, since: Mark) -> Seen<'_, Tree> {
        Box::pin(self.settle(since))
    }

    fn set_text<'a>(&'a self, field: NodeKey, text: &'a str) -> Seen<'a, Typed> {
        Box::pin(async move {
            self.wake(ANSWER).await?;
            self.0.calm.is_about_to_change();
            self.with(|world| world.set_text(field, text))
        })
    }

    fn type_text<'a>(&'a self, field: NodeKey, text: &'a str) -> Seen<'a, Typed> {
        Box::pin(async move {
            self.wake(ANSWER).await?;
            self.0.calm.is_about_to_change();
            self.with(|world| world.type_text(field, text))
        })
    }

    fn select(&self, field: NodeKey, all: bool) -> Seen<'_, bool> {
        Box::pin(async move {
            self.wake(ANSWER).await?;
            self.with(|world| world.select(field, all))
        })
    }

    fn submit(&self, field: Option<NodeKey>) -> Seen<'_, ()> {
        Box::pin(async move {
            self.wake(ANSWER).await?;
            self.0.calm.is_about_to_change();
            self.with(|world| world.press_return(field))
        })
    }

    fn turn(&self, landscape: bool) -> Seen<'_, bool> {
        Box::pin(async move {
            self.check()?;
            self.0.calm.is_about_to_change();
            Ok(self.with(|world| world.turn(landscape)))
        })
    }

    fn rest(&self) -> BoxFuture<'_, ()> {
        Box::pin(async { self.with(World::rest_eyes) })
    }

    fn close(&self) -> BoxFuture<'_, ()> {
        Box::pin(async { self.with(World::close_eyes) })
    }
}
