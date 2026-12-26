// SPDX-License-Identifier: AGPL-3.0-only
//! Where the daemon learns its settings: the control socket, the way the bar
//! and the toast stack do. `get_config {path}` for each `night-light.*` key,
//! once on connect and again on every `config` event (a successful hot
//! reload). No second channel, no file watch.
//!
//! A compositor that is not there yet, or that restarts, is ordinary: the
//! last settings stay in force and the connection is retried.

use std::os::fd::RawFd;
use std::time::{Duration, Instant};

use ec_ipc::{Client, EventKind};
use serde_json::json;

use crate::schedule::{value_of, Settings, KEYS};

const RETRY: Duration = Duration::from_secs(3);

pub struct Source {
    client: Option<Client>,
    retry_at: Instant,
    pub settings: Settings,
}

impl Source {
    pub fn new() -> Self {
        Self {
            client: None,
            retry_at: Instant::now(),
            settings: Settings::default(),
        }
    }

    /// The socket to poll for readability, while connected.
    pub fn fd(&self) -> Option<RawFd> {
        self.client.as_ref().map(Client::as_raw_fd)
    }

    /// Connect if due, read pending events, refetch on a reload. Returns
    /// whether the settings changed.
    pub fn service(&mut self) -> bool {
        let before = self.settings.clone();
        if self.client.is_none() && Instant::now() >= self.retry_at {
            self.retry_at = Instant::now() + RETRY;
            if let Ok(mut c) = Client::connect() {
                if c.subscribe(&[EventKind::Config]).is_ok() {
                    self.client = Some(c);
                    self.refetch();
                }
            }
        }
        let mut reload = false;
        if let Some(c) = self.client.as_mut() {
            loop {
                match c.poll_event() {
                    Ok(Some(ev)) => reload |= ev.kind == EventKind::Config,
                    Ok(None) => break,
                    Err(e) => {
                        eprintln!("ec-nightlight: control socket lost ({e}); will reconnect");
                        self.client = None;
                        break;
                    }
                }
            }
        }
        if reload {
            self.refetch();
        }
        self.settings != before
    }

    fn refetch(&mut self) {
        let Some(c) = self.client.as_mut() else { return };
        let mut next = self.settings.clone();
        for key in KEYS {
            match c.call("get_config", json!({ "path": key })) {
                Ok(reply) => {
                    if let Some(v) = value_of(&reply) {
                        next.set(key, v);
                    }
                }
                // An older compositor without the key: keep the default.
                Err(ec_ipc::Error::Rpc { .. }) => {}
                Err(e) => {
                    eprintln!("ec-nightlight: reading {key} failed ({e}); will reconnect");
                    self.client = None;
                    return;
                }
            }
        }
        self.settings = next;
    }
}

impl Default for Source {
    fn default() -> Self {
        Self::new()
    }
}
