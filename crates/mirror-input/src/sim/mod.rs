//! A phone that does not exist, with a screen that reacts. A touch hits what its control tree
//! shows at that point, and the next reading shows what the touch did. Everything on it is
//! invented. docs/development.md lists what is where.

mod apps;
mod eyes;
mod fields;
mod finger;
mod journal;
mod link;
mod options;
mod package;
mod pages;
mod screen;
mod world;

use std::sync::{Arc, Mutex, PoisonError};

use tokio::sync::watch;

pub use options::SimOptions;
use world::World;

use crate::iphone_calm::Calm;

/// Cheap to clone, and every clone is the same phone. `control` gives its input side; it is
/// its own `Eyes` and `Apps`.
#[derive(Clone)]
pub struct SimPhone(Arc<Shared>);

struct Shared {
    options: SimOptions,
    world: Mutex<World>,
    /// Of an iPhone.
    calm: Calm,
    /// Until the connection drops. `None`: it does not drop.
    writes_left: watch::Sender<Option<u32>>,
}

impl SimPhone {
    pub fn new(options: SimOptions) -> Self {
        Self(Arc::new(Shared {
            world: Mutex::new(World::new(options.android, options.side.is_some())),
            calm: Calm::default(),
            writes_left: watch::Sender::new(None),
            options,
        }))
    }

    pub fn options(&self) -> &SimOptions {
        &self.0.options
    }

    fn is_gone(&self) -> bool {
        *self.0.writes_left.borrow() == Some(0)
    }

    fn with<T>(&self, act: impl FnOnce(&mut World) -> T) -> T {
        let mut world = self.0.world.lock().unwrap_or_else(PoisonError::into_inner);
        world.act(act)
    }
}

#[cfg(test)]
mod tests;
