// SPDX-License-Identifier: AGPL-3.0-only
//! A scripted, in-memory [`BlueZ`] for the ladder's tests.
//!
//! Each call is recorded by name, so a test can assert on order and count.
//! Calls with no script answer `Ok`. A test that needs an error queues it.

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};

use super::heal::{BlueZ, Class, Snapshot};

#[derive(Default)]
pub struct Fake {
    snapshot: RefCell<Option<Result<Snapshot, Class>>>,
    script: RefCell<HashMap<&'static str, VecDeque<Result<(), Class>>>>,
    calls: RefCell<Vec<&'static str>>,
}

impl Fake {
    pub fn new(snapshot: Result<Snapshot, Class>) -> Self {
        let fake = Self::default();
        fake.set(snapshot);
        fake
    }

    /// What the next `snapshot` call reads.
    pub fn set(&self, snapshot: Result<Snapshot, Class>) {
        *self.snapshot.borrow_mut() = Some(snapshot);
    }

    /// Queue results for the named call, in order.
    pub fn script<const N: usize>(&self, call: &'static str, results: [Result<(), Class>; N]) {
        self.script.borrow_mut().entry(call).or_default().extend(results);
    }

    pub fn calls(&self) -> Vec<&'static str> {
        self.calls.borrow().clone()
    }

    pub fn count(&self, call: &str) -> usize {
        self.calls.borrow().iter().filter(|c| **c == call).count()
    }

    pub fn position(&self, call: &str) -> Option<usize> {
        self.calls.borrow().iter().position(|c| *c == call)
    }

    fn step(&self, call: &'static str) -> Result<(), Class> {
        self.calls.borrow_mut().push(call);
        self.script
            .borrow_mut()
            .get_mut(call)
            .and_then(VecDeque::pop_front)
            .unwrap_or(Ok(()))
    }
}

impl BlueZ for Fake {
    fn snapshot(&self) -> Result<Snapshot, Class> {
        self.calls.borrow_mut().push("snapshot");
        self.snapshot.borrow().clone().unwrap_or(Err(Class::BusDown))
    }

    fn connect(&self, _addr: &str) -> Result<(), Class> {
        self.step("connect")
    }

    fn disconnect(&self, _addr: &str) -> Result<(), Class> {
        self.step("disconnect")
    }

    fn pair(&self, _addr: &str) -> Result<(), Class> {
        self.step("pair")
    }

    fn remove_device(&self, _addr: &str) -> Result<(), Class> {
        self.step("remove_device")
    }

    fn set_trusted(&self, _addr: &str, _on: bool) -> Result<(), Class> {
        self.step("set_trusted")
    }

    fn set_blocked(&self, _addr: &str, _on: bool) -> Result<(), Class> {
        self.step("set_blocked")
    }

    fn set_powered(&self, _on: bool) -> Result<(), Class> {
        self.step("set_powered")
    }

    fn start_discovery(&self) -> Result<(), Class> {
        self.step("start_discovery")
    }

    fn stop_discovery(&self) -> Result<(), Class> {
        self.step("stop_discovery")
    }

    fn unblock_rfkill(&self) -> Result<(), Class> {
        self.step("unblock_rfkill")
    }

    fn restart_bluetooth(&self) -> Result<(), Class> {
        self.step("restart_bluetooth")
    }
}
