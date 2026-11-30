// SPDX-License-Identifier: AGPL-3.0-only
//! The little the gateway asks of the `tailscale` CLI (ADR 0133). Tailscale is never a
//! package dependency; when it is missing the helpers say so and point at its own docs.

use std::process::{Command, Stdio};

use serde_json::Value;

pub(crate) const INSTALL_URL: &str = "https://tailscale.com/kb/1017/install";
pub(crate) const DOWNLOAD_URL: &str = "https://tailscale.com/download";

fn run(args: &[&str]) -> Result<String, String> {
    let out = Command::new("tailscale")
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::piped())
        .output()
        .map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                "tailscale is not installed".to_owned()
            } else {
                format!("cannot run tailscale: {e}")
            }
        })?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_owned());
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

pub(crate) fn installed() -> bool {
    !matches!(run(&["version"]), Err(e) if e == "tailscale is not installed")
}

#[derive(Debug)]
pub(crate) struct Me {
    pub(crate) login: String,
    /// The MagicDNS name without the trailing dot.
    pub(crate) dns_name: String,
}

/// Parse `tailscale status --json`: this node's owner login and MagicDNS name, and whether
/// the backend is running.
pub(crate) fn parse_me(v: &Value) -> Result<Me, String> {
    if v.get("BackendState").and_then(Value::as_str) != Some("Running") {
        return Err("tailscale is installed but not connected: run `tailscale up`".to_owned());
    }
    let me = v.get("Self").ok_or("no Self in tailscale status")?;
    let uid = me
        .get("UserID")
        .and_then(Value::as_u64)
        .ok_or("this node has no user (a tagged node cannot use the login allowlist)")?;
    let login = v
        .get("User")
        .and_then(|u| u.get(uid.to_string()))
        .and_then(|u| u.get("LoginName"))
        .and_then(Value::as_str)
        .ok_or("cannot read this node's login")?;
    let dns = me
        .get("DNSName")
        .and_then(Value::as_str)
        .map(|d| d.trim_end_matches('.'))
        .filter(|d| !d.is_empty())
        .ok_or("MagicDNS is off: enable it (and HTTPS certificates) in the admin console")?;
    Ok(Me {
        login: login.to_owned(),
        dns_name: dns.to_owned(),
    })
}

pub(crate) fn me() -> Result<Me, String> {
    let out = run(&["status", "--json"])?;
    let v: Value = serde_json::from_str(&out).map_err(|e| format!("bad tailscale status: {e}"))?;
    parse_me(&v)
}

/// Whether any `serve` entry is exposed to the public internet (Funnel).
pub(crate) fn funnel_in(v: &Value) -> bool {
    v.get("AllowFunnel")
        .and_then(Value::as_object)
        .is_some_and(|m| m.values().any(|x| x.as_bool() == Some(true)))
}

/// Funnel is on for this node. A missing or stopped tailscale exposes nothing, so it is not.
pub(crate) fn funnel_on() -> bool {
    run(&["serve", "status", "--json"])
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .is_some_and(|v| funnel_in(&v))
}

/// The HTTPS ports `serve` already answers on (`TCP` entries with `HTTPS: true`).
pub(crate) fn https_ports_in(v: &Value) -> Vec<u16> {
    let mut ports: Vec<u16> = v
        .get("TCP")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter(|(_, e)| e.get("HTTPS").and_then(Value::as_bool) == Some(true))
        .filter_map(|(p, _)| p.parse().ok())
        .collect();
    ports.sort_unstable();
    ports
}

/// The HTTPS port whose handlers already proxy to `sock`: our own earlier setup.
pub(crate) fn our_port_in(v: &Value, sock: &str) -> Option<u16> {
    let want = format!("unix:{sock}");
    v.get("Web")?.as_object()?.iter().find_map(|(hostport, w)| {
        let ours = w
            .get("Handlers")
            .and_then(Value::as_object)?
            .values()
            .any(|h| h.get("Proxy").and_then(Value::as_str) == Some(want.as_str()));
        if ours {
            hostport.rsplit_once(':')?.1.parse().ok()
        } else {
            None
        }
    })
}

/// Where to serve the page: the port we already own, else 443 when free, else the first free
/// port from 8443. Another site on the tailnet name must never be replaced.
pub(crate) fn pick_port(v: &Value, sock: &str) -> u16 {
    if let Some(p) = our_port_in(v, sock) {
        return p;
    }
    let taken = https_ports_in(v);
    std::iter::once(443)
        .chain(8443..8500)
        .find(|p| !taken.contains(p))
        .unwrap_or(8443)
}

/// What `tailscale serve` serves now, as JSON; `Null` when nothing is or tailscale is absent.
pub(crate) fn serve_state() -> Value {
    run(&["serve", "status", "--json"])
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or(Value::Null)
}

/// `tailscale serve --bg --https=PORT unix:PATH`.
pub(crate) fn serve_socket(path: &std::path::Path, port: u16) -> Result<(), String> {
    run(&[
        "serve",
        "--bg",
        &format!("--https={port}"),
        &format!("unix:{}", path.display()),
    ])
    .map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn serve(port: &str, proxy: &str) -> Value {
        json!({
            "TCP": {port: {"HTTPS": true}},
            "Web": {format!("h.ts.net:{port}"): {"Handlers": {"/": {"Proxy": proxy}}}}
        })
    }

    #[test]
    fn a_free_443_is_used_and_a_taken_one_is_never_replaced() {
        const SOCK: &str = "/run/user/1000/eclipse/remote-shell.sock";
        assert_eq!(pick_port(&Value::Null, SOCK), 443);
        assert_eq!(pick_port(&json!({}), SOCK), 443);
        // Another site owns 443 (mainframe's real state): leave it alone, take 8443.
        let other = serve("443", "http://127.0.0.1:8080");
        assert_eq!(https_ports_in(&other), vec![443]);
        assert_eq!(pick_port(&other, SOCK), 8443);
        // Our own earlier setup: reuse it, on whichever port it has.
        assert_eq!(pick_port(&serve("443", &format!("unix:{SOCK}")), SOCK), 443);
        assert_eq!(
            pick_port(&serve("8443", &format!("unix:{SOCK}")), SOCK),
            8443
        );
        // 443 and 8443 both taken by others: the next one.
        let mut two = serve("443", "http://127.0.0.1:8080");
        two["TCP"]["8443"] = json!({"HTTPS": true});
        assert_eq!(pick_port(&two, SOCK), 8444);
        // A plain TCP forward does not take an HTTPS port.
        assert_eq!(
            pick_port(
                &json!({"TCP": {"443": {"TCPForward": "127.0.0.1:22"}}}),
                SOCK
            ),
            443
        );
    }

    #[test]
    fn me_comes_from_self_and_the_user_table() {
        let v = json!({
            "BackendState": "Running",
            "Self": {"UserID": 42, "DNSName": "framework.tail1234.ts.net."},
            "User": {"42": {"LoginName": "me@example.com"}},
        });
        let m = parse_me(&v).unwrap();
        assert_eq!(m.login, "me@example.com");
        assert_eq!(m.dns_name, "framework.tail1234.ts.net");
    }

    #[test]
    fn a_stopped_tagged_or_nameless_node_is_explained() {
        let stopped = json!({"BackendState": "Stopped"});
        assert!(parse_me(&stopped).unwrap_err().contains("tailscale up"));
        let tagged = json!({"BackendState": "Running", "Self": {"DNSName": "x.ts.net."}});
        assert!(parse_me(&tagged).unwrap_err().contains("tagged"));
        let nameless = json!({
            "BackendState": "Running",
            "Self": {"UserID": 1, "DNSName": ""},
            "User": {"1": {"LoginName": "a@b"}},
        });
        assert!(parse_me(&nameless).unwrap_err().contains("MagicDNS"));
    }

    #[test]
    fn funnel_is_any_public_entry() {
        assert!(funnel_in(&json!({"AllowFunnel": {"h.ts.net:443": true}})));
        assert!(!funnel_in(&json!({"AllowFunnel": {"h.ts.net:443": false}})));
        assert!(!funnel_in(&json!({"TCP": {"443": {"HTTPS": true}}})));
        assert!(!funnel_in(&json!({})));
    }
}
