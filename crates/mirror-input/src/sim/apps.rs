//! The apps and files of the simulated phone.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use tokio::task::spawn_blocking;
use tokio::time::{sleep, timeout};

use super::SimPhone;
use super::package;
use super::world::{Installed, SHOP, World};
use crate::apps::{AppInfo, Apps, AppsError, Crash, Done, Logs, Package, ShellResult};

/// Everything but an installation ends by then.
const LIMIT: Duration = Duration::from_secs(10);
/// How often it looks whether the person has answered.
const PAUSE: Duration = Duration::from_millis(50);

/// A question goes away with whoever asked it.
struct Asking<'a> {
    phone: &'a SimPhone,
    question: u64,
}

impl Drop for Asking<'_> {
    fn drop(&mut self) {
        self.phone
            .with(|world| world.forget_question(self.question));
    }
}

impl SimPhone {
    /// The work, unless the phone is gone.
    fn ask<T>(&self, act: impl FnOnce(&mut World) -> Result<T, AppsError>) -> Result<T, AppsError> {
        match self.is_gone() {
            true => Err(AppsError::NotConnected),
            false => self.with(act),
        }
    }

    fn ask_android<T>(
        &self,
        act: impl FnOnce(&mut World) -> Result<T, AppsError>,
    ) -> Result<T, AppsError> {
        self.ask(|world| match world.android {
            true => act(world),
            false => Err(AppsError::Unsupported),
        })
    }

    /// Until the person taps an answer on the phone.
    async fn wait_for_consent(&self, name: String) -> Result<(), AppsError> {
        let question = self.ask(|world| Ok(world.ask_person(name)))?;
        let _asking = Asking {
            phone: self,
            question,
        };
        loop {
            match self.ask(|world| Ok(world.answer_to(question)))? {
                Some(true) => return Ok(()),
                Some(false) => return Err(refused("the person cancelled it on the phone")),
                None => sleep(PAUSE).await,
            }
        }
    }

    async fn put(&self, file: &Path) -> Result<(), AppsError> {
        let new = self.unpack(file).await?;
        if !new.signed {
            return Err(refused("the package has no valid signature"));
        }
        if self.0.options.install_asks {
            self.wait_for_consent(new.package.name.clone()).await?;
        }
        let info = AppInfo {
            name: new.package.name,
            id: new.package.id,
            version: new.package.version,
            system: false,
        };
        let quits = new.quits;
        self.ask(|world| world.install(Installed { info, quits }))
    }

    async fn unpack(&self, file: &Path) -> Result<package::Contents, AppsError> {
        let (file, android) = (file.to_owned(), self.0.options.android);
        on_disk(move || package::open(&file, android)).await
    }

    async fn run(&self, command: &str) -> Result<ShellResult, AppsError> {
        self.ask_android(|_| Ok(()))?;
        let (program, rest) = command.split_once(' ').unwrap_or((command, ""));
        let (code, output, complete) = match program {
            "echo" => (0, format!("{rest}\n"), true),
            "sleep" => {
                let time = Duration::from_secs(rest.trim().parse().unwrap_or(0));
                sleep(time).await;
                (0, String::new(), true)
            }
            // It never ends by itself.
            "yes" => (0, "y\n".repeat(1000), false),
            _ => (127, format!("sh: {program}: not found\n"), true),
        };
        Ok(ShellResult {
            code,
            output,
            complete,
        })
    }
}

impl World {
    fn known(&self, id: &str) -> Result<&Installed, AppsError> {
        self.app(id).ok_or(AppsError::NoSuchApp)
    }

    fn install(&mut self, new: Installed) -> Result<(), AppsError> {
        if self.app(&new.info.id).is_some_and(|old| old.info.system) {
            return Err(refused("this app belongs to the phone"));
        }
        self.stop(&new.info.id);
        self.installed.retain(|app| app.info.id != new.info.id);
        self.installed.push(new);
        Ok(())
    }

    fn uninstall(&mut self, id: &str) -> Result<(), AppsError> {
        if self.known(id)?.info.system {
            return Err(refused("this app belongs to the phone"));
        }
        self.stop(id);
        self.journal.forget(id);
        self.installed.retain(|app| app.info.id != id);
        Ok(())
    }

    /// Only the shop opens links.
    fn open_url(&mut self, url: &str, app: Option<&str>) -> Result<(), AppsError> {
        if app.is_none() && !self.android {
            return Err(refused("an iPhone has to be told which app opens a link"));
        }
        let app = app.unwrap_or(SHOP);
        self.known(app)?;
        let opens = ["shop://", "https://shop.example/"];
        if app != SHOP || !opens.iter().any(|start| url.starts_with(start)) {
            return Err(refused("no app on the phone opens this link"));
        }
        self.launch(app);
        self.link = Some(url.into());
        Ok(())
    }
}

/// Work with a file of this Mac. It may be slow, so nobody waits for it who needs the phone.
async fn on_disk<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, AppsError> + Send + 'static,
) -> Result<T, AppsError> {
    match timeout(LIMIT, spawn_blocking(work)).await {
        Ok(done) => done.unwrap_or_else(|error| Err(AppsError::Failed(error.to_string()))),
        Err(_) => Err(AppsError::Timeout),
    }
}

fn unusable(error: std::io::Error) -> AppsError {
    refused(&error.to_string())
}

fn refused(why: &str) -> AppsError {
    AppsError::Refused(why.into())
}

impl Apps for SimPhone {
    fn list(&self) -> Done<'_, Vec<AppInfo>> {
        Box::pin(async {
            let mut apps = self.ask(|world| {
                let infos = world.installed.iter().map(|app| app.info.clone());
                Ok(infos.collect::<Vec<_>>())
            })?;
            apps.sort_by(|a, b| a.name.cmp(&b.name));
            Ok(apps)
        })
    }

    fn open<'a>(&'a self, id: &'a str) -> Done<'a, ()> {
        Box::pin(async move {
            self.ask(|world| match world.launch(id) {
                true => Ok(()),
                false => Err(AppsError::NoSuchApp),
            })
        })
    }

    fn stop<'a>(&'a self, id: &'a str) -> Done<'a, ()> {
        Box::pin(async move {
            self.ask(|world| {
                world.known(id)?;
                world.stop(id);
                Ok(())
            })
        })
    }

    fn open_url<'a>(&'a self, url: &'a str, app: Option<&'a str>) -> Done<'a, ()> {
        Box::pin(async move { self.ask(|world| world.open_url(url, app)) })
    }

    fn inspect<'a>(&'a self, file: &'a Path) -> Done<'a, Package> {
        Box::pin(async move { Ok(self.unpack(file).await?.package) })
    }

    fn install<'a>(&'a self, file: &'a Path) -> Done<'a, ()> {
        Box::pin(self.put(file))
    }

    fn uninstall<'a>(&'a self, id: &'a str) -> Done<'a, ()> {
        Box::pin(async move { self.ask(|world| world.uninstall(id)) })
    }

    fn logs<'a>(&'a self, id: &'a str, since: Duration) -> Done<'a, Logs> {
        Box::pin(async move {
            self.ask(|world| {
                world.known(id)?;
                Ok(world.journal.logs(id, since, world.now))
            })
        })
    }

    fn crashes<'a>(&'a self, id: &'a str) -> Done<'a, Vec<Crash>> {
        Box::pin(async move {
            self.ask(|world| {
                world.known(id)?;
                Ok(world.journal.crashes(id))
            })
        })
    }

    /// An iPhone does not know it at once.
    fn crashed<'a>(&'a self, id: &'a str, since: Duration) -> Done<'a, Option<String>> {
        Box::pin(async move {
            self.ask(|world| {
                let why = world.journal.crashed(id, since, world.now);
                Ok(why.filter(|_| world.android))
            })
        })
    }

    fn push<'a>(&'a self, from: &'a Path, to: &'a str) -> Done<'a, bool> {
        Box::pin(async move {
            self.ask_android(|_| Ok(()))?;
            let from = from.to_owned();
            let read = move || std::fs::read(from).map_err(unusable);
            let content = Arc::new(on_disk(read).await?);
            self.ask_android(|world| {
                let old = world.files.insert(to.into(), content);
                Ok(old.is_some())
            })
        })
    }

    fn pull<'a>(&'a self, from: &'a str, to: &'a Path) -> Done<'a, ()> {
        Box::pin(async move {
            let content = self.ask_android(|world| {
                let content = world.files.get(from).cloned();
                content.ok_or(refused("there is no such file on the phone"))
            })?;
            let to = to.to_owned();
            on_disk(move || std::fs::write(to, &*content).map_err(unusable)).await
        })
    }

    fn shell<'a>(&'a self, command: &'a str) -> Done<'a, ShellResult> {
        Box::pin(async move {
            let run = timeout(LIMIT, self.run(command)).await;
            run.unwrap_or(Err(AppsError::Timeout))
        })
    }
}
