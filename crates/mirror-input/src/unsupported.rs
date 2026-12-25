//! For a phone whose screen and apps an outside agent cannot reach.

use std::path::Path;
use std::time::Duration;

use futures_util::future::{BoxFuture, ready};

use crate::apps::{AppInfo, Apps, AppsError, Crash, Done, Logs, Package, ShellResult};
use crate::tree::{Eyes, EyesError, Mark, NodeKey, Seen, Tree, Typed};

/// Answers `Unsupported` to everything.
#[derive(Debug, Clone, Copy)]
pub struct Unsupported;

fn unseen<'a, T: Send + 'a>() -> Seen<'a, T> {
    Box::pin(ready(Err(EyesError::Unsupported)))
}

fn undone<'a, T: Send + 'a>() -> Done<'a, T> {
    Box::pin(ready(Err(AppsError::Unsupported)))
}

impl Eyes for Unsupported {
    fn open(&self) -> Seen<'_, ()> {
        unseen()
    }
    fn read(&self) -> Seen<'_, Tree> {
        unseen()
    }
    fn mark(&self) -> Seen<'_, Mark> {
        unseen()
    }
    fn settled(&self, _: Mark) -> Seen<'_, Tree> {
        unseen()
    }
    fn set_text<'a>(&'a self, _: NodeKey, _: &'a str) -> Seen<'a, Typed> {
        unseen()
    }
    fn type_text<'a>(&'a self, _: NodeKey, _: &'a str) -> Seen<'a, Typed> {
        unseen()
    }
    fn submit(&self, _: Option<NodeKey>) -> Seen<'_, ()> {
        unseen()
    }
    fn turn(&self, _: bool) -> Seen<'_, bool> {
        unseen()
    }
    fn rest(&self) -> BoxFuture<'_, ()> {
        Box::pin(ready(()))
    }
    fn close(&self) -> BoxFuture<'_, ()> {
        Box::pin(ready(()))
    }
}

impl Apps for Unsupported {
    fn list(&self) -> Done<'_, Vec<AppInfo>> {
        undone()
    }
    fn open<'a>(&'a self, _: &'a str) -> Done<'a, ()> {
        undone()
    }
    fn stop<'a>(&'a self, _: &'a str) -> Done<'a, ()> {
        undone()
    }
    fn open_url<'a>(&'a self, _: &'a str, _: Option<&'a str>) -> Done<'a, ()> {
        undone()
    }
    fn inspect<'a>(&'a self, _: &'a Path) -> Done<'a, Package> {
        undone()
    }
    fn install<'a>(&'a self, _: &'a Path) -> Done<'a, ()> {
        undone()
    }
    fn uninstall<'a>(&'a self, _: &'a str) -> Done<'a, ()> {
        undone()
    }
    fn logs<'a>(&'a self, _: &'a str, _: Duration) -> Done<'a, Logs> {
        undone()
    }
    fn crashes<'a>(&'a self, _: &'a str) -> Done<'a, Vec<Crash>> {
        undone()
    }
    fn push<'a>(&'a self, _: &'a Path, _: &'a str) -> Done<'a, bool> {
        undone()
    }
    fn pull<'a>(&'a self, _: &'a str, _: &'a Path) -> Done<'a, ()> {
        undone()
    }
    fn shell<'a>(&'a self, _: &'a str) -> Done<'a, ShellResult> {
        undone()
    }
}
