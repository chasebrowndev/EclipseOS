// SPDX-License-Identifier: AGPL-3.0-only
//! The control-socket connection, and the two failures every DE app renders
//! the same way: `DENIED (-32000)` and a config error.

use ec_ipc::{Client, Error, EventKind};
use serde_json::{json, Value};

/// A failure worth showing the user. Anything the app can retry silently does
/// not become one of these.
#[derive(Debug, Clone, PartialEq)]
pub enum Problem {
    /// `-32000`. The message carries `{"file","path","reason"}` for a config
    /// write; anything else is shown verbatim.
    Denied { path: Option<String>, reason: String },
    /// The `ConfigError` shape: a parse or validation failure with a position.
    Config {
        file: String,
        line: u64,
        col: u64,
        message: String,
    },
    /// The socket is gone. The client must be rebuilt.
    Disconnected(String),
    /// Everything else.
    Other(String),
    /// This app refused the input itself, before asking the compositor
    /// anything. Nothing was written.
    Refused { headline: String, detail: String },
}

impl Problem {
    /// Short line for the banner.
    pub fn headline(&self) -> String {
        match self {
            Problem::Denied { path: Some(p), .. } => format!("DENIED  {p}"),
            Problem::Denied { path: None, .. } => "DENIED".into(),
            Problem::Config { file, line, col, .. } if !file.is_empty() => {
                format!("{file}:{line}:{col}")
            }
            Problem::Config { .. } => "invalid value".into(),
            Problem::Disconnected(_) => "the compositor closed the socket".into(),
            Problem::Other(_) => "the compositor rejected that".into(),
            Problem::Refused { headline, .. } => headline.clone(),
        }
    }

    /// A picture this page refused to send, with the refusal's own words.
    pub fn picture_refused(detail: String) -> Self {
        Problem::Refused {
            headline: "Not a picture this page can read".into(),
            detail,
        }
    }

    /// Whether the app itself refused (so the banner may float, not push).
    pub fn is_local(&self) -> bool {
        matches!(self, Problem::Refused { .. })
    }

    pub fn detail(&self) -> &str {
        match self {
            Problem::Denied { reason, .. } => reason,
            Problem::Config { message, .. } => message,
            Problem::Disconnected(m) | Problem::Other(m) => m,
            Problem::Refused { detail, .. } => detail,
        }
    }

    /// `RpcError::denied` packs JSON into the message; a denial that does not
    /// is still a denial and is shown as one.
    fn from_denied(message: &str) -> Self {
        match serde_json::from_str::<Value>(message) {
            Ok(v) if v.is_object() => Problem::Denied {
                path: v.get("path").and_then(Value::as_str).map(str::to_owned),
                reason: v
                    .get("reason")
                    .and_then(Value::as_str)
                    .unwrap_or("edit requires the policy editor")
                    .to_owned(),
            },
            _ => Problem::Denied {
                path: None,
                reason: message.to_owned(),
            },
        }
    }

    /// The `ConfigError` object shape shared by `validate_config` and the
    /// `config-error` event.
    pub fn from_config_error(v: &Value) -> Self {
        Problem::Config {
            file: v
                .get("file")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            line: v.get("line").and_then(Value::as_u64).unwrap_or(0),
            col: v.get("col").and_then(Value::as_u64).unwrap_or(0),
            message: v
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("invalid")
                .to_owned(),
        }
    }

    fn from_error(e: Error) -> Self {
        match e {
            Error::Rpc {
                code: -32000,
                message,
            } => Self::from_denied(&message),
            Error::Rpc { message, .. } => Problem::Other(message),
            Error::Connect(m) => Problem::Disconnected(m),
            Error::Io(e) => Problem::Disconnected(e.to_string()),
            Error::Protocol(m) => Problem::Other(m),
        }
    }
}

/// The socket, plus whatever went wrong reaching it. The app stays up with no
/// compositor so the failure is visible rather than a window that never opens.
pub struct Conn {
    client: Option<Client>,
    pub problem: Option<Problem>,
    /// `get_config.animations` from the last [`Conn::load_schema`]: every
    /// event resolved by the compositor, so the Animations page never
    /// expands the live preset itself. `Null` until a reply carries one.
    pub animations: Value,
    /// `get_config.collections` from the last [`Conn::load_schema`]: the
    /// wallpaper overrides and the widget blocks, as the compositor lists
    /// them. `Null` until a reply carries it.
    pub collections: Value,
}

impl Default for Conn {
    fn default() -> Self {
        Self::new()
    }
}

impl Conn {
    pub fn new() -> Self {
        let mut conn = Conn {
            client: None,
            problem: None,
            animations: Value::Null,
            collections: Value::Null,
        };
        conn.reconnect();
        conn
    }

    pub fn reconnect(&mut self) {
        match ec_ipc::Client::connect() {
            Ok(mut client) => {
                // Output hot-plug (COMP-03), config errors from someone else
                // editing the file under us, and a live reload succeeding
                // (BLUR-06's glass radius rides on the last one) all land as
                // events.
                let _ = client.subscribe(&[EventKind::Output, EventKind::ConfigError, EventKind::Config]);
                self.client = Some(client);
                self.problem = None;
            }
            Err(e) => {
                self.client = None;
                self.problem = Some(Problem::from_error(e));
            }
        }
    }

    pub fn is_connected(&self) -> bool {
        self.client.is_some()
    }

    /// One blocking call. A dropped socket clears the client so the next
    /// interaction reconnects instead of failing forever.
    pub fn call(&mut self, method: &str, params: Value) -> Result<Value, Problem> {
        self.call_coded(method, params).map_err(|(_, problem)| problem)
    }

    /// [`Conn::call`], keeping the JSON-RPC code of a refusal. `None` is a
    /// failure with no code (no socket, a dropped one, a malformed reply).
    /// A page that must tell an older compositor from a refusal reads the
    /// code; everything else takes the [`Problem`].
    pub fn call_coded(&mut self, method: &str, params: Value) -> Result<Value, (Option<i32>, Problem)> {
        let Some(client) = self.client.as_mut() else {
            let problem = self
                .problem
                .clone()
                .unwrap_or_else(|| Problem::Disconnected("not connected".into()));
            return Err((None, problem));
        };
        match client.call(method, params) {
            Ok(v) => Ok(v),
            Err(e) => {
                let code = match &e {
                    Error::Rpc { code, .. } => Some(*code),
                    _ => None,
                };
                let problem = Problem::from_error(e);
                if matches!(problem, Problem::Disconnected(_)) {
                    self.client = None;
                }
                Err((code, problem))
            }
        }
    }

    /// Drain whatever the compositor has pushed since the last poll.
    pub fn drain_events(&mut self) -> Vec<ec_ipc::Event> {
        let mut out = Vec::new();
        let Some(client) = self.client.as_mut() else {
            return out;
        };
        loop {
            match client.poll_event() {
                Ok(Some(ev)) => out.push(ev),
                Ok(None) => break,
                Err(e) => {
                    let problem = Problem::from_error(e);
                    if matches!(problem, Problem::Disconnected(_)) {
                        self.client = None;
                    }
                    self.problem = Some(problem);
                    break;
                }
            }
        }
        out
    }

    /// Every schema row for `abyss.kdl` *and* `policy.kdl` — the policy rows
    /// come back unreadable but present, and this app shows them locked rather
    /// than pretending the setting does not exist.
    pub fn load_schema(&mut self) -> Result<Vec<crate::schema::Row>, Problem> {
        let reply = self.call("get_config", json!({ "schema": true }))?;
        self.animations = reply.get("animations").cloned().unwrap_or(Value::Null);
        self.collections = reply.get("collections").cloned().unwrap_or(Value::Null);
        Ok(crate::schema::parse_keys(&reply))
    }

    /// Check a value without writing it. `valid: false` carries the same error
    /// objects the config file itself produces.
    pub fn validate(&mut self, path: &str, value: Value) -> Result<(), Problem> {
        let reply = self.call(
            "validate_config",
            json!({ "file": "abyss", "path": path, "value": value }),
        )?;
        if reply.get("valid").and_then(Value::as_bool) == Some(true) {
            return Ok(());
        }
        let first = reply
            .get("errors")
            .and_then(Value::as_array)
            .and_then(|e| e.first());
        Err(match first {
            Some(v) => Problem::from_config_error(v),
            None => Problem::Other("the value was rejected".into()),
        })
    }

    /// The compositor's live glass-corner radius (`decoration.rounding`,
    /// BLUR-06). `None` on any failure — no connection, no such key — so the
    /// caller keeps whatever value it already had.
    pub fn glass_radius(&mut self) -> Option<f32> {
        let client = self.client.as_mut()?;
        ec_ui::ipc::fetch_config_radius(client, "decoration.rounding")
    }

    /// Whether the compositor's blur is on (`decoration.blur.mode`). `None`
    /// on any failure, so the caller keeps whatever value it already had.
    pub fn blur(&mut self) -> Option<bool> {
        let client = self.client.as_mut()?;
        ec_ui::ipc::fetch_blur(client)
    }

    /// Whether a card is hairline-only: `decoration.blur.mode` is `off` or
    /// `blur`. `glass` and `frost` keep the glass panel. `None` on any failure.
    pub fn hairline_cards(&mut self) -> Option<bool> {
        let client = self.client.as_mut()?;
        let reply = client
            .call("get_config", json!({ "path": "decoration.blur.mode" }))
            .ok()?;
        let mode = reply.get("keys")?.as_array()?.first()?.get("value")?.as_str()?;
        Some(matches!(mode, "off" | "blur"))
    }

    /// Read `decoration.surface.*` into the shared surface values
    /// ([`ec_ui::surface`]). `false`, with the last values kept, on any failure.
    pub fn sync_surface(&mut self) -> bool {
        self.client.as_mut().is_some_and(ec_ui::ipc::sync_surface)
    }

    /// Write one scalar. Returns whether the change needs a restart to apply.
    pub fn set(&mut self, path: &str, value: Value) -> Result<bool, Problem> {
        let reply = self.call("set_config_value", json!({ "path": path, "value": value }))?;
        Ok(reply
            .get("restart_required")
            .and_then(Value::as_bool)
            .unwrap_or(false))
    }

    /// Write several scalars from one file as one commit (`null` removes a
    /// key). All or nothing: one config event, never a half-applied change.
    /// Returns whether any of them needs a restart to apply.
    pub fn set_many(&mut self, edits: &[(String, Value)]) -> Result<bool, Problem> {
        let edits: Vec<Value> = edits
            .iter()
            .map(|(path, value)| json!({ "path": path, "value": value }))
            .collect();
        let reply = self.call("set_config_values", json!({ "edits": edits }))?;
        Ok(reply
            .get("restart_required")
            .and_then(Value::as_bool)
            .unwrap_or(false))
    }

    /// Every `widget` block in `abyss.kdl`, in file order (ADR 0065).
    pub fn widgets(&mut self) -> Result<Vec<ec_ipc::Widget>, Problem> {
        let client = self
            .client
            .as_mut()
            .ok_or_else(|| Problem::Disconnected("not connected".into()))?;
        client.widgets().map_err(Problem::from_error)
    }

    /// Installed add-ons and the abyss hooks they turn on (ADR 0066).
    pub fn addons(&mut self) -> Result<ec_ipc::Addons, Problem> {
        let client = self
            .client
            .as_mut()
            .ok_or_else(|| Problem::Disconnected("not connected".into()))?;
        client.addons().map_err(Problem::from_error)
    }

    /// Every widget's approval state, withheld ones included (ADR 0067).
    pub fn widget_statuses(&mut self) -> Result<Vec<ec_ipc::WidgetStatus>, Problem> {
        let client = self
            .client
            .as_mut()
            .ok_or_else(|| Problem::Disconnected("not connected".into()))?;
        client.widget_statuses().map_err(Problem::from_error)
    }

    /// Ask the compositor to show a withheld widget's approval prompt again.
    /// Carries no answer: the owner gives that on the compositor's own
    /// surface. `false` when the prompt is already queued or on screen.
    pub fn review_widget(&mut self, name: &str) -> Result<bool, Problem> {
        let client = self
            .client
            .as_mut()
            .ok_or_else(|| Problem::Disconnected("not connected".into()))?;
        client.review_widget(name).map_err(Problem::from_error)
    }

    /// One `set_config_collection` write on the widget collection. A dry run
    /// answers `valid: false` with positioned errors rather than failing.
    pub fn widget_write(
        &mut self,
        op: &ec_ipc::WidgetOp<'_>,
        dry_run: bool,
    ) -> Result<ec_ipc::WriteResult, Problem> {
        let client = self
            .client
            .as_mut()
            .ok_or_else(|| Problem::Disconnected("not connected".into()))?;
        client.widget_write(op, dry_run).map_err(|e| {
            let problem = Problem::from_error(e);
            if matches!(problem, Problem::Disconnected(_)) {
                self.client = None;
            }
            problem
        })
    }
}

#[cfg(test)]
mod refusal_tests {
    use super::*;

    #[test]
    fn a_local_refusal_names_itself_and_floats() {
        let p = Problem::picture_refused(
            "a.txt is not a PNG or JPEG the page can read. Nothing was changed.".into(),
        );
        assert_eq!(p.headline(), "Not a picture this page can read");
        assert!(p.detail().starts_with("a.txt is not"));
        assert!(p.is_local());
        assert!(!Problem::Other("x".into()).is_local());
    }
}
