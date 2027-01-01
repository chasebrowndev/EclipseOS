// SPDX-License-Identifier: AGPL-3.0-only
//! The second wave of action handlers (T-13 §4-§6, T-11 §1): the tab, interface, pane,
//! broadcast, keyboard, session and layout actions that `run_action` hands on through
//! `run_more`. Each arm is one call into a sibling module (`hold`, `layouts`, `input_modes`,
//! `extra`) or a small piece of window state; nothing here logs pane text or keys.
//!
//! Actions not handled here (tab.detach, window.toggle-decorations, the workspace and focus
//! cycles, interface.toggle-status-bar) are not in `HANDLED`; the reasons are in the report.

use apoth_action::Action;
use apoth_action::enums::LayoutVerb;
use apoth_mux::{LayoutSpec, NodeSpec, TabSpec};

use super::App;
use super::clip;
use super::extra::MAX_PIN_TITLE;
use super::launch::LaunchReq;
use super::layouts::SESSION_NAME;
use super::take::TextSink;
use crate::pane::PaneKey;
use crate::view::{CopyTarget, ViewCmd};

/// The value a show/hide config key takes to hide the element (`never`), or back to `shown`.
/// Pure: `never` toggles back to `shown`, anything else goes to `never`.
pub(super) fn toggled_hidden(current: Option<&str>, shown: &'static str) -> &'static str {
    if current == Some("never") {
        shown
    } else {
        "never"
    }
}

/// Clear every command argv in a tab's tree and floats: a restored tab's processes are not
/// revived (T-13 §6), so its panes start their profile's shell in the saved cwd.
fn strip_argv_node(n: &mut NodeSpec) {
    match n {
        NodeSpec::Pane(p) => p.spec.argv.clear(),
        NodeSpec::Stack { panes, .. } => {
            for p in panes {
                p.spec.argv.clear();
            }
        }
        NodeSpec::Split { a, b, .. } => {
            strip_argv_node(a);
            strip_argv_node(b);
        }
    }
}

/// [`strip_argv_node`] over a whole tab.
pub(super) fn strip_argv(tab: &mut TabSpec) {
    if let Some(root) = tab.root.as_mut() {
        strip_argv_node(root);
    }
    for f in &mut tab.floats {
        f.pane.spec.argv.clear();
    }
}

impl App {
    /// The title pane `id` shows: its pinned title (`pane.set-title`), else the program's.
    pub(super) fn shown_title(&self, id: PaneKey) -> &str {
        self.extra
            .pinned_title(id)
            .unwrap_or_else(|| self.panes.get(&id).map_or("", |p| p.title.as_str()))
    }

    /// Run the actions of the second wave. `None` when handled here, else the action back.
    pub(super) fn run_more(&mut self, a: Action) -> Option<Action> {
        use Action as A;
        let focus = self.focused();
        match a {
            A::TabReopenClosed {} => self.reopen_closed(),
            A::InterfaceToggleTabBar {} => {
                let cur = self.config_str("tabs.show");
                let next = toggled_hidden(cur.as_deref(), "multiple");
                self.set_runtime("tabs.show", next);
            }
            A::InterfaceToggleScrollbar {} => {
                let cur = self.config_str("scrollbar.mode");
                let next = toggled_hidden(cur.as_deref(), "auto");
                self.set_runtime("scrollbar.mode", next);
            }
            A::PaneSetTitle { title } => self.set_pinned_title(focus, title.as_deref()),
            A::PaneToggleReadonly {} => self.toggle_readonly(focus),
            A::PaneSignalChild { signal } => self.signal_child(focus, signal),
            A::BroadcastSet { mode } => self.set_broadcast(mode),
            A::BroadcastToggle {} => self.toggle_broadcast(),
            A::KeyboardToggleInhibit {} => self.toggle_inhibit(),
            A::SessionSave { name } => {
                let name = name.unwrap_or_else(|| SESSION_NAME.to_owned());
                self.save_session(&name);
            }
            A::SessionRestore { name } => {
                let name = name.unwrap_or_else(|| SESSION_NAME.to_owned());
                self.restore_named(&name);
                self.relayout();
            }
            A::AppNewInstance {} => {
                let cwd = self.inherited_cwd();
                self.spawn_window(None, cwd, None);
            }
            A::LayoutApply { name } => {
                self.apply_named(&name);
                self.relayout();
            }
            A::LayoutSave { name } => self.save_named(&name),
            A::LayoutPrev {} => self.with_tab(|t, _| {
                if let Err(e) = t.prev_preset() {
                    tracing::info!(error = ?e, "layout.prev: no preset");
                }
            }),
            A::LayoutAdjust { verb, amount: _ } => self.layout_adjust(verb),
            A::BlockCopyCommand {} => self.block_copy_command(),
            A::BlockCopyOutput {} => {
                self.block_output_to(TextSink::Clipboard(CopyTarget::Clipboard));
            }
            A::BlockOpenOutput { argv } => self.block_open_output(argv.as_ref()),
            A::BlockPipeOutput { argv } => self.block_pipe_output(&argv),
            A::BlockSelectOutput {} => self.view(ViewCmd::SelectBlockOutput),
            A::Capture {
                source,
                dest,
                path,
                argv,
            } => self.capture_action(source, dest, path, argv.as_ref()),
            A::ClipboardClear { board } => self.clipboard_clear(board),
            A::ClipboardPasteTo { board } => self.clipboard_paste_to(board),
            A::ConfigOpen { argv } => self.config_open(argv.as_ref()),
            A::ConfigPersist { key, value } => self.config_persist(&key, &value),
            A::ConfigSaveOverride { scope } => self.config_save_override(scope),
            A::FontBlendingSet { mode } => self.font_blending_set(&mode),
            A::FontFamilySet { family } => self.font_family_set(&family),
            A::FontFeatureToggle { feature } => self.font_feature_toggle(&feature),
            A::FontLigaturesSet { enabled, scope } => self.font_ligatures_set(enabled, scope),
            A::FontReload {} => self.font_reload(),
            A::FontSizeSet { size } => self.font_size_set(size),
            A::Launch {
                kind,
                cwd,
                workdir,
                env,
                stdin,
                hold,
                location,
                bias,
                profile,
                title,
                argv,
            } => self.launch_action(LaunchReq {
                kind,
                cwd,
                workdir,
                env,
                stdin,
                hold,
                location,
                bias,
                profile,
                title,
                argv,
            }),
            A::Pipe { source, argv } => self.pipe_action(source, &argv),
            A::ScrollbackSave { path } => self.scrollback_save(&path),
            A::SelectionExtend { dir, unit } => self.selection_extend(dir, unit),
            A::SelectionSelect { unit } => self.selection_select(unit),
            A::ThemeReload {} => self.theme_reload(),
            A::ThemeSet { name } => self.theme_set(&name),
            other => return Some(other),
        }
        None
    }

    /// The string value of config key `key`, copied out of the reloader.
    fn config_str(&self, key: &str) -> Option<String> {
        self.reloader.config().str(key).map(str::to_owned)
    }

    /// `runtime_override` of one key, logging a refusal by key only.
    fn set_runtime(&mut self, key: &str, value: &str) {
        if self.runtime_override(key, Some(value)).is_err() {
            tracing::info!(key, "runtime override refused");
        }
    }

    /// `tab.reopen-closed`: the most recent closed tab's layout, its processes not revived.
    fn reopen_closed(&mut self) {
        let Some(mut tab) = self.extra.closed.pop() else {
            tracing::info!("tab.reopen-closed: no closed tab");
            return;
        };
        strip_argv(&mut tab);
        let spec = LayoutSpec {
            name: String::new(),
            tabs: vec![tab],
        };
        if self.apply_spec(&spec, false).is_some() {
            self.relayout();
        }
    }

    /// `pane.set-title {title}`: pin a title for pane `id`, or clear it (no argument or empty).
    pub(super) fn set_pinned_title(&mut self, id: Option<PaneKey>, title: Option<&str>) {
        let Some(id) = id else { return };
        if !self.panes.contains_key(&id) {
            return;
        }
        let pinned = title
            .map(|t| clip(t, MAX_PIN_TITLE))
            .filter(|t| !t.is_empty())
            .map(str::to_owned);
        self.extra.panes.entry(id).or_default().title = pinned;
        if self.focused() == Some(id) {
            self.term_title = self.shown_title(id).to_owned();
            let t = self.window_title_now();
            self.handle.set_title(self.win, &t);
        }
        self.send_layout();
    }

    /// `layout.adjust {verb}` on the focused tab. The verbs the mux has a model for run; the
    /// others (resize, mirror, bias-cycle) have no defined semantics yet and are logged.
    fn layout_adjust(&mut self, verb: LayoutVerb) {
        match verb {
            LayoutVerb::Equalize => self.with_tab(|t, _| t.equalize()),
            LayoutVerb::Maximize => self.with_tab(|t, _| {
                let _ = t.zoom_toggle();
            }),
            LayoutVerb::Rotate => self.with_tab(|t, _| {
                let _ = t.rotate(true);
            }),
            other => tracing::info!(verb = other.as_str(), "layout.adjust verb not defined yet"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use apoth_mux::{Orient, PaneNode, PaneSpec, RATIO_ONE};

    fn pane(argv: &[&str], cwd: &str) -> PaneNode {
        PaneNode {
            spec: PaneSpec {
                cwd: Some(cwd.to_owned()),
                argv: argv.iter().map(|s| (*s).to_owned()).collect(),
                profile: None,
                suspended: false,
            },
            focus: false,
        }
    }

    #[test]
    fn show_hide_keys_toggle_between_hidden_and_shown() {
        assert_eq!(toggled_hidden(Some("multiple"), "multiple"), "never");
        assert_eq!(toggled_hidden(Some("never"), "multiple"), "multiple");
        assert_eq!(toggled_hidden(Some("always"), "auto"), "never");
        assert_eq!(toggled_hidden(None, "auto"), "never");
    }

    #[test]
    fn a_reopened_tab_keeps_its_cwds_and_drops_its_commands() {
        let mut tab = TabSpec {
            name: "t".into(),
            root: Some(NodeSpec::Split {
                orient: Orient::Horizontal,
                ratio: RATIO_ONE / 2,
                a: Box::new(NodeSpec::Pane(pane(&["htop"], "/srv"))),
                b: Box::new(NodeSpec::Stack {
                    style: apoth_mux::StackStyle::Horizontal,
                    active: 0,
                    panes: vec![pane(&["vim", "x"], "/src"), pane(&[], "/home")],
                }),
            }),
            floats: Vec::new(),
        };
        strip_argv(&mut tab);
        let Some(NodeSpec::Split { a, b, .. }) = tab.root.as_ref() else {
            panic!("the split survives");
        };
        let NodeSpec::Pane(p) = a.as_ref() else {
            panic!("a pane")
        };
        assert!(p.spec.argv.is_empty());
        assert_eq!(p.spec.cwd.as_deref(), Some("/srv"));
        let NodeSpec::Stack { panes, .. } = b.as_ref() else {
            panic!("a stack")
        };
        assert!(panes.iter().all(|p| p.spec.argv.is_empty()));
        assert_eq!(panes[0].spec.cwd.as_deref(), Some("/src"));
    }
}
