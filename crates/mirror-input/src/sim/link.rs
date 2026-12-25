//! The connection that carries fingers, keys and buttons to the simulated phone.

use std::time::Duration;

use futures_util::future::{BoxFuture, ready};
use tokio::sync::mpsc::UnboundedSender;
use tokio::time::sleep;

use super::SimPhone;
use super::screen::Point;
use super::world::World;
use crate::android::AndroidPhone;
use crate::orientation::{Orientation, PanelPoint};
use crate::owner::{Phone, iphone_press};
use crate::session::{ControlEvent, ControlSession};
use crate::types::Button;

const KEY_V: u16 = 0x19;
/// Until an iPhone has said which way it was turned.
const TURNING: Duration = Duration::from_millis(50);

struct Link<const ANDROID: bool>(SimPhone);

impl SimPhone {
    /// Connects to it. What was done to it before stays. Must be called within a tokio runtime.
    pub fn control(&self, events: UnboundedSender<ControlEvent>) -> ControlSession {
        let phone = self.clone();
        match self.0.options.android {
            true => ControlSession::start(events, async { Ok(Link::<true>::new(phone)) }),
            false => ControlSession::start(events, async { Ok(Link::<false>::new(phone)) }),
        }
    }
}

impl<const ANDROID: bool> Link<ANDROID> {
    fn new(phone: SimPhone) -> Self {
        let writes = phone.0.options.drops_after;
        phone.0.writes_left.send_replace(writes);
        Self(phone)
    }

    /// One write that the phone takes, if it is still there.
    fn write<T>(&self, act: impl FnOnce(&mut World) -> T) -> Result<T, String> {
        let left = *self.0.0.writes_left.borrow();
        if left == Some(0) {
            return Err("the phone is gone".into());
        }
        let result = self.0.with(act);
        if let Some(left) = left {
            self.0.0.writes_left.send_replace(Some(left - 1));
        }
        if left == Some(1) {
            self.0.with(World::let_go);
        }
        Ok(result)
    }

    /// An iPhone reports in the portrait of its panel, whichever way it is turned.
    fn visible(&self, world: &World, (x, y): PanelPoint) -> Point {
        let part = |value: u16| f64::from(value) / f64::from(u16::MAX);
        match world.landscape() && !ANDROID {
            true if self.side() == Orientation::Right => (1.0 - part(y), part(x)),
            true => (part(y), 1.0 - part(x)),
            false => (part(x), part(y)),
        }
    }

    fn side(&self) -> Orientation {
        self.0.0.options.side.unwrap_or(Orientation::Left)
    }
}

impl<const ANDROID: bool> Phone for Link<ANDROID> {
    const FRAME_POINTS: bool = ANDROID;
    const TELLS_CANCEL: bool = ANDROID;

    fn press(button: Button) -> Option<(u16, Duration, u8)> {
        match ANDROID {
            true => AndroidPhone::press(button),
            false => iphone_press(button),
        }
    }

    fn has_key(usage: u16) -> bool {
        !ANDROID || AndroidPhone::has_key(usage)
    }

    async fn touch(&mut self, contact: bool, point: PanelPoint, _: u64) -> Result<(), String> {
        self.write(|world| world.touch(contact, self.visible(world, point)))
    }

    /// Only an Android phone can tell this from a lift.
    async fn cancel(&mut self, point: PanelPoint, stamp: u64) -> Result<(), String> {
        match ANDROID {
            true => self.write(World::cancel),
            false => self.touch(false, point, stamp).await,
        }
    }

    async fn key(&mut self, usage: u16, down: bool) -> Result<(), String> {
        self.write(|world| world.key(usage, down))
    }

    /// Both kinds of codes, they do not overlap. The volume is not on the screen.
    async fn button(&mut self, code: u16, down: bool) -> Result<(), String> {
        self.write(|world| match code {
            _ if !down => {}
            3 | 0x40 => world.home(),
            4 => world.back(),
            187 => world.switcher(),
            223 | 0x30 => world.lock(),
            _ => {}
        })
    }

    async fn set_clipboard(&mut self, text: &str) -> Result<(), String> {
        self.write(|world| world.clipboard = text.into())
    }

    async fn paste(&mut self, text: &str) -> Option<Result<bool, String>> {
        let paste = |world: &mut World| {
            world.clipboard = text.into();
            world.insert(text)
        };
        ANDROID.then(|| self.write(paste))
    }

    fn landscape(&self) -> BoxFuture<'static, Orientation> {
        let side = self.side();
        Box::pin(async move {
            sleep(TURNING).await;
            side
        })
    }

    fn orientation(&self) -> BoxFuture<'static, Option<Orientation>> {
        let turned = match self.0.with(|world| world.landscape()) {
            true => self.side(),
            false => Orientation::Up,
        };
        Box::pin(ready(Some(turned)))
    }

    fn lost(&self) -> BoxFuture<'static, ()> {
        let mut left = self.0.0.writes_left.subscribe();
        Box::pin(async move {
            let _ = left.wait_for(|left| *left == Some(0)).await;
        })
    }
}

impl World {
    /// Letters, digits and spaces, plus what Skydive presses.
    fn key(&mut self, usage: u16, down: bool) {
        if (0xE0..=0xE7).contains(&usage) {
            self.keys.retain(|key| *key != usage);
            if down {
                self.keys.push(usage);
            }
            return;
        }
        let holds = |either: [u16; 2]| self.keys.iter().any(|key| either.contains(key));
        let (shift, command) = (holds([0xE1, 0xE5]), holds([0xE3, 0xE7]));
        match usage {
            _ if !down => {}
            KEY_V if command => drop(self.insert(&self.clipboard.clone())),
            _ if command => {}
            0x28 => drop(self.submit()),
            0x29 if self.android => self.back(),
            0x2A => self.delete(),
            _ => drop(self.insert(typed(usage, shift).as_str())),
        }
    }
}

fn typed(usage: u16, shift: bool) -> String {
    let nth = |first: char, from: u16| char::from_u32(first as u32 + u32::from(usage - from));
    let key = match usage {
        0x04..=0x1D if shift => nth('A', 0x04),
        0x04..=0x1D => nth('a', 0x04),
        0x1E..=0x26 => nth('1', 0x1E),
        0x27 => Some('0'),
        0x2C => Some(' '),
        _ => None,
    };
    key.map(String::from).unwrap_or_default()
}
