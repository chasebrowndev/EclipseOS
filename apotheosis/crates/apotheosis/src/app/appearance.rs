// SPDX-License-Identifier: AGPL-3.0-only
//! The appearance and config actions (T-10 §5, §7; T-11 §1): font size, family, ligatures,
//! features and blending, the theme, and the config file's editor, persist and save-override.
//!
//! Font and theme changes go through the runtime override layer (`runtime_override`), the
//! same path `config.set` takes, so the schema validates them and their class applies. The
//! config file is only written through `apoth-config`'s atomic edit (comment-preserving), and
//! a `security` or `grant` key is never persisted from here (`check_persist`).

use apoth_action::Argv;
use apoth_action::enums::Scope;
use apoth_config::Value;
use apoth_config::fs::RealFs;
use apoth_config::types::Scope as ConfigScope;

use super::App;
use super::take::{env_argv, viewer_argv};
use crate::settings::load_input;

/// Longest name a font family, theme or feature tag may carry (MAX_NAME_BYTES).
const MAX_NAME: usize = 128;

/// Is `tag` an OpenType feature tag: four ASCII letters or digits (`ss01`, `liga`)?
pub(crate) fn feature_tag_ok(tag: &str) -> bool {
    tag.len() == 4 && tag.bytes().all(|b| b.is_ascii_alphanumeric())
}

/// The `font.features` list with `tag` toggled (pure). An explicit `+tag` becomes `-tag` and
/// back; an absent tag is added as `+tag`.
pub(crate) fn toggle_feature(list: &[String], tag: &str) -> Vec<String> {
    let on = format!("+{tag}");
    let off = format!("-{tag}");
    if list.contains(&on) {
        list.iter()
            .map(|f| if *f == on { off.clone() } else { f.clone() })
            .collect()
    } else if list.contains(&off) {
        list.iter()
            .map(|f| if *f == off { on.clone() } else { f.clone() })
            .collect()
    } else {
        let mut out = list.to_vec();
        out.push(on);
        out
    }
}

/// `font.ligatures` after `font.ligatures-set`: an explicit value, else a toggle between
/// `never` and `always` (pure).
pub(crate) fn ligatures_value(current: Option<&str>, enabled: Option<bool>) -> &'static str {
    match enabled {
        Some(true) => "always",
        Some(false) => "never",
        None if current == Some("never") => "always",
        None => "never",
    }
}

/// A family name the runtime override can carry as one quoted argument.
pub(crate) fn family_ok(family: &str) -> bool {
    !family.is_empty()
        && family.len() <= MAX_NAME
        && !family.contains(['"', '\\'])
        && !family.chars().any(char::is_control)
}

/// Only the global layer is written by the runtime overrides; a narrower scope would need
/// scoped overrides, which are not built, so it is refused rather than widened.
fn global_only(scope: Option<Scope>) -> bool {
    matches!(scope, None | Some(Scope::Global))
}

impl App {
    /// `font.size-set {size}`: the size in points, validated by the schema range.
    pub(super) fn font_size_set(&mut self, size: f32) {
        if !size.is_finite() {
            tracing::info!("font.size-set: not a number");
            return;
        }
        if self
            .runtime_override("font.size", Some(&size.to_string()))
            .is_err()
        {
            tracing::info!("font.size-set refused");
        }
    }

    /// `font.family-set {family}`.
    pub(super) fn font_family_set(&mut self, family: &str) {
        if !family_ok(family) {
            tracing::info!("font.family-set: bad family name");
            return;
        }
        if self.runtime_override("font.family", Some(family)).is_err() {
            tracing::info!("font.family-set refused");
        }
    }

    /// `font.ligatures-set {enabled, scope}`: with no argument, toggle.
    pub(super) fn font_ligatures_set(&mut self, enabled: Option<bool>, scope: Option<Scope>) {
        if !global_only(scope) {
            tracing::info!("font.ligatures-set: scoped overrides are not built");
            return;
        }
        let current = self
            .reloader
            .config()
            .str("font.ligatures")
            .map(str::to_owned);
        let value = ligatures_value(current.as_deref(), enabled);
        if self
            .runtime_override("font.ligatures", Some(value))
            .is_err()
        {
            tracing::info!("font.ligatures-set refused");
        }
    }

    /// `font.feature-toggle {feature}`: flip one OpenType feature in `font.features`.
    pub(super) fn font_feature_toggle(&mut self, feature: &str) {
        if !feature_tag_ok(feature) {
            tracing::info!("font.feature-toggle: not a four-character tag");
            return;
        }
        let cur: Vec<String> = self
            .reloader
            .config()
            .get("font.features")
            .and_then(Value::as_list)
            .map(<[String]>::to_vec)
            .unwrap_or_default();
        let next = toggle_feature(&cur, feature);
        // Every entry is a validated `+tag` or `-tag`, so quoting each one is exact.
        let text = next
            .iter()
            .map(|f| format!("\"{f}\""))
            .collect::<Vec<_>>()
            .join(" ");
        if self.runtime_override("font.features", Some(&text)).is_err() {
            tracing::info!("font.feature-toggle refused");
        }
    }

    /// `font.blending-set {mode}`: the glyph blending mode (`render.text-blending`).
    pub(super) fn font_blending_set(&mut self, mode: &str) {
        if self
            .runtime_override("render.text-blending", Some(mode))
            .is_err()
        {
            tracing::info!("font.blending-set refused");
        }
    }

    /// `font.reload`: re-resolve the fonts and hand them to the renderer.
    pub(super) fn font_reload(&mut self) {
        self.send_render_update(true);
    }

    /// `theme.set {name}`: a named scheme, `system`, or `light=X dark=Y`.
    pub(super) fn theme_set(&mut self, name: &str) {
        if name.is_empty() || name.len() > MAX_NAME || name.chars().any(char::is_control) {
            tracing::info!("theme.set: bad theme name");
            return;
        }
        if self.runtime_override("theme", Some(name)).is_err() {
            tracing::info!("theme.set refused");
        }
    }

    /// `theme.reload`: re-read the configuration, which includes the theme files.
    pub(super) fn theme_reload(&mut self) {
        self.start_reload();
    }

    /// The user's main config file (where `config.persist` and `config.open` write and open).
    fn user_config_file(&self) -> Option<std::path::PathBuf> {
        load_input(&self.launch).user
    }

    /// `config.open {argv}`: the config file in an editor, in a new tab. Without an argv the
    /// editor is `VISUAL`, else `EDITOR`; with none set, nothing opens.
    pub(super) fn config_open(&mut self, argv: Option<&Argv>) {
        let Some(file) = self.user_config_file() else {
            tracing::info!("config.open: no config file");
            return;
        };
        let argv = match argv {
            Some(a) => match self.expand_argv(a).filter(|v| !v.is_empty()) {
                Some(v) => v,
                None => {
                    tracing::info!("config.open: no editor");
                    return;
                }
            },
            None => match env_argv("VISUAL").or_else(|| env_argv("EDITOR")) {
                Some(a) => a,
                None => {
                    tracing::info!("config.open: no editor");
                    return;
                }
            },
        };
        let argv = viewer_argv(&argv, &file);
        let _ = self.new_tab_with(Some(argv), None, Vec::new());
    }

    /// `config.persist {key, value}`: write one key into the user's config file, then reload.
    pub(super) fn config_persist(&mut self, key: &str, value: &str) {
        if let Err(refusal) = apoth_config::overrides::check_persist(key) {
            tracing::info!(
                class = refusal.class.map(|c| c.name()),
                "config.persist refused"
            );
            return;
        }
        let Some(k) = apoth_config::schema::key(key) else {
            tracing::info!("config.persist: unknown key");
            return;
        };
        let v = match apoth_config::overrides::parse_override_value(k, value) {
            Ok(v) => v,
            Err(_) => {
                tracing::info!(key, "config.persist: value does not fit the key");
                return;
            }
        };
        let Some(file) = self.user_config_file() else {
            tracing::info!("config.persist: no config file");
            return;
        };
        let written = apoth_config::edit::apply_write(
            &RealFs,
            self.reloader.config(),
            &file,
            &[],
            key,
            Some(&v),
            None,
        );
        match written {
            Ok(Some(_)) => self.start_reload(),
            Ok(None) => {}
            Err(e) => tracing::info!(key, error = ?e, "config.persist failed"),
        }
    }

    /// `config.save-override {scope}`: write every runtime override of the global layer into
    /// the config file. Narrower scopes have no overrides to save.
    pub(super) fn config_save_override(&mut self, scope: Option<Scope>) {
        if !global_only(scope) {
            tracing::info!("config.save-override: scoped overrides are not built");
            return;
        }
        let Some(file) = self.user_config_file() else {
            tracing::info!("config.save-override: no config file");
            return;
        };
        let at = apoth_config::overrides::ScopeKey {
            scope: ConfigScope::Global,
            id: 0,
        };
        let saved = apoth_config::edit::save_overrides(
            &RealFs,
            self.reloader.config(),
            &file,
            self.reloader.runtime(),
            at,
            None,
        );
        match saved {
            Ok(paths) => tracing::info!(files = paths.len(), "runtime overrides saved"),
            Err(e) => tracing::info!(error = ?e, "config.save-override failed"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn feature_tags_are_four_alphanumerics() {
        assert!(feature_tag_ok("ss01"));
        assert!(feature_tag_ok("liga"));
        assert!(!feature_tag_ok("liga "));
        assert!(!feature_tag_ok("+liga"));
        assert!(!feature_tag_ok("ss1"));
        assert!(!feature_tag_ok("a\"bc"));
    }

    #[test]
    fn toggling_a_feature_flips_its_sign_or_adds_it() {
        let l = |v: &[&str]| v.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        assert_eq!(toggle_feature(&l(&[]), "ss01"), l(&["+ss01"]));
        assert_eq!(toggle_feature(&l(&["+ss01"]), "ss01"), l(&["-ss01"]));
        assert_eq!(toggle_feature(&l(&["-ss01"]), "ss01"), l(&["+ss01"]));
        assert_eq!(
            toggle_feature(&l(&["-calt", "+liga"]), "liga"),
            l(&["-calt", "-liga"])
        );
        assert_eq!(
            toggle_feature(&l(&["+liga"]), "ss01"),
            l(&["+liga", "+ss01"])
        );
    }

    #[test]
    fn ligatures_set_or_toggle() {
        assert_eq!(ligatures_value(Some("always"), Some(false)), "never");
        assert_eq!(ligatures_value(Some("never"), Some(true)), "always");
        assert_eq!(ligatures_value(Some("always"), None), "never");
        assert_eq!(ligatures_value(Some("never"), None), "always");
        assert_eq!(ligatures_value(None, None), "never");
        assert_eq!(ligatures_value(Some("cursor"), None), "never");
    }

    #[test]
    fn families_are_plain_names() {
        assert!(family_ok("JetBrains Mono"));
        assert!(!family_ok(""));
        assert!(!family_ok("a\"b"));
        assert!(!family_ok("a\\b"));
        assert!(!family_ok("a\nb"));
        assert!(!family_ok(&"x".repeat(MAX_NAME + 1)));
    }

    #[test]
    fn only_the_global_layer_is_written() {
        assert!(global_only(None));
        assert!(global_only(Some(Scope::Global)));
        assert!(!global_only(Some(Scope::Pane)));
        assert!(!global_only(Some(Scope::Window)));
    }
}
