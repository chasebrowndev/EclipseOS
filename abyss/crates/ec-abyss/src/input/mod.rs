// SPDX-License-Identifier: AGPL-3.0-only
//! Human input path (COMP-04 §2). M1: keyboard + pointer from a single
//! backend, one hardcoded quit binding, focus-follows-mouse.

use smithay::{
    backend::input::{
        AbsolutePositionEvent, Axis, AxisRelativeDirection, AxisSource, ButtonState, Event,
        GestureBeginEvent, GestureEndEvent, GesturePinchUpdateEvent as _, GestureSwipeUpdateEvent as _,
        InputBackend, InputEvent, KeyState, KeyboardKeyEvent, PointerAxisEvent, PointerButtonEvent,
        PointerMotionEvent, ProximityState, Switch, SwitchState, SwitchToggleEvent, TabletToolButtonEvent,
        TabletToolEvent, TabletToolProximityEvent, TabletToolTipEvent, TabletToolTipState, TouchEvent,
        TouchSlot,
    },
    input::{
        keyboard::{FilterResult, Keycode, Keysym, ModifiersState},
        pointer::{
            AxisFrame, ButtonEvent, GestureHoldBeginEvent, GestureHoldEndEvent, GesturePinchBeginEvent,
            GesturePinchEndEvent, GesturePinchUpdateEvent, GestureSwipeBeginEvent, GestureSwipeEndEvent,
            GestureSwipeUpdateEvent, MotionEvent, RelativeMotionEvent,
        },
    },
    reexports::wayland_server::protocol::wl_surface::WlSurface,
    utils::{Logical, Point, Size, SERIAL_COUNTER},
    wayland::tablet_manager::{TabletDescriptor, TabletSeatTrait},
};

use crate::addons::Hook;
use crate::contain::{contain, Feature};
use crate::outputs::overscan::OverscanGeometry as _;
use crate::state::AbyssState;

pub mod cursor_anim;
pub mod grabs;
pub mod idle;
pub mod inject;
pub mod origin;

pub use origin::Origin;

// The binding data types are plain data produced by the config parser, so they
// live in `ec-abyss-config`; the dispatch that acts on them stays here.
pub use ec_abyss_config::input::{
    swipe_direction, Action, Bind, Direction, DragGesture, GestureBind, Mods, MouseAction, MouseBind,
    MouseButton, SWIPE_THRESHOLD,
};

/// The held xkb modifiers as a binding's `Mods` (a binding matches on equality).
pub fn held_mods(state: &ModifiersState) -> Mods {
    Mods {
        logo: state.logo,
        shift: state.shift,
        ctrl: state.ctrl,
        alt: state.alt,
    }
}

/// The keysym a binding sees: Caps Lock upper-cases letters, but a bind
/// is written for the key, so case follows Shift alone. ASCII letters only
/// (their keysyms are their codepoints).
pub fn bind_sym(sym: Keysym, state: &ModifiersState) -> Keysym {
    let raw = sym.raw();
    if !state.caps_lock || !matches!(raw, 0x41..=0x5a | 0x61..=0x7a) {
        return sym;
    }
    let lower = raw | 0x20;
    Keysym::new(if state.shift { lower & !0x20 } else { lower })
}

#[cfg(test)]
mod hw_tests;

/// The fixed command for a volume, mute or brightness key, the same ones the
/// default binds run. Used where config binds are off (session lock, greeter
/// kiosk), so the owner's rebinds never reach a locked screen. Plain F1, F2,
/// F3, F7 and F8 stand in for the media keys on keyboards that send F-keys
/// unless Fn is held; `plain` is true when no modifier is down, so
/// Ctrl+Alt+F-n VT switching and chords are untouched. Brightness falls back
/// to DDC (`ddcutil`, optional) when there is no backlight device.
fn hardware_key(raw: u32, plain: bool) -> Option<&'static str> {
    use smithay::input::keyboard::keysyms as k;
    const UP: &str = "brightnessctl -e4 -n2 set 5%+ || ddcutil setvcp 10 + 10";
    const DOWN: &str = "brightnessctl -e4 -n2 set 5%- || ddcutil setvcp 10 - 10";
    const VOL_UP: &str = "wpctl set-volume -l 1 @DEFAULT_AUDIO_SINK@ 5%+";
    const VOL_DOWN: &str = "wpctl set-volume @DEFAULT_AUDIO_SINK@ 5%-";
    const MUTE: &str = "wpctl set-mute @DEFAULT_AUDIO_SINK@ toggle";
    Some(match raw {
        k::KEY_XF86AudioRaiseVolume => VOL_UP,
        k::KEY_XF86AudioLowerVolume => VOL_DOWN,
        k::KEY_XF86AudioMute => MUTE,
        k::KEY_XF86MonBrightnessUp => UP,
        k::KEY_XF86MonBrightnessDown => DOWN,
        k::KEY_F1 if plain => MUTE,
        k::KEY_F2 if plain => VOL_DOWN,
        k::KEY_F3 if plain => VOL_UP,
        k::KEY_F7 if plain => DOWN,
        k::KEY_F8 if plain => UP,
        _ => return None,
    })
}

/// What one key event asks of the code after the keyboard filter returns
/// (the filter itself may not touch focus: the keyboard is locked then).
#[derive(Default)]
struct KeyEffects {
    /// The modifiers of the chord that ran `switch-windows`.
    hold: Option<ec_abyss_config::input::Mods>,
    /// A release ended the Alt-Tab chord: activate the selection.
    commit_switcher: bool,
}

/// A swipe the compositor has claimed at begin. Only the deltas are kept, so
/// the update path adds two floats and allocates nothing.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GestureCapture {
    pub fingers: u32,
    pub dx: f64,
    pub dy: f64,
}

/// `linux/input-event-codes.h`. The selector drags with left and cancels with
/// right; every other button is swallowed.
const BTN_LEFT: u32 = 0x110;
const BTN_RIGHT: u32 = 0x111;

/// `XF86_Switch_VT_1` .. `XF86_Switch_VT_12`.
const VT_SWITCH_FIRST: u32 = 0x1008_FE01;
const VT_SWITCH_LAST: u32 = 0x1008_FE0C;

impl AbyssState {
    /// An event from a device on the human seat (libinput, winit): the
    /// origin of everything it causes is `Physical` (COMP-19 §3).
    pub fn process_input_event<B: InputBackend>(&mut self, event: InputEvent<B>) {
        self.with_origin(Origin::Physical, |s| s.process_event::<B>(event));
    }

    fn process_event<B: InputBackend>(&mut self, event: InputEvent<B>) {
        // Activity only — never the event's content (COMP-04, F-02).
        idle::on_activity(self);
        match event {
            InputEvent::Keyboard { event } => self.on_keyboard::<B>(event),
            InputEvent::PointerMotion { event } => self.on_pointer_motion::<B>(event),
            InputEvent::PointerMotionAbsolute { event } => self.on_pointer_motion_absolute::<B>(event),
            InputEvent::PointerButton { event } => self.on_pointer_button::<B>(event),
            InputEvent::PointerAxis { event } => self.on_pointer_axis::<B>(event),
            InputEvent::SwitchToggle { event } => self.on_switch::<B>(event),
            InputEvent::TouchDown { event } => self.on_touch_down::<B>(event),
            InputEvent::TouchMotion { event } => self.on_touch_motion::<B>(event),
            InputEvent::TouchUp { event } => {
                let (slot, time) = (slot_id(event.slot()), event.time_msec());
                if crate::trusted_ui::indicator::touch_followup(self, slot, true) {
                    return;
                }
                if !crate::protocols::agent::lock::hold_touch_up(self, slot, time) {
                    self.inject_touch_up(slot, time);
                }
            }
            InputEvent::TouchCancel { .. } => self.on_touch_cancel(),
            InputEvent::TouchFrame { .. } => {
                if let Some(touch) = self.seat.get_touch() {
                    touch.frame(self);
                }
            }
            InputEvent::GestureSwipeBegin { event } => {
                self.on_swipe_begin(event.fingers(), event.time_msec())
            }
            InputEvent::GestureSwipeUpdate { event } => {
                self.on_swipe_update(event.delta(), event.time_msec());
            }
            InputEvent::GestureSwipeEnd { event } => self.on_swipe_end(event.cancelled(), event.time_msec()),
            InputEvent::GesturePinchBegin { event } => {
                self.on_pinch_begin(event.fingers(), event.time_msec())
            }
            InputEvent::GesturePinchUpdate { event } => self.on_pinch_update(&GesturePinchUpdateEvent {
                time: event.time_msec(),
                delta: event.delta(),
                scale: event.scale(),
                rotation: event.rotation(),
            }),
            InputEvent::GesturePinchEnd { event } => self.on_pinch_end(event.cancelled(), event.time_msec()),
            InputEvent::GestureHoldBegin { event } => self.on_hold_begin(event.fingers(), event.time_msec()),
            InputEvent::GestureHoldEnd { event } => self.on_hold_end(event.cancelled(), event.time_msec()),
            InputEvent::TabletToolProximity { event } => self.on_tablet_proximity::<B>(event),
            InputEvent::TabletToolAxis { event } => self.on_tablet_axis::<B>(&event),
            InputEvent::TabletToolTip { event } => self.on_tablet_tip::<B>(event),
            InputEvent::TabletToolButton { event } => self.on_tablet_button::<B>(event),
            InputEvent::DeviceAdded { .. } | InputEvent::DeviceRemoved { .. } | InputEvent::Special(_) => {}
        }
    }

    fn on_keyboard<B: InputBackend>(&mut self, event: B::KeyboardKeyEvent) {
        self.keyboard_key(event.key_code(), event.state(), Event::time_msec(&event));
    }

    /// A human key press or release. Split from `on_keyboard` so tests drive
    /// the real path.
    pub(crate) fn keyboard_key(&mut self, key_code: Keycode, key_state: KeyState, time: u32) {
        // Kiosk (the login screen) debugging: once, whether a key reached the
        // compositor and whether a client holds the keyboard. Never the key.
        if self.kiosk {
            static FIRST: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
            if !FIRST.swap(true, std::sync::atomic::Ordering::Relaxed) {
                let focused = self
                    .seat
                    .get_keyboard()
                    .is_some_and(|k| k.current_focus().is_some());
                tracing::info!(
                    client_has_keyboard_focus = focused,
                    "kiosk: first key event (content not logged)"
                );
            }
        }
        let mut fx = KeyEffects::default();
        self.keyboard_key_inner(key_code, key_state, time, &mut fx);
        // After the key itself went where it was going: the release that ends
        // an Alt-Tab chord is forwarded first and the switcher then activates;
        // the modifiers that opened it are noted once it exists.
        if let Some(hold) = fx.hold {
            self.switcher.set_hold(hold);
        }
        if fx.commit_switcher {
            contain(self, Feature::Overview, crate::overview::switcher::commit);
        }
    }

    fn keyboard_key_inner(&mut self, key_code: Keycode, key_state: KeyState, time: u32, fx: &mut KeyEffects) {
        let serial = SERIAL_COUNTER.next_serial();
        let keyboard = self.seat.get_keyboard().unwrap();
        // An input method can grab the keyboard again while locked; a grab
        // receives every key whatever holds focus, so the unlock password would
        // go to it. The filter below still runs first, so VT switching works.
        if self.lock.locked && keyboard.is_grabbed() {
            keyboard.unset_grab(self);
        }
        // The key's keysym and whether any modifier but a lock is down, for
        // the protected-surface gate below (COMP-19 §6).
        let mut facts = (0u32, false);
        let (filtered, mods_changed) =
            keyboard.input_intercept(self, key_code, key_state, |state, mods, handle| {
                facts = (
                    handle.modified_sym().raw(),
                    !(mods.shift
                        || mods.ctrl
                        || mods.alt
                        || mods.logo
                        || mods.iso_level3_shift
                        || mods.iso_level5_shift),
                );
                if key_state != KeyState::Pressed {
                    // Letting go of the modifiers that opened the window
                    // switcher activates its selection (after this release is
                    // forwarded).
                    if state.switcher.releases(held_mods(mods)) {
                        fx.commit_switcher = true;
                    }
                    return FilterResult::Forward;
                }
                let sym = bind_sym(handle.modified_sym(), mods);
                let held = held_mods(mods);
                let raw = sym.raw();
                if (VT_SWITCH_FIRST..=VT_SWITCH_LAST).contains(&raw) {
                    return FilterResult::Intercept(Action::SwitchVt((raw - VT_SWITCH_FIRST + 1) as i32));
                }
                // Locked: no binding may act on the session behind the lock.
                // Keys still reach the locker, which holds keyboard focus.
                // Volume and brightness keys are the exception: a fixed
                // command, nothing from config, nothing on the session.
                if state.lock.locked {
                    return match hardware_key(raw, facts.1) {
                        Some(cmd) => FilterResult::Intercept(Action::Hardware(cmd)),
                        None => FilterResult::Forward,
                    };
                }
                // The greeter's kiosk drops every `Spawn`; these keys keep
                // their fixed commands there too.
                if state.kiosk {
                    if let Some(cmd) = hardware_key(raw, facts.1) {
                        return FilterResult::Intercept(Action::Hardware(cmd));
                    }
                }
                // A trusted prompt takes the keyboard before anything else
                // can (COMP-10 §4): no client and no binding sees the key,
                // except the override chord, which always works (COMP-04 §6).
                if crate::trusted_ui::holds_seat(state) {
                    match state.config.action_for(&held, sym) {
                        Some(Action::AgentOverride) => return FilterResult::Intercept(Action::AgentOverride),
                        Some(Action::AgentTerminate) => {
                            return FilterResult::Intercept(Action::AgentTerminate)
                        }
                        _ => {}
                    }
                    return FilterResult::Intercept(Action::Prompt(sym));
                }
                // The window menu (`mode "de"`) owns the keyboard while it is
                // open: no client and no binding sees the key, except the
                // reserved override chords, which always work. It holds no
                // keyboard grab, so nothing is left to release when it closes.
                if state.winmenu.is_open() {
                    match state.config.action_for(&held, sym) {
                        Some(Action::AgentOverride) => return FilterResult::Intercept(Action::AgentOverride),
                        Some(Action::AgentTerminate) => {
                            return FilterResult::Intercept(Action::AgentTerminate)
                        }
                        _ => {}
                    }
                    return FilterResult::Intercept(Action::WindowMenu(sym));
                }
                // The window switcher and the overview (`mode "de"`) own the
                // keyboard while open, the same way: no client and no binding
                // sees the key, except the reserved override chords and the
                // bind that toggles the overview (which closes it again).
                // Neither sets a keyboard grab.
                if crate::overview::holds_keys(state) {
                    match state.config.action_for(&held, sym) {
                        Some(Action::AgentOverride) => return FilterResult::Intercept(Action::AgentOverride),
                        Some(Action::AgentTerminate) => {
                            return FilterResult::Intercept(Action::AgentTerminate)
                        }
                        Some(Action::ToggleOverview) if state.overview.is_open() => {
                            return FilterResult::Intercept(Action::ToggleOverview)
                        }
                        _ => {}
                    }
                    return FilterResult::Intercept(Action::Overlay(handle.modified_sym(), mods.shift));
                }
                // Calibration owns the seat outright while it runs: every key
                // is consumed, including ones that are bound to something else.
                if let Some(step) = crate::outputs::calibrate::step_for(state, mods, sym) {
                    return FilterResult::Intercept(Action::Calibrate(step));
                }
                // So does the region selector: a modal grab that leaked a
                // chord through would let the human act on the session while
                // the screen says it is picking a rectangle.
                if state.region_select.active() {
                    let chord = matches!(
                        state.config.action_for(&held, sym),
                        Some(Action::AnnotationSelect | Action::ScreenshotRegion)
                    );
                    return FilterResult::Intercept(Action::RegionSelect(crate::render::select::key(
                        sym, chord,
                    )));
                }
                // The focused client holds a shortcuts inhibitor: every binding
                // but the reserved chords goes to it (COMP-04 §5, §6).
                let inhibited = crate::protocols::standard::shortcuts_inhibit::focus_inhibits(state);
                match state.config.action_for(&held, sym) {
                    Some(a)
                        if inhibited
                            && !crate::protocols::standard::shortcuts_inhibit::survives_inhibit(a) =>
                    {
                        FilterResult::Forward
                    }
                    // Shipped add-on chords only take the key while their hook
                    // is on, so a stock install without the add-on loses nothing.
                    Some(Action::AnnotationSelect) if !state.addons.hooks.is_on(Hook::RegionSelect) => {
                        FilterResult::Forward
                    }
                    Some(
                        Action::AnnotationDismiss
                        | Action::AnnotationExpand
                        | Action::AnnotationAutoToggle
                        | Action::AnnotationModelSwitch
                        | Action::AnnotationImageToggle,
                    ) if !state.addons.hooks.is_on(Hook::Annotations) => FilterResult::Forward,
                    Some(a @ Action::Switcher(_)) => {
                        fx.hold = Some(held);
                        FilterResult::Intercept(a.clone())
                    }
                    Some(a) => FilterResult::Intercept(a.clone()),
                    None => FilterResult::Forward,
                }
            });
        // `KeyboardHandle::input` is this split: the filter decides, then the
        // key is forwarded to the focus unless a binding took it.
        match filtered {
            FilterResult::Intercept(action) => self.run_action(action),
            FilterResult::Forward => {
                // An agent's compat lock holds the human's key for the
                // locked window, to be delivered on release (COMP-04 §7).
                let pressed = key_state == KeyState::Pressed;
                // A protected surface takes physical keys only, and an
                // unmodified Enter is the commit slot's, never the client's
                // (COMP-19 §3, §6).
                if crate::protocols::protected::gate::key(self, pressed, facts.0, facts.1, time) {
                    return;
                }
                if !crate::protocols::agent::lock::hold_key(self, key_code, pressed, time) {
                    keyboard.input_forward(self, key_code, key_state, serial, time, mods_changed);
                }
            }
        }
    }

    fn run_action(&mut self, action: Action) {
        use crate::shell;
        // The one choke point for keys, pointer binds and gestures. In kiosk
        // mode the default binds are still merged in, so this is what keeps a
        // shell off the login screen.
        if self.kiosk && !crate::kiosk::permits(&action) {
            tracing::debug!("kiosk: bound action dropped");
            return;
        }
        match action {
            Action::Quit => self.quit(),
            Action::SwitchVt(vt) => self.switch_vt(vt),
            Action::Spawn(cmd) => shell::spawn(self, &cmd),
            Action::Close => shell::close_focused(self),
            Action::ToggleFloating => shell::toggle_floating(self),
            Action::ToggleFullscreen => shell::toggle_fullscreen(self),
            Action::ToggleMaximize => shell::maximize::toggle(self),
            Action::Tile(dir) => shell::quicktile::bind(self, dir),
            Action::DesktopSwitch(dir) => {
                shell::desktop::switch(self, dir);
            }
            Action::DesktopMove(dir) => {
                shell::desktop::move_with(self, dir);
            }
            Action::Minimize => shell::minimize_focused(self),
            Action::Unminimize => shell::unminimize_last(self),
            Action::ToggleLayout => shell::toggle_layout(self),
            Action::Focus(dir) => shell::focus_direction(self, dir),
            Action::Move(dir) => shell::move_direction(self, dir),
            Action::Priority(delta) => shell::adjust_priority(self, delta),
            Action::SwitchWorkspace(n) => shell::switch_workspace(self, n),
            Action::WorkspaceNext => shell::switch_workspace_relative(self, 1),
            Action::WorkspacePrev => shell::switch_workspace_relative(self, -1),
            Action::MoveToWorkspace(n) => shell::move_to_workspace(self, n),
            Action::MoveToOutputWorkspace(n) => shell::move_to_output_workspace(self, n),
            Action::AgentOverride => self.agent_override(),
            Action::AgentTerminate => self.agent_terminate(),
            Action::AgentAttention => self.agent_attention(),
            Action::Calibrate(step) => {
                crate::outputs::calibrate::apply(self, step);
            }
            Action::RegionSelect(key) => self.region_select_key(key),
            Action::Prompt(sym) => crate::trusted_ui::key(self, sym),
            Action::Hardware(cmd) => shell::spawn(self, cmd),
            Action::WindowMenu(sym) => shell::winmenu::key(self, sym),
            // Contained (ADR 0102): a panic in the overlays closes them and
            // turns them off; the key was already consumed.
            Action::Switcher(reverse) => {
                contain(self, Feature::Overview, |s| {
                    crate::overview::switcher::step_or_open(s, reverse)
                });
            }
            Action::ToggleOverview => {
                contain(self, Feature::Overview, crate::overview::toggle);
            }
            Action::Overlay(sym, shift) => {
                contain(self, Feature::Overview, |s| crate::overview::key(s, sym, shift));
            }
            // ADR 0066: add-on hooks. Off, the chord is consumed and does nothing.
            Action::AnnotationSelect if !self.addons.hooks.is_on(Hook::RegionSelect) => {
                tracing::debug!("region-select hook is off; chord ignored");
            }
            Action::AnnotationSelect => self.region_select_start(),
            Action::ScreenshotFull => {
                self.shot.full();
                crate::backend::damage_all(self);
            }
            Action::ScreenshotRegion if self.region_select.active() => {
                self.region_select.cancel();
                crate::backend::damage_all(self);
            }
            Action::ScreenshotRegion => {
                self.shot.begin_region();
                self.region_select_start();
            }
            Action::AnnotationDismiss
            | Action::AnnotationExpand
            | Action::AnnotationAutoToggle
            | Action::AnnotationModelSwitch
            | Action::AnnotationImageToggle
                if !self.addons.hooks.is_on(Hook::Annotations) => {}
            Action::AnnotationDismiss => self.emit_keybind("annotation-dismiss"),
            Action::AnnotationExpand => self.emit_keybind("annotation-expand"),
            Action::AnnotationAutoToggle => self.emit_keybind("annotation-auto-toggle"),
            Action::AnnotationModelSwitch => self.emit_keybind("annotation-model-switch"),
            Action::AnnotationImageToggle => self.emit_keybind("annotation-image-toggle"),
        }
    }

    /// COMP-04 §6: hand the seat back to the human, unconditionally. Every
    /// agent is paused at once (new requests answer `paused`); resume is
    /// explicit and human-seat only. Pressed with no agents running it still
    /// does the same, so the chord is the same muscle memory every time.
    fn agent_override(&mut self) {
        crate::policy::lifecycle::pause_all(self);
        // COMP-10 §3.3: the panel is what the human sees after the brakes are
        // already on.
        crate::trusted_ui::panel::open(self);
        tracing::warn!("agent override chord pressed; every agent paused");
    }

    /// COMP-04 §6, the second reserved chord: pause and terminate every
    /// agent via `policyd`.
    fn agent_terminate(&mut self) {
        crate::policy::lifecycle::terminate_all(self);
        tracing::warn!("agent terminate chord pressed; every agent terminated");
    }

    /// COMP-10 §3.10: opens the pending decision queue. Both agent chords are
    /// evaluated on the human seat only — agent seats carry no bindings
    /// (COMP-04 §5), so injected keys can never reach here.
    fn agent_attention(&mut self) {
        // COMP-10 §2 (DA-03): with no personal secret set, the chord opens
        // phrase entry first; its normal target is delayed, never replaced.
        if crate::trusted_ui::phrase::prompt_if_unset(self) {
            return;
        }
        tracing::warn!("agent attention chord pressed; no pending decision queue exists yet");
    }

    /// COMP-18 §4: forward a chord to whoever subscribed, and do nothing
    /// else. The compositor learns no state from an addon being there, which
    /// is what keeps Oracle-Eyes outside the TCB.
    fn emit_keybind(&mut self, action: &str) {
        crate::ipc::emit(self, "keybind", serde_json::json!({ "action": action }));
    }

    /// COMP-18 §1.3: enter modal region selection. The chord toggles, so the
    /// same key that started it gets the human back out.
    /// A compositor-owned modal holds the seat: the region selector or a
    /// trusted prompt. Nothing behind either takes touch, gesture or tablet.
    pub(crate) fn seat_held(&self) -> bool {
        self.region_select.active() || crate::trusted_ui::holds_seat(self)
    }

    fn region_select_start(&mut self) {
        if self.region_select.active() {
            self.region_select.cancel();
        } else {
            self.region_select.start(self.pointer_location.to_i32_round());
        }
        crate::backend::damage_all(self);
    }

    fn region_select_key(&mut self, key: crate::render::select::SelectKey) {
        use crate::render::select::SelectKey;
        match key {
            // Cancelling emits nothing at all: an addon must not be able to
            // tell a refused selection from one that never started.
            SelectKey::Cancel => {
                self.region_select.cancel();
                crate::backend::damage_all(self);
            }
            SelectKey::Ignored => {}
        }
    }

    /// A pointer button while the selector owns the seat. No client sees it.
    fn region_select_button(&mut self, pressed: bool) {
        let pos = self.pointer_location.to_i32_round();
        if pressed {
            self.region_select.press(pos);
        } else if let Some(rect) = self.region_select.release(pos) {
            if self.shot.selecting() {
                self.shot.crop(rect);
            } else {
                let payload = crate::render::select::payload(rect);
                crate::ipc::emit(self, "keybind", payload);
            }
        }
        crate::backend::damage_all(self);
    }

    fn switch_vt(&mut self, vt: i32) {
        if let Some(backend) = self.backend_mut() {
            backend.change_vt(vt);
        }
    }

    /// Clamp a candidate pointer position into the union of output geometry.
    fn clamp_to_outputs(&self, pos: Point<f64, Logical>) -> Point<f64, Logical> {
        let geometries: Vec<_> = self
            .space
            .outputs()
            .filter_map(|o| self.space.output_geometry(o))
            .collect();
        if geometries.is_empty() || geometries.iter().any(|g| g.to_f64().contains(pos)) {
            return pos;
        }
        // Outside every output: clamp into whichever one is nearest.
        let clamp = |g: &smithay::utils::Rectangle<i32, Logical>| -> Point<f64, Logical> {
            let max_x = (g.loc.x + g.size.w - 1).max(g.loc.x) as f64;
            let max_y = (g.loc.y + g.size.h - 1).max(g.loc.y) as f64;
            (
                pos.x.clamp(g.loc.x as f64, max_x),
                pos.y.clamp(g.loc.y as f64, max_y),
            )
                .into()
        };
        geometries
            .iter()
            .map(clamp)
            .min_by(|a, b| {
                let d = |p: &Point<f64, Logical>| (p.x - pos.x).powi(2) + (p.y - pos.y).powi(2);
                d(a).total_cmp(&d(b))
            })
            .unwrap_or(pos)
    }

    /// Shared tail for both relative and absolute motion.
    pub(crate) fn pointer_moved(&mut self, pos: Point<f64, Logical>, time: u32) {
        let pos = self.clamp_to_outputs(pos);
        // Hot corners (`mode "de"`): the dwell is a timer; this only compares
        // the point against the precomputed corner rectangles.
        contain(self, Feature::Overview, |s| {
            crate::overview::corners::motion(s, pos)
        });
        // A trusted prompt holds the pointer too: the cursor moves, no
        // surface hears about it (COMP-10 §4).
        if crate::trusted_ui::holds_seat(self) {
            self.pointer_location = pos;
            return;
        }
        // The cursor is compositor-drawn, so it keeps moving during a
        // selection; nothing under it hears about that until the drag commits.
        if self.region_select.active() {
            self.pointer_location = pos;
            if self.region_select.motion(pos.to_i32_round()) {
                crate::backend::damage_all(self);
            }
            return;
        }
        // The window menu holds the pointer: the cursor moves, the highlight
        // follows it, and no client hears about it.
        if self.winmenu.is_open() {
            self.pointer_location = pos;
            crate::shell::winmenu::motion(self, pos);
            return;
        }
        // So do the window switcher and the overview.
        if crate::overview::holds_pointer(self) {
            self.pointer_location = pos;
            contain(self, Feature::Overview, |s| crate::overview::motion(s, pos));
            return;
        }
        let current = self.pointer_location;
        let pointer = self.seat.get_pointer().unwrap();
        let focus = pointer.current_focus();
        drop(pointer);
        // A `zwp_pointer_constraints_v1` lock/confine on the currently
        // focused surface overrides raw device motion (COMP-06 §1):
        // smithay does no clamping itself, only tracks activation state.
        let pos = if let Some(surface) = &focus {
            let origin = crate::shell::surface_under(self, current)
                .filter(|(s, _)| s == surface)
                .map(|(_, p)| p.to_i32_round());
            crate::protocols::standard::pointer_constraints::apply_pointer_constraint(
                self,
                Some(surface),
                origin,
                current,
                pos,
            )
        } else {
            pos
        };
        self.pointer_location = pos;
        if self.lock.locked {
            // The pointer still moves (the cursor is compositor-drawn) but no
            // surface under the lock ever sees it.
            let serial = SERIAL_COUNTER.next_serial();
            let pointer = self.seat.get_pointer().unwrap();
            pointer.motion(
                self,
                None,
                &MotionEvent {
                    location: pos,
                    serial,
                    time,
                },
            );
            pointer.frame(self);
            self.last_pointer_focus = None;
            return;
        }
        // Pointer motion moves output focus, so a new window opens where the
        // human is looking (COMP-03 §3).
        let under_output = self
            .space
            .output_under(pos)
            .next()
            .and_then(|o| self.outputs.by_output(o))
            .map(|e| e.id);
        // Not while a drag is running: the grab keeps the window's focus where
        // it was, and the output follows the drop instead (`shell::drop_window`).
        let dragging = self.pointer_grab_active || self.tile_drag.is_some();
        if let Some(id) = under_output.filter(|_| !dragging) {
            if self.outputs.set_focused(id) {
                // Only on a real transition: the unchanged path must not
                // allocate, and this is pointer motion.
                let name = self
                    .outputs
                    .get(id)
                    .map(|e| e.connector.clone())
                    .unwrap_or_default();
                crate::ipc::emit(self, "output", serde_json::json!({ "focused": id, "name": name }));
            }
        }
        let serial = SERIAL_COUNTER.next_serial();
        let under = self.surface_under(pos);
        crate::shell::titlebar::motion(self, pos);
        grabs::strip_motion(self);
        // A protected surface is not pointed at by anything but a physical
        // device, and nothing is pointed at inside a commit slot (COMP-19).
        crate::protocols::protected::gate::note_pointer_origin(self);
        let under = crate::protocols::protected::gate::filter_under(
            self,
            under,
            pos,
            crate::protocols::protected::gate::Mode::Event,
        );

        // Focus-follows-mouse (decided 2026-09-05), config-gated. The rules
        // themselves live in one pure function (ADR 0042); this path only
        // reads the context, then applies the verdict. Compute the action
        // while the borrow is shared, then drop it before applying.
        if self.config.general.focus_follows_mouse {
            let action =
                crate::shell::focus::decide_pointer_focus(&crate::shell::focus::pointer_focus_ctx(self, pos));
            crate::shell::focus::apply_focus(self, action, crate::shell::focus::FocusCause::Pointer);
        }

        let new_focus = under.as_ref().map(|(s, _)| s.clone());
        self.last_pointer_focus = under.as_ref().map(|(s, p)| (s.clone(), p.to_i32_round()));
        let pointer = self.seat.get_pointer().unwrap();
        pointer.motion(
            self,
            under,
            &MotionEvent {
                location: pos,
                serial,
                time,
            },
        );
        pointer.frame(self);
        // After the seat's own motion, whose focus change resets the cursor.
        crate::shell::edge::motion(self, pos);
        // Smithay deactivates a constraint on the surface being left
        // automatically (`PointerTarget::leave`); activating one held by the
        // surface being entered is the compositor's half (COMP-06 §1).
        crate::protocols::standard::pointer_constraints::update_pointer_constraint_focus(
            self,
            focus.as_ref(),
            new_focus.as_ref(),
        );
    }

    /// Re-evaluate what the pointer is over when the *scene* changed under a
    /// stationary pointer: a window moved or resized, a subsurface slid
    /// under/out from under it, or an input region shrank away (COMP-04 §6).
    /// Device motion goes through `pointer_moved`; this is its scene-driven
    /// twin. It moves keyboard focus too when `general.refocus-on-scene-change`
    /// is set (the default), so a window closing under a stationary cursor
    /// hands focus to whatever is now underneath instead of leaving it stale
    /// until the mouse is jiggled (ADR 0042).
    pub(crate) fn refresh_pointer_focus(&mut self) {
        self.refresh_pointer_focus_with(true);
    }

    /// [`Self::refresh_pointer_focus`] for an overlay going away (switcher,
    /// overview, window menu, hover preview): no window changed, so the pointer
    /// finds its surface again but the keyboard stays where it is.
    pub(crate) fn refresh_pointer_focus_keeping_keyboard(&mut self) {
        self.refresh_pointer_focus_with(false);
    }

    fn refresh_pointer_focus_with(&mut self, keyboard: bool) {
        if self.lock.locked
            || crate::trusted_ui::holds_seat(self)
            || self.winmenu.is_open()
            || crate::overview::holds_pointer(self)
        {
            return;
        }
        // An interactive move/resize deliberately clears pointer focus for the
        // duration of the drag, so there is nothing to refresh — and refreshing
        // would be fatal: this is called from `shell::place_at`, which the move
        // grab calls from inside its own `motion` callback, and smithay holds
        // the pointer's internal mutex across that callback. Re-entering
        // `PointerHandle::motion` there deadlocks the compositor thread.
        //
        // This reads like a redundant subset of `grabs::drag_active` and is
        // not: that predicate calls `PointerHandle::is_grabbed`, which takes
        // the very mutex smithay is holding on the re-entrant path. This bail
        // must stay a plain flag read, and must stay first.
        if self.pointer_grab_active {
            return;
        }
        let Some(pointer) = self.seat.get_pointer() else {
            return;
        };
        let under = self.surface_under(self.pointer_location);
        let location = self.pointer_location;
        crate::shell::titlebar::motion(self, location);
        grabs::strip_motion(self);
        let under = crate::protocols::protected::gate::filter_under(
            self,
            under,
            location,
            crate::protocols::protected::gate::Mode::Refresh,
        );
        let next = under.as_ref().map(|(s, p)| (s.clone(), p.to_i32_round()));
        // Smithay forwards a same-focus refresh as an unconditional
        // `wl_pointer.motion`, so only deliver when something actually moved.
        if next == self.last_pointer_focus {
            crate::shell::edge::motion(self, location);
            return;
        }
        // The scene changed under a stationary pointer, so re-derive keyboard
        // focus from the same rules a real motion would use. Gated: with
        // `refocus-on-scene-change` off, only pointer focus is refreshed.
        let ctx = crate::shell::focus::pointer_focus_ctx(self, self.pointer_location);
        // Under `mode "de"` with click-to-focus the keyboard never follows a
        // stationary pointer: a closing popup or overlay must not undo an
        // explicit activate. Unmaps are `refocus_topmost`'s job.
        let click_to_focus_de =
            self.config.mode == crate::config::Mode::De && !self.config.general.focus_follows_mouse;
        if keyboard && ctx.refocus_on_scene_change && !click_to_focus_de {
            let action = crate::shell::focus::decide_pointer_focus(&ctx);
            crate::shell::focus::apply_focus(self, action, crate::shell::focus::FocusCause::WindowUnmap);
        }

        let old_focus = self.last_pointer_focus.take().map(|(s, _)| s);
        let new_focus = next.as_ref().map(|(s, _)| s.clone());
        self.last_pointer_focus = next;
        let serial = SERIAL_COUNTER.next_serial();
        let time = self.start_time.elapsed().as_millis() as u32;
        let location = self.pointer_location;
        pointer.motion(
            self,
            under,
            &MotionEvent {
                location,
                serial,
                time,
            },
        );
        pointer.frame(self);
        crate::shell::edge::motion(self, location);
        crate::protocols::standard::pointer_constraints::update_pointer_constraint_focus(
            self,
            old_focus.as_ref(),
            new_focus.as_ref(),
        );
    }

    /// Hardware switches (COMP-01 §4.1). Lid close/open drives the internal
    /// output; tablet mode is logged and otherwise ignored for now.
    fn on_switch<B: InputBackend>(&mut self, event: B::SwitchToggleEvent) {
        match event.switch() {
            Some(Switch::Lid) => {
                let closed = event.state() == SwitchState::On;
                crate::outputs::power::lid_switch(self, closed);
            }
            Some(Switch::TabletMode) => {
                tracing::info!(on = event.state() == SwitchState::On, "tablet-mode switch");
            }
            other => tracing::debug!(?other, "unhandled switch"),
        }
    }

    fn on_pointer_motion<B: InputBackend>(&mut self, event: B::PointerMotionEvent) {
        // The raw delta goes out on `zwp_relative_pointer_v1` before the
        // absolute motion, as libinput reports it. A locked pointer
        // never moves, so mouse-look in games (and Xwayland's warp
        // emulation and XI2 raw motion) lives entirely on this event (COMP-06 §1).
        self.relative_motion(event.delta(), event.delta_unaccel(), event.time());
        let pos = self.pointer_location + event.delta();
        self.pointer_moved(pos, event.time_msec());
    }

    /// Send one `zwp_relative_pointer_v1` motion to the surface under the
    /// pointer. Shared by device and injected motion. Nothing is sent while
    /// the session lock, a trusted prompt or a region selection holds the
    /// seat, because the focused client must not hear motion it isn't shown.
    pub(crate) fn relative_motion(
        &mut self,
        delta: Point<f64, Logical>,
        delta_unaccel: Point<f64, Logical>,
        utime: u64,
    ) {
        if self.lock.locked || self.seat_held() {
            return;
        }
        let pointer = self.seat.get_pointer().unwrap();
        // A protected surface hears no relative motion from an origin that
        // may not reach it (COMP-19 §3).
        let here = self.pointer_location;
        let under = self.surface_under(here);
        let under = crate::protocols::protected::gate::filter_under(
            self,
            under,
            here,
            crate::protocols::protected::gate::Mode::Event,
        );
        pointer.relative_motion(
            self,
            under,
            &RelativeMotionEvent {
                delta,
                delta_unaccel,
                utime,
            },
        );
    }

    pub(crate) fn surface_under(&self, pos: Point<f64, Logical>) -> Option<(WlSurface, Point<f64, Logical>)> {
        crate::shell::surface_under(self, pos)
    }

    fn on_pointer_motion_absolute<B: InputBackend>(&mut self, event: B::PointerMotionAbsoluteEvent) {
        if let Some(pos) = self.absolute_to_global(|size| event.position_transformed(size)) {
            self.pointer_moved(pos, event.time_msec());
        }
    }

    /// Map an absolute device position into global coordinates. `local` turns
    /// the chosen output's logical size into an output-local position — the
    /// device's own `position_transformed`. Shared by the absolute pointer,
    /// touch and the tablet tool, so all three pick the same output and get
    /// the same overscan correction.
    fn absolute_to_global(
        &self,
        local: impl FnOnce(Size<i32, Logical>) -> Point<f64, Logical>,
    ) -> Option<Point<f64, Logical>> {
        // Absolute devices are output-relative; use the output the pointer is
        // already on, else the focused one.
        let output = self
            .space
            .output_under(self.pointer_location)
            .next()
            .cloned()
            .or_else(|| self.outputs.focused().map(|e| e.output.clone()));
        let output = output?;
        let geometry = self.space.output_geometry(&output)?;
        // The event lands where the *panel* was touched; with overscan the
        // desktop is painted into an inset rect, so invert that map or the
        // pointer sits off by the margin (COMP-03 §2).
        let overscan = self
            .outputs
            .by_output(&output)
            .map(|e| e.overscan)
            .unwrap_or_default();
        let mut local = local(geometry.size);
        if !overscan.is_zero() {
            let (w, h) = (geometry.size.w.max(1) as f64, geometry.size.h.max(1) as f64);
            let unit = Point::<f64, Logical>::from((local.x / w, local.y / h));
            let unit = overscan.untransform_unit(unit, crate::outputs::mode_size(&output));
            local = (unit.x * w, unit.y * h).into();
        }
        Some(local + geometry.loc.to_f64())
    }

    /// The selector owns the seat (COMP-18 §1.3), so a touch cannot start or
    /// steer anything behind the dim. Up, cancel and frame still pass, so a
    /// point already down when the selection began is released normally.
    fn on_touch_down<B: InputBackend>(&mut self, event: B::TouchDownEvent) {
        if self.seat_held() {
            return;
        }
        // A touch is a click outside the window menu: it dismisses it, and is
        // not delivered.
        if self.winmenu.is_open() {
            self.winmenu.close();
            crate::backend::damage_all(self);
            self.refresh_pointer_focus_keeping_keyboard();
            return;
        }
        if crate::overview::holds_pointer(self) {
            contain(self, Feature::Overview, crate::overview::close);
            return;
        }
        if let Some(pos) = self.absolute_to_global(|size| event.position_transformed(size)) {
            // A finger on a trusted indicator is the compositor's (COMP-10 §3.3).
            if crate::trusted_ui::indicator::touch_down(self, slot_id(event.slot()), pos) {
                return;
            }
            // A compat lock queues touches on its window (COMP-04 §7).
            if crate::protocols::agent::lock::hold_touch_down(
                self,
                slot_id(event.slot()),
                pos,
                event.time_msec(),
            ) {
                return;
            }
            self.inject_touch_down(slot_id(event.slot()), pos, event.time_msec());
        }
    }

    fn on_touch_motion<B: InputBackend>(&mut self, event: B::TouchMotionEvent) {
        if self.seat_held() {
            return;
        }
        if crate::trusted_ui::indicator::touch_followup(self, slot_id(event.slot()), false) {
            return;
        }
        if let Some(pos) = self.absolute_to_global(|size| event.position_transformed(size)) {
            if crate::protocols::agent::lock::hold_touch_move(
                self,
                slot_id(event.slot()),
                pos,
                event.time_msec(),
            ) {
                return;
            }
            self.inject_touch_motion(slot_id(event.slot()), pos, event.time_msec());
        }
    }

    /// libinput gave up on the sequence (a palm, or another grab took over).
    /// Every point is gone at once, so the down-time bookkeeping goes too.
    pub(crate) fn on_touch_cancel(&mut self) {
        crate::trusted_ui::indicator::touch_cancel(self);
        self.touch_points.clear();
        if let Some(touch) = self.seat.get_touch() {
            touch.cancel(self);
        }
    }

    /// Touchpad swipe begin (COMP-04 §2). Who owns the swipe is decided here,
    /// once: a bound finger count is the compositor's from begin to end, and
    /// an unbound one is the app's, so no client ever sees half a gesture. The
    /// region selector claims every swipe, bound or not, for the same reason
    /// it swallows buttons.
    fn on_swipe_begin(&mut self, fingers: u32, time: u32) {
        // Nothing behind the lock sees a gesture, and none runs an action.
        if self.lock.locked {
            self.gesture_capture = None;
            return;
        }
        // A swipe cannot begin inside one still in flight: its end was lost.
        if self.gesture_drag.as_ref().is_some_and(|d| d.fingers >= 3) {
            grabs::end_drag_gesture(self, true);
        }
        // A drag gesture with its modifiers held owns the swipe outright,
        // unless the region selector or a trusted prompt holds the seat.
        if !self.seat_held() && grabs::start_drag_gesture(self, fingers) {
            self.gesture_capture = None;
            return;
        }
        if self.seat_held() || self.config.gesture_bound(fingers) {
            self.gesture_capture = Some(GestureCapture {
                fingers,
                dx: 0.0,
                dy: 0.0,
            });
            return;
        }
        self.gesture_capture = None;
        let pointer = self.seat.get_pointer().unwrap();
        pointer.gesture_swipe_begin(
            self,
            &GestureSwipeBeginEvent {
                serial: SERIAL_COUNTER.next_serial(),
                time,
                fingers,
            },
        );
        pointer.frame(self);
    }

    fn on_swipe_update(&mut self, delta: Point<f64, Logical>, time: u32) {
        if self.gesture_drag.as_ref().is_some_and(|d| d.fingers >= 3) {
            grabs::update_drag_gesture(self, delta);
            return;
        }
        if let Some(capture) = self.gesture_capture.as_mut() {
            capture.dx += delta.x;
            capture.dy += delta.y;
            return;
        }
        if self.lock.locked || self.seat_held() {
            return;
        }
        let pointer = self.seat.get_pointer().unwrap();
        pointer.gesture_swipe_update(self, &GestureSwipeUpdateEvent { time, delta });
        pointer.frame(self);
    }

    fn on_swipe_end(&mut self, cancelled: bool, time: u32) {
        if self.gesture_drag.as_ref().is_some_and(|d| d.fingers >= 3) {
            grabs::end_drag_gesture(self, cancelled);
            return;
        }
        if let Some(capture) = self.gesture_capture.take() {
            // Re-checked at end: the lock or a selection may have come up
            // while the fingers were moving.
            if cancelled || self.lock.locked || self.seat_held() {
                return;
            }
            let action = swipe_direction(capture.dx, capture.dy, SWIPE_THRESHOLD)
                .and_then(|dir| self.config.gesture_for(capture.fingers, dir))
                .cloned();
            if let Some(action) = action {
                self.run_action(action);
            }
            return;
        }
        // An app's swipe always gets its end, even under a selection, so it is
        // never left mid-gesture. Not under the lock: that fails closed.
        if self.lock.locked {
            return;
        }
        let pointer = self.seat.get_pointer().unwrap();
        pointer.gesture_swipe_end(
            self,
            &GestureSwipeEndEvent {
                serial: SERIAL_COUNTER.next_serial(),
                time,
                cancelled,
            },
        );
        pointer.frame(self);
    }

    /// Pinch and hold are never bound (the spec binds swipes only); they go
    /// to the pointer focus, except under the lock or a selection. That is
    /// decided at begin and remembered, like a swipe's claim, so a gesture
    /// dropped at begin has its end dropped too: no client sees an end
    /// without a begin.
    fn gesture_dropped_at_begin(&mut self) -> bool {
        self.gesture_dropped = self.lock.locked || self.seat_held();
        self.gesture_dropped
    }

    /// The end of a pinch or hold is forwarded only if its begin was, and
    /// never under the lock (which fails closed even mid-gesture).
    fn gesture_end_dropped(&mut self) -> bool {
        std::mem::take(&mut self.gesture_dropped) || self.lock.locked
    }

    fn on_pinch_begin(&mut self, fingers: u32, time: u32) {
        if self.gesture_dropped_at_begin() {
            return;
        }
        let pointer = self.seat.get_pointer().unwrap();
        pointer.gesture_pinch_begin(
            self,
            &GesturePinchBeginEvent {
                serial: SERIAL_COUNTER.next_serial(),
                time,
                fingers,
            },
        );
        pointer.frame(self);
    }

    fn on_pinch_update(&mut self, event: &GesturePinchUpdateEvent) {
        if self.gesture_dropped || self.lock.locked || self.seat_held() {
            return;
        }
        let pointer = self.seat.get_pointer().unwrap();
        pointer.gesture_pinch_update(self, event);
        pointer.frame(self);
    }

    fn on_pinch_end(&mut self, cancelled: bool, time: u32) {
        if self.gesture_end_dropped() {
            return;
        }
        let pointer = self.seat.get_pointer().unwrap();
        pointer.gesture_pinch_end(
            self,
            &GesturePinchEndEvent {
                serial: SERIAL_COUNTER.next_serial(),
                time,
                cancelled,
            },
        );
        pointer.frame(self);
    }

    fn on_hold_begin(&mut self, fingers: u32, time: u32) {
        if self.gesture_dropped_at_begin() {
            return;
        }
        let pointer = self.seat.get_pointer().unwrap();
        pointer.gesture_hold_begin(
            self,
            &GestureHoldBeginEvent {
                serial: SERIAL_COUNTER.next_serial(),
                time,
                fingers,
            },
        );
        pointer.frame(self);
    }

    fn on_hold_end(&mut self, cancelled: bool, time: u32) {
        if self.gesture_end_dropped() {
            return;
        }
        let pointer = self.seat.get_pointer().unwrap();
        pointer.gesture_hold_end(
            self,
            &GestureHoldEndEvent {
                serial: SERIAL_COUNTER.next_serial(),
                time,
                cancelled,
            },
        );
        pointer.frame(self);
    }

    /// The surface a tablet tool at `pos` talks to. `None` under the lock or
    /// a selection, which smithay turns into a proximity-out: the tool fails
    /// closed exactly like the pointer.
    fn tablet_focus(&mut self, pos: Point<f64, Logical>) -> Option<(WlSurface, Point<f64, Logical>)> {
        if self.lock.locked || self.seat_held() {
            return None;
        }
        let under = self.surface_under(pos);
        crate::protocols::protected::gate::filter_under(
            self,
            under,
            pos,
            crate::protocols::protected::gate::Mode::Event,
        )
    }

    /// Tool in or out of proximity (COMP-06 §1). The tool is added to the
    /// tablet seat on first sight; smithay keeps it, so later proximity-ins
    /// find the existing handle. The tablet is resolved here, once, and kept
    /// for the axis events that follow.
    fn on_tablet_proximity<B: InputBackend>(&mut self, event: B::TabletToolProximityEvent) {
        let tablet_seat = self.seat.tablet_seat();
        let time = event.time_msec();
        if event.state() == ProximityState::Out {
            if let Some(tool) = tablet_seat.get_tool(&event.tool()) {
                tool.proximity_out(time);
            }
            self.tablet_in_use = None;
            return;
        }
        let dh = self.display_handle.clone();
        tablet_seat.add_tool::<AbyssState>(self, &dh, &event.tool());
        self.tablet_in_use = tablet_seat.get_tablet(&TabletDescriptor::from(&event.device()));
        // Proximity-in carries a position; deliver it as the first motion,
        // which is also what sends `proximity_in` to the surface under it.
        self.on_tablet_axis::<B>(&event);
    }

    /// Motion plus whichever axes changed. The cursor follows the stylus: it
    /// is compositor-drawn, and the pointer path is what moves it (and applies
    /// the lock and the selector to it).
    fn on_tablet_axis<B: InputBackend>(&mut self, event: &impl TabletToolEvent<B>) {
        let Some(pos) = self.absolute_to_global(|size| event.position_transformed(size)) else {
            return;
        };
        let time = event.time_msec();
        self.pointer_moved(pos, time);
        let pos = self.pointer_location;
        let Some(tablet) = self.tablet_in_use.clone() else {
            return;
        };
        let Some(tool) = self.seat.tablet_seat().get_tool(&event.tool()) else {
            return;
        };
        if event.pressure_has_changed() {
            tool.pressure(event.pressure());
        }
        if event.distance_has_changed() {
            tool.distance(event.distance());
        }
        if event.tilt_has_changed() {
            tool.tilt(event.tilt());
        }
        if event.slider_has_changed() {
            tool.slider_position(event.slider_position());
        }
        if event.rotation_has_changed() {
            tool.rotation(event.rotation());
        }
        if event.wheel_has_changed() {
            tool.wheel(event.wheel_delta(), event.wheel_delta_discrete());
        }
        let focus = self.tablet_focus(pos);
        tool.motion(pos, focus, &tablet, SERIAL_COUNTER.next_serial(), time);
    }

    /// Tip down is the stylus's click: it focuses and raises what it lands on,
    /// through the same focus path as the pointer.
    fn on_tablet_tip<B: InputBackend>(&mut self, event: B::TabletToolTipEvent) {
        let down = event.tip_state() == TabletToolTipState::Down;
        let (tool, time) = (event.tool(), event.time_msec());
        // A tip on a trusted indicator is the compositor's, like a click.
        if crate::trusted_ui::indicator::stylus_tip(self, down) {
            return;
        }
        // A compat lock queues the stylus's taps for the locked window like
        // the pointer's buttons, delivered on release (COMP-04 §7).
        if crate::protocols::agent::lock::hold_tablet_tip(self, &tool, down, time) {
            return;
        }
        self.tablet_tip(&tool, down, time);
    }

    /// The delivery half of [`Self::on_tablet_tip`]; a compat lock's replay
    /// comes back here.
    pub(crate) fn tablet_tip(
        &mut self,
        desc: &smithay::backend::input::TabletToolDescriptor,
        down: bool,
        time: u32,
    ) {
        // The tool's focus may predate the lock or selection if it has not
        // moved since; refuse rather than deliver to it.
        if self.lock.locked || self.seat_held() {
            return;
        }
        let Some(tool) = self.seat.tablet_seat().get_tool(desc) else {
            return;
        };
        if down {
            let pos = self.pointer_location;
            let action =
                crate::shell::focus::decide_pointer_focus(&crate::shell::focus::click_focus_ctx(self, pos));
            crate::shell::focus::apply_focus(self, action, crate::shell::focus::FocusCause::Click);
            tool.tip_down(SERIAL_COUNTER.next_serial(), time);
        } else {
            tool.tip_up(time);
        }
    }

    fn on_tablet_button<B: InputBackend>(&mut self, event: B::TabletToolButtonEvent) {
        let (tool, time) = (event.tool(), event.time_msec());
        let (button, state) = (event.button(), event.button_state());
        if crate::trusted_ui::indicator::stylus_button(self, button, state == ButtonState::Pressed) {
            return;
        }
        if crate::protocols::agent::lock::hold_tablet_button(self, &tool, button, state, time) {
            return;
        }
        self.tablet_button(&tool, button, state, time);
    }

    /// The delivery half of [`Self::on_tablet_button`].
    pub(crate) fn tablet_button(
        &mut self,
        desc: &smithay::backend::input::TabletToolDescriptor,
        button: u32,
        state: ButtonState,
        time: u32,
    ) {
        if self.lock.locked || self.seat_held() {
            return;
        }
        if let Some(tool) = self.seat.tablet_seat().get_tool(desc) {
            tool.button(button, state, SERIAL_COUNTER.next_serial(), time);
        }
    }

    fn on_pointer_button<B: InputBackend>(&mut self, event: B::PointerButtonEvent) {
        self.pointer_button(event.button_code(), event.state(), event.time_msec());
    }

    /// A human pointer button press or release, by evdev code. Split from
    /// `on_pointer_button` so tests drive the real path.
    pub(crate) fn pointer_button(&mut self, button: u32, button_state: ButtonState, time: u32) {
        let pressed = button_state == ButtonState::Pressed;
        // The release of a press a titlebar swallowed is swallowed, behind no gate.
        if !pressed {
            grabs::strip_release(self, button);
        }
        if !pressed && crate::shell::titlebar::release(self, button) {
            return;
        }
        if pressed {
            cursor_anim::press(self);
        }
        if self.lock.locked {
            self.locked_pointer_button(button, button_state, time);
            return;
        }
        // A trusted prompt answers to the left button and swallows the rest.
        if crate::trusted_ui::holds_seat(self) {
            if button == BTN_LEFT {
                crate::trusted_ui::button(self, pressed);
            }
            return;
        }
        // The selector holds the pointer as well as the keyboard: a press that
        // reached a client would focus or activate something behind the dim.
        if self.region_select.active() {
            match button {
                BTN_LEFT => self.region_select_button(pressed),
                // Right-click cancels, the same as Escape: the pointer hand is
                // already on the mouse, so make it reachable from there too.
                BTN_RIGHT if pressed => self.region_select_key(crate::render::select::SelectKey::Cancel),
                _ => {}
            }
            return;
        }
        // The window menu holds the pointer while it is open (`mode "de"`).
        if self.winmenu.is_open() {
            crate::shell::winmenu::button(self, button, pressed);
            return;
        }
        // So do the window switcher and the overview.
        if crate::overview::holds_pointer(self) {
            contain(self, Feature::Overview, |s| {
                crate::overview::button(s, button, pressed)
            });
            return;
        }
        // A press on a trusted indicator is the compositor's, never a
        // client's; the left button opens the emergency panel (COMP-10 §3.3).
        if crate::trusted_ui::indicator::button(self, button, pressed) {
            return;
        }
        // A protected surface takes physical buttons only, and a press inside
        // a commit slot is the slot's, never the client's (COMP-19 §3, §6).
        match crate::protocols::protected::gate::button(self, button, pressed) {
            crate::protocols::protected::gate::Button::Pass => {}
            crate::protocols::protected::gate::Button::Drop => return,
            crate::protocols::protected::gate::Button::Slot { slot, x, y } => {
                // The click still focuses the host, as any click would.
                if self.popup_grabs.is_empty() && !self.lock.locked {
                    let pos = self.pointer_location;
                    let action = crate::shell::focus::decide_pointer_focus(
                        &crate::shell::focus::click_focus_ctx(self, pos),
                    );
                    crate::shell::focus::apply_focus(self, action, crate::shell::focus::FocusCause::Click);
                }
                crate::protocols::protected::on_click(self, slot, x, y, time);
                return;
            }
        }
        // A compat lock held by an agent queues the human's buttons for the
        // locked window, delivered on release (COMP-04 §7).
        if crate::protocols::agent::lock::hold_button(self, button, pressed, time) {
            return;
        }
        // A press on a titlebar is the compositor's (COMP-05 §7.1): it focuses
        // and raises the window, a button acts on release, and no client hears
        // either. Behind every gate above, so a prompt, the lock and a
        // protected surface keep the pointer exactly as they did.
        if crate::shell::titlebar::button(self, button, button_state) {
            return;
        }
        // So is a press in the resize band just outside a decorated window.
        if crate::shell::edge::button(self, button, pressed) {
            return;
        }
        // A `mousebind` press (Alt+drag by default) starts a compositor-owned
        // move/resize. The grab has to be in place *before* the seat sees the
        // press: it clears pointer focus, so the press goes into the grab and
        // the client under the pointer never receives it (ADR 0057). Whether it
        // fired or not, the press carries on to the seat and click-to-focus.
        if pressed {
            let moved = grabs::start_mouse_bind(self, button);
            // Else a left press on a floating window's top strip may become a move.
            if !moved && button == BTN_LEFT {
                grabs::arm_strip_drag(self);
            }
        }
        // An X11 client decides what to do with a press from whether it holds
        // the X input focus when the press arrives; Qt drops the click that
        // activates its window. So an X11 window under the pointer takes
        // focus *before* the press is delivered, and the press lands on a
        // focused window. Wayland clients keep the press-then-focus order.
        let mut focused_first = false;
        if pressed && self.popup_grabs.is_empty() {
            let pos = self.pointer_location;
            let action =
                crate::shell::focus::decide_pointer_focus(&crate::shell::focus::click_focus_ctx(self, pos));
            if matches!(&action, crate::shell::focus::FocusAction::Window(w) if w.x11_surface().is_some()) {
                crate::shell::focus::apply_focus(self, action, crate::shell::focus::FocusCause::Click);
                focused_first = true;
            }
        }
        let pointer = self.seat.get_pointer().unwrap();
        pointer.button(
            self,
            &ButtonEvent {
                serial: SERIAL_COUNTER.next_serial(),
                time,
                button,
                state: button_state,
            },
        );
        pointer.frame(self);
        // Click-to-focus, the complement of focus-follows-mouse: the pointer
        // can come to rest on a window that is not focused — a surface opened
        // or closed under a still pointer, or a keyboard-exclusive layer
        // surface that held the keyboard — and then no motion event is coming
        // to fix it. A press says which window the human means. Not while a
        // popup grab is up: there the press is the dismissal, handled below.
        if pressed && self.popup_grabs.is_empty() && !focused_first {
            let pos = self.pointer_location;
            let action =
                crate::shell::focus::decide_pointer_focus(&crate::shell::focus::click_focus_ctx(self, pos));
            crate::shell::focus::apply_focus(self, action, crate::shell::focus::FocusCause::Click);
        }
        // A press outside the grab dismisses it, and must be delivered first:
        // xdg-shell forbids `popup_done` preceding the button that caused it.
        if pressed && !self.popup_grabs.is_empty() {
            let under = self.surface_under(self.pointer_location).map(|(s, _)| s);
            crate::shell::popup_grab_button_press(self, under.as_ref());
        }
    }

    /// A button under the lock reaches no surface and never moves keyboard
    /// focus. It still goes through `PointerHandle::button` so smithay's
    /// pressed-button set, which ends the click grab, stays in step with the
    /// hardware.
    fn locked_pointer_button(&mut self, button: u32, state: ButtonState, time: u32) {
        let pointer = self.seat.get_pointer().unwrap();
        if pointer.current_focus().is_some() {
            pointer.motion(
                self,
                None,
                &MotionEvent {
                    location: self.pointer_location,
                    serial: SERIAL_COUNTER.next_serial(),
                    time,
                },
            );
        }
        pointer.button(
            self,
            &ButtonEvent {
                serial: SERIAL_COUNTER.next_serial(),
                time,
                button,
                state,
            },
        );
        pointer.frame(self);
    }

    fn on_pointer_axis<B: InputBackend>(&mut self, event: B::PointerAxisEvent) {
        // Nothing under the lock, behind a prompt or behind the window menu
        // scrolls.
        if self.lock.locked
            || crate::trusted_ui::holds_seat(self)
            || self.winmenu.is_open()
            || crate::overview::holds_pointer(self)
        {
            // A two-finger drag must not outlive the scroll that carried it.
            if self.gesture_drag.as_ref().is_some_and(|d| d.fingers == 2) {
                grabs::end_drag_gesture(self, true);
            }
            return;
        }
        let source = event.source();
        if source == AxisSource::Finger && self.finger_scroll_drag::<B>(&event) {
            return;
        }
        let mut frame = AxisFrame::new(event.time_msec()).source(source);
        for axis in [Axis::Horizontal, Axis::Vertical] {
            let amount = event
                .amount(axis)
                .unwrap_or_else(|| event.amount_v120(axis).unwrap_or(0.0) * 15.0 / 120.0);
            if amount != 0.0 {
                frame = frame.value(axis, amount);
                if let Some(v120) = event.amount_v120(axis) {
                    frame = frame.v120(axis, v120 as i32);
                }
            } else if source == AxisSource::Finger {
                frame = frame.stop(axis);
            }
        }
        // Physical scrolling only reaches a protected surface (COMP-19 §3).
        if crate::protocols::protected::gate::axis(self) {
            return;
        }
        if crate::protocols::agent::lock::hold_axis(self, frame) {
            return;
        }
        let pointer = self.seat.get_pointer().unwrap();
        pointer.axis(self, frame);
        pointer.frame(self);
    }
}

impl AbyssState {
    /// Two-finger touchpad drag (COMP-04 §2, amended C-12). libinput reports
    /// two fingers as finger scroll, a sequence of axis events ended by one
    /// whose every axis is zero. Ownership is decided on the sequence's first
    /// event and kept to its end, like a swipe's: a drag's scroll never
    /// reaches the app, and an app's scroll never turns into a drag. Returns
    /// whether the event was the drag's.
    fn finger_scroll_drag<B: InputBackend>(&mut self, event: &B::PointerAxisEvent) -> bool {
        let delta = finger_scroll_motion(
            event.amount(Axis::Horizontal).unwrap_or(0.0),
            event.amount(Axis::Vertical).unwrap_or(0.0),
            event.relative_direction(Axis::Horizontal) == AxisRelativeDirection::Inverted,
            event.relative_direction(Axis::Vertical) == AxisRelativeDirection::Inverted,
        );
        let stop = delta == Point::default();
        if self.gesture_drag.as_ref().is_some_and(|d| d.fingers == 2) {
            if stop {
                grabs::end_drag_gesture(self, false);
            } else {
                grabs::update_drag_gesture(self, delta);
            }
            return true;
        }
        if stop {
            self.finger_scroll_forwarded = false;
            return false;
        }
        if self.finger_scroll_forwarded {
            return false;
        }
        if grabs::start_drag_gesture(self, 2) {
            grabs::update_drag_gesture(self, delta);
            return true;
        }
        self.finger_scroll_forwarded = true;
        false
    }
}

/// How far the fingers moved for one finger-scroll event, in screen
/// coordinates. libinput's scroll values point where the fingers went
/// (fingers down, positive); natural scrolling inverts them, so an inverted
/// axis is flipped back.
pub fn finger_scroll_motion(h: f64, v: f64, h_inverted: bool, v_inverted: bool) -> Point<f64, Logical> {
    let flip = |x: f64, inverted: bool| if inverted { -x } else { x };
    Point::from((flip(h, h_inverted), flip(v, v_inverted)))
}

/// A libinput slot as the id `wl_touch` carries. A single-touch device has
/// no slot at all; it is the only point, so it is point 0.
fn slot_id(slot: TouchSlot) -> u32 {
    u32::try_from(i32::from(slot)).unwrap_or(0)
}

/// Borrowed xkb settings from the `input` block (COMP-13 §1.2). Rules and model
/// stay at the xkb defaults; the spec exposes neither.
pub fn xkb_config(input: &crate::config::Input) -> smithay::input::keyboard::XkbConfig<'_> {
    smithay::input::keyboard::XkbConfig {
        layout: &input.kb_layout,
        variant: &input.kb_variant,
        options: input.kb_options.clone(),
        ..Default::default()
    }
}

/// Push the current `input` block onto the live seat and every open device.
/// Called once at startup and again on every config reload.
pub fn apply_config(state: &mut AbyssState) {
    let Some(kbd) = state.seat.get_keyboard() else {
        return;
    };
    let (rate, delay) = (state.config.input.repeat_rate, state.config.input.repeat_delay);
    kbd.change_repeat_info(rate, delay);
    // A bad layout must not take the keyboard away: the old keymap stays.
    let cfg = state.config.clone();
    if let Err(err) = kbd.set_xkb_config(state, xkb_config(&cfg.input)) {
        tracing::error!(?err, layout = cfg.input.kb_layout, "keeping the previous keymap");
    }
    #[cfg(feature = "drm")]
    if let Some(drm) = state.drm.as_mut() {
        for device in drm.input_devices.iter_mut() {
            crate::backend::drm::configure_input_device(device, &cfg.input);
        }
    }
}

/// The settings one pointer device ends up with, after its `device` block (if
/// any) is laid over the global `input` keys. Strings borrow the config.
#[derive(Debug, Clone, PartialEq)]
pub struct DeviceSettings<'a> {
    /// `flat` | `adaptive`.
    pub accel_profile: &'a str,
    pub accel_speed: f64,
    /// libinput scroll method name (`none`, `two-finger`, `edge`,
    /// `on-button-down`); `None` restores the device's own default.
    pub scroll_method: Option<&'a str>,
    /// Present only for a touchpad.
    pub touchpad: Option<TouchpadSettings<'a>>,
    /// `None` restores the device's default matrix.
    pub calibration: Option<[f32; 6]>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TouchpadSettings<'a> {
    pub natural_scroll: bool,
    pub tap_to_click: bool,
    pub tap_and_drag: bool,
    pub dwt: bool,
    /// `clickfinger` | `button-areas`.
    pub click_method: &'a str,
}

/// Resolve the effective settings for the device called `name` (COMP-04 §2,
/// COMP-13). A `device` block whose name matches exactly wins key by key; a
/// key it leaves out, or a device with no block, gets the global one.
/// `touchpad` is whether the device taps (libinput's finger count), which
/// decides whether the touchpad keys or the pointer `scroll-method` apply.
pub fn device_settings<'a>(
    input: &'a crate::config::Input,
    name: &str,
    touchpad: bool,
) -> DeviceSettings<'a> {
    let d = input.devices.iter().find(|d| d.name == name);
    let t = d.map(|d| &d.touchpad);
    let g = &input.touchpad;
    let scroll_method = if touchpad {
        Some(
            t.and_then(|t| t.scroll_method.as_deref())
                .unwrap_or(&g.scroll_method),
        )
    } else {
        Some(
            d.and_then(|d| d.scroll_method.as_deref())
                .unwrap_or(&input.scroll_method),
        )
        .filter(|m| *m != "default")
    };
    DeviceSettings {
        accel_profile: d
            .and_then(|d| d.accel_profile.as_deref())
            .unwrap_or(&input.accel_profile),
        accel_speed: d.and_then(|d| d.accel_speed).unwrap_or(input.accel_speed),
        scroll_method,
        touchpad: touchpad.then(|| TouchpadSettings {
            natural_scroll: t.and_then(|t| t.natural_scroll).unwrap_or(g.natural_scroll),
            tap_to_click: t.and_then(|t| t.tap_to_click).unwrap_or(g.tap_to_click),
            tap_and_drag: t.and_then(|t| t.tap_and_drag).unwrap_or(g.tap_and_drag),
            dwt: t.and_then(|t| t.dwt).unwrap_or(g.dwt),
            click_method: t
                .and_then(|t| t.click_method.as_deref())
                .unwrap_or(&g.click_method),
        }),
        calibration: d.and_then(|d| d.calibration),
    }
}

#[cfg(test)]
mod device_settings_tests {
    use super::*;

    fn input(kdl: &str) -> crate::config::Input {
        let cfg = crate::config::tests::widgets_cfg(kdl);
        assert!(cfg.errors.is_empty(), "{:?}", cfg.errors);
        cfg.input
    }

    const KDL: &str = r#"
        input {
            accel-profile "flat"
            accel-speed 0.5
            scroll-method "on-button-down"
            touchpad { tap-to-click #true; scroll-method "two-finger"; click-method "button-areas" }
            device "Pad" {
                accel-speed -0.25
                touchpad { scroll-method "edge"; tap-to-click #false }
            }
            device "Mouse" { scroll-method "none" }
            device "Screen" { calibration 0 -1 1 1 0 0 }
        }
    "#;

    #[test]
    fn a_device_block_wins_key_by_key_over_the_globals() {
        let i = input(KDL);
        let s = device_settings(&i, "Pad", true);
        assert_eq!(s.accel_profile, "flat");
        assert_eq!(s.accel_speed, -0.25);
        assert_eq!(s.scroll_method, Some("edge"));
        let t = s.touchpad.unwrap();
        assert!(!t.tap_to_click);
        assert_eq!(t.click_method, "button-areas");
        assert!(t.tap_and_drag && !t.dwt && !t.natural_scroll);
        assert_eq!(s.calibration, None);
        assert_eq!(device_settings(&i, "Mouse", false).scroll_method, Some("none"));
        assert_eq!(
            device_settings(&i, "Screen", false).calibration,
            Some([0.0, -1.0, 1.0, 1.0, 0.0, 0.0])
        );
    }

    #[test]
    fn a_device_with_no_block_gets_the_globals() {
        let i = input(KDL);
        let pad = device_settings(&i, "Other Pad", true);
        assert_eq!((pad.accel_profile, pad.accel_speed), ("flat", 0.5));
        assert_eq!(pad.scroll_method, Some("two-finger"));
        assert!(pad.touchpad.unwrap().tap_to_click);
        assert_eq!(pad.calibration, None);
        let mouse = device_settings(&i, "Other Mouse", false);
        assert_eq!(mouse.scroll_method, Some("on-button-down"));
        assert!(mouse.touchpad.is_none());
        // Matching is exact: case and prefixes do not count.
        assert_eq!(device_settings(&i, "pad", true).accel_speed, 0.5);
        assert_eq!(device_settings(&i, "Pad ", true).accel_speed, 0.5);
    }

    #[test]
    fn default_scroll_method_leaves_a_pointer_alone() {
        let i = crate::config::Input::default();
        assert_eq!(device_settings(&i, "TrackPoint", false).scroll_method, None);
        assert_eq!(device_settings(&i, "Pad", true).scroll_method, Some("two-finger"));
        let s = device_settings(&i, "Pad", true);
        assert_eq!((s.accel_profile, s.accel_speed), ("adaptive", 0.0));
        assert!(s.touchpad.unwrap().tap_and_drag);
    }
}

/// The swipe path end to end, through `process_input_event` on a live state:
/// a fake backend stands in for libinput, which is the only thing that can
/// produce a real swipe.
#[cfg(test)]
mod gesture_tests {
    use smithay::backend::input::{
        Device, DeviceCapability, GestureHoldBeginEvent, GestureHoldEndEvent, GesturePinchBeginEvent,
        GesturePinchEndEvent, GestureSwipeBeginEvent, GestureSwipeEndEvent, GestureSwipeUpdateEvent,
        UnusedEvent,
    };
    use smithay::input::keyboard::{Keysym, ModifiersState};

    use super::*;
    use crate::shell::focus::state_tests::harness;

    struct Fake;

    #[derive(PartialEq, Eq, Hash)]
    struct Pad;

    impl Device for Pad {
        fn id(&self) -> String {
            "pad".into()
        }
        fn name(&self) -> String {
            "pad".into()
        }
        fn has_capability(&self, _: DeviceCapability) -> bool {
            false
        }
        fn usb_id(&self) -> Option<(u32, u32)> {
            None
        }
        fn syspath(&self) -> Option<std::path::PathBuf> {
            None
        }
    }

    struct Begin(u32);
    struct Update(f64, f64);
    struct End(bool);
    /// A finger-scroll event; `(0, 0)` is the sequence's stop.
    struct Scroll(f64, f64);

    macro_rules! event {
        ($($t:ty),*) => {$(
            impl Event<Fake> for $t {
                fn time(&self) -> u64 {
                    0
                }
                fn device(&self) -> Pad {
                    Pad
                }
            }
        )*};
    }
    event!(Begin, Update, End, Scroll);

    impl PointerAxisEvent<Fake> for Scroll {
        fn amount(&self, axis: Axis) -> Option<f64> {
            Some(match axis {
                Axis::Horizontal => self.0,
                Axis::Vertical => self.1,
            })
        }
        fn amount_v120(&self, _: Axis) -> Option<f64> {
            None
        }
        fn source(&self) -> AxisSource {
            AxisSource::Finger
        }
        fn relative_direction(&self, _: Axis) -> AxisRelativeDirection {
            AxisRelativeDirection::Identical
        }
    }

    impl GestureBeginEvent<Fake> for Begin {
        fn fingers(&self) -> u32 {
            self.0
        }
    }
    impl GestureSwipeBeginEvent<Fake> for Begin {}
    impl GestureSwipeUpdateEvent<Fake> for Update {
        fn delta_x(&self) -> f64 {
            self.0
        }
        fn delta_y(&self) -> f64 {
            self.1
        }
    }
    impl GestureEndEvent<Fake> for End {
        fn cancelled(&self) -> bool {
            self.0
        }
    }
    impl GestureSwipeEndEvent<Fake> for End {}
    impl GesturePinchBeginEvent<Fake> for Begin {}
    impl GesturePinchEndEvent<Fake> for End {}
    impl GestureHoldBeginEvent<Fake> for Begin {}
    impl GestureHoldEndEvent<Fake> for End {}

    impl InputBackend for Fake {
        type Device = Pad;
        type KeyboardKeyEvent = UnusedEvent;
        type PointerAxisEvent = Scroll;
        type PointerButtonEvent = UnusedEvent;
        type PointerMotionEvent = UnusedEvent;
        type PointerMotionAbsoluteEvent = UnusedEvent;
        type GestureSwipeBeginEvent = Begin;
        type GestureSwipeUpdateEvent = Update;
        type GestureSwipeEndEvent = End;
        type GesturePinchBeginEvent = Begin;
        type GesturePinchUpdateEvent = UnusedEvent;
        type GesturePinchEndEvent = End;
        type GestureHoldBeginEvent = Begin;
        type GestureHoldEndEvent = End;
        type TouchDownEvent = UnusedEvent;
        type TouchUpEvent = UnusedEvent;
        type TouchMotionEvent = UnusedEvent;
        type TouchCancelEvent = UnusedEvent;
        type TouchFrameEvent = UnusedEvent;
        type TabletToolAxisEvent = UnusedEvent;
        type TabletToolProximityEvent = UnusedEvent;
        type TabletToolTipEvent = UnusedEvent;
        type TabletToolButtonEvent = UnusedEvent;
        type SwitchToggleEvent = UnusedEvent;
        type SpecialEvent = ();
    }

    /// Two updates, so the capture has to accumulate rather than keep the last.
    fn swipe(state: &mut AbyssState, fingers: u32, dx: f64, cancelled: bool) {
        state.process_input_event::<Fake>(InputEvent::GestureSwipeBegin {
            event: Begin(fingers),
        });
        state.process_input_event::<Fake>(InputEvent::GestureSwipeUpdate {
            event: Update(dx / 2.0, 0.0),
        });
        state.process_input_event::<Fake>(InputEvent::GestureSwipeUpdate {
            event: Update(dx / 2.0, 0.0),
        });
        state.process_input_event::<Fake>(InputEvent::GestureSwipeEnd {
            event: End(cancelled),
        });
    }

    fn active(state: &AbyssState) -> usize {
        state.outputs.focused().expect("focused output").active
    }

    #[test]
    fn a_bound_swipe_switches_workspace_and_is_never_forwarded() {
        let mut h = harness();
        let s = &mut h.state;
        let far = SWIPE_THRESHOLD * 1.5;
        assert_eq!(active(s), 0);

        // Fingers left: the next workspace. Right: back.
        swipe(s, 3, -far, false);
        assert_eq!(active(s), 1);
        swipe(s, 3, far, false);
        assert_eq!(active(s), 0);
        // Clamped at the first workspace, not wrapped to the last.
        swipe(s, 3, far, false);
        assert_eq!(active(s), 0);

        // Short of the threshold, or cancelled: nothing runs.
        swipe(s, 3, -(SWIPE_THRESHOLD - 1.0), false);
        swipe(s, 3, -far, true);
        assert_eq!(active(s), 0);

        // The capture is taken at begin and cleared at end.
        s.process_input_event::<Fake>(InputEvent::GestureSwipeBegin { event: Begin(3) });
        assert!(s.gesture_capture.is_some());
        s.process_input_event::<Fake>(InputEvent::GestureSwipeEnd { event: End(false) });
        assert!(s.gesture_capture.is_none());

        // An unbound finger count belongs to the app.
        s.process_input_event::<Fake>(InputEvent::GestureSwipeBegin { event: Begin(4) });
        assert!(s.gesture_capture.is_none());
        s.process_input_event::<Fake>(InputEvent::GestureSwipeEnd { event: End(false) });
        assert_eq!(active(s), 0);
    }

    fn scroll(state: &mut AbyssState, h: f64, v: f64) {
        state.process_input_event::<Fake>(InputEvent::PointerAxis { event: Scroll(h, v) });
    }

    fn hold(state: &AbyssState, mods: ModifiersState) {
        state
            .seat
            .get_keyboard()
            .expect("keyboard")
            .set_modifier_state(mods);
    }

    /// Ownership of a finger scroll is settled on its first event: with no
    /// window under the pointer even Super + two fingers is the app's scroll,
    /// and Super pressed mid-scroll does not turn the rest into a drag.
    #[test]
    fn a_finger_scroll_is_owned_from_its_first_event_to_its_stop() {
        let mut h = harness();
        let s = &mut h.state;
        let sup = ModifiersState {
            logo: true,
            ..Default::default()
        };
        hold(s, sup);
        scroll(s, 4.0, 1.0);
        assert!(s.gesture_drag.is_none(), "nothing under the pointer to drag");
        assert!(s.finger_scroll_forwarded);
        scroll(s, 0.0, 0.0);
        assert!(!s.finger_scroll_forwarded, "the stop ends the sequence");

        hold(s, ModifiersState::default());
        scroll(s, 0.0, 3.0);
        assert!(s.finger_scroll_forwarded);
        hold(s, sup);
        scroll(s, 0.0, 3.0);
        assert!(s.gesture_drag.is_none() && s.finger_scroll_forwarded);
        scroll(s, 0.0, 0.0);
        assert!(!s.finger_scroll_forwarded);
    }

    #[test]
    fn finger_scroll_motion_follows_the_fingers_under_natural_scrolling() {
        assert_eq!(
            finger_scroll_motion(3.0, -2.0, false, false),
            Point::from((3.0, -2.0))
        );
        assert_eq!(
            finger_scroll_motion(3.0, -2.0, true, true),
            Point::from((-3.0, 2.0))
        );
        assert_eq!(
            finger_scroll_motion(3.0, -2.0, false, true),
            Point::from((3.0, 2.0))
        );
    }

    #[test]
    fn no_swipe_acts_under_the_lock() {
        let mut h = harness();
        let s = &mut h.state;
        s.lock.locked = true;
        swipe(s, 3, -SWIPE_THRESHOLD * 2.0, false);
        assert_eq!(active(s), 0);
        assert!(s.gesture_capture.is_none());

        // The lock coming up mid-swipe cancels the action too.
        s.lock.locked = false;
        s.process_input_event::<Fake>(InputEvent::GestureSwipeBegin { event: Begin(3) });
        s.process_input_event::<Fake>(InputEvent::GestureSwipeUpdate {
            event: Update(-SWIPE_THRESHOLD * 2.0, 0.0),
        });
        s.lock.locked = true;
        s.process_input_event::<Fake>(InputEvent::GestureSwipeEnd { event: End(false) });
        assert_eq!(active(s), 0);
    }

    /// A trusted prompt holds the seat (COMP-10 §4) until it is answered,
    /// lets go of it under the lock, and Escape answers with its safe button.
    #[test]
    fn a_trusted_prompt_holds_the_seat_except_under_the_lock() {
        use crate::trusted_ui::{self, Button, Modal, Role};
        let mut h = harness();
        let s = &mut h.state;
        let m = Modal::new(
            9,
            "Command approval",
            None,
            "body",
            "Command:",
            "echo hi",
            vec![
                Button {
                    label: "Not now",
                    role: Role::Safe,
                },
                Button {
                    label: "Allow",
                    role: Role::Grant,
                },
            ],
        )
        .unwrap();
        assert!(trusted_ui::open(s, m.clone()));
        assert!(!trusted_ui::open(s, m), "one prompt at a time");
        assert!(trusted_ui::holds_seat(s));
        // No bound swipe runs behind it.
        swipe(s, 3, -SWIPE_THRESHOLD * 2.0, false);
        assert_eq!(active(s), 0);

        s.lock.locked = true;
        assert!(
            !trusted_ui::holds_seat(s),
            "the lock is never covered by a prompt"
        );
        s.lock.locked = false;
        assert!(trusted_ui::holds_seat(s), "and it is still pending after unlock");

        // Tab to Allow, then Enter: nothing. Escape: the safe answer.
        trusted_ui::key(s, Keysym::Tab);
        trusted_ui::key(s, Keysym::Return);
        assert!(s.trusted_ui.is_open(), "Enter never approves");
        trusted_ui::key(s, Keysym::Escape);
        assert!(!s.trusted_ui.is_open());
        assert!(!trusted_ui::holds_seat(s));
    }

    /// A pinch or hold dropped at begin has its end dropped too, even if the
    /// selection that dropped it is gone by then: no end without a begin.
    #[test]
    fn a_pinch_or_hold_dropped_at_begin_drops_its_end() {
        let mut h = harness();
        let s = &mut h.state;
        for hold in [false, true] {
            s.region_select.start((0, 0).into());
            if hold {
                s.process_input_event::<Fake>(InputEvent::GestureHoldBegin { event: Begin(2) });
            } else {
                s.process_input_event::<Fake>(InputEvent::GesturePinchBegin { event: Begin(2) });
            }
            assert!(s.gesture_dropped);
            s.region_select.cancel();
            assert!(s.gesture_end_dropped(), "the matching end is dropped");
            assert!(!s.gesture_dropped, "and the claim is spent");
            // The next one, begun with nothing in the way, is forwarded whole.
            s.process_input_event::<Fake>(InputEvent::GesturePinchBegin { event: Begin(2) });
            assert!(!s.gesture_dropped);
            s.process_input_event::<Fake>(InputEvent::GesturePinchEnd { event: End(false) });
        }
    }

    /// A finger down before the lock must not keep driving the app behind
    /// it: locking cancels the touch sequence, which releases smithay's grab
    /// holding the point to its down-time surface.
    #[test]
    fn locking_cancels_a_touch_already_down() {
        let mut h = harness();
        let s = &mut h.state;
        let at = s.pointer_location;
        s.inject_touch_down(0, at, 0);
        let touch = s.seat.get_touch().expect("touch capability");
        assert!(touch.is_grabbed(), "a point down holds the touch grab");
        s.engage_lock();
        assert!(!touch.is_grabbed(), "the lock cancelled the sequence");
        assert!(s.touch_points.is_empty());
        // Motion after the lock reaches nothing: no grab, and focus is `None`.
        s.inject_touch_motion(0, at, 1);
        assert!(!touch.is_grabbed());
    }
}

#[cfg(test)]
mod bind_sym_tests {
    use super::*;

    fn mods(caps_lock: bool, shift: bool) -> ModifiersState {
        ModifiersState {
            caps_lock,
            shift,
            ..Default::default()
        }
    }

    #[test]
    fn caps_lock_folds_letters_to_shift_case() {
        assert_eq!(bind_sym(Keysym::R, &mods(true, false)), Keysym::r);
        assert_eq!(bind_sym(Keysym::r, &mods(true, true)), Keysym::R);
        assert_eq!(bind_sym(Keysym::r, &mods(false, false)), Keysym::r);
        assert_eq!(bind_sym(Keysym::Return, &mods(true, false)), Keysym::Return);
    }
}
