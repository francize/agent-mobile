//! Skydive's own picture of an Android phone. The phone encodes it, this Mac only passes it on.

use std::future::pending;

use mirror_input::{AndroidLink, Picture, PictureFormat};
use tokio::sync::mpsc;

pub struct PhoneVideo {
    link: AndroidLink,
    pictures: Option<mpsc::Receiver<Picture>>,
    shown: Option<PictureFormat>,
}

impl PhoneVideo {
    pub fn new(link: AndroidLink) -> Self {
        Self {
            link,
            pictures: None,
            shown: None,
        }
    }

    /// The phone encodes a second picture only while someone looks at it.
    pub fn run(&mut self, wanted: bool) {
        if wanted == self.pictures.is_some() {
            return;
        }
        if wanted {
            self.pictures = Some(self.link.start_agent());
        } else {
            self.pictures = None;
            self.link.stop_agent();
        }
    }

    /// `None` once the phone cannot send any more. Cancel safe; pending while nobody looks.
    pub async fn next(&mut self) -> Option<Picture> {
        match &mut self.pictures {
            Some(pictures) => pictures.recv().await,
            None => pending().await,
        }
    }

    /// Whether the picture differs from the last one in size or turn. A new encoder alone does
    /// not count: a resize would end what the agent is doing.
    pub fn turned(&mut self, format: PictureFormat) -> bool {
        self.shown.replace(format) != Some(format)
    }
}

impl Drop for PhoneVideo {
    fn drop(&mut self) {
        self.run(false);
    }
}
