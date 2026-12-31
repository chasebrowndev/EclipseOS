// SPDX-License-Identifier: AGPL-3.0-only
//! The `zwlr_gamma_control_v1` client: one control per output while a ramp
//! other than the identity is wanted, none otherwise.
//!
//! Holding no control when the screen is neutral leaves the outputs free for
//! another gamma client, and the compositor restores the identity ramp the
//! moment a control goes away. A control the compositor answers with `failed`
//! (a nested session, another client holding the output) or a `gamma_size` of
//! 0 (a backend without a LUT) is logged once, left alone, and tried again on
//! the next [`Gamma::retry_failed`]; it never takes the daemon down.

use std::fs::File;
use std::io::{self, Seek, Write};
use std::os::fd::{AsFd, AsRawFd, FromRawFd, RawFd};

use wayland_client::{
    protocol::{wl_output::WlOutput, wl_registry},
    Connection, Dispatch, EventQueue, Proxy, QueueHandle,
};
use wayland_protocols_wlr::gamma_control::v1::client::{
    zwlr_gamma_control_manager_v1::ZwlrGammaControlManagerV1,
    zwlr_gamma_control_v1::{self, ZwlrGammaControlV1},
};

use crate::ramp::ramp_bytes;

/// Where one output stands.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct SlotState {
    /// Ramp entries per channel; 0 until the compositor says.
    pub size: u32,
    /// The compositor refused control, or the output has no LUT.
    pub failed: bool,
    /// The failure was already logged.
    pub warned: bool,
    /// The (kelvin, dim percent) last sent.
    pub applied: Option<(u32, u32)>,
}

impl SlotState {
    pub fn on_size(&mut self, size: u32) {
        if size == 0 {
            self.failed = true;
        } else {
            self.size = size;
        }
    }

    pub fn on_failed(&mut self) {
        self.failed = true;
        self.size = 0;
        self.applied = None;
    }

    /// Should `level` be sent now?
    pub fn wants(&self, level: (u32, u32)) -> bool {
        !self.failed && self.size > 0 && self.applied != Some(level)
    }

    /// Forget everything about the control (it was destroyed).
    pub fn released(&mut self) {
        self.size = 0;
        self.applied = None;
    }
}

struct Slot {
    name: u32,
    output: WlOutput,
    control: Option<ZwlrGammaControlV1>,
    st: SlotState,
}

#[derive(Default)]
struct State {
    manager: Option<ZwlrGammaControlManagerV1>,
    slots: Vec<Slot>,
}

pub struct Gamma {
    conn: Connection,
    queue: EventQueue<State>,
    state: State,
}

impl Gamma {
    pub fn connect() -> Result<Gamma, String> {
        let conn = Connection::connect_to_env().map_err(|e| format!("no Wayland display: {e}"))?;
        let queue = conn.new_event_queue::<State>();
        let qh = queue.handle();
        conn.display().get_registry(&qh, ());
        let mut g = Gamma {
            conn,
            queue,
            state: State::default(),
        };
        g.queue
            .roundtrip(&mut g.state)
            .map_err(|e| format!("registry roundtrip: {e}"))?;
        if g.state.manager.is_none() {
            eprintln!("ec-nightlight: the compositor offers no zwlr_gamma_control_manager_v1; idling");
        }
        Ok(g)
    }

    /// Outputs the compositor has announced.
    pub fn outputs(&self) -> usize {
        self.state.slots.len()
    }

    /// Wait up to `timeout_ms` for the Wayland socket or `extra`, dispatching
    /// whatever arrives. Returns whether `extra` is readable.
    pub fn wait(&mut self, extra: Option<RawFd>, timeout_ms: i32) -> io::Result<bool> {
        // Anything already queued is handled before sleeping.
        self.queue
            .dispatch_pending(&mut self.state)
            .map_err(|e| io::Error::other(e.to_string()))?;
        self.queue.flush().map_err(|e| io::Error::other(e.to_string()))?;
        let Some(guard) = self.queue.prepare_read() else {
            return Ok(false);
        };
        let mut fds = [
            libc::pollfd {
                fd: guard.connection_fd().as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            },
            libc::pollfd {
                fd: extra.unwrap_or(-1),
                events: libc::POLLIN,
                revents: 0,
            },
        ];
        // SAFETY: `fds` is a valid array of two pollfds; a negative fd is
        // ignored by poll.
        let n = unsafe { libc::poll(fds.as_mut_ptr(), 2, timeout_ms) };
        if n < 0 {
            let e = io::Error::last_os_error();
            return if e.kind() == io::ErrorKind::Interrupted {
                Ok(false)
            } else {
                Err(e)
            };
        }
        if fds[0].revents != 0 {
            match guard.read() {
                Ok(_) => {}
                Err(wayland_client::backend::WaylandError::Io(e))
                    if e.kind() == io::ErrorKind::WouldBlock => {}
                Err(e) => return Err(io::Error::other(e.to_string())),
            }
        } else {
            drop(guard);
        }
        self.queue
            .dispatch_pending(&mut self.state)
            .map_err(|e| io::Error::other(e.to_string()))?;
        Ok(fds[1].revents != 0)
    }

    /// Drive every output toward `level` (kelvin, dim percent). `None` releases them all, which
    /// restores the identity ramp. Cheap to call every tick.
    pub fn apply(&mut self, level: Option<(u32, u32)>) {
        let qh = self.queue.handle();
        let State { manager, slots } = &mut self.state;
        for slot in slots.iter_mut() {
            let Some(k) = level else {
                if let Some(c) = slot.control.take() {
                    c.destroy();
                }
                slot.st.released();
                continue;
            };
            if slot.control.is_none() && !slot.st.failed {
                if let Some(m) = manager {
                    slot.control = Some(m.get_gamma_control(&slot.output, &qh, slot.name));
                }
            }
            if slot.st.failed && !slot.st.warned {
                slot.st.warned = true;
                eprintln!(
                    "ec-nightlight: output {} cannot be tinted (gamma control refused or no gamma table); leaving it alone",
                    slot.name
                );
            }
            if !slot.st.wants(k) {
                continue;
            }
            let Some(control) = slot.control.as_ref() else {
                continue;
            };
            match send_ramp(control, k.0, k.1, slot.st.size as usize) {
                Ok(()) => slot.st.applied = Some(k),
                Err(e) => {
                    eprintln!(
                        "ec-nightlight: could not build the ramp for output {}: {e}",
                        slot.name
                    );
                    slot.st.failed = true;
                }
            }
        }
        let _ = self.conn.flush();
    }

    /// Give outputs that failed another chance (called on a change of wanted
    /// state and on the slow tick). The failure is logged once per output
    /// until it succeeds.
    pub fn retry_failed(&mut self) {
        for slot in &mut self.state.slots {
            if slot.st.failed {
                if let Some(c) = slot.control.take() {
                    c.destroy();
                }
                slot.st.failed = false;
                slot.st.released();
            }
        }
    }

    /// Any output currently holding a control it could use.
    pub fn any_active(&self) -> bool {
        self.state
            .slots
            .iter()
            .any(|s| s.control.is_some() && !s.st.failed)
    }
}

/// Fill a memfd with the ramp and hand it over. The fd's offset is left at 0:
/// the compositor reads from the start without seeking.
fn send_ramp(control: &ZwlrGammaControlV1, kelvin: u32, dim: u32, size: usize) -> io::Result<()> {
    // SAFETY: memfd_create with a NUL-terminated static name and a flag.
    let raw = unsafe { libc::memfd_create(c"ec-nightlight-ramp".as_ptr(), libc::MFD_CLOEXEC) };
    if raw < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `raw` is a fresh descriptor we own.
    let mut file = unsafe { File::from_raw_fd(raw) };
    file.write_all(&ramp_bytes(kelvin as f32, dim as f32, size))?;
    file.rewind()?;
    control.set_gamma(file.as_fd());
    Ok(())
}

impl Dispatch<wl_registry::WlRegistry, ()> for State {
    fn event(
        state: &mut Self,
        registry: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        match event {
            wl_registry::Event::Global {
                name,
                interface,
                version,
            } => match interface.as_str() {
                "wl_output" => {
                    let output = registry.bind::<WlOutput, _, _>(name, version.min(4), qh, name);
                    state.slots.push(Slot {
                        name,
                        output,
                        control: None,
                        st: SlotState::default(),
                    });
                }
                "zwlr_gamma_control_manager_v1" => {
                    state.manager = Some(registry.bind::<ZwlrGammaControlManagerV1, _, _>(name, 1, qh, ()));
                }
                _ => {}
            },
            wl_registry::Event::GlobalRemove { name } => {
                if let Some(i) = state.slots.iter().position(|s| s.name == name) {
                    let slot = state.slots.remove(i);
                    if let Some(c) = slot.control {
                        c.destroy();
                    }
                    if slot.output.version() >= 3 {
                        slot.output.release();
                    }
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<WlOutput, u32> for State {
    fn event(
        _: &mut Self,
        _: &WlOutput,
        _: <WlOutput as wayland_client::Proxy>::Event,
        _: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ZwlrGammaControlManagerV1, ()> for State {
    fn event(
        _: &mut Self,
        _: &ZwlrGammaControlManagerV1,
        _: <ZwlrGammaControlManagerV1 as wayland_client::Proxy>::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ZwlrGammaControlV1, u32> for State {
    fn event(
        state: &mut Self,
        _: &ZwlrGammaControlV1,
        event: zwlr_gamma_control_v1::Event,
        name: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let Some(slot) = state.slots.iter_mut().find(|s| s.name == *name) else {
            return;
        };
        match event {
            zwlr_gamma_control_v1::Event::GammaSize { size } => slot.st.on_size(size),
            zwlr_gamma_control_v1::Event::Failed => {
                slot.st.on_failed();
                // The object is dead after `failed`; drop it.
                if let Some(c) = slot.control.take() {
                    c.destroy();
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_slot_waits_for_its_size_then_sends_once_per_temperature() {
        let mut s = SlotState::default();
        assert!(!s.wants((3400, 0)), "no size yet");
        s.on_size(256);
        assert!(s.wants((3400, 0)));
        s.applied = Some((3400, 0));
        assert!(!s.wants((3400, 0)));
        assert!(s.wants((3300, 0)));
        assert!(s.wants((3400, 10)), "a dim change alone is sent");
    }

    #[test]
    fn failed_and_size_zero_slots_are_left_alone() {
        let mut s = SlotState::default();
        s.on_size(0);
        assert!(s.failed && !s.wants((3400, 0)));
        let mut s = SlotState::default();
        s.on_size(256);
        s.applied = Some((3000, 0));
        s.on_failed();
        assert!(!s.wants((3400, 0)));
        assert_eq!((s.size, s.applied), (0, None));
    }

    #[test]
    fn releasing_forgets_what_was_sent() {
        let mut s = SlotState::default();
        s.on_size(256);
        s.applied = Some((3400, 0));
        s.released();
        assert_eq!((s.size, s.applied), (0, None));
        assert!(!s.wants((3400, 0)), "a new control must report its size first");
    }
}
