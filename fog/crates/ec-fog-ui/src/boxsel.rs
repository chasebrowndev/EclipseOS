// SPDX-License-Identifier: AGPL-3.0-only

//! The arithmetic of a box (rubber-band) selection (FOG §UI, selection),
//! apart from the browser that holds the marks.
//!
//! A band starts on a snapshot of the marks (`base`). While it is drawn, a
//! row ends marked as [`marked`] says, from whether it was marked at the start
//! and whether the band covers it now. Each motion only changes the rows that
//! entered or left the band: [`minus`] yields those runs, so a motion costs
//! O(rows that changed), not O(folder).

use std::collections::BTreeSet;
use std::ops::Range;

use ec_fog_widgets::Covered;

/// What the band does to the marks it starts on: a plain drag replaces them,
/// Ctrl toggles the rows it covers, Shift adds them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Replace,
    Toggle,
    Extend,
}

impl Mode {
    /// The mode for the modifiers held when the band began.
    pub fn of(ctrl: bool, shift: bool) -> Self {
        if ctrl {
            Self::Toggle
        } else if shift {
            Self::Extend
        } else {
            Self::Replace
        }
    }
}

/// Whether a row ends marked: `base` is whether it was marked when the band
/// began, `inside` whether the band covers it now.
pub fn marked(mode: Mode, base: bool, inside: bool) -> bool {
    match mode {
        Mode::Replace => inside,
        Mode::Toggle => base ^ inside,
        Mode::Extend => base || inside,
    }
}

/// The indices of `a` that are not in `b`, as ascending runs. Both are run
/// lists in ascending order (a grid's band covers one run per row). A merge,
/// so the cost is the runs of both, not the rows they span.
pub fn minus_runs(a: &[Range<usize>], b: &[Range<usize>]) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let mut j = 0;
    for r in a.iter().filter(|r| !r.is_empty()) {
        let mut start = r.start;
        // Runs of `b` that end before this one starts cannot cut it again.
        while j < b.len() && b[j].end <= start {
            j += 1;
        }
        let mut k = j;
        while k < b.len() && b[k].start < r.end {
            if b[k].start > start {
                out.push(start..b[k].start);
            }
            start = start.max(b[k].end);
            k += 1;
        }
        if start < r.end {
            out.push(start..r.end);
        }
    }
    out
}

/// A band in progress, held by the browser.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Band {
    /// The marks as they were when the band began: what Esc restores, and
    /// what Toggle and Extend keep.
    pub base: BTreeSet<Vec<u8>>,
    pub mode: Mode,
    /// The visible rows the band covers now, as runs.
    pub covered: Covered,
}

#[cfg(test)]
#[allow(clippy::single_range_in_vec_init)]
mod tests {
    use super::*;

    #[test]
    fn modifiers_pick_the_mode() {
        assert_eq!(Mode::of(false, false), Mode::Replace);
        assert_eq!(Mode::of(true, false), Mode::Toggle);
        assert_eq!(Mode::of(false, true), Mode::Extend);
        // Ctrl wins, as it does for a row click.
        assert_eq!(Mode::of(true, true), Mode::Toggle);
    }

    #[test]
    fn a_row_ends_marked_by_the_mode_and_its_start() {
        // Replace: only the band's rows are marked, whatever they were.
        assert!(marked(Mode::Replace, true, true));
        assert!(!marked(Mode::Replace, true, false));
        // Toggle: covered rows flip.
        assert!(marked(Mode::Toggle, false, true));
        assert!(!marked(Mode::Toggle, true, true));
        assert!(marked(Mode::Toggle, true, false));
        assert!(!marked(Mode::Toggle, false, false));
        // Extend: covered rows are added, the rest keep their marks.
        assert!(marked(Mode::Extend, true, false));
        assert!(marked(Mode::Extend, false, true));
        assert!(!marked(Mode::Extend, false, false));
    }

    #[test]
    fn minus_is_the_rows_only_in_the_first_range() {
        let runs =
            |a: Range<usize>, b: Range<usize>| -> Vec<Range<usize>> { minus_runs(&[a], &[b]) };
        // Grows at the bottom.
        assert_eq!(runs(2..5, 2..8), Vec::<Range<usize>>::new());
        assert_eq!(runs(2..8, 2..5), vec![5..8]);
        // Shrinks at the top.
        assert_eq!(runs(2..8, 4..8), vec![2..4]);
        // Inside: both ends.
        assert_eq!(runs(0..10, 3..6), vec![0..3, 6..10]);
        // Disjoint, and against nothing.
        assert_eq!(runs(0..3, 10..12), vec![0..3]);
        assert_eq!(runs(0..3, 0..0), vec![0..3]);
        assert_eq!(runs(0..0, 3..5), Vec::<Range<usize>>::new());
        // Identical.
        assert_eq!(runs(4..9, 4..9), Vec::<Range<usize>>::new());
    }

    #[test]
    fn minus_runs_cuts_each_run_by_every_run_it_meets() {
        // Two rows of cells, the second band covers the middle of both.
        let a = [0..6, 9..15];
        let b = [2..4, 11..12, 20..30];
        assert_eq!(minus_runs(&a, &b), vec![0..2, 4..6, 9..11, 12..15]);
        assert_eq!(minus_runs(&a, &[]), vec![0..6, 9..15]);
        assert_eq!(minus_runs(&[], &b), Vec::<Range<usize>>::new());
        // A run of `b` spanning two runs of `a` cuts both, and an empty run
        // in `a` is nothing.
        assert_eq!(minus_runs(&[0..3, 5..8, 9..9], &[1..6]), vec![0..1, 6..8]);
    }

    /// Applying the changed runs in both directions reproduces the marks a
    /// full recomputation gives, for every pair of small bands.
    #[test]
    fn incremental_updates_match_a_full_recomputation() {
        let ranges: Vec<Range<usize>> = (0..7)
            .flat_map(|a| (a..7).map(move |b| a..b))
            .chain(std::iter::once(0..0))
            .collect();
        for mode in [Mode::Replace, Mode::Toggle, Mode::Extend] {
            for base_bits in 0u8..16 {
                let base_has = |i: usize| base_bits & (1 << (i % 4)) != 0;
                for old in &ranges {
                    for new in &ranges {
                        let inside = |r: &Range<usize>, i: usize| r.contains(&i);
                        // Start from the marks of `old`.
                        let mut state: Vec<bool> = (0..7)
                            .map(|i| marked(mode, base_has(i), inside(old, i)))
                            .collect();
                        // Apply only the changed runs.
                        for run in minus_runs(std::slice::from_ref(old), std::slice::from_ref(new))
                            .into_iter()
                            .chain(minus_runs(
                                std::slice::from_ref(new),
                                std::slice::from_ref(old),
                            ))
                        {
                            for i in run {
                                state[i] = marked(mode, base_has(i), inside(new, i));
                            }
                        }
                        let full: Vec<bool> = (0..7)
                            .map(|i| marked(mode, base_has(i), inside(new, i)))
                            .collect();
                        assert_eq!(state, full, "{mode:?} {old:?} -> {new:?}");
                    }
                }
            }
        }
    }
}
