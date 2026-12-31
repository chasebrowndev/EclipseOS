// SPDX-License-Identifier: AGPL-3.0-only

//! Quick Look's state (FOG §Performance model, Quick Look): which file the
//! preview sheet shows, the request it waits on, and what came back. Pure: no
//! drawing and no I/O. [`crate::app`] sends the requests and reads the cached
//! PNG in the background; [`crate::view::quick`] draws a [`Quick`].
//!
//! One preview is in flight per client. A reply is taken only when its id is
//! the sheet's current request and its path is the file the sheet shows; any
//! other reply (a file the cursor has left, a cancelled request) is stale and
//! ignored. A reply is taken once: a sheet waiting on nothing ignores repeats.

use ec_fog_proto::{Kind, PreviewContent, PreviewFailure};
use iced::widget::{image, Id};

/// The scrollable that holds a text preview. Page keys scroll it.
pub fn text_id() -> Id {
    Id::new("fog-quick-text")
}

/// What the sheet knows about the cursor's file before the daemon answers.
/// Taken from the listing, so the header and the facts show at once, with no
/// I/O on the UI thread.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Facts {
    /// The file's absolute path (raw bytes), as the request names it.
    pub path: Vec<u8>,
    /// The file's name (raw bytes), for the header.
    pub name: Vec<u8>,
    pub kind: Kind,
    pub mode: Option<u32>,
    /// From the listing: `None` until phase 2 has sent them.
    pub size: Option<u64>,
    pub mtime_ns: Option<i128>,
    /// The cursor's place in the listing: 1-based, and the listing's length.
    pub at: (usize, usize),
}

/// The sheet's state: the request it is on, the file's own facts, and what
/// it shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Quick {
    /// The request this sheet is waiting on, or was answered by.
    pub id: u64,
    pub facts: Facts,
    /// Size and mtime as the preview read them. A followed symlink reports
    /// its target. `None` until the daemon answers.
    pub size: Option<u64>,
    pub mtime_ns: Option<i128>,
    pub show: Show,
}

/// What the hero shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Show {
    /// Waiting for the daemon. The picture's ground is empty meanwhile: no
    /// spinner, and the previous file's content is never kept.
    Loading,
    /// The daemon's downscaled PNG is being read in the background.
    Reading {
        width: u32,
        height: u32,
    },
    /// The picture, ready to draw. `width` and `height` are the original's.
    Image {
        handle: image::Handle,
        width: u32,
        height: u32,
    },
    Text {
        text: String,
        truncated: bool,
    },
    Directory {
        items: u32,
        truncated: bool,
    },
    /// Not previewable: the facts card stands in.
    Other,
    Failed(Failure),
}

/// Why the hero has no preview.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failure {
    /// The daemon refused or could not preview the file.
    Daemon(PreviewFailure),
    /// The daemon's cached PNG could not be read.
    Read,
}

/// What the owner of the sheet must do after a reply.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// The reply was stale or repeated: nothing changed.
    Ignore,
    /// The state changed; nothing else to do.
    Shown,
    /// Read this cached PNG (absolute path, raw bytes) in the background and
    /// answer with [`Quick::on_bytes`].
    Read(Vec<u8>),
}

impl Quick {
    /// A sheet for the cursor's file, waiting on request `id`.
    pub fn open(id: u64, facts: Facts) -> Self {
        Self {
            id,
            facts,
            size: None,
            mtime_ns: None,
            show: Show::Loading,
        }
    }

    /// The cursor is on `facts`. The same file only refreshes the facts (its
    /// place in the listing may have moved) and returns `false`. Another file
    /// takes request `id`, starts loading and returns `true`: the caller
    /// sends the request. The daemon cancels the one it replaces.
    pub fn follow(&mut self, id: u64, facts: Facts) -> bool {
        if self.facts.path == facts.path {
            self.facts = facts;
            return false;
        }
        self.id = id;
        self.facts = facts;
        self.size = None;
        self.mtime_ns = None;
        self.show = Show::Loading;
        true
    }

    /// Still waiting on the daemon.
    pub fn loading(&self) -> bool {
        matches!(self.show, Show::Loading)
    }

    /// Whether `id` and `path` are the request and file this sheet waits on.
    fn current(&self, id: u64, path: &[u8]) -> bool {
        self.id == id && self.facts.path == path && self.loading()
    }

    /// A [`ec_fog_proto::Reply::Preview`] for request `id`.
    pub fn on_reply(
        &mut self,
        id: u64,
        path: &[u8],
        size: u64,
        mtime_ns: i128,
        content: PreviewContent,
    ) -> Step {
        if !self.current(id, path) {
            return Step::Ignore;
        }
        self.size = Some(size);
        self.mtime_ns = Some(mtime_ns);
        match content {
            PreviewContent::Image {
                cached,
                width,
                height,
            } => {
                self.show = Show::Reading { width, height };
                Step::Read(cached)
            }
            PreviewContent::Text { text, truncated } => {
                self.show = Show::Text { text, truncated };
                Step::Shown
            }
            PreviewContent::Directory { items, truncated } => {
                self.show = Show::Directory { items, truncated };
                Step::Shown
            }
            PreviewContent::Other { .. } => {
                self.show = Show::Other;
                Step::Shown
            }
        }
    }

    /// A [`ec_fog_proto::Reply::PreviewFailed`] for request `id`.
    pub fn on_failed(&mut self, id: u64, path: &[u8], reason: PreviewFailure) -> bool {
        if !self.current(id, path) {
            return false;
        }
        self.show = Show::Failed(Failure::Daemon(reason));
        true
    }

    /// The cached PNG of request `id` read in the background; `None` when the
    /// read failed. Only a sheet still reading that request takes it.
    pub fn on_bytes(&mut self, id: u64, bytes: Option<Vec<u8>>) -> bool {
        if self.id != id {
            return false;
        }
        let Show::Reading { width, height } = self.show else {
            return false;
        };
        self.show = match bytes {
            Some(bytes) => Show::Image {
                handle: image::Handle::from_bytes(bytes),
                width,
                height,
            },
            None => Show::Failed(Failure::Read),
        };
        true
    }

    /// The request to send again when the connection comes back, if the
    /// last one was never answered.
    pub fn resend(&self) -> Option<&[u8]> {
        self.loading().then_some(self.facts.path.as_slice())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts(path: &str, at: usize) -> Facts {
        Facts {
            path: path.as_bytes().to_vec(),
            name: path.rsplit('/').next().unwrap_or("").as_bytes().to_vec(),
            kind: Kind::File,
            mode: None,
            size: Some(10),
            mtime_ns: None,
            at: (at, 5),
        }
    }

    fn png() -> Vec<u8> {
        b"\x89PNG\r\n\x1a\n".to_vec()
    }

    fn image(cached: &str) -> PreviewContent {
        PreviewContent::Image {
            cached: cached.as_bytes().to_vec(),
            width: 4000,
            height: 3000,
        }
    }

    #[test]
    fn opens_loading_on_the_cursor_file() {
        let q = Quick::open(7, facts("/d/a.png", 1));
        assert_eq!(q.id, 7);
        assert!(q.loading());
        assert_eq!(q.resend(), Some(&b"/d/a.png"[..]));
    }

    #[test]
    fn the_same_file_only_refreshes_its_place() {
        let mut q = Quick::open(1, facts("/d/a.txt", 1));
        assert!(!q.follow(2, facts("/d/a.txt", 3)));
        assert_eq!(q.id, 1, "no new request for the same file");
        assert_eq!(q.facts.at, (3, 5));
    }

    #[test]
    fn another_file_starts_a_new_request_and_drops_the_old_content() {
        let mut q = Quick::open(1, facts("/d/a.txt", 1));
        q.on_reply(
            1,
            b"/d/a.txt",
            10,
            0,
            PreviewContent::Text {
                text: "hello".into(),
                truncated: false,
            },
        );
        assert!(q.follow(2, facts("/d/b.txt", 2)));
        assert_eq!(q.id, 2);
        assert!(q.loading(), "the previous file's text must not stay up");
        assert_eq!(q.size, None);
    }

    #[test]
    fn a_reply_for_a_file_the_cursor_left_is_ignored() {
        let mut q = Quick::open(1, facts("/d/a.txt", 1));
        q.follow(2, facts("/d/b.txt", 2));
        let step = q.on_reply(
            1,
            b"/d/a.txt",
            10,
            0,
            PreviewContent::Other { kind: Kind::File },
        );
        assert_eq!(step, Step::Ignore);
        assert!(q.loading());
    }

    #[test]
    fn a_reply_with_the_right_file_but_an_old_id_is_ignored() {
        let mut q = Quick::open(5, facts("/d/a.txt", 1));
        let step = q.on_reply(
            4,
            b"/d/a.txt",
            10,
            0,
            PreviewContent::Other { kind: Kind::File },
        );
        assert_eq!(step, Step::Ignore);
        assert!(q.loading());
    }

    #[test]
    fn a_repeated_reply_is_ignored() {
        let mut q = Quick::open(1, facts("/d/a.txt", 1));
        let text = || PreviewContent::Text {
            text: "x".into(),
            truncated: false,
        };
        assert_eq!(q.on_reply(1, b"/d/a.txt", 1, 0, text()), Step::Shown);
        assert_eq!(
            q.on_reply(
                1,
                b"/d/a.txt",
                1,
                0,
                PreviewContent::Other { kind: Kind::File }
            ),
            Step::Ignore
        );
        assert!(matches!(q.show, Show::Text { .. }));
    }

    #[test]
    fn text_keeps_its_truncation() {
        let mut q = Quick::open(1, facts("/d/a.log", 1));
        q.on_reply(
            1,
            b"/d/a.log",
            99,
            5,
            PreviewContent::Text {
                text: "line".into(),
                truncated: true,
            },
        );
        assert_eq!(
            q.show,
            Show::Text {
                text: "line".into(),
                truncated: true
            }
        );
        assert_eq!((q.size, q.mtime_ns), (Some(99), Some(5)));
    }

    #[test]
    fn a_directory_counts_its_items() {
        let mut q = Quick::open(1, facts("/d/sub", 1));
        q.on_reply(
            1,
            b"/d/sub",
            4096,
            0,
            PreviewContent::Directory {
                items: 10_000,
                truncated: true,
            },
        );
        assert_eq!(
            q.show,
            Show::Directory {
                items: 10_000,
                truncated: true
            }
        );
    }

    #[test]
    fn an_image_is_read_in_the_background_then_shown() {
        let mut q = Quick::open(3, facts("/d/a.png", 1));
        let step = q.on_reply(3, b"/d/a.png", 800, 0, image("/cache/x.png"));
        assert_eq!(step, Step::Read(b"/cache/x.png".to_vec()));
        assert_eq!(
            q.show,
            Show::Reading {
                width: 4000,
                height: 3000
            }
        );

        assert!(q.on_bytes(3, Some(png())));
        assert!(matches!(
            q.show,
            Show::Image {
                width: 4000,
                height: 3000,
                ..
            }
        ));
    }

    #[test]
    fn an_unreadable_cache_file_is_a_failure_not_a_stall() {
        let mut q = Quick::open(3, facts("/d/a.png", 1));
        q.on_reply(3, b"/d/a.png", 800, 0, image("/cache/gone.png"));
        assert!(q.on_bytes(3, None));
        assert_eq!(q.show, Show::Failed(Failure::Read));
    }

    #[test]
    fn bytes_for_a_request_the_sheet_has_left_are_ignored() {
        let mut q = Quick::open(3, facts("/d/a.png", 1));
        q.on_reply(3, b"/d/a.png", 800, 0, image("/cache/x.png"));
        q.follow(4, facts("/d/b.png", 2));
        assert!(!q.on_bytes(3, Some(png())));
        assert!(q.loading());
    }

    #[test]
    fn bytes_before_the_reply_are_ignored() {
        let mut q = Quick::open(3, facts("/d/a.png", 1));
        assert!(!q.on_bytes(3, Some(png())));
        assert!(q.loading());
    }

    #[test]
    fn a_failure_for_the_current_request_is_shown() {
        let mut q = Quick::open(9, facts("/d/a.bin", 1));
        assert!(q.on_failed(9, b"/d/a.bin", PreviewFailure::Corrupt));
        assert_eq!(
            q.show,
            Show::Failed(Failure::Daemon(PreviewFailure::Corrupt))
        );
    }

    #[test]
    fn a_stale_failure_is_ignored() {
        let mut q = Quick::open(9, facts("/d/a.bin", 1));
        assert!(!q.on_failed(8, b"/d/a.bin", PreviewFailure::Corrupt));
        assert!(!q.on_failed(9, b"/d/other", PreviewFailure::Corrupt));
        assert!(q.loading());
        assert_eq!(q.resend(), Some(&b"/d/a.bin"[..]));
    }

    #[test]
    fn a_resend_after_reconnect_only_while_loading() {
        let mut q = Quick::open(1, facts("/d/a.txt", 1));
        q.on_reply(
            1,
            b"/d/a.txt",
            1,
            0,
            PreviewContent::Other { kind: Kind::File },
        );
        assert_eq!(q.resend(), None);
    }
}
