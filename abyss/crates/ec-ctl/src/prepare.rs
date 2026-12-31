// SPDX-License-Identifier: AGPL-3.0-only
//! The requests that need a read first: typing `config set` words against the
//! schema, editing a list by item, merging a wallpaper override, and naming an
//! output by connector. The reads are plain calls; the decisions are pure.

use serde_json::{json, Value};

/// A method name beginning with `@` is one of these, not a socket method.
pub const LIST_EDIT: &str = "@list_edit";
pub const WALLPAPER_SET: &str = "@wallpaper_set";

/// What to do once the reads are in.
#[derive(Debug, PartialEq)]
pub enum Ready {
    Send(String, Value),
    /// Nothing to write; this is the answer.
    Done(Value),
}

#[derive(Debug, PartialEq)]
pub enum Failure {
    /// The command line was wrong (exit 2).
    Usage(String),
    /// The compositor or the data refused (exit 1).
    Refused(String),
}

pub type Rpc<'a> = dyn FnMut(&str, Value) -> Result<Value, String> + 'a;

/// Turn the parsed request into the one to send, reading what it needs.
pub fn prepare(method: String, params: Value, rpc: &mut Rpc) -> Result<Ready, Failure> {
    let refused = Failure::Refused;
    match method.as_str() {
        "set_config_value" | "set_config_values" => {
            let mut params = params;
            if has_text(&params) {
                let schema = rpc("get_config", json!({"schema": true})).map_err(refused)?;
                type_values(&mut params, &schema).map_err(Failure::Usage)?;
            }
            Ok(Ready::Send(method, params))
        }
        LIST_EDIT => {
            let path = params["path"].as_str().unwrap_or_default().to_owned();
            let reply = rpc("get_config", json!({"schema": true, "path": path})).map_err(refused)?;
            list_edit(&reply, &params)
        }
        WALLPAPER_SET => {
            let reply = rpc("get_config", json!({"file": "abyss"})).map_err(refused)?;
            Ok(Ready::Send(
                "set_config_collection".into(),
                merge_wallpaper(&reply, &params),
            ))
        }
        "set_output" | "calibrate_output" if params["output"].is_string() => {
            let outputs = rpc("get_outputs", json!({"all": true})).map_err(refused)?;
            let mut params = params;
            let want = params["output"].as_str().unwrap_or_default();
            params["output"] = json!(output_id(&outputs, want).map_err(refused)?);
            Ok(Ready::Send(method, params))
        }
        _ => Ok(Ready::Send(method, params)),
    }
}

/// Whether any value is still a shell word, to be typed.
fn has_text(params: &Value) -> bool {
    params["value"].is_string()
        || params["edits"]
            .as_array()
            .is_some_and(|e| e.iter().any(|e| e["value"].is_string()))
}

fn row<'a>(reply: &'a Value, path: &str) -> Option<&'a Value> {
    reply["keys"].as_array()?.iter().find(|r| r["path"] == path)
}

/// One shell word as the JSON a key of type `ty` takes. A word that does not
/// parse stays a string, so the compositor's own message (with the range or
/// the allowed values) is the one the human reads.
pub fn convert(path: &str, ty: &str, raw: &str) -> Result<Value, String> {
    let as_is = || json!(raw);
    Ok(match ty {
        "bool" => match raw {
            "true" => json!(true),
            "false" => json!(false),
            _ => as_is(),
        },
        "int" => raw.parse::<i64>().map_or_else(|_| as_is(), |n| json!(n)),
        "float" => match raw.parse::<f64>() {
            Ok(f) if f.is_finite() => json!(f),
            _ => as_is(),
        },
        "string-list" => match serde_json::from_str::<Vec<String>>(raw) {
            Ok(list) => json!(list),
            Err(_) => {
                return Err(format!(
                    "{path} is a list: pass a JSON array of strings, {path}='[\"a\",\"b\"]' \
                     ({path}='[]' empties it), or use `ec-ctl config add|remove {path} ITEM...`"
                ))
            }
        },
        _ => as_is(),
    })
}

/// Replace the string values of a `set_config_value(s)` request by typed
/// ones. An unknown key is left alone for the compositor to name.
pub fn type_values(params: &mut Value, schema: &Value) -> Result<(), String> {
    let one = |edit: &mut Value| -> Result<(), String> {
        let (Some(path), Some(raw)) = (edit["path"].as_str(), edit["value"].as_str()) else {
            return Ok(());
        };
        let Some(ty) = row(schema, path).and_then(|r| r["type"].as_str()) else {
            return Ok(());
        };
        let typed = convert(path, ty, raw)?;
        edit["value"] = typed;
        Ok(())
    };
    match params.get_mut("edits").and_then(Value::as_array_mut) {
        Some(edits) => edits.iter_mut().try_for_each(one),
        None => one(params),
    }
}

/// `config add|remove`: `{path, items, add, dry_run}` against the key's row.
pub fn list_edit(reply: &Value, params: &Value) -> Result<Ready, Failure> {
    let path = params["path"].as_str().unwrap_or_default();
    let r = row(reply, path).ok_or_else(|| Failure::Refused(format!("no such setting: {path}")))?;
    if r["type"] != "string-list" {
        return Err(Failure::Usage(format!(
            "{path} is not a list (type {}); use `ec-ctl config set {path}=VALUE`",
            r["type"].as_str().unwrap_or("unknown")
        )));
    }
    let Some(current) = r["value"].as_array() else {
        return Err(Failure::Refused(format!(
            "{path} is unset, unreadable or awaiting approval, so there is no list to edit; \
             write it whole with `ec-ctl config set {path}='[...]'`"
        )));
    };
    let items = params["items"].as_array().cloned().unwrap_or_default();
    let mut next = current.clone();
    if params["add"] == true {
        for item in items {
            if !next.contains(&item) {
                next.push(item);
            }
        }
    } else {
        next.retain(|v| !items.contains(v));
    }
    if &next == current {
        return Ok(Ready::Done(json!({
            "applied": false, "unchanged": true, "valid": true, "value": current,
        })));
    }
    Ok(Ready::Send(
        "set_config_value".into(),
        json!({"path": path, "value": next, "dry_run": params["dry_run"]}),
    ))
}

/// `config wallpaper set`: `{name, changes: {key: string|null}, dry_run}` over
/// the block(s) already in the file. An upsert replaces the whole block, so
/// every key is sent; nothing left in it is a removal (as `ec-settings` does).
pub fn merge_wallpaper(reply: &Value, params: &Value) -> Value {
    let name = &params["name"];
    let mut entry = json!({"path": null, "mode": null, "color": null});
    // A later block of the same name wins key by key.
    for block in reply["collections"]["wallpaper.output"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|b| &b["output"] == name)
    {
        for key in ["path", "mode", "color"] {
            if !block[key].is_null() {
                entry[key] = block[key].clone();
            }
        }
    }
    for (key, value) in params["changes"].as_object().into_iter().flatten() {
        entry[key.as_str()] = value.clone();
    }
    let mut out = json!({
        "collection": "wallpaper.output", "name": name, "dry_run": params["dry_run"],
    });
    if ["path", "mode", "color"].iter().all(|k| entry[*k].is_null()) {
        out["op"] = json!("remove");
    } else {
        out["op"] = json!("upsert");
        out["entry"] = entry;
    }
    out
}

/// The numeric id of the output whose connector is `name`.
pub fn output_id(outputs: &Value, name: &str) -> Result<u64, String> {
    let rows = outputs.as_array().map(Vec::as_slice).unwrap_or_default();
    rows.iter()
        .find(|o| o["name"] == name)
        .and_then(|o| o["id"].as_u64())
        .ok_or_else(|| {
            let have: Vec<&str> = rows.iter().filter_map(|o| o["name"].as_str()).collect();
            format!("no output named {name:?}; have: {}", have.join(", "))
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use ec_abyss_config::schema::{Ty, TABLE};

    fn schema(rows: &[(&str, &str, Value)]) -> Value {
        json!({"keys": rows.iter().map(|(p, t, v)| json!({"path": p, "type": t, "value": v})).collect::<Vec<_>>()})
    }

    #[test]
    fn words_are_typed_by_the_schema_not_guessed() {
        let s = schema(&[
            ("s", "string", json!("")),
            ("b", "bool", json!(false)),
            ("i", "int", json!(1)),
            ("f", "float", json!(1.0)),
        ]);
        let typed = |path: &str, raw: &str| {
            let mut p = json!({"path": path, "value": raw});
            type_values(&mut p, &s).unwrap();
            p["value"].clone()
        };
        assert_eq!(typed("s", "true"), json!("true"));
        assert_eq!(typed("s", "123"), json!("123"));
        assert_eq!(typed("b", "true"), json!(true));
        assert_eq!(typed("b", "yes"), json!("yes"));
        assert_eq!(typed("i", "12"), json!(12));
        assert_eq!(typed("f", "2"), json!(2.0));
        assert_eq!(typed("unknown.key", "1"), json!("1"));
        let mut p = json!({"edits": [{"path": "i", "value": "3"}, {"path": "s", "value": "3"}]});
        type_values(&mut p, &s).unwrap();
        assert_eq!(
            p["edits"],
            json!([{"path": "i", "value": 3}, {"path": "s", "value": "3"}])
        );
    }

    #[test]
    fn every_list_setting_takes_a_json_array() {
        let lists: Vec<&str> = TABLE
            .iter()
            .filter(|k| matches!(k.ty, Ty::StrList))
            .map(|k| k.path)
            .collect();
        for must in ["bar.pinned-apps", "bar.widgets.order", "bar.tray.pinned"] {
            assert!(lists.contains(&must), "{must}");
        }
        for path in lists {
            assert_eq!(
                convert(path, "string-list", r#"["a","b c"]"#),
                Ok(json!(["a", "b c"]))
            );
            assert_eq!(convert(path, "string-list", "[]"), Ok(json!([])));
            for bad in ["a", "a b", "[1]", "[a]", ""] {
                let e = convert(path, "string-list", bad).unwrap_err();
                assert!(e.contains(&format!("{path}='[")), "{e}");
            }
        }
    }

    #[test]
    fn list_add_and_remove_rewrite_the_whole_list() {
        let s = schema(&[
            ("l", "string-list", json!(["a", "b"])),
            ("u", "string-list", Value::Null),
            ("s", "string", json!("x")),
        ]);
        let edit = |path: &str, items: &[&str], add: bool| {
            list_edit(
                &s,
                &json!({"path": path, "items": items, "add": add, "dry_run": true}),
            )
        };
        let sent = |v: Value| {
            Ok(Ready::Send(
                "set_config_value".into(),
                json!({"path": "l", "value": v, "dry_run": true}),
            ))
        };
        assert_eq!(edit("l", &["c", "a", "c"], true), sent(json!(["a", "b", "c"])));
        assert_eq!(edit("l", &["a", "zz"], false), sent(json!(["b"])));
        assert!(matches!(edit("l", &["a"], true), Ok(Ready::Done(_))));
        assert!(matches!(edit("l", &["zz"], false), Ok(Ready::Done(_))));
        assert!(matches!(edit("u", &["a"], true), Err(Failure::Refused(_))));
        assert!(matches!(edit("s", &["a"], true), Err(Failure::Usage(_))));
        assert!(matches!(edit("nope", &["a"], true), Err(Failure::Refused(_))));
    }

    #[test]
    fn a_wallpaper_set_keeps_the_other_fields() {
        let reply = json!({"collections": {"wallpaper.output": [
            {"output": "DP-1", "path": "/a.png", "mode": null, "color": null},
            {"output": "DP-2", "path": "/z.png", "mode": "fit", "color": null},
            {"output": "DP-1", "path": null, "mode": "fit", "color": null},
        ]}});
        let merged = |name: &str, changes: Value| {
            merge_wallpaper(
                &reply,
                &json!({"name": name, "changes": changes, "dry_run": false}),
            )
        };
        assert_eq!(
            merged("DP-1", json!({"color": "#000000"})),
            json!({"collection": "wallpaper.output", "name": "DP-1", "op": "upsert", "dry_run": false,
                   "entry": {"path": "/a.png", "mode": "fit", "color": "#000000"}})
        );
        assert_eq!(
            merged("DP-2", json!({"path": null, "mode": null}))["op"],
            "remove"
        );
        assert_eq!(
            merged("DP-3", json!({"mode": "center"}))["entry"]["path"],
            Value::Null
        );
    }

    #[test]
    fn outputs_resolve_by_connector_name() {
        let o = json!([{"id": 4, "name": "eDP-1"}]);
        assert_eq!(output_id(&o, "eDP-1"), Ok(4));
        assert!(output_id(&o, "DP-9").unwrap_err().contains("eDP-1"));
    }

    #[test]
    fn only_shell_words_need_the_schema() {
        let mut calls = 0;
        let mut rpc = |_: &str, _: Value| {
            calls += 1;
            Ok(json!({"keys": []}))
        };
        let p = json!({"path": "night-light.enabled", "value": true});
        prepare("set_config_value".into(), p, &mut rpc).unwrap();
        let p = json!({"path": "a", "value": null});
        prepare("set_config_value".into(), p, &mut rpc).unwrap();
        assert_eq!(calls, 0);
    }
}
