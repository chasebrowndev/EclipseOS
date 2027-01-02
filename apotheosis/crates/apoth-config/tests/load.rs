// SPDX-License-Identifier: AGPL-3.0-only
use apoth_config::edit::Editor;
use apoth_config::fs::MemFs;
use apoth_config::load::{LoadInput, load};
use apoth_config::schema::TABLE;
use apoth_config::types::Value;
use std::path::PathBuf;

fn run(files: &[(&str, &str)]) -> apoth_config::LoadResult {
    let mut fs = MemFs::new();
    for (p, t) in files {
        fs = fs.with(p, t);
    }
    let input = LoadInput {
        user: Some(PathBuf::from("/home/u/apotheosis.kdl")),
        ..Default::default()
    };
    load(&fs, &input, None)
}

fn user(text: &str) -> apoth_config::LoadResult {
    run(&[("/home/u/apotheosis.kdl", text)])
}

#[test]
fn empty_file_is_defaults() {
    let r = user("");
    assert!(r.is_valid(), "{}", r.render());
    assert!(apoth_config::diff::diff_from_defaults(&r.config).is_empty());
}

/// A representative non-default value for a key that has no written default.
fn sample(ty: &apoth_config::types::Ty) -> Vec<Value> {
    use apoth_config::types::Ty;
    match ty {
        Ty::Font => vec![Value::Str("Test Mono".into())],
        Ty::Color => vec![Value::Color([1, 2, 3, 255]), Value::Color([9, 8, 7, 128])],
        Ty::Palette16 => vec![Value::List(
            (0..16)
                .map(|i| format!("#{:02x}{:02x}{:02x}", i, i * 2, i * 3))
                .collect(),
        )],
        Ty::ThemeRef => vec![
            Value::Str("system".into()),
            Value::Str("Gruvbox".into()),
            Value::Str("light=Day dark=Night".into()),
        ],
        Ty::Float { min, max } => vec![Value::Float((min + max) / 2.0)],
        Ty::Enum(set) => set.iter().map(|s| Value::Str((*s).into())).collect(),
        Ty::Path => vec![Value::Str("/tmp/x".into())],
        Ty::Str => vec![Value::Str("abc".into())],
        other => panic!("no sample for null-default type {other:?}"),
    }
}

#[test]
fn every_default_validates_and_round_trips() {
    use apoth_config::types::Dv;
    let mut ed = Editor::parse("").unwrap();
    let mut written = Vec::new();
    let mut null_keys = Vec::new();
    for k in TABLE {
        let v = k.default_value();
        if matches!(v, Value::Null) {
            null_keys.push(k);
            continue;
        }
        ed.set(k.path, &v)
            .unwrap_or_else(|e| panic!("{}: {e}", k.path));
        written.push((k.path, v));
    }
    let text = ed.text();
    let r = user(&text);
    assert!(r.is_valid(), "{}", r.render());
    for (path, v) in written {
        assert_eq!(r.config.get(path), Some(&v), "round trip of {path}");
    }
    // The unset-by-default and computed-default keys round-trip with a sample value of
    // their type (every variant of an enum, both colour forms, both theme forms).
    assert!(!null_keys.is_empty());
    assert!(
        null_keys
            .iter()
            .any(|k| matches!(k.default, Dv::Computed { .. })),
        "computed keys are covered"
    );
    let mut covered = 0;
    for k in null_keys {
        for v in sample(&k.ty) {
            let mut ed = Editor::parse("").unwrap();
            ed.set(k.path, &v)
                .unwrap_or_else(|e| panic!("{}: {e}", k.path));
            let r = user(&ed.text());
            assert!(r.is_valid(), "{}: {}", k.path, r.render());
            assert_eq!(r.config.get(k.path), Some(&v), "round trip of {}", k.path);
            // And the editor reads back what it wrote, then unsets it.
            assert_eq!(ed.get(k.path).unwrap(), Some(v));
            assert!(ed.unset(k.path).unwrap());
            covered += 1;
        }
    }
    assert!(covered >= 20, "{covered}");
}

#[test]
fn errors_carry_file_line_column_and_suggestion() {
    let r = user("font {\n    sizee 12\n}\n");
    let d = r
        .diagnostics
        .iter()
        .find(|d| d.is_error())
        .expect("an error");
    assert_eq!(
        d.file.as_deref(),
        Some(std::path::Path::new("/home/u/apotheosis.kdl"))
    );
    assert_eq!(d.line, 2);
    assert!(d.column >= 1);
    assert!(d.render().contains(":2:"));
}

#[test]
fn all_diagnostics_are_collected() {
    let r = user("bogus-one 1\nbogus-two 2\nfont { sizee 1 }\n");
    assert!(r.error_count() >= 3, "{}", r.render());
}

#[test]
fn bad_scalar_keeps_default() {
    let r = user("font { size \"huge\" }\n");
    assert!(!r.is_valid());
    assert_eq!(
        r.config.get("font.size"),
        apoth_config::Config::defaults().get("font.size")
    );
}

#[test]
fn include_cycle_is_reported() {
    let r = run(&[
        ("/home/u/apotheosis.kdl", "include \"a.kdl\"\n"),
        ("/home/u/a.kdl", "include \"b.kdl\"\n"),
        ("/home/u/b.kdl", "include \"a.kdl\"\n"),
    ]);
    assert!(
        r.diagnostics.iter().any(|d| d.message.contains("cycle")),
        "{}",
        r.render()
    );
}

#[test]
fn include_depth_is_capped_at_eight() {
    let mut files: Vec<(String, String)> = vec![(
        "/home/u/apotheosis.kdl".into(),
        "include \"f1.kdl\"\n".into(),
    )];
    for i in 1..=10 {
        files.push((
            format!("/home/u/f{i}.kdl"),
            format!("include \"f{}.kdl\"\n", i + 1),
        ));
    }
    files.push(("/home/u/f11.kdl".into(), String::new()));
    let refs: Vec<(&str, &str)> = files
        .iter()
        .map(|(a, b)| (a.as_str(), b.as_str()))
        .collect();
    let r = run(&refs);
    assert!(
        r.diagnostics.iter().any(|d| d.message.contains("depth")),
        "{}",
        r.render()
    );
}

#[test]
fn later_layers_win_and_origin_is_recorded() {
    let fs = MemFs::new()
        .with("/etc/apotheosis.kdl", "font { size 10 }\n")
        .with("/home/u/apotheosis.kdl", "font { size 14 }\n");
    let input = LoadInput {
        system: Some(PathBuf::from("/etc/apotheosis.kdl")),
        user: Some(PathBuf::from("/home/u/apotheosis.kdl")),
        ..Default::default()
    };
    let r = load(&fs, &input, None);
    assert!(r.is_valid(), "{}", r.render());
    assert_eq!(
        r.config.get("font.size").and_then(Value::as_float),
        Some(14.0)
    );
    let o = r.config.origin("font.size").unwrap();
    assert_eq!(o.layer, apoth_config::model::Layer::User);
    assert_eq!(o.line, 1);
}

#[test]
fn syntax_error_marks_rejected() {
    let r = user("font {\n");
    assert!(r.rejected);
    assert!(r.error_count() >= 1);
}

#[test]
fn newer_version_is_refused() {
    let r = user("version 999\n");
    assert!(!r.is_valid());
}

#[test]
fn chord_and_argv_validation_matches_apoth_action() {
    use apoth_config::chord::parse_chord_seq;
    use apoth_config::lang::validate_argv;
    for bad in [
        "hyper+a",
        "meta+a",
        "windows+a",
        "ctrl+shift",
        "a>a>a>a>a>a>a>a>a",
    ] {
        assert!(parse_chord_seq(bad).is_err(), "{bad}");
        assert!(apoth_action::key::parse_sequence(bad).is_err(), "{bad}");
    }
    for ok in ["cmd+a", "option+a", "ctrl+shift+t"] {
        assert!(parse_chord_seq(ok).is_ok(), "{ok}");
    }
    let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
    assert!(validate_argv(&s(&["sh", "-c", "echo {selection}x"])).is_err());
    assert!(validate_argv(&s(&["sh", "{selection}"])).is_ok());
    assert!(validate_argv(&s(&["a{{b"])).is_ok());
    assert!(validate_argv(&["x".repeat(20_000)]).is_err());
}

#[test]
fn failed_lower_layer_does_not_discard_valid_higher_layer() {
    let fs = MemFs::new()
        .with("/etc/apotheosis.kdl", "font { size \"x\" }\n")
        .with("/home/u/apotheosis.kdl", "font { size 14 }\n");
    let input = LoadInput {
        system: Some(PathBuf::from("/etc/apotheosis.kdl")),
        user: Some(PathBuf::from("/home/u/apotheosis.kdl")),
        ..Default::default()
    };
    let prev = load(&MemFs::new(), &LoadInput::default(), None).config;
    let r = load(&fs, &input, Some(&prev));
    assert_eq!(
        r.config.get("font.size").and_then(Value::as_float),
        Some(14.0)
    );
}

#[test]
fn bad_profile_value_does_not_clobber_global_key() {
    let prev = user("font { size 10 }\n").config;
    let r = run_prev(
        "font { size 14 }\nprofile \"x\" { font { size 999 } }\n",
        &prev,
    );
    assert_eq!(
        r.config.get("font.size").and_then(Value::as_float),
        Some(14.0)
    );
}

/// CONFIG-02: with no `--profile`, the configured `profile.default` applies as layer 6, the
/// same as `--profile base` would.
#[test]
fn configured_default_profile_applies_at_startup() {
    let r = user("profile \"base\" { font { size 20 } }\nprofile { default \"base\" }\n");
    assert!(r.is_valid(), "{}", r.render());
    assert_eq!(
        r.config.get("font.size").and_then(Value::as_float),
        Some(20.0)
    );
}

/// CONFIG-02: an explicit `--profile` is the one that applies; the configured default does not
/// stack on top of it.
#[test]
fn explicit_profile_overrides_the_configured_default() {
    let fs = MemFs::new().with(
        "/home/u/apotheosis.kdl",
        "profile \"base\" { font { size 20 } }\nprofile \"other\" { font { size 30 } }\nprofile { default \"base\" }\n",
    );
    let input = LoadInput {
        user: Some(PathBuf::from("/home/u/apotheosis.kdl")),
        active_profiles: vec!["other".into()],
        ..Default::default()
    };
    let r = load(&fs, &input, None);
    assert_eq!(
        r.config.get("font.size").and_then(Value::as_float),
        Some(30.0)
    );
}

fn run_prev(text: &str, prev: &apoth_config::Config) -> apoth_config::LoadResult {
    let fs = MemFs::new().with("/home/u/apotheosis.kdl", text);
    let input = LoadInput {
        user: Some(PathBuf::from("/home/u/apotheosis.kdl")),
        ..Default::default()
    };
    load(&fs, &input, Some(prev))
}

#[test]
fn include_fanout_is_budgeted_and_dir_globs_are_diagnosed() {
    let line = "include \"b.kdl\"\n";
    let fs = MemFs::new()
        .with("/home/u/apotheosis.kdl", &line.repeat(20))
        .with("/home/u/b.kdl", &line.repeat(20));
    let input = LoadInput {
        user: Some(PathBuf::from("/home/u/apotheosis.kdl")),
        ..Default::default()
    };
    let r = load(&fs, &input, None);
    assert!(r.files.len() <= apoth_config::load::MAX_FILE_LOADS + 64);
    assert!(!r.is_valid());
    let r = user("include \"conf.d/*/x.kdl\"\n");
    assert!(
        r.render().contains("final path component"),
        "{}",
        r.render()
    );
}

#[test]
fn ssh_domains_parse_and_refuse_option_like_destinations() {
    let r = user(
        "domain \"box\" { ssh \"me@box\"; persist \"always\" }\ndomain \"plain\" { ssh \"h\" }\n",
    );
    assert!(r.is_valid(), "{}", r.render());
    let d: Vec<_> = r.config.domains.iter().map(|d| &d.value).collect();
    assert_eq!(d[0].ssh.as_deref(), Some("me@box"));
    assert_eq!(d[0].persist.as_deref(), Some("always"));
    assert_eq!(d[1].persist, None);
    for bad in [
        "domain \"x\" { ssh \"-oProxyCommand=sh\" }\n",
        "domain \"x\" { ssh \"a b\" }\n",
        "domain \"x\" { ssh 3 }\n",
        "domain \"x\" { persist \"auto\" }\n",
        "domain \"x\" { ssh \"h\"; persist \"sometimes\" }\n",
        "domain \"x\" { ssh \"h\"; mux #true }\n",
    ] {
        let r = user(bad);
        assert!(!r.is_valid(), "{bad}");
        assert!(r.config.domains.is_empty(), "{bad}");
    }
}

#[test]
fn two_string_bind_is_the_block_form() {
    // `bind "chord" "action"` means the block holding that one action, nothing else.
    let short = user("binds {\n bind \"ctrl+shift+y\" \"tab.new\"\n}\n");
    let block = user("binds {\n bind \"ctrl+shift+y\" {\n  tab.new\n }\n}\n");
    assert!(short.is_valid(), "{}", short.render());
    assert!(block.is_valid(), "{}", block.render());
    assert_eq!(short.config.binds, block.config.binds);
    assert!(
        short.config.binds.iter().any(|b| {
            b.value.actions.len() == 1
                && b.value.actions[0].id == "tab.new"
                && b.value.actions[0].args.is_empty()
        }),
        "the bind is in the config"
    );
}

#[test]
fn two_string_bind_rejects_bad_action_and_mixed_forms() {
    let bad_id = user("binds {\n bind \"ctrl+shift+y\" \"no such/action\"\n}\n");
    assert!(!bad_id.is_valid());
    let both = user("binds {\n bind \"ctrl+shift+y\" \"tab.new\" {\n  tab.new\n }\n}\n");
    assert!(!both.is_valid());
    let non_string = user("binds {\n bind \"ctrl+shift+y\" 3\n}\n");
    assert!(!non_string.is_valid());
}

/// The `security.sequence` entries of a loaded config, as (class, decisions).
fn sequence_entries(r: &apoth_config::LoadResult) -> Vec<(String, Vec<String>)> {
    match r.config.get("security.sequence") {
        Some(Value::Map(m)) => m.clone(),
        _ => Vec::new(),
    }
}

/// CONFIG-30: the T-18 §3 KDL form `security { sequence "<class>" local=… remote=… }` is read,
/// one node per class, and two nodes merge.
#[test]
fn sequence_policy_kdl_form_is_parsed() {
    let r = user(
        "security {\n  sequence \"window-ops-report\" local=\"deny\" remote=\"deny\"\n  sequence \"title-report\" local=\"ask\"\n}\n",
    );
    assert!(r.is_valid(), "{}", r.render());
    let e = sequence_entries(&r);
    assert!(
        e.iter()
            .any(|(k, v)| k == "window-ops-report" && v == &["deny", "deny"]),
        "{e:?}"
    );
    assert!(
        e.iter().any(|(k, v)| k == "title-report" && v == &["ask"]),
        "{e:?}"
    );
}

/// CONFIG-30: an entry that does not parse never allows its class. The class is pinned to
/// `deny` (the stricter reading) and the error is reported.
#[test]
fn an_unparsed_sequence_entry_denies_rather_than_allows() {
    let r = user("security { sequence \"window-ops-report\" local=\"alow\" }\n");
    assert!(!r.is_valid(), "a misspelt decision must be reported");
    let e = sequence_entries(&r);
    assert!(
        e.iter()
            .any(|(k, v)| k == "window-ops-report" && v.iter().all(|d| d == "deny")),
        "a misspelt decision must not allow the class: {e:?}"
    );
}

/// CONFIG-30: the T-18 §3 table spellings name the same classes as the ids, in every form a
/// class is written in.
#[test]
fn sequence_classes_take_the_spec_spellings() {
    let pairs = [
        ("colour", "color"),
        ("notification", "notifications"),
        ("user-var", "user-vars"),
        ("hyperlink", "hyperlinks"),
    ];
    for (spec, id) in pairs {
        for kdl in [
            format!("security {{\n  sequence \"{spec}\" local=\"deny\"\n}}\n"),
            format!("security {{\n  sequence {{\n    {spec} \"deny\"\n  }}\n}}\n"),
        ] {
            let r = user(&kdl);
            assert!(r.is_valid(), "{kdl}{}", r.render());
            let e = sequence_entries(&r);
            assert_eq!(e, [(id.to_owned(), vec!["deny".to_owned()])], "{kdl}");
        }
        let r = user(&format!(
            "profile \"p\" {{\n  security {{\n    {spec} \"deny\"\n  }}\n}}\n"
        ));
        assert!(r.is_valid(), "{spec}: {}", r.render());
        assert!(format!("{:?}", r.config.profiles).contains(id), "{spec}");
    }
    // Both spellings of one class are one entry, the later one.
    let r = user(
        "security {\n  sequence \"color\" local=\"allow\"\n  sequence \"colour\" local=\"deny\"\n}\n",
    );
    assert_eq!(
        sequence_entries(&r),
        [("color".to_owned(), vec!["deny".to_owned()])]
    );
}

#[test]
fn copy_on_select_takes_all_four_values_and_legacy_bools() {
    // INPUT-39: the four-way enum, default primary.
    for v in ["none", "primary", "clipboard", "both"] {
        let r = user(&format!(
            "version 1\nselection {{\n    copy-on-select \"{v}\"\n}}\n"
        ));
        assert!(r.is_valid(), "{v}: {}", r.render());
        assert_eq!(r.config.str("selection.copy-on-select"), Some(v));
    }
    let r = user("");
    assert_eq!(r.config.str("selection.copy-on-select"), Some("primary"));
    // Legacy booleans still load: true is primary, false is none.
    let r = user("version 1\nselection {\n    copy-on-select #true\n}\n");
    assert!(r.is_valid(), "{}", r.render());
    assert_eq!(r.config.str("selection.copy-on-select"), Some("primary"));
    let r = user("version 1\nselection {\n    copy-on-select #false\n}\n");
    assert!(r.is_valid(), "{}", r.render());
    assert_eq!(r.config.str("selection.copy-on-select"), Some("none"));
    // Anything else is refused, not coerced.
    let r = user("version 1\nselection {\n    copy-on-select \"always\"\n}\n");
    assert!(!r.is_valid());
}

/// T-07 §2: the echo bypass window defaults to 30 ms (PERFORMANCE-04). The renderer reads
/// this key through `Config::millis`, so the schema default is the value that takes effect.
#[test]
fn echo_window_default_is_the_spec_30_ms() {
    let cfg = apoth_config::Config::defaults();
    assert_eq!(cfg.millis("render.echo-window"), 30);
}
