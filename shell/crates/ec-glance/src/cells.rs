// SPDX-License-Identifier: AGPL-3.0-only
//! How the greeting, the account list, the password field and the power pills
//! are sized inside their tile: the rest of the tile kinds' half of the shared
//! rules that [`crate::tile`] starts with the clock and the Glances.
//!
//! The same contract as `tile`: pure, no iced, no I/O. Every plan takes the
//! tile's *inner* box ([`crate::tile::inner`]) in logical px of the real
//! screen and returns plain data. The greeter turns it into widgets; the
//! layout builder's preview draws it scaled by its own factor. Every number a
//! tile of these kinds is drawn with lives here (or in `tile`), so a change to
//! the screen is a change to the preview.
//!
//! Plans never exceed the box they are given (a size is a hint; a tile never
//! gets a size it cannot hold), for any input including zero and NaN.

use crate::tile::{fit_in, line, Inner, LINE};
use ec_layout::AccountVariant;

// ---- shapes ----------------------------------------------------------------

/// The card's corner radius (STYLE.md: 22px for login and lock cards). Glass
/// panes are clamped to half their short side, so a small card stays round.
pub const CARD_RADIUS: f32 = 22.0;
/// A cell inside a card: a user row, the password field.
pub const CELL_RADIUS: f32 = 14.0;
/// Asks for a pill: clamped to half the cell's short side.
pub const PILL_RADIUS: f32 = 999.0;
/// The radius a shape of `short` px on its short side is drawn with: its ask,
/// clamped to half of it.
pub fn radius(ask: f32, short: f32) -> f32 {
    ask.min(short / 2.0).max(0.0)
}

/// The drop under a login or lock card painted without compositor glass
/// (STYLE.md: 0 16px 36px on both screens). Its colour is the screen's own
/// `cell_shadow`.
pub const CARD_SHADOW_Y: f32 = 16.0;
pub const CARD_SHADOW_BLUR: f32 = 36.0;

/// The motion the lock and the greeter share: a tile springs up and fades in
/// when the screen appears, a damped spring with about a tenth overshoot.
pub mod motion {
    /// Spring stiffness (1/s^2) and damping (1/s).
    pub const STIFFNESS: f32 = 300.0;
    pub const DAMPING: f32 = 20.0;
    /// The delay between tiles on appearance, ms, in layout order.
    pub const STAGGER_MS: u64 = 70;
    /// How far a tile rises as it appears, px.
    pub const RISE: f32 = 28.0;
}

/// The frosted look of a pane: ink laid over what is behind it, as `(fill,
/// rim)` alphas of the text colour. A card first, then a cell inside it. How far
/// a card's backing is darkened before the frost shows through is [`CARD_BACK`].
pub const CARD: (f32, f32) = (0.035, 0.18);
pub const CARD_BACK: f32 = 0.30;
pub const CELL: (f32, f32) = (0.045, 0.10);

/// A control that cannot be used yet: its ground and its ink, as a share.
pub const DISABLED: f32 = 0.5;

// ---- greeting ----------------------------------------------------------------

/// The greeting line: the smaller of a height share and a width share, clamped.
pub const GREETING_H: f32 = 0.62;
pub const GREETING_W: f32 = 0.07;
pub const GREETING_MIN: f32 = 20.0;
pub const GREETING_MAX: f32 = 44.0;

// ---- inside a card -------------------------------------------------------------

pub const FIELD_MIN: f32 = 36.0;
pub const FIELD_MAX: f32 = 56.0;
/// The line under the field: what is happening.
pub const NOTE_H: f32 = 18.0;
pub const NOTE_GAP: f32 = 10.0;
/// The Users header row.
pub const HEAD_H: f32 = 16.0;
pub const ROW_MIN: f32 = 36.0;
pub const ROW_MAX: f32 = 64.0;
pub const ROW_GAP: f32 = 8.0;
pub const ROW_PAD_X: f32 = 14.0;
/// The gap under the Users header, and between a disc and its name or the
/// field and its pill.
pub const LINE_GAP: f32 = 11.0;
/// An account's disc: a share of its row, clamped; its letter a share of it.
pub const AVATAR_FRAC: f32 = 0.7;
pub const AVATAR_MIN: f32 = 22.0;
pub const AVATAR_MAX: f32 = 44.0;
pub const INITIAL_FRAC: f32 = 0.45;
/// The typed length: dots, then a caret.
pub const DOT: f32 = 8.0;
pub const DOT_GAP: f32 = 7.0;
pub const DOTS_MAX: usize = 24;
pub const CARET_W: f32 = 2.0;
pub const CARET_H: f32 = 20.0;
/// The Unlock pill beside the field: a share of the tile, clamped.
pub const SUBMIT_W_FRAC: f32 = 0.3;
pub const SUBMIT_MIN: f32 = 72.0;
pub const SUBMIT_MAX: f32 = 140.0;
/// The inner width at which the three power pills carry their full labels.
pub const POWER_FULL_W: f32 = 300.0;

// ---- words ---------------------------------------------------------------------

pub const ACCOUNTS_HEAD: &str = "ACCOUNTS";
/// The session picker's heading, when it has room for one.
pub const SESSION_HEAD: &str = "SESSION";
/// The session picker's trigger when the default session is not in the list
/// (nothing installed names the built-in command): what the next sign-in starts.
pub const SESSION_DEFAULT: &str = "Default session";
pub const NO_ACCOUNTS: &str = "No accounts";
pub const PLACEHOLDER: &str = "Password";
/// The greeter's button beside the field.
pub const SIGN_IN: &str = "Sign in";
/// The note under the field before an account is chosen: how the screen starts.
pub const NOTE_IDLE: &str = "Choose an account to sign in";
/// The account the Dropdown and Account looks show before one is chosen.
pub const CHOOSE_ACCOUNT: &str = "Choose account";
/// The one button of the Power menu look, and the menu's way out.
pub const POWER_MENU: &str = "Power";
pub const MENU_CANCEL: &str = "Cancel";
/// The power pills, `(full label, short label)`, in order: suspend, restart,
/// power off. The short ones are for a tile too narrow for three full ones.
pub const POWER: [(&str, &str); 3] = [("Suspend", "Sleep"), ("Restart", "Restart"), ("Power off", "Off")];

/// What the list says when accounts did not fit.
pub fn more_label(more: usize) -> String {
    format!("+{more} more")
}

// ---- greeting plan ---------------------------------------------------------------

/// The greeting's size, px: one line, centred vertically, never wrapped.
pub fn greeting(inner: Inner) -> f32 {
    fit_in(
        (inner.h * GREETING_H).min(inner.w * GREETING_W),
        GREETING_MIN,
        GREETING_MAX,
    )
}

// ---- users plan -------------------------------------------------------------------

/// What the account list draws: the header, then `shown` rows of `row_h`, then
/// a "+N more" line when `more > 0`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UsersPlan {
    pub shown: usize,
    pub more: usize,
    pub row_h: f32,
    /// The disc's diameter; its letter is `avatar * INITIAL_FRAC`.
    pub avatar: f32,
}

impl UsersPlan {
    /// The height the list takes, header included; never above the inner height
    /// when the tile can hold the header.
    pub fn used_h(&self) -> f32 {
        let rows = (self.shown + usize::from(self.more > 0)) as f32;
        HEAD_H + LINE_GAP + rows * self.row_h + (rows - 1.0).max(0.0) * ROW_GAP
    }
}

/// The account list for `n` accounts: as many comfortable rows as fit, the last
/// slot given to "+N more" when some do not.
pub fn users(inner: Inner, n: usize) -> UsersPlan {
    let avail = (inner.h - HEAD_H - LINE_GAP).max(0.0);
    let fit_rows = (((avail + ROW_GAP) / (ROW_MIN + ROW_GAP)).floor().max(1.0)) as usize;
    let shown = if n > fit_rows {
        fit_rows.saturating_sub(1).max(1)
    } else {
        n
    };
    let more = n.saturating_sub(shown);
    let total = (shown + usize::from(more > 0)).max(1) as f32;
    let row_h = ((avail - ROW_GAP * (total - 1.0)) / total).clamp(0.0, ROW_MAX);
    let avatar = fit_in(row_h * AVATAR_FRAC, AVATAR_MIN, AVATAR_MAX).min(row_h);
    UsersPlan {
        shown,
        more,
        row_h,
        avatar,
    }
}

// ---- password plan ------------------------------------------------------------------

/// The field row: the field (filling) and the Unlock pill, both `field_h` tall,
/// with the note beneath.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PasswordPlan {
    pub field_h: f32,
    pub submit_w: f32,
}

pub fn password(inner: Inner) -> PasswordPlan {
    PasswordPlan {
        field_h: fit_in(inner.h - NOTE_H - NOTE_GAP, FIELD_MIN, FIELD_MAX),
        submit_w: fit_in(inner.w * SUBMIT_W_FRAC, SUBMIT_MIN, SUBMIT_MAX),
    }
}

// ---- power plan --------------------------------------------------------------------

/// Three equal pills in a row, centred vertically.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PowerPlan {
    pub pill_h: f32,
    /// Full labels, else the short ones.
    pub full: bool,
}

pub fn power(inner: Inner) -> PowerPlan {
    PowerPlan {
        pill_h: fit_in(inner.h, 0.0, FIELD_MAX),
        full: inner.w >= POWER_FULL_W,
    }
}

// ---- the other looks -------------------------------------------------------------
//
// One plan per look (ADR 0126, amendment 2026-12-04). The plans above are each
// kind's default look; these are the rest. A caller asks the plan that matches
// the tile's `ec_layout::Variant`: `users_dropdown` for `UsersVariant::Dropdown`,
// `account(AccountVariant::Inline, ..)` for `Inline`, and so on. Every plan is
// pure, takes the tile's inner box and never returns a size that exceeds it.

/// Users as a dropdown: one closed trigger showing the chosen account, the list
/// opening over it. `head` is the "ACCOUNTS" line, shown when the tile has room.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DropdownPlan {
    pub head: bool,
    /// The trigger's height; its width fills the tile.
    pub trigger_h: f32,
    /// The chosen account's disc, or `0` where the trigger shows no avatar.
    pub avatar: f32,
    /// The disclosure mark's size.
    pub chevron: f32,
}

/// The trigger is the field's height range: a short row, never a field.
pub const DROPDOWN_MIN: f32 = 36.0;
pub const DROPDOWN_MAX: f32 = 56.0;
pub const DROPDOWN_AVATAR_FRAC: f32 = 0.6;
pub const DROPDOWN_CHEVRON_FRAC: f32 = 0.3;
pub const CHEVRON_MIN: f32 = 8.0;
pub const CHEVRON_MAX: f32 = 14.0;

fn dropdown(inner: Inner, avatar: bool) -> DropdownPlan {
    let head = inner.h >= HEAD_H + LINE_GAP + DROPDOWN_MIN;
    let avail = if head {
        inner.h - HEAD_H - LINE_GAP
    } else {
        inner.h
    };
    let trigger_h = fit_in(avail, DROPDOWN_MIN, DROPDOWN_MAX);
    let avatar = if avatar {
        fit_in(trigger_h * DROPDOWN_AVATAR_FRAC, AVATAR_MIN, AVATAR_MAX).min(trigger_h)
    } else {
        0.0
    };
    let chevron = fit_in(trigger_h * DROPDOWN_CHEVRON_FRAC, CHEVRON_MIN, CHEVRON_MAX).min(trigger_h);
    DropdownPlan {
        head,
        trigger_h,
        avatar,
        chevron,
    }
}

/// Users as a dropdown (`UsersVariant::Dropdown`).
pub fn users_dropdown(inner: Inner) -> DropdownPlan {
    dropdown(inner, true)
}

/// The session picker as a dropdown (`SessionVariant::Dropdown`): no avatar.
pub fn session_dropdown(inner: Inner) -> DropdownPlan {
    dropdown(inner, false)
}

/// The session list when the picker is open (`SessionVariant::Dropdown`): one
/// row per session, in the tile's own box. The heading is kept only when two
/// rows still fit under it; a shorter tile drops it, so every row it can hold
/// is a session. A row never gets shorter than [`SESSION_ROW_MIN`] while a
/// session is left out: those become "+N more" instead.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SessionListPlan {
    pub head: bool,
    pub shown: usize,
    pub more: usize,
    pub row_h: f32,
}

/// The shortest a session row is drawn: the body line and its padding.
pub const SESSION_ROW_MIN: f32 = 28.0;

/// The session list for `n` sessions in `inner`. Never taller than the box.
pub fn session_list(inner: Inner, n: usize) -> SessionListPlan {
    let h = inner.h.max(0.0);
    let head = h >= HEAD_H + LINE_GAP + 2.0 * SESSION_ROW_MIN + ROW_GAP;
    let avail = if head { h - HEAD_H - LINE_GAP } else { h };
    let fit = ((avail + ROW_GAP) / (SESSION_ROW_MIN + ROW_GAP)).floor().max(1.0) as usize;
    let shown = if n > fit { fit.saturating_sub(1).max(1) } else { n };
    let more = n.saturating_sub(shown);
    let total = (shown + usize::from(more > 0)).max(1) as f32;
    let row_h = ((avail - ROW_GAP * (total - 1.0)) / total).clamp(0.0, ROW_MAX);
    SessionListPlan {
        head,
        shown,
        more,
        row_h,
    }
}

/// Users as a row of avatar discs, no names (`UsersVariant::Avatars`). `shown`
/// discs, then "+N" when `more > 0` in the last slot.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AvatarsPlan {
    pub disc: f32,
    pub gap: f32,
    pub shown: usize,
    pub more: usize,
}

pub const AVATARS_FRAC: f32 = 0.9;
pub const AVATAR_GAP: f32 = 10.0;

/// The avatar row for `n` accounts: as many discs as the width holds, the last
/// slot given to "+N" when some do not fit.
pub fn users_avatars(inner: Inner, n: usize) -> AvatarsPlan {
    let (w, h) = (inner.w.max(0.0), inner.h.max(0.0));
    let disc = fit_in(h * AVATARS_FRAC, AVATAR_MIN, AVATAR_MAX).min(h).min(w);
    // `as usize` takes a NaN or a negative to 0, which is the right answer for a
    // box with no width.
    let cols = ((w + AVATAR_GAP) / (disc + AVATAR_GAP)).floor() as usize;
    let (shown, more) = if n <= cols {
        (n, 0)
    } else {
        let s = cols.saturating_sub(1);
        (s, n - s)
    };
    AvatarsPlan {
        disc,
        gap: AVATAR_GAP,
        shown,
        more,
    }
}

/// The selected account (`Kind::Account`): its avatar, and its name beside or
/// under it. `name_px` is `None` for the avatar alone.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AccountPlan {
    pub disc: f32,
    pub initial_px: f32,
    pub name_px: Option<f32>,
    /// The name sits under the avatar (`Stacked`) rather than beside it.
    pub below: bool,
}

pub const ACCOUNT_NAME_FRAC: f32 = 0.22;
pub const ACCOUNT_NAME_MIN: f32 = 14.0;
pub const ACCOUNT_NAME_MAX: f32 = 28.0;
pub const ACCOUNT_INLINE_NAME_FRAC: f32 = 0.5;
pub const ACCOUNT_GAP: f32 = 6.0;
/// The shortest box a stacked account keeps its name in: a minimum disc, the gap
/// and one line of the smallest name. Shorter, it shows the avatar alone.
pub const ACCOUNT_STACK_MIN_H: f32 = AVATAR_MIN + ACCOUNT_GAP + LINE * ACCOUNT_NAME_MIN;

/// The account's parts for `name` in look `v`, fitted by width as well as by
/// height: the name is never wider than the room beside (or under) the disc.
/// A name that would need less than the smallest size is hidden, not shrunk
/// under the floor, as every other text here is. Use this where the name is
/// known; [`account`] alone sizes the name by height only.
pub fn account_named(v: AccountVariant, inner: Inner, name: &str) -> AccountPlan {
    let mut plan = account(v, inner);
    let Some(px) = plan.name_px else {
        return plan;
    };
    let chars = name.chars().count().max(1) as f32;
    let avail = if plan.below {
        inner.w.max(0.0)
    } else {
        (inner.w.max(0.0) - plan.disc - ACCOUNT_GAP).max(0.0)
    };
    let by_w = avail / (chars * crate::tile::TEXT_EM);
    let fitted = px.min(by_w);
    if fitted < ACCOUNT_NAME_MIN {
        plan.name_px = None;
        plan.below = false;
    } else {
        plan.name_px = Some(fitted);
    }
    plan
}

/// The account's parts for look `v` in `inner`.
pub fn account(v: AccountVariant, inner: Inner) -> AccountPlan {
    let (w, h) = (inner.w.max(0.0), inner.h.max(0.0));
    let (disc, name_px, below) = match v {
        AccountVariant::Stacked if h >= ACCOUNT_STACK_MIN_H => {
            let name = fit_in(h * ACCOUNT_NAME_FRAC, ACCOUNT_NAME_MIN, ACCOUNT_NAME_MAX);
            let disc = fit_in(h - line(name) - ACCOUNT_GAP, AVATAR_MIN, AVATAR_MAX).min(w);
            (disc, Some(name), true)
        }
        AccountVariant::Stacked | AccountVariant::AvatarOnly => {
            (fit_in(w.min(h), AVATAR_MIN, AVATAR_MAX), None, false)
        }
        AccountVariant::Inline => {
            let disc = fit_in(h, AVATAR_MIN, AVATAR_MAX).min(w);
            let name = fit_in(
                disc * ACCOUNT_INLINE_NAME_FRAC,
                ACCOUNT_NAME_MIN,
                ACCOUNT_NAME_MAX,
            );
            (disc, Some(name), false)
        }
    };
    AccountPlan {
        disc,
        initial_px: disc * INITIAL_FRAC,
        name_px,
        below,
    }
}

/// The minimal password bar (`PasswordVariant::Bar`): the field alone, its
/// caret, no pill and no note. Enter submits. The lock uses it in its own frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BarPlan {
    pub bar_h: f32,
    pub caret_h: f32,
}

pub const BAR_CARET_FRAC: f32 = 0.5;

pub fn password_bar(inner: Inner) -> BarPlan {
    let bar_h = fit_in(inner.h, FIELD_MIN, FIELD_MAX);
    BarPlan {
        bar_h,
        caret_h: (bar_h * BAR_CARET_FRAC).min(CARET_H),
    }
}

/// The power actions as three icon buttons in a row (`PowerVariant::Icons`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct IconsPlan {
    /// The button's side; the three sit centred with `gap` between.
    pub icon: f32,
    pub gap: f32,
}

pub const ICON_MIN: f32 = 22.0;
pub const ICON_MAX: f32 = 44.0;
pub const ICON_GAP: f32 = 10.0;

pub fn power_icons(inner: Inner) -> IconsPlan {
    let (w, h) = (inner.w.max(0.0), inner.h.max(0.0));
    let by_w = (w - 2.0 * ICON_GAP) / 3.0;
    IconsPlan {
        icon: fit_in(h.min(by_w), ICON_MIN, ICON_MAX),
        gap: ICON_GAP,
    }
}

/// The power actions behind one button that opens a menu (`PowerVariant::Menu`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MenuPlan {
    pub button_h: f32,
    /// The button can say "Power off" in full, not "Off".
    pub full: bool,
}

pub fn power_menu(inner: Inner) -> MenuPlan {
    MenuPlan {
        button_h: fit_in(inner.h, DROPDOWN_MIN, DROPDOWN_MAX),
        full: inner.w >= POWER_FULL_W,
    }
}

#[cfg(test)]
mod looks_tests {
    use super::*;
    use crate::tile::{clock_line, clock_time_only};
    use ec_layout::{AccountVariant, Variant};

    fn boxes() -> Vec<Inner> {
        let mut v = Vec::new();
        for w in [0.0, 10.0, 60.0, 120.0, 200.0, 301.0, 640.0, 1900.0] {
            for h in [0.0, 10.0, 22.0, 40.0, 50.0, 90.0, 170.0, 400.0] {
                v.push(Inner { w, h });
            }
        }
        v.push(Inner {
            w: f32::NAN,
            h: f32::NAN,
        });
        v
    }

    #[test]
    fn no_look_plan_exceeds_its_box() {
        let eps = 0.01;
        // NaN has no box to exceed: it must only not panic (`nan_never_panics`).
        for b in boxes().into_iter().filter(|b| b.w.is_finite() && b.h.is_finite()) {
            let d = users_dropdown(b);
            let used = d.trigger_h + if d.head { HEAD_H + LINE_GAP } else { 0.0 };
            assert!(used <= b.h + eps, "{b:?}");
            assert!(d.avatar <= d.trigger_h + eps && d.chevron <= d.trigger_h + eps);
            let s = session_dropdown(b);
            assert!(s.trigger_h <= b.h + eps && s.avatar == 0.0);
            for n in [0usize, 1, 3, 9] {
                let a = users_avatars(b, n);
                assert!(a.disc <= b.h + eps && a.disc <= b.w + eps, "{b:?} {n}");
                assert_eq!(a.shown + a.more, n);
            }
            for v in [
                AccountVariant::Stacked,
                AccountVariant::Inline,
                AccountVariant::AvatarOnly,
            ] {
                let p = account(v, b);
                assert!(p.disc <= b.w + eps && p.disc <= b.h + eps, "{b:?} {v:?}");
                if p.below {
                    let name = p.name_px.unwrap();
                    assert!(p.disc + ACCOUNT_GAP + LINE * name <= b.h + eps, "{b:?}");
                }
            }
            let bar = password_bar(b);
            assert!(bar.bar_h <= b.h + eps && bar.caret_h <= bar.bar_h + eps);
            let i = power_icons(b);
            assert!(i.icon <= b.h + eps && 3.0 * i.icon + 2.0 * i.gap <= b.w + eps || i.icon == 0.0);
            assert!(power_menu(b).button_h <= b.h + eps);
            let c = clock_line(b, true, true);
            assert!(LINE * c.text <= b.h + eps || c.text == 0.0);
            if let Some(d) = c.date {
                assert!(LINE * d <= b.h + eps);
            }
        }
    }

    #[test]
    fn a_dropdown_is_short_and_the_list_is_not() {
        let inner = Inner { w: 300.0, h: 120.0 };
        let d = users_dropdown(inner);
        assert!(d.head && (DROPDOWN_MIN..=DROPDOWN_MAX).contains(&d.trigger_h));
        let list = users(inner, 4);
        let d_used = d.trigger_h + HEAD_H + LINE_GAP;
        assert!(
            d_used < list.used_h(),
            "the closed dropdown takes less height than the list"
        );
        // No room for the head: the trigger takes the whole box.
        let tight = users_dropdown(Inner { w: 300.0, h: 40.0 });
        assert!(!tight.head);
    }

    #[test]
    fn avatars_fit_the_width_and_keep_a_slot_for_more() {
        let a = users_avatars(Inner { w: 200.0, h: 60.0 }, 2);
        assert_eq!((a.shown, a.more), (2, 0));
        let a = users_avatars(Inner { w: 200.0, h: 60.0 }, 20);
        assert!(a.more > 0 && a.shown < 20);
        assert_eq!(a.shown + a.more, 20);
        // The discs and the "+N" slot together fit the width.
        let slots = (a.shown + 1) as f32;
        assert!(slots * a.disc + (slots - 1.0) * a.gap <= 200.0 + 0.01);
        let none = users_avatars(Inner { w: 0.0, h: 60.0 }, 3);
        assert_eq!((none.shown, none.more), (0, 3));
    }

    #[test]
    fn a_stacked_account_keeps_its_name_above_the_minimum_height() {
        let tall = account(AccountVariant::Stacked, Inner { w: 200.0, h: 150.0 });
        assert!(tall.below && tall.name_px.is_some());
        let short = account(AccountVariant::Stacked, Inner { w: 200.0, h: 30.0 });
        assert!(!short.below && short.name_px.is_none(), "shows the avatar alone");
        let inline = account(AccountVariant::Inline, Inner { w: 300.0, h: 60.0 });
        assert!(!inline.below && inline.name_px.is_some());
        let only = account(AccountVariant::AvatarOnly, Inner { w: 300.0, h: 60.0 });
        assert!(only.name_px.is_none());
        assert_eq!(only.disc, inline.disc, "the same disc beside a name");
    }

    #[test]
    fn the_bar_is_the_field_height_and_the_menu_is_one_button() {
        let bar = password_bar(Inner { w: 300.0, h: 60.0 });
        // A 60 px box is taller than a field can be: the bar takes the field's maximum.
        assert_eq!(bar.bar_h, 60.0_f32.clamp(FIELD_MIN, FIELD_MAX));
        assert!(bar.caret_h > 0.0);
        let m = power_menu(Inner { w: 100.0, h: 50.0 });
        assert!(
            !m.full
                && power_menu(Inner {
                    w: POWER_FULL_W,
                    h: 50.0
                })
                .full
        );
    }

    #[test]
    fn icons_are_three_in_a_row_and_never_wider_than_the_box() {
        let i = power_icons(Inner { w: 400.0, h: 200.0 });
        assert_eq!(i.icon, ICON_MAX, "capped, not stretched");
        let i = power_icons(Inner { w: 120.0, h: 200.0 });
        assert!(3.0 * i.icon + 2.0 * i.gap <= 120.0 + 0.01);
    }

    #[test]
    fn every_look_has_a_plan_and_its_default_is_today_s() {
        // The default look's plan is the plan that already drew the tile.
        let inner = Inner { w: 300.0, h: 200.0 };
        assert_eq!(users(inner, 3).shown, 3);
        assert_eq!(clock_time_only(inner, true).date, None);
        for k in ec_layout::ALL {
            for v in k.variants() {
                assert_eq!(v.kind(), k);
                assert_eq!(Variant::from_name(k, v.name()), Some(*v));
            }
        }
    }

    #[test]
    fn clock_line_puts_the_date_beside_only_with_room() {
        let wide = clock_line(Inner { w: 600.0, h: 80.0 }, false, true);
        assert!(wide.date.is_some(), "date beside the time");
        let narrow = clock_line(Inner { w: 120.0, h: 80.0 }, false, true);
        assert!(narrow.date.is_none());
        assert!(clock_line(Inner { w: 600.0, h: 80.0 }, false, false)
            .date
            .is_none());
    }
}

// ---- the lock screen ------------------------------------------------------------
//
// The lock draws the same layout engine's tiles but not the greeter's panes:
// the clock is bare type, the greeting is a pill holding the account, the
// password is a field with its note and key hints. Same contract: the lock
// view and the layout builder's lock preview both ask these.

/// The lock's own sizes inside a pane.
pub mod lock {
    pub const FIELD_MIN: f32 = 44.0;
    /// Below this the Unlock pill trims its padding to stay inside the field.
    pub const FIELD_ROOMY: f32 = 52.0;
    pub const UNLOCK_PAD_TIGHT: f32 = 2.0;
    pub const FIELD_MAX: f32 = 56.0;
    /// The line under the field: what is happening.
    pub const NOTE_H: f32 = 18.0;
    pub const NOTE_GAP: f32 = 6.0;
    /// The hint line under the note, when the pane has the room.
    pub const HINT_H: f32 = 22.0;
    /// The account disc in the greeting pill: a share of the pill, clamped.
    pub const AVATAR_FRAC: f32 = 0.9;
    pub const AVATAR_MIN: f32 = 22.0;
    pub const AVATAR_MAX: f32 = 44.0;
    /// The initial's size as a share of its disc.
    pub const INITIAL_FRAC: f32 = 0.5;
    /// The greeting drops its state word below this inner width.
    pub const GREETING_WORD_W: f32 = 220.0;
    /// A pill's horizontal padding as a share of its radius.
    pub const PILL_PAD_X: f32 = 0.7;
    /// The gap a tile leaves on each side (`Rect::to_px`).
    pub const TILE_GAP: u32 = 8;
    /// A pane's corner radius and a pill's ask.
    pub const PANE_RADIUS: f32 = 22.0;
    pub const PILL_RADIUS: f32 = 999.0;
    /// The words, at rest (the lock is up, nothing typed).
    /// The lock's button beside the field.
    pub const UNLOCK: &str = "Unlock";
    pub const MARKER: &str = "\u{203a}";
    pub const NOTE_READY: &str = "Enter your password to unlock";
    pub const WORD_LOCKED: &str = "locked";
    pub const WORD_UNLOCKED: &str = "unlocked";
    pub const HINTS: [(&str, &str); 2] = [("enter", "unlock"), ("esc", "clear")];
    /// The headings the lock gives its Glances (set small-caps by the view).
    pub const HEAD_BATTERY: &str = "battery";
    pub const HEAD_LINK: &str = "link";
    /// The account the builder's preview shows (display only).
    pub const SAMPLE_USER: &str = "robin";
}

/// A lock tile's padding and inner box. A pill's content keeps clear of its
/// curve: the horizontal pad is most of the radius, never less than the pane's
/// own, never more than a quarter of the width.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LockFrame {
    pub pad: f32,
    pub pad_x: f32,
    pub inner: Inner,
}

pub fn lock_frame(w: f32, h: f32, pill: bool) -> LockFrame {
    let pad = crate::tile::pad_for(w, h);
    let pill_r = if pill { w.min(h) / 2.0 } else { 0.0 };
    let pad_x = pad.max(pill_r * lock::PILL_PAD_X).min(w / 4.0);
    LockFrame {
        pad,
        pad_x,
        inner: Inner {
            w: (w - 2.0 * pad_x).max(0.0),
            h: (h - 2.0 * pad).max(0.0),
        },
    }
}

/// The greeting pill's parts.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LockGreeting {
    pub disc: f32,
    pub initial_px: f32,
    pub name_px: f32,
    /// The state word at the right, only when the pill is wide enough.
    pub word: bool,
}

pub fn lock_greeting(inner: Inner) -> LockGreeting {
    let disc = fit_in(inner.h * lock::AVATAR_FRAC, lock::AVATAR_MIN, lock::AVATAR_MAX).min(inner.h.max(0.0));
    LockGreeting {
        disc,
        initial_px: disc * lock::INITIAL_FRAC,
        name_px: ec_style_tokens::size::PROMPT,
        word: inner.w >= lock::GREETING_WORD_W,
    }
}

/// The password pane: the field, its note and, where there is room, the hints.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LockPassword {
    pub field_h: f32,
    pub hints: bool,
    /// The Unlock pill trims its padding to stay inside a short field.
    pub tight: bool,
}

pub fn lock_password(inner: Inner) -> LockPassword {
    let note_room = lock::NOTE_H + lock::NOTE_GAP;
    let hint_room = lock::HINT_H + lock::NOTE_GAP;
    let hints = inner.h >= lock::FIELD_MIN + note_room + hint_room;
    let avail = inner.h - note_room - if hints { hint_room } else { 0.0 };
    let field_h = fit_in(avail, lock::FIELD_MIN, lock::FIELD_MAX);
    LockPassword {
        field_h,
        hints,
        tight: field_h < lock::FIELD_ROOMY,
    }
}

// Every clamp takes its bounds in order; a reversed pair would panic.
const _: () = {
    assert!(GREETING_MIN < GREETING_MAX);
    assert!(FIELD_MIN < FIELD_MAX);
    assert!(ROW_MIN < ROW_MAX);
    assert!(SUBMIT_MIN < SUBMIT_MAX);
    assert!(AVATAR_MIN < AVATAR_MAX);
    assert!(DROPDOWN_MIN < DROPDOWN_MAX);
    assert!(CHEVRON_MIN < CHEVRON_MAX);
    assert!(ICON_MIN < ICON_MAX);
    assert!(ACCOUNT_NAME_MIN < ACCOUNT_NAME_MAX);
    assert!(lock::FIELD_MIN < lock::FIELD_MAX);
    assert!(lock::AVATAR_MIN < lock::AVATAR_MAX);
};

#[cfg(test)]
mod tests {
    use super::*;

    fn boxes() -> Vec<Inner> {
        let mut v = Vec::new();
        for w in [0.0, 10.0, 80.0, 200.0, 301.0, 640.0, 1900.0] {
            for h in [0.0, 10.0, 40.0, 90.0, 170.0, 400.0, 1000.0] {
                v.push(Inner { w, h });
            }
        }
        v.push(Inner {
            w: f32::NAN,
            h: f32::NAN,
        });
        v
    }

    #[test]
    fn no_plan_exceeds_its_box() {
        for b in boxes() {
            if b.w.is_nan() {
                continue;
            }
            assert!(greeting(b) <= (b.h * GREETING_H).max(0.0) + 0.001);
            let p = password(b);
            assert!(p.field_h <= (b.h - NOTE_H - NOTE_GAP).max(0.0) + 0.001);
            assert!(p.submit_w <= b.w * SUBMIT_W_FRAC + 0.001);
            let w = power(b);
            assert!(w.pill_h <= b.h + 0.001);
            for n in [0, 1, 3, 9, 40] {
                let u = users(b, n);
                assert!(u.shown + u.more == n.max(u.shown));
                assert!(u.row_h <= ROW_MAX && u.avatar <= u.row_h + 0.001);
                if b.h >= HEAD_H + LINE_GAP + ROW_MIN && n > 0 {
                    assert!(u.used_h() <= b.h + 0.001, "{b:?} n={n} {u:?}");
                }
            }
        }
    }

    #[test]
    fn nan_never_panics() {
        let b = Inner {
            w: f32::NAN,
            h: f32::NAN,
        };
        let _ = (greeting(b), password(b), power(b), users(b, 3));
    }

    #[test]
    fn the_list_trades_a_row_for_the_more_line() {
        // Room for two rows, three accounts: one row and "+2 more".
        let h = HEAD_H + LINE_GAP + 2.0 * ROW_MIN + ROW_GAP;
        let u = users(Inner { w: 400.0, h }, 3);
        assert_eq!((u.shown, u.more), (1, 2));
        let u = users(Inner { w: 400.0, h: 1000.0 }, 3);
        assert_eq!((u.shown, u.more), (3, 0));
        assert_eq!(users(Inner { w: 400.0, h: 1000.0 }, 0).shown, 0);
    }

    #[test]
    fn short_power_labels_below_the_threshold() {
        assert!(
            !power(Inner {
                w: POWER_FULL_W - 1.0,
                h: 40.0
            })
            .full
        );
        assert!(
            power(Inner {
                w: POWER_FULL_W,
                h: 40.0
            })
            .full
        );
    }

    #[test]
    fn lock_plans_stay_inside_their_box() {
        for b in boxes() {
            if b.w.is_nan() {
                continue;
            }
            let g = lock_greeting(b);
            assert!(g.disc <= b.h.max(0.0) + 0.001);
            let p = lock_password(b);
            assert!(p.field_h <= lock::FIELD_MAX);
            let f = lock_frame(b.w, b.h, true);
            assert!(f.inner.w <= b.w + 0.001 && f.pad_x <= b.w / 4.0 + 0.001);
        }
        let _ = (
            lock_greeting(Inner {
                w: f32::NAN,
                h: f32::NAN,
            }),
            lock_password(Inner {
                w: f32::NAN,
                h: f32::NAN,
            }),
        );
    }

    #[test]
    fn the_lock_shows_hints_only_with_room_for_them() {
        let need = lock::FIELD_MIN + lock::NOTE_H + 2.0 * lock::NOTE_GAP + lock::HINT_H;
        assert!(lock_password(Inner { w: 400.0, h: need }).hints);
        assert!(
            !lock_password(Inner {
                w: 400.0,
                h: need - 1.0
            })
            .hints
        );
        assert!(
            !lock_greeting(Inner {
                w: lock::GREETING_WORD_W - 1.0,
                h: 40.0
            })
            .word
        );
    }

    #[test]
    fn the_radius_is_clamped_to_half_the_short_side() {
        assert_eq!(radius(PILL_RADIUS, 40.0), 20.0);
        assert_eq!(radius(CARD_RADIUS, 500.0), CARD_RADIUS);
    }
}

#[cfg(test)]
mod account_name_tests {
    use super::*;

    #[test]
    fn a_long_name_is_fitted_into_the_width_beside_the_disc() {
        let inner = Inner { w: 200.0, h: 120.0 };
        let short = account_named(AccountVariant::Inline, inner, "ada");
        let long = account_named(AccountVariant::Inline, inner, &"x".repeat(40));
        let (sn, ln) = (short.name_px.unwrap_or(0.0), long.name_px);
        assert!(
            ln.is_none() || ln.unwrap_or(0.0) < sn,
            "a long name is smaller or hidden"
        );
        if let Some(px) = ln {
            let room = inner.w - long.disc - ACCOUNT_GAP;
            assert!(40.0 * crate::tile::TEXT_EM * px <= room + 0.01, "fits the width");
        }
    }

    #[test]
    fn a_name_under_the_floor_is_hidden_not_shrunk() {
        let inner = Inner { w: 40.0, h: 120.0 };
        let p = account_named(AccountVariant::Stacked, inner, &"m".repeat(60));
        assert_eq!(p.name_px, None);
        assert!(!p.below);
    }

    #[test]
    fn a_short_name_keeps_the_height_fit() {
        let inner = Inner { w: 300.0, h: 160.0 };
        let base = account(AccountVariant::Stacked, inner);
        let p = account_named(AccountVariant::Stacked, inner, "ada");
        assert_eq!(p.name_px, base.name_px);
        assert!(p.below);
    }
}

#[cfg(test)]
mod session_list_tests {
    use super::*;

    #[test]
    fn two_sessions_fit_a_two_row_tile_without_a_heading() {
        // A two-row picker tile's inner box is about 70 px tall.
        let p = session_list(Inner { w: 300.0, h: 70.0 }, 2);
        assert!(!p.head);
        assert_eq!((p.shown, p.more), (2, 0));
        assert!(p.row_h >= SESSION_ROW_MIN, "a row is never under the floor");
    }

    #[test]
    fn a_tall_tile_keeps_the_heading() {
        let p = session_list(Inner { w: 300.0, h: 200.0 }, 3);
        assert!(p.head);
        assert_eq!((p.shown, p.more), (3, 0));
    }

    #[test]
    fn a_tile_with_room_for_one_row_says_how_many_more() {
        let p = session_list(Inner { w: 300.0, h: 40.0 }, 2);
        assert_eq!((p.shown, p.more), (1, 1));
    }

    #[test]
    fn no_list_exceeds_its_box() {
        let mut boxes = Vec::new();
        for w in [0.0, 80.0, 300.0] {
            for h in [0.0, 10.0, 40.0, 70.0, 110.0, 400.0, f32::NAN] {
                boxes.push(Inner { w, h });
            }
        }
        for inner in boxes {
            for n in [0usize, 1, 2, 5, 40] {
                let p = session_list(inner, n);
                let used = if p.head { HEAD_H + LINE_GAP } else { 0.0 };
                let rows = (p.shown + usize::from(p.more > 0)) as f32;
                let total = used + rows * p.row_h + (rows - 1.0).max(0.0) * ROW_GAP;
                // Under one row's height nothing fits: the tile clips, as the account list does.
                if inner.h >= SESSION_ROW_MIN {
                    assert!(total <= inner.h + 0.01, "{inner:?} {n}");
                }
                assert!(p.row_h.is_finite() && p.row_h >= 0.0);
                assert_eq!(p.shown + p.more, n);
            }
        }
    }
}
