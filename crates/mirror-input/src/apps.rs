//! The apps of a phone and its files, for an outside agent. Whatever needs the consent of a
//! person has it before it gets here.

use std::path::Path;
use std::time::Duration;

use futures_util::FutureExt;
use futures_util::future::BoxFuture;
use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AppInfo {
    /// As under its icon.
    pub name: String,
    pub id: String,
    pub version: Option<String>,
    /// Came with the phone.
    pub system: bool,
}

/// What an installer file says about itself.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Package {
    pub name: String,
    pub id: String,
    pub version: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LogLine {
    /// As the phone writes it.
    pub time: String,
    pub level: String,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Logs {
    pub lines: Vec<LogLine>,
    /// False: older lines were left out.
    pub complete: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Crash {
    pub time: String,
    pub reason: String,
    /// Of the thread that failed, outermost call last.
    pub stack: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ShellResult {
    pub code: i32,
    pub output: String,
    pub complete: bool,
}

#[derive(Debug, thiserror::Error, Clone, PartialEq, Eq)]
pub enum AppsError {
    #[error("this phone cannot do that")]
    Unsupported,
    #[error("there is no such app on the phone")]
    NoSuchApp,
    /// The phone said no. The text is what it said.
    #[error("{0}")]
    Refused(String),
    #[error("the phone took too long")]
    Timeout,
    #[error("no connection to the phone")]
    NotConnected,
    /// The phone started it, but it is not in front. The text says what is there instead.
    #[error("{0}")]
    DidNotOpen(String),
    #[error("{0}")]
    Failed(String),
}

/// Whether this is one link, in which a person and every program read the same site. For a browser
/// a backslash is a slash, and it does not mind how many slashes there are. Others do.
pub fn is_link(url: &str) -> bool {
    let Some((scheme, rest)) = url.split_once(':') else {
        return false;
    };
    let fits = |letter: char| letter.is_ascii_alphanumeric() || "+-.".contains(letter);
    let is_scheme = scheme.starts_with(|first: char| first.is_ascii_alphabetic())
        && scheme.chars().all(fits)
        && !url.contains(char::is_control);
    let is_web = ["http", "https"]
        .iter()
        .any(|web| scheme.eq_ignore_ascii_case(web));
    is_scheme && (!is_web || names_a_site(rest))
}

fn names_a_site(rest: &str) -> bool {
    let site = rest.strip_prefix("//").unwrap_or_default();
    let site = site.split(['/', '?', '#']).next().unwrap_or_default();
    let host = site.rsplit('@').next().unwrap_or_default();
    !site.contains('\\') && !host.is_empty() && !host.starts_with(':')
}

pub type Done<'a, T> = BoxFuture<'a, Result<T, AppsError>>;

/// Dropping a future ends the work on this side at once. Everything ends by itself: `shell`
/// within half a minute, `push`, `pull` and `install` within ten minutes, all others within
/// ten seconds. `install` may wait for a person who confirms it on the phone.
/// No text from the agent ever reaches a command line of the phone unquoted, except in `shell`.
/// A path on this Mac is a real one. For Android, one with a link anywhere in it is refused.
pub trait Apps: Send + Sync + 'static {
    /// Those with an icon, sorted by name.
    fn list(&self) -> Done<'_, Vec<AppInfo>>;
    /// The one with this id, if it is on the phone. Where some apps have no icon, it has to look
    /// further than the list. Such an app has its id for a name.
    fn find<'a>(&'a self, id: &'a str) -> Done<'a, Option<AppInfo>> {
        async move { Ok(self.list().await?.into_iter().find(|app| app.id == id)) }.boxed()
    }
    /// Brings it to the front. Whoever calls this looks whether it stays there.
    fn open<'a>(&'a self, id: &'a str) -> Done<'a, ()>;
    fn stop<'a>(&'a self, id: &'a str) -> Done<'a, ()>;
    /// `app`: who opens it. An iPhone needs to be told.
    fn open_url<'a>(&'a self, url: &'a str, app: Option<&'a str>) -> Done<'a, ()>;
    /// Reads a file on this Mac. Does not touch the phone.
    fn inspect<'a>(&'a self, file: &'a Path) -> Done<'a, Package>;
    fn install<'a>(&'a self, file: &'a Path) -> Done<'a, ()>;
    fn uninstall<'a>(&'a self, id: &'a str) -> Done<'a, ()>;
    /// Only lines of this app.
    fn logs<'a>(&'a self, id: &'a str, since: Duration) -> Done<'a, Logs>;
    /// What the agent should know about the lines of this kind of phone.
    fn logs_note(&self) -> Option<&'static str> {
        None
    }
    /// Only of this app, newest first.
    fn crashes<'a>(&'a self, id: &'a str) -> Done<'a, Vec<Crash>>;
    /// Why this app crashed, if it did within the last `since`. Not every phone knows at once.
    fn crashed<'a>(&'a self, _: &'a str, _: Duration) -> Done<'a, Option<String>> {
        async { Ok(None) }.boxed()
    }
    /// Whether it took the place of a file that was there.
    fn push<'a>(&'a self, from: &'a Path, to: &'a str) -> Done<'a, bool>;
    fn pull<'a>(&'a self, from: &'a str, to: &'a Path) -> Done<'a, ()>;
    /// What the command leaves in the background ends with it.
    fn shell<'a>(&'a self, command: &'a str) -> Done<'a, ShellResult>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_leads_everybody_to_the_same_site() {
        for link in [
            "https://good.example",
            "https://good.example/a/b?c=https:/x#d",
            "HTTPS://good.example:8443/",
            "http://name:word@good.example/",
            "http://[::1]:8080/x",
            "https://例え.example/",
            // Behind the site it does no harm.
            r"https://good.example/a\b?c=\d",
            "shop://sale",
            "shop:sale",
            "tel:123",
            r"shop:\\sale",
        ] {
            assert!(is_link(link), "{link}");
        }
        for link in [
            "https:/evil.example/x",
            "https:evil.example/x",
            "https:///evil.example/x",
            r"https:\\evil.example/x",
            r"https:/\evil.example/x",
            r"https://\evil.example/x",
            r"https://evil.example\.good.example/",
            r"https://evil.example\@good.example/x",
            r"HTTP://evil.example\@good.example/x",
            "https://",
            "https:///",
            "https://?x",
            "https://#x",
            "https://:80/",
            "https://name@/x",
            "https:",
        ] {
            assert!(!is_link(link), "{link}");
        }
    }
}
