// SPDX-License-Identifier: AGPL-3.0-only
//! The terminal's collections (binds, key tables, rules, profiles, open-with),
//! through the pages' own editors in `ec_settings`; plain keys go to
//! `apoth config`.

use std::path::{Path, PathBuf};
use std::process::Command;

use apoth_config::lang::OPEN_TERMINAL_HANDLERS;
use ec_settings::term_edit::{
    self, apply, check_op, commit_text, gate, list_binds, list_profiles, list_rules, list_tables, BindForm,
    Entry, MatchForm, Op, ProfileEntry, ProfileForm, RuleForm, Scope, MATCH_FIELDS,
};
use ec_settings::term_open::{self, Rule};
use ec_settings::terminal::load_layers;
use serde_json::{json, Value};

use crate::cli::Args;
use crate::system::on_off;
use crate::{data, done, dry, usage, Fail, Res};

fn text() -> (PathBuf, String) {
    let (user, _) = load_layers();
    let text = term_edit::read(&user);
    (user, text)
}

/// Write `new`, or under `--dry-run` only check it loads.
fn finish(a: &Args, user: &Path, old: &str, new: &str) -> Res {
    if a.dry_run {
        gate(user, old, new)?;
        return dry(json!({"file": user, "changed": old != new, "content": new}));
    }
    let changed = commit_text(user, old, new)?;
    done(
        changed,
        if changed {
            format!("Saved {}", user.display())
        } else {
            "Nothing to change.".to_owned()
        },
    )
}

/// One file edit, checked the way the page's Save checks it.
fn edit(a: &Args, user: &Path, old: &str, op: &Op) -> Res {
    let (_, loaded) = load_layers();
    check_op(old, &loaded.config, op)?;
    let new = apply(old, op)?;
    finish(a, user, old, &new)
}

fn direction(s: &str) -> Result<bool, Fail> {
    match s {
        "up" => Ok(false),
        "down" => Ok(true),
        _ => Err(usage("move up or down")),
    }
}

fn switch(a: &Args, name: &str, now: bool) -> Result<bool, Fail> {
    a.opt(name).map_or(Ok(now), |v| {
        on_off(v).ok_or_else(|| usage(format!("{name} takes on or off")))
    })
}

// ---- binds -----------------------------------------------------------------

fn scope(a: &Args, text: &str) -> Result<Scope, Fail> {
    match a.opt("--table") {
        None => Ok(Scope::Global),
        Some(t) if list_tables(text).iter().any(|n| n == t) => Ok(Scope::Table(t.to_owned())),
        Some(t) => Err(Fail::Error(format!(
            "no key table `{t}`; `terminal table add` makes one"
        ))),
    }
}

fn bind_json(i: usize, e: &Entry<BindForm>) -> Value {
    let f = &e.form;
    json!({
        "index": i,
        "chord": f.chord,
        "actions": f.actions,
        "unbind": f.unbind,
        "repeat": f.repeat,
        "mode": f.mode,
        "release": f.release,
        "global": f.global,
        "performable": f.performable,
        "editable": !e.opaque,
    })
}

pub fn bind_list(a: &Args) -> Res {
    a.exactly::<0>()?;
    let (_, text) = text();
    let binds = list_binds(&text, &scope(a, &text)?);
    data(json!({"binds": binds.iter().enumerate().map(|(i, e)| bind_json(i, e)).collect::<Vec<_>>()}))
}

pub fn bind_add(a: &Args) -> Res {
    let Some((chord, actions)) = a.pos.split_first() else {
        return Err(usage("needs CHORD and at least one ACTION"));
    };
    let unbind = a.flag("--unbind");
    if actions.is_empty() != unbind {
        return Err(usage("give at least one ACTION, or --unbind and none"));
    }
    let form = BindForm {
        unbind,
        chord: chord.clone(),
        actions: actions.to_vec(),
        repeat: !a.flag("--no-repeat"),
        mode: a.opt("--mode").unwrap_or_default().to_owned(),
        release: a.flag("--release"),
        global: a.flag("--global"),
        performable: a.flag("--performable"),
    };
    let (user, text) = text();
    let op = Op::BindAdd(scope(a, &text)?, form);
    edit(a, &user, &text, &op)
}

fn index(s: &str, len: usize) -> Result<usize, Fail> {
    let i: usize = s.parse().map_err(|_| usage("INDEX is a number from `list`"))?;
    if i >= len {
        return Err(Fail::Error(format!("no entry {i}; there are {len}")));
    }
    Ok(i)
}

pub fn bind_set(a: &Args) -> Res {
    let [at] = a.exactly()?;
    let (user, text) = text();
    let scope = scope(a, &text)?;
    let binds = list_binds(&text, &scope);
    let i = index(at, binds.len())?;
    if binds[i].opaque {
        return Err(Fail::Error(
            "this bind nests actions; edit the file by hand".into(),
        ));
    }
    let mut f = binds[i].form.clone();
    if let Some(c) = a.opt("--chord") {
        f.chord = c.to_owned();
    }
    if let Some(m) = a.opt("--mode") {
        f.mode = m.to_owned();
    }
    let actions = a.all("--action");
    if !actions.is_empty() {
        f.actions = actions.into_iter().map(str::to_owned).collect();
    }
    f.repeat = switch(a, "--repeat", f.repeat)?;
    f.release = switch(a, "--release", f.release)?;
    f.global = switch(a, "--global", f.global)?;
    f.performable = switch(a, "--performable", f.performable)?;
    f.unbind = switch(a, "--unbind", f.unbind)?;
    let op = Op::BindSet(scope, i, f);
    edit(a, &user, &text, &op)
}

pub fn bind_rm(a: &Args) -> Res {
    let [at] = a.exactly()?;
    let (user, text) = text();
    let scope = scope(a, &text)?;
    let i = index(at, list_binds(&text, &scope).len())?;
    edit(a, &user, &text, &Op::BindRemove(scope, i))
}

pub fn bind_mv(a: &Args) -> Res {
    let [at, way] = a.exactly()?;
    let down = direction(way)?;
    let (user, text) = text();
    let scope = scope(a, &text)?;
    let i = index(at, list_binds(&text, &scope).len())?;
    edit(a, &user, &text, &Op::BindMove(scope, i, down))
}

pub fn table_list(a: &Args) -> Res {
    a.exactly::<0>()?;
    data(json!({"tables": list_tables(&text().1)}))
}

pub fn table_add(a: &Args) -> Res {
    let [name] = a.exactly()?;
    let (user, text) = text();
    edit(a, &user, &text, &Op::TableAdd(name.to_owned()))
}

pub fn table_rm(a: &Args) -> Res {
    let [name] = a.exactly()?;
    let (user, text) = text();
    edit(a, &user, &text, &Op::TableRemove(name.to_owned()))
}

// ---- rules -----------------------------------------------------------------

pub fn rule_list(a: &Args) -> Res {
    a.exactly::<0>()?;
    let rules: Vec<Value> = list_rules(&text().1)
        .iter()
        .map(|e| {
            let f = &e.form;
            json!({
                "name": f.name,
                "on": f.event,
                "where": f.when,
                "do": f.actions,
                "allow_input": f.allow_input,
                "allow_spawn": f.allow_spawn,
                "editable": !e.opaque,
            })
        })
        .collect();
    data(json!({ "rules": rules }))
}

fn find_rule(text: &str, name: &str) -> Result<(usize, Entry<RuleForm>), Fail> {
    list_rules(text)
        .into_iter()
        .enumerate()
        .find(|(_, e)| e.form.name == name)
        .ok_or_else(|| Fail::Error(format!("no rule `{name}`")))
}

pub fn rule_add(a: &Args) -> Res {
    let [name] = a.exactly()?;
    let actions = a.all("--do");
    let Some(event) = a.opt("--on") else {
        return Err(usage("a rule needs --on EVENT"));
    };
    if actions.is_empty() {
        return Err(usage("a rule needs --do ACTION"));
    }
    let form = RuleForm {
        name: name.to_owned(),
        event: event.to_owned(),
        when: a.opt("--where").unwrap_or_default().to_owned(),
        actions: actions.into_iter().map(str::to_owned).collect(),
        allow_input: a.flag("--allow-input"),
        allow_spawn: a.flag("--allow-spawn"),
    };
    let (user, text) = text();
    edit(a, &user, &text, &Op::RuleAdd(form))
}

pub fn rule_set(a: &Args) -> Res {
    let [name] = a.exactly()?;
    let (user, text) = text();
    let (i, entry) = find_rule(&text, name)?;
    if entry.opaque {
        return Err(Fail::Error(
            "this rule nests actions; edit the file by hand".into(),
        ));
    }
    let mut f = entry.form;
    if let Some(v) = a.opt("--name") {
        f.name = v.to_owned();
    }
    if let Some(v) = a.opt("--on") {
        f.event = v.to_owned();
    }
    if let Some(v) = a.opt("--where") {
        f.when = v.to_owned();
    }
    let actions = a.all("--do");
    if !actions.is_empty() {
        f.actions = actions.into_iter().map(str::to_owned).collect();
    }
    f.allow_input = switch(a, "--allow-input", f.allow_input)?;
    f.allow_spawn = switch(a, "--allow-spawn", f.allow_spawn)?;
    edit(a, &user, &text, &Op::RuleSet(i, f))
}

pub fn rule_rm(a: &Args) -> Res {
    let [name] = a.exactly()?;
    let (user, text) = text();
    let (i, _) = find_rule(&text, name)?;
    edit(a, &user, &text, &Op::RuleRemove(i))
}

pub fn rule_mv(a: &Args) -> Res {
    let [name, way] = a.exactly()?;
    let down = direction(way)?;
    let (user, text) = text();
    let (i, _) = find_rule(&text, name)?;
    edit(a, &user, &text, &Op::RuleMove(i, down))
}

// ---- profiles --------------------------------------------------------------

pub fn profile_list(a: &Args) -> Res {
    a.exactly::<0>()?;
    let profiles: Vec<Value> = list_profiles(&text().1)
        .iter()
        .map(|p| {
            let f = &p.form;
            let matches: Vec<Value> = f
                .matches
                .iter()
                .map(|m| {
                    MATCH_FIELDS
                        .iter()
                        .filter(|k| !m.field(k).is_empty())
                        .map(|k| ((*k).to_owned(), json!(m.field(k))))
                        .collect::<serde_json::Map<_, _>>()
                        .into()
                })
                .collect();
            let keys: serde_json::Map<String, Value> =
                f.keys.iter().map(|(k, v)| (k.clone(), json!(v))).collect();
            json!({
                "name": f.name,
                "inherits": f.inherits,
                "sticky": f.sticky,
                "matches": matches,
                "keys": keys,
                "binds": p.binds,
                "security": p.security,
            })
        })
        .collect();
    data(json!({ "profiles": profiles }))
}

fn matches(a: &Args) -> Result<Vec<MatchForm>, Fail> {
    a.all("--match")
        .into_iter()
        .map(|text| {
            let bad = || usage(format!("--match takes JSON with {}", MATCH_FIELDS.join(", ")));
            let Ok(Value::Object(o)) = serde_json::from_str::<Value>(text) else {
                return Err(bad());
            };
            let mut m = MatchForm::default();
            for (k, v) in o {
                if !MATCH_FIELDS.contains(&k.as_str()) {
                    return Err(bad());
                }
                *m.field_mut(&k) = v.as_str().ok_or_else(bad)?.to_owned();
            }
            Ok(m)
        })
        .collect()
}

/// Apply `--key PATH=VALUE` to the form's keys.
fn set_keys(a: &Args, form: &mut ProfileForm) -> Result<(), Fail> {
    for pair in a.all("--key") {
        let (path, value) = pair
            .split_once('=')
            .ok_or_else(|| usage("--key takes PATH=VALUE"))?;
        match form.keys.iter_mut().find(|(p, _)| p == path) {
            Some(slot) => slot.1 = value.to_owned(),
            None => form.keys.push((path.to_owned(), value.to_owned())),
        }
    }
    Ok(())
}

fn find_profile(text: &str, name: &str) -> Result<(usize, Vec<ProfileEntry>), Fail> {
    let all = list_profiles(text);
    let i = all
        .iter()
        .position(|p| p.form.name == name)
        .ok_or_else(|| Fail::Error(format!("no profile `{name}` in the user file")))?;
    Ok((i, all))
}

pub fn profile_add(a: &Args) -> Res {
    let [name] = a.exactly()?;
    let mut form = ProfileForm {
        name: name.to_owned(),
        inherits: a.opt("--inherits").unwrap_or_default().to_owned(),
        sticky: a.flag("--sticky"),
        matches: matches(a)?,
        keys: Vec::new(),
    };
    set_keys(a, &mut form)?;
    let (user, text) = text();
    edit(a, &user, &text, &Op::ProfileSet(None, form, Vec::new()))
}

pub fn profile_set(a: &Args) -> Res {
    let [name] = a.exactly()?;
    let (user, text) = text();
    let (i, all) = find_profile(&text, name)?;
    let mut form = all[i].form.clone();
    if let Some(v) = a.opt("--inherits") {
        form.inherits = v.to_owned();
    }
    form.sticky = switch(a, "--sticky", form.sticky)?;
    let new = matches(a)?;
    if !new.is_empty() || a.flag("--no-match") {
        form.matches = new;
    }
    let removed: Vec<String> = a.all("--unset-key").into_iter().map(str::to_owned).collect();
    if let Some(k) = removed.iter().find(|k| !form.keys.iter().any(|(p, _)| p == *k)) {
        return Err(Fail::Error(format!("the profile does not set `{k}`")));
    }
    form.keys.retain(|(p, _)| !removed.contains(p));
    set_keys(a, &mut form)?;
    edit(a, &user, &text, &Op::ProfileSet(Some(i), form, removed))
}

pub fn profile_rm(a: &Args) -> Res {
    let [name] = a.exactly()?;
    let (user, text) = text();
    let (i, _) = find_profile(&text, name)?;
    edit(a, &user, &text, &Op::ProfileRemove(i))
}

pub fn profile_mv(a: &Args) -> Res {
    let [name, way] = a.exactly()?;
    let down = direction(way)?;
    let (user, text) = text();
    let (i, all) = find_profile(&text, name)?;
    if !term_edit::can_move_profile(&all, i, down) {
        return Err(Fail::Error(
            "cannot move there: the end of the list, or a parent is declared before its child".into(),
        ));
    }
    edit(a, &user, &text, &Op::ProfileMove(i, down))
}

// ---- open with -------------------------------------------------------------

pub fn open_list(a: &Args) -> Res {
    a.exactly::<0>()?;
    let rules: Vec<Value> = term_open::list(&text().1)
        .iter()
        .map(|r| json!({"mime": r.mime, "handler": r.handler, "placement": r.placement}))
        .collect();
    data(json!({ "rules": rules }))
}

pub fn open_apps(a: &Args) -> Res {
    if a.pos.len() > 1 {
        return Err(usage("apps takes at most one MIME type"));
    }
    let apps: Vec<Value> = term_open::installed()
        .iter()
        .filter(|app| a.pos.first().is_none_or(|m| term_open::declares(&app.mimes, m)))
        .map(|app| json!({"id": app.id, "name": app.name, "mimes": app.mimes}))
        .collect();
    data(json!({ "apps": apps }))
}

/// Check `rule` as the form does, then make the edit `old` to `rule`.
fn open_edit(a: &Args, old: Option<&str>, rule: Option<&Rule>) -> Res {
    let (user, text) = text();
    if let Some(why) = term_open::stale(&text, old, rule) {
        return Err(Fail::Error(why));
    }
    if let Some(r) = rule {
        if !r.placement.is_empty() && !OPEN_TERMINAL_HANDLERS.contains(&r.handler.as_str()) {
            return Err(Fail::Error(
                "only apoth-icat and apoth-play take a placement".into(),
            ));
        }
        let taken: Vec<String> = term_open::list(&text)
            .iter()
            .map(|x| x.mime.trim().to_ascii_lowercase())
            .filter(|m| old.is_none_or(|o| !o.eq_ignore_ascii_case(m)))
            .collect();
        if let Some(why) = r.problem(&taken) {
            return Err(Fail::Error(why));
        }
    }
    let new = term_open::edited(&text, old, rule)?;
    finish(a, &user, &text, &new)
}

/// The file's own spelling of the rule for `mime`.
fn find_open(mime: &str) -> Result<Rule, Fail> {
    term_open::list(&text().1)
        .into_iter()
        .find(|r| r.mime.eq_ignore_ascii_case(mime))
        .ok_or_else(|| Fail::Error(format!("no rule for {mime}")))
}

pub fn open_add(a: &Args) -> Res {
    if !(2..=3).contains(&a.pos.len()) {
        return Err(usage("add takes MIME HANDLER [PLACEMENT]"));
    }
    let rule = Rule {
        mime: a.pos[0].clone(),
        handler: a.pos[1].clone(),
        placement: a.pos.get(2).cloned().unwrap_or_default(),
    };
    open_edit(a, None, Some(&rule))
}

pub fn open_set(a: &Args) -> Res {
    let [mime] = a.exactly()?;
    let old = find_open(mime)?;
    let mut rule = old.clone();
    if let Some(v) = a.opt("--mime") {
        rule.mime = v.to_owned();
    }
    if let Some(v) = a.opt("--handler") {
        // As the form: a handler that takes no placement drops it.
        if !OPEN_TERMINAL_HANDLERS.contains(&v) {
            rule.placement.clear();
        }
        rule.handler = v.to_owned();
    }
    if let Some(v) = a.opt("--placement") {
        rule.placement = v.to_owned();
    }
    open_edit(a, Some(&old.mime), Some(&rule))
}

pub fn open_rm(a: &Args) -> Res {
    let [mime] = a.exactly()?;
    let old = find_open(mime)?;
    open_edit(a, Some(&old.mime), None)
}

// ---- plain keys ------------------------------------------------------------

/// `apoth config VERB …`. `apoth` ignores `--dry-run` for these verbs, so a
/// dry run of a write is answered here and nothing is started.
fn apoth(a: &Args, verb: &str, writes: bool) -> Res {
    if a.pos.is_empty() {
        return Err(usage(format!("terminal {verb} needs a KEY")));
    }
    let mut argv = vec!["config".to_owned(), verb.to_owned()];
    argv.extend(a.pos.iter().cloned());
    if a.json {
        // Before any `--` the user passed.
        argv.insert(2, "--json".to_owned());
    }
    if writes && a.dry_run {
        argv.insert(0, "apoth".to_owned());
        return dry(json!({"would": "run", "argv": argv}));
    }
    let out = Command::new("apoth")
        .args(&argv)
        .output()
        .map_err(|e| format!("could not run apoth: {e}"))?;
    let stdout = String::from_utf8_lossy(&out.stdout).trim_end().to_owned();
    if !out.status.success() {
        let why = serde_json::from_str::<Value>(&stdout)
            .ok()
            .and_then(|v| v["error"].as_str().map(str::to_owned))
            .unwrap_or_else(|| String::from_utf8_lossy(&out.stderr).trim().to_owned());
        return Err(match out.status.code() {
            Some(2) => Fail::Usage(why),
            _ => Fail::Error(why),
        });
    }
    let json =
        serde_json::from_str::<Value>(&stdout).unwrap_or_else(|_| json!({"ok": true, "output": stdout}));
    Ok(crate::Out {
        json,
        text: Some(stdout),
    })
}

pub fn plain_get(a: &Args) -> Res {
    apoth(a, "get", false)
}

pub fn plain_set(a: &Args) -> Res {
    apoth(a, "set", true)
}

pub fn plain_unset(a: &Args) -> Res {
    apoth(a, "unset", true)
}

pub fn plain_add(a: &Args) -> Res {
    apoth(a, "add", true)
}

pub fn plain_remove(a: &Args) -> Res {
    apoth(a, "remove", true)
}
