// SPDX-License-Identifier: AGPL-3.0-only
//! Synthetic input (COMP-04 §6).
//!
//! A headless session has no input device, so events reach it through this
//! path alone: the conformance harness, the IPC layer and (later) agent seats
//! all call in here. The point of routing them through `AbyssState` rather
//! than through `PointerHandle` directly is that everything a real device
//! event triggers — idle activity, output focus, focus-follows-mouse, cursor
//! clamping, session-lock suppression — happens for an injected event too. A
//! test that drove the seat handle directly would be testing the seat, not the
//! compositor.

use smithay::{
    backend::input::{ButtonState, TouchSlot},
    input::{
        pointer::ButtonEvent,
        touch::{DownEvent, MotionEvent as TouchMotionEvent, UpEvent},
    },
    utils::{Logical, Point, SERIAL_COUNTER},
};

use crate::state::AbyssState;

use smithay::input::keyboard::{Keycode, Keysym};
use smithay::reexports::calloop::{
    timer::{TimeoutAction, Timer},
    RegistrationToken,
};

/// A scripted drag waiting out its `hold-ms` with the button down. Owned by
/// `AbyssState`; the timer behind `token` releases it.
#[derive(Debug)]
pub struct DragHold {
    button: u32,
    held: Vec<Keycode>,
    token: RegistrationToken,
    /// The window under the press: only its going away ends the hold.
    window: Option<smithay::desktop::Window>,
}

/// Keys held down for a control client (`press_key` with `action: "down"`).
/// The modifiers and the key, in press order; let go in reverse.
#[derive(Debug)]
pub struct HeldKeys {
    conn: u64,
    codes: Vec<Keycode>,
    deadline: std::time::Instant,
    token: RegistrationToken,
}

/// Longest a scripted key may be held, and the default.
pub const HOLD_MAX_MS: u64 = 120_000;
pub const HOLD_DEFAULT_MS: u64 = 10_000;

/// Event-time spacing between the clicks of a scripted multi-click.
const CLICK_STEP_MS: u32 = 40;

/// A key, and the Shift that must be held to get its keysym.
#[derive(Clone, Copy)]
struct KeySeq {
    shift: Option<Keycode>,
    key: Keycode,
}

/// Find the key that types `sym` in the seat's active layout, bare or shifted.
fn find_key(state: &mut AbyssState, sym: u32) -> Option<KeySeq> {
    let kbd = state.seat.get_keyboard()?;
    kbd.with_xkb_state(state, |ctx| {
        let xkb = ctx.xkb().lock().ok()?;
        // SAFETY: the keymap reference does not outlive the guard.
        let keymap = unsafe { xkb.keymap() };
        let active = xkb.active_layout().0;
        let target = Keysym::new(sym);
        let shift = Keysym::new(0xffe1);
        let mut shift_key = None;
        let mut best: Option<(Keycode, u32)> = None;
        for raw in keymap.min_keycode().raw()..=keymap.max_keycode().raw() {
            let code = Keycode::new(raw);
            let layouts = keymap.num_layouts_for_key(code);
            if layouts == 0 {
                continue;
            }
            let layout = active.min(layouts - 1);
            for level in 0..keymap.num_levels_for_key(code, layout).min(2) {
                let syms = keymap.key_get_syms_by_level(code, layout, level);
                if level == 0 && shift_key.is_none() && syms == [shift] {
                    shift_key = Some(code);
                }
                if syms.contains(&target) && best.is_none_or(|(_, l)| level < l) {
                    best = Some((code, level));
                }
            }
        }
        let (key, level) = best?;
        match level {
            0 => Some(KeySeq { shift: None, key }),
            _ => Some(KeySeq {
                shift: Some(shift_key?),
                key,
            }),
        }
    })
}

impl AbyssState {
    /// Absolute pointer motion, in global compositor coordinates.
    pub fn inject_pointer_absolute(&mut self, location: Point<f64, Logical>, time: u32) {
        if self.trusted_ui.active() {
            return;
        }
        super::idle::on_activity(self);
        self.pointer_moved(location, time);
    }

    /// Relative pointer motion. Both the relative-pointer protocol event and
    /// the absolute one are sent, in that order — the same pair a libinput
    /// motion event produces.
    pub fn inject_pointer_relative(&mut self, delta: Point<f64, Logical>, time: u32) {
        if self.trusted_ui.active() {
            return;
        }
        super::idle::on_activity(self);
        self.relative_motion(delta, delta, time as u64 * 1000);
        let location = self.pointer_location + delta;
        self.pointer_moved(location, time);
    }

    /// Pointer button press or release, by evdev button code.
    pub fn inject_pointer_button(&mut self, button: u32, pressed: bool, time: u32) {
        // A trusted prompt owns the seat; scripted input cannot answer or
        // steer around it (COMP-10 §3.10).
        if self.trusted_ui.active() {
            return;
        }
        super::idle::on_activity(self);
        if pressed {
            super::cursor_anim::press(self);
        }
        // Injected buttons reach a protected surface only if their origin may
        // (COMP-19 §3), and never a commit slot's rectangle.
        if crate::protocols::protected::gate::button(self, button, pressed)
            != crate::protocols::protected::gate::Button::Pass
        {
            return;
        }
        let serial = SERIAL_COUNTER.next_serial();
        let pointer = self.seat.get_pointer().unwrap();
        // Click-to-focus. Skipped under a grab (an active drag or popup grab
        // owns the focus) and under the lock screen, which sees no client.
        if pressed && !pointer.is_grabbed() && !self.lock.locked {
            // The same entry point real input uses (ADR 0042): scripted input
            // must exercise the focus rules, not a copy of them, or a focus
            // bug passes WLCS and still ships.
            let pos = self.pointer_location;
            let action =
                crate::shell::focus::decide_pointer_focus(&crate::shell::focus::click_focus_ctx(self, pos));
            crate::shell::focus::apply_focus(self, action, crate::shell::focus::FocusCause::Click);
        }
        pointer.button(
            self,
            &ButtonEvent {
                serial,
                time,
                button,
                state: if pressed {
                    ButtonState::Pressed
                } else {
                    ButtonState::Released
                },
            },
        );
        pointer.frame(self);
        // A press outside the grab dismisses it, and must be delivered after
        // the button: xdg-shell forbids `popup_done` preceding its cause.
        if pressed && !self.popup_grabs.is_empty() {
            let under = self.surface_under(self.pointer_location).map(|(s, _)| s);
            crate::shell::popup_grab_button_press(self, under.as_ref());
        }
    }

    /// A scroll frame. The `AxisFrame` is built by the caller, since only it
    /// knows the source, discrete steps and stop flags of the event.
    pub fn inject_pointer_axis(&mut self, frame: smithay::input::pointer::AxisFrame) {
        // A trusted prompt owns the seat; scripted input cannot answer or
        // steer around it (COMP-10 §3.10).
        if self.trusted_ui.active() {
            return;
        }
        super::idle::on_activity(self);
        if crate::protocols::protected::gate::axis(self) {
            return;
        }
        let pointer = self.seat.get_pointer().unwrap();
        pointer.axis(self, frame);
        pointer.frame(self);
    }

    /// A touch point coming down, in global compositor coordinates.
    ///
    /// Touch has no cursor, so there is nothing to clamp and no
    /// focus-follows-motion: the surface under the point at down time owns the
    /// whole sequence (smithay's `DefaultGrab` holds it until the last point
    /// lifts). Down does raise and focus its window, the same way a pointer
    /// click does — a tap is how a touch user picks a window.
    pub fn inject_touch_down(&mut self, slot: u32, location: Point<f64, Logical>, time: u32) {
        // A trusted prompt owns the seat; scripted input cannot answer or
        // steer around it (COMP-10 §3.10).
        if self.trusted_ui.active() {
            return;
        }
        super::idle::on_activity(self);
        let serial = SERIAL_COUNTER.next_serial();
        let touch = match self.seat.get_touch() {
            Some(touch) => touch,
            None => return,
        };
        // Fail closed under the lock screen: no surface behind it sees input.
        let focus = if self.lock.locked {
            None
        } else {
            let under = self.surface_under(location);
            crate::protocols::protected::gate::filter_under(
                self,
                under,
                location,
                crate::protocols::protected::gate::Mode::Event,
            )
        };
        if !self.lock.locked && !touch.is_grabbed() {
            // As above: one focus path, shared with the pointer. The context is
            // built at the touch point, not at `pointer_location` — touch has
            // no cursor.
            let action = crate::shell::focus::decide_pointer_focus(&crate::shell::focus::click_focus_ctx(
                self, location,
            ));
            crate::shell::focus::apply_focus(self, action, crate::shell::focus::FocusCause::Touch);
        }
        if let Some((surface, _)) = &focus {
            if let Some(client) = smithay::reexports::wayland_server::Resource::client(surface) {
                self.touch_points.retain(|p| p.slot != slot);
                self.touch_points.push(crate::state::TouchPoint {
                    slot,
                    surface: surface.clone(),
                    client,
                });
            }
        }
        touch.down(
            self,
            focus,
            &DownEvent {
                slot: TouchSlot::from(Some(slot)),
                location,
                serial,
                time,
            },
        );
        touch.frame(self);
    }

    /// A touch point moving. The focus handed to smithay here is only used to
    /// find drag-and-drop targets; the point keeps the surface it came down on.
    pub fn inject_touch_motion(&mut self, slot: u32, location: Point<f64, Logical>, time: u32) {
        // A trusted prompt owns the seat; scripted input cannot answer or
        // steer around it (COMP-10 §3.10).
        if self.trusted_ui.active() {
            return;
        }
        super::idle::on_activity(self);
        let touch = match self.seat.get_touch() {
            Some(touch) => touch,
            None => return,
        };
        let focus = if self.lock.locked {
            None
        } else {
            let under = self.surface_under(location);
            crate::protocols::protected::gate::filter_under(
                self,
                under,
                location,
                crate::protocols::protected::gate::Mode::Event,
            )
        };
        touch.motion(
            self,
            focus,
            &TouchMotionEvent {
                slot: TouchSlot::from(Some(slot)),
                location,
                time,
            },
        );
        touch.frame(self);
    }

    /// A touch point lifting.
    pub fn inject_touch_up(&mut self, slot: u32, time: u32) {
        super::idle::on_activity(self);
        self.touch_points.retain(|p| p.slot != slot);
        let touch = match self.seat.get_touch() {
            Some(touch) => touch,
            None => return,
        };
        touch.up(
            self,
            &UpEvent {
                slot: TouchSlot::from(Some(slot)),
                serial: SERIAL_COUNTER.next_serial(),
                time,
            },
        );
        touch.frame(self);
    }

    /// Scripted click (COMP-13 §2.2): move to `location`, then press and
    /// release `button` `count` times, through the same entry points a device
    /// uses so focus rules, grabs and gating all apply.
    pub fn inject_click(&mut self, location: Point<f64, Logical>, button: u32, count: u32) {
        let time = self.start_time.elapsed().as_millis() as u32;
        self.inject_pointer_absolute(location, time);
        for (at, state) in click_events(time, count) {
            self.pointer_button(button, state, at);
        }
    }
}

/// The press and release times of a `count`-click burst starting at `time`.
fn click_events(time: u32, count: u32) -> Vec<(u32, ButtonState)> {
    (0..count)
        .flat_map(|n| {
            // Every event of a burst used to carry one timestamp, so a client
            // that times its double-click on event times saw zero-length
            // presses and zero gaps and counted none. Space them like a hand
            // would, well inside any double-click interval.
            let down = time + n * CLICK_STEP_MS;
            [
                (down, ButtonState::Pressed),
                (down + CLICK_STEP_MS / 2, ButtonState::Released),
            ]
        })
        .collect()
}

impl AbyssState {
    /// Scripted drag (COMP-13 §2.2): hold `mods`, press `button` at `from`,
    /// move to `to` in `steps` equal steps, release. It goes through the entry
    /// points `inject_click` does (`pointer_moved`, `pointer_button`), so a
    /// titlebar, a resize band, a grab and the edge-tile preview all see it.
    ///
    /// The button and the modifiers are always let go: the release is not
    /// conditional on anything the moves did, so a compositor that stopped
    /// listening part way (a lock, a prompt, a menu) is never left with a
    /// button down. With `hold_ms` the release waits on a timer after the last
    /// move, so a caller can look at the screen mid-drag; nothing blocks, and
    /// the pending release is [`DragHold`] on the state, ended early by
    /// [`AbyssState::cancel_drag_hold`]. Without `hold_ms` no state outlives the
    /// call. Only one hold at a time.
    pub fn inject_drag(
        &mut self,
        from: Point<f64, Logical>,
        to: Point<f64, Logical>,
        button: u32,
        steps: u32,
        mods: &[&str],
        hold_ms: u64,
    ) -> Result<(), &'static str> {
        if self.drag_hold.is_some() {
            return Err("a drag is already being held");
        }
        // Everything that can be refused is refused before the first event.
        let mut held = Vec::with_capacity(mods.len());
        for m in mods {
            let msym = match *m {
                "ctrl" => 0xffe3,
                "alt" => 0xffe9,
                "shift" => 0xffe1,
                "logo" | "super" => 0xffeb,
                _ => return Err("unknown modifier"),
            };
            held.push(find_key(self, msym).ok_or("modifier has no key")?.key);
        }
        let clock = |s: &Self| s.start_time.elapsed().as_millis() as u32;
        for code in &held {
            let t = clock(self);
            self.keyboard_key(*code, smithay::backend::input::KeyState::Pressed, t);
        }
        let t = clock(self);
        self.inject_pointer_absolute(from, t);
        self.pointer_button(button, ButtonState::Pressed, t);
        let target = crate::shell::titlebar::bar_at(self, from)
            .map(|(w, _)| w)
            .or_else(|| crate::shell::winops::element_under(self, from).map(|(w, _)| w.clone()));
        let steps = steps.max(1);
        for i in 1..=steps {
            if self.lock.locked {
                break;
            }
            let f = f64::from(i) / f64::from(steps);
            let at =
                Point::<f64, Logical>::from((from.x + (to.x - from.x) * f, from.y + (to.y - from.y) * f));
            let t = clock(self);
            self.inject_pointer_absolute(at, t);
        }
        if hold_ms > 0 && !self.lock.locked {
            let timer = Timer::from_duration(std::time::Duration::from_millis(hold_ms));
            let inserted = self.loop_handle.insert_source(timer, |_, _, state| {
                state.finish_drag_hold();
                TimeoutAction::Drop
            });
            if let Ok(token) = inserted {
                self.drag_hold = Some(DragHold {
                    button,
                    held,
                    token,
                    window: target,
                });
                return Ok(());
            }
        }
        self.release_drag(button, &held);
        Ok(())
    }

    /// Let go of `button` and the modifiers, in the order a person would.
    fn release_drag(&mut self, button: u32, held: &[Keycode]) {
        let t = self.start_time.elapsed().as_millis() as u32;
        self.pointer_button(button, ButtonState::Released, t);
        for code in held.iter().rev() {
            self.keyboard_key(*code, smithay::backend::input::KeyState::Released, t);
        }
    }

    /// The hold timer fired: release as scripted input.
    pub(crate) fn finish_drag_hold(&mut self) {
        if let Some(hold) = self.drag_hold.take() {
            self.with_origin(super::Origin::Scripted, |s| {
                s.release_drag(hold.button, &hold.held)
            });
        }
    }

    /// End a held scripted drag now: the session locked or a window went away.
    /// The timer is removed and the button released, so nothing is left down
    /// and nothing fires later. A no-op when none is held.
    pub fn cancel_drag_hold(&mut self) {
        self.cancel_drag_hold_if(|_| true);
    }

    /// [`Self::cancel_drag_hold`] only for a hold pressed on `window`: an
    /// unrelated window going away leaves the hold alone.
    pub fn cancel_drag_hold_for(&mut self, window: &smithay::desktop::Window) {
        self.cancel_drag_hold_if(|h| h.window.as_ref() == Some(window));
    }

    fn cancel_drag_hold_if(&mut self, pred: impl Fn(&DragHold) -> bool) {
        if self.drag_hold.as_ref().is_some_and(pred) {
            self.end_drag_hold();
        }
    }

    fn end_drag_hold(&mut self) {
        if let Some(hold) = self.drag_hold.take() {
            self.loop_handle.remove(hold.token);
            tracing::info!("scripted drag hold cancelled");
            self.with_origin(super::Origin::Scripted, |s| {
                s.release_drag(hold.button, &hold.held)
            });
        }
    }

    /// Scripted scroll: move to `location`, then one wheel frame of `dx`/`dy`
    /// detents (positive is down/right).
    pub fn inject_scroll(&mut self, location: Point<f64, Logical>, dx: f64, dy: f64) {
        use smithay::backend::input::{Axis, AxisSource};
        let time = self.start_time.elapsed().as_millis() as u32;
        self.inject_pointer_absolute(location, time);
        let mut frame = smithay::input::pointer::AxisFrame::new(time).source(AxisSource::Wheel);
        for (axis, d) in [(Axis::Horizontal, dx), (Axis::Vertical, dy)] {
            if d != 0.0 {
                frame = frame.value(axis, d * 15.0).v120(axis, (d * 120.0) as i32);
            }
        }
        self.inject_pointer_axis(frame);
    }

    /// Scripted text: each character as the key (and Shift) that types it in
    /// the active layout. Every character is resolved before any key is sent,
    /// so a string that cannot be typed types nothing. The text is never
    /// logged. Returns how many characters were typed.
    pub fn inject_text(&mut self, text: &str) -> Result<usize, &'static str> {
        let mut seqs = Vec::with_capacity(text.len());
        for c in text.chars() {
            let sym = match c {
                '\n' => 0xff0d,
                '\t' => 0xff09,
                c if c.is_control() => return Err("character cannot be typed"),
                c => Keysym::from_char(c).raw(),
            };
            seqs.push(find_key(self, sym).ok_or("character cannot be typed")?);
        }
        let n = seqs.len();
        for seq in seqs {
            self.send_seq(seq, &[]);
        }
        Ok(n)
    }

    /// The keycodes that type `name` with `mods` held, in press order: the
    /// modifiers, then the key's own Shift if it needs one, then the key.
    fn resolve_chord(&mut self, name: &str, mods: &[&str]) -> Result<Vec<Keycode>, &'static str> {
        let sym = smithay::input::keyboard::xkb::keysym_from_name(
            name,
            smithay::input::keyboard::xkb::KEYSYM_NO_FLAGS,
        )
        .raw();
        if sym == 0 {
            return Err("unknown key name");
        }
        let mut codes = Vec::with_capacity(mods.len() + 2);
        for m in mods {
            let msym = match *m {
                "ctrl" => 0xffe3,
                "alt" => 0xffe9,
                "shift" => 0xffe1,
                "logo" | "super" => 0xffeb,
                _ => return Err("unknown modifier"),
            };
            codes.push(find_key(self, msym).ok_or("modifier has no key")?.key);
        }
        let seq = find_key(self, sym).ok_or("key is not on the active layout")?;
        codes.extend(seq.shift);
        codes.push(seq.key);
        let mut seen = Vec::with_capacity(codes.len());
        codes.retain(|c| {
            let fresh = !seen.contains(c);
            seen.push(*c);
            fresh
        });
        Ok(codes)
    }

    /// Scripted key by keysym name (`Return`, `Escape`, `a`), with optional
    /// held modifiers (`ctrl`, `alt`, `shift`, `logo`).
    pub fn inject_key(&mut self, name: &str, mods: &[&str]) -> Result<(), &'static str> {
        use smithay::backend::input::KeyState;
        let codes = self.resolve_chord(name, mods)?;
        let time = self.start_time.elapsed().as_millis() as u32;
        super::idle::on_activity(self);
        for code in &codes {
            self.keyboard_key(*code, KeyState::Pressed, time);
        }
        for code in codes.iter().rev() {
            self.keyboard_key(*code, KeyState::Released, time);
        }
        Ok(())
    }

    /// Press the chord and keep it down for control connection `conn`, until
    /// [`Self::release_held_keys_if`] lets it go: an `up`, the connection
    /// closing, the session locking, or `timeout_ms` passing. A key already
    /// held is refused rather than pressed twice.
    pub fn inject_key_down(
        &mut self,
        conn: u64,
        name: &str,
        mods: &[&str],
        timeout_ms: u64,
    ) -> Result<(), &'static str> {
        use smithay::backend::input::KeyState;
        let codes = self.resolve_chord(name, mods)?;
        if self
            .held_keys
            .iter()
            .any(|h| h.codes.iter().any(|c| codes.contains(c)))
        {
            return Err("a key in that chord is already held");
        }
        let timeout = std::time::Duration::from_millis(timeout_ms);
        let token = self
            .loop_handle
            .insert_source(Timer::from_duration(timeout), |_, _, state| {
                let now = std::time::Instant::now();
                state.release_held_keys_if(|h| h.deadline <= now);
                TimeoutAction::Drop
            })
            .map_err(|_| "could not arm the hold timeout")?;
        let time = self.start_time.elapsed().as_millis() as u32;
        super::idle::on_activity(self);
        for code in &codes {
            self.keyboard_key(*code, KeyState::Pressed, time);
        }
        self.held_keys.push(HeldKeys {
            conn,
            codes,
            deadline: std::time::Instant::now() + timeout,
            token,
        });
        Ok(())
    }

    /// Let go of the chord that includes `name`'s key. Returns whether one
    /// was held. Releasing is always safe, so any connection may do it.
    pub fn inject_key_up(&mut self, name: &str) -> Result<bool, &'static str> {
        let sym = smithay::input::keyboard::xkb::keysym_from_name(
            name,
            smithay::input::keyboard::xkb::KEYSYM_NO_FLAGS,
        )
        .raw();
        if sym == 0 {
            return Err("unknown key name");
        }
        let key = find_key(self, sym).ok_or("key is not on the active layout")?.key;
        let before = self.held_keys.len();
        self.release_held_keys_if(|h| h.codes.contains(&key));
        Ok(self.held_keys.len() < before)
    }

    /// Release (as scripted input, last pressed first) every held chord that
    /// `pred` selects, and drop its timer.
    pub fn release_held_keys_if(&mut self, pred: impl Fn(&HeldKeys) -> bool) {
        use smithay::backend::input::KeyState;
        let (gone, kept): (Vec<_>, Vec<_>) = std::mem::take(&mut self.held_keys).into_iter().partition(pred);
        self.held_keys = kept;
        for held in gone {
            self.loop_handle.remove(held.token);
            let time = self.start_time.elapsed().as_millis() as u32;
            self.with_origin(super::Origin::Scripted, |s| {
                for code in held.codes.iter().rev() {
                    s.keyboard_key(*code, KeyState::Released, time);
                }
            });
            tracing::info!("scripted held key released");
        }
    }

    /// Control connection `conn` is gone: nothing it held may stay down.
    pub fn release_held_keys_of(&mut self, conn: u64) {
        self.release_held_keys_if(|h| h.conn == conn);
    }

    fn send_seq(&mut self, seq: KeySeq, held: &[Keycode]) {
        use smithay::backend::input::KeyState;
        let time = self.start_time.elapsed().as_millis() as u32;
        super::idle::on_activity(self);
        for code in held.iter().copied().chain(seq.shift) {
            self.keyboard_key(code, KeyState::Pressed, time);
        }
        self.keyboard_key(seq.key, KeyState::Pressed, time);
        self.keyboard_key(seq.key, KeyState::Released, time);
        for code in seq.shift.into_iter().chain(held.iter().rev().copied()) {
            self.keyboard_key(code, KeyState::Released, time);
        }
    }

    /// Release every touch point that came down on `surface`.
    ///
    /// Called when a surface is destroyed: the client must still get an `up`
    /// for each id it saw come down, or it goes on believing the point is held.
    /// `wl_touch.cancel` is not a substitute — it carries no id, and a client
    /// that does not listen for it (wlcs does not) never learns anything.
    ///
    /// smithay cannot do this for us. It routes touch events through the focus
    /// surface (`for_each_focused_touch` matches `wl_touch` instances by
    /// client), and by the time `CompositorHandler::destroyed` runs the surface
    /// is already dead and has no client, so the event is silently dropped. So
    /// the `up` goes straight to the client's `wl_touch` here, and smithay's own
    /// slot bookkeeping is then cleared through the normal `up` path (which
    /// delivers nothing, for the same reason).
    pub(crate) fn release_touch_on(
        &mut self,
        surface: &smithay::reexports::wayland_server::protocol::wl_surface::WlSurface,
        time: u32,
    ) {
        let points: Vec<crate::state::TouchPoint> = self
            .touch_points
            .iter()
            .filter(|p| &p.surface == surface)
            .cloned()
            .collect();
        for point in points {
            if let Some(touch) = client_touch(&self.display_handle, &point.client) {
                let serial = SERIAL_COUNTER.next_serial();
                touch.up(serial.into(), time, point.slot as i32);
                touch.frame();
            }
            self.inject_touch_up(point.slot, time);
        }
    }
}

/// The client's `wl_touch`, if it has one.
///
/// wayland-server exposes no way to enumerate a client's objects, only
/// `object_from_protocol_id`, so the client's id space is walked. Client object
/// ids are handed out from 2 upwards and a Wayland client that has a seat has a
/// handful of objects, not thousands; this runs once per touch point whose
/// surface was destroyed under it, never on the input path.
fn client_touch(
    dh: &smithay::reexports::wayland_server::DisplayHandle,
    client: &smithay::reexports::wayland_server::Client,
) -> Option<smithay::reexports::wayland_server::protocol::wl_touch::WlTouch> {
    (2..=MAX_CLIENT_OBJECT_ID)
        .find_map(|id| client.object_from_protocol_id(dh, id).ok())
        .filter(smithay::reexports::wayland_server::Resource::is_alive)
}

/// How far to walk a client's object id space looking for its `wl_touch`.
const MAX_CLIENT_OBJECT_ID: u32 = 1024;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::focus::state_tests::harness;

    /// Item 3 of the nested-session report: `;` typed as `;:`. Every printable
    /// ASCII character must resolve to one key (and Shift only where the
    /// layout needs it), and the pair must produce that very character.
    #[test]
    fn every_printable_ascii_character_resolves_to_exactly_its_key() {
        let mut h = harness();
        for c in (0x20u8..0x7f).map(char::from) {
            let sym = Keysym::from_char(c).raw();
            let seq = find_key(&mut h.state, sym).unwrap_or_else(|| panic!("no key for {c:?}"));
            let kbd = h.state.seat.get_keyboard().unwrap();
            let produced = kbd.with_xkb_state(&mut h.state, |ctx| {
                let xkb = ctx.xkb().lock().unwrap();
                // SAFETY: the keymap reference does not outlive the guard.
                let keymap = unsafe { xkb.keymap() };
                let level = u32::from(seq.shift.is_some());
                keymap
                    .key_get_syms_by_level(seq.key, xkb.active_layout().0, level)
                    .to_vec()
            });
            assert!(produced.contains(&Keysym::new(sym)), "{c:?} -> {produced:?}");
        }
    }

    /// Item 4: modifiers dropped. While the key goes down the compositor's
    /// own modifier state must show every held modifier.
    #[test]
    fn a_held_modifier_is_down_when_the_key_is_pressed() {
        let mut h = harness();
        let kbd = h.state.seat.get_keyboard().unwrap();
        for (name, sym) in [
            ("ctrl", 0xffe3),
            ("alt", 0xffe9),
            ("shift", 0xffe1),
            ("logo", 0xffeb),
        ] {
            let code = find_key(&mut h.state, sym).expect(name).key;
            h.state
                .keyboard_key(code, smithay::backend::input::KeyState::Pressed, 1);
            let m = kbd.modifier_state();
            let down = match name {
                "ctrl" => m.ctrl,
                "alt" => m.alt,
                "shift" => m.shift,
                _ => m.logo,
            };
            h.state
                .keyboard_key(code, smithay::backend::input::KeyState::Released, 2);
            assert!(
                down,
                "{name} was not in the modifier state after its key went down"
            );
            let m = kbd.modifier_state();
            assert!(!(m.ctrl || m.alt || m.shift || m.logo), "{name} stuck");
        }
    }

    #[test]
    fn a_multi_click_spreads_its_events_over_time() {
        let ev = click_events(1000, 3);
        assert_eq!(ev.len(), 6);
        let times: Vec<u32> = ev.iter().map(|e| e.0).collect();
        assert!(times.windows(2).all(|w| w[0] < w[1]), "{times:?}");
        // Presses and releases alternate; the whole burst fits any
        // double-click interval (GTK and Qt default to 400-500 ms).
        assert!(ev.iter().step_by(2).all(|e| e.1 == ButtonState::Pressed));
        assert!(times[5] - times[0] < 200);
    }
}
