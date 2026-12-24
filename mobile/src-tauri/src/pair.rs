//! Pairing from the app's side (PLAN-tablet-android.md, 10a): reach the computer,
//! trade the pairing code for a device token once a person approves on the
//! computer, keep the token. The page gets the computer's name and id, never the
//! token.

use crate::http::{self, Cancel};
use crate::store::{now, Addr, Computer, ComputerView, Store};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::net::{IpAddr, Ipv4Addr};
use std::time::Duration;

/// Where a connection may go over plain `ws://` / `http://`: this machine, a
/// private network, Tailscale. Anything else is refused, so a QR code cannot
/// point the app at a server on the internet.
pub fn allowed_host(addr: &str) -> bool {
    let Some((host, port)) = addr.rsplit_once(':') else { return false };
    if port.parse::<u16>().is_err() || addr.len() > 100 {
        return false;
    }
    let host = host.trim_matches(['[', ']']);
    if host == "localhost" || host.ends_with(".ts.net") {
        return host.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-');
    }
    match host.parse::<IpAddr>() {
        Ok(IpAddr::V4(ip)) => private_v4(ip),
        Ok(IpAddr::V6(ip)) => ip.is_loopback() || (ip.segments()[0] & 0xfe00) == 0xfc00 || (ip.segments()[0] & 0xffc0) == 0xfe80,
        Err(_) => false,
    }
}

fn private_v4(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    ip.is_loopback() || ip.is_private() || ip.is_link_local() || (o[0] == 100 && (64..128).contains(&o[1]))
}

/// "tailscale" for 100.64.0.0/10 and `.ts.net`, else "lan".
pub fn kind_of(addr: &str) -> &'static str {
    let host = addr.rsplit_once(':').map(|x| x.0).unwrap_or(addr);
    if host.ends_with(".ts.net") {
        return "tailscale";
    }
    match host.parse::<Ipv4Addr>() {
        Ok(ip) if ip.octets()[0] == 100 && (64..128).contains(&ip.octets()[1]) => "tailscale",
        _ => "lan",
    }
}

/// Must match playdown-remote (src/pairing.rs `confirm_code`): the six digits
/// both screens show.
pub fn confirm_code(code: &str, nonce: &str) -> String {
    let norm: String = code.chars().filter(|c| c.is_ascii_alphanumeric()).map(|c| c.to_ascii_uppercase()).collect();
    let h = Sha256::digest(format!("{norm}:{nonce}").as_bytes());
    format!("{:06}", u32::from_be_bytes([h[0], h[1], h[2], h[3]]) % 1_000_000)
}

fn nonce() -> String {
    use rand::RngCore;
    let mut b = [0u8; 16];
    rand::thread_rng().fill_bytes(&mut b);
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// `GET /info` on each address in turn; the first that answers.
fn reach(addrs: &[String]) -> Result<(String, Value), String> {
    let mut tried = Vec::new();
    for a in addrs {
        match http::request(a, "GET", "/info", None, Duration::from_secs(3), Duration::from_secs(4), None) {
            Ok(r) if r.status == 200 => {
                if let Ok(v) = serde_json::from_str::<Value>(&r.body) {
                    return Ok((a.clone(), v));
                }
                tried.push(a.clone());
            }
            _ => tried.push(a.clone()),
        }
    }
    Err(format!("unreachable:{}", tried.join(",")))
}

/// Everything `computer_pair` does except talking to the page. `progress` is
/// called with `waiting` (the digits to show) before the long wait.
pub fn pair(
    store: &Store,
    addrs: Vec<String>,
    code: &str,
    device_name: &str,
    platform: &str,
    cancel: &Cancel,
    progress: &dyn Fn(Value),
) -> Result<ComputerView, String> {
    if addrs.is_empty() || addrs.len() > 6 || !addrs.iter().all(|a| allowed_host(a)) {
        return Err("bad_address".into());
    }
    let (addr, info) = reach(&addrs)?;
    if info["proto"].as_u64().unwrap_or(0) < 2 {
        return Err("update_playdown".into());
    }
    if info["pairing"].as_bool() != Some(true) {
        // Nothing is open on the computer: the same answer as a bad code.
        return Err("invalid_or_expired".into());
    }
    let nonce = nonce();
    let confirm = confirm_code(code, &nonce);
    let name = info["name"].as_str().unwrap_or("Computer").to_string();
    progress(json!({ "stage": "waiting", "confirm": confirm, "addr": addr, "computerName": name, "kind": kind_of(&addr) }));

    let body = json!({ "code": code, "deviceName": device_name, "platform": platform, "nonce": nonce }).to_string();
    let r = http::request(&addr, "POST", "/pair", Some(&body), Duration::from_secs(4), Duration::from_secs(135), Some(cancel))
        .map_err(|e| if e == "timed out" { "timeout".to_string() } else { "cancelled_or_lost".to_string() })?;
    let v: Value = serde_json::from_str(&r.body).unwrap_or(Value::Null);
    if r.status != 200 {
        return Err(v["error"].as_str().unwrap_or("failed").to_string());
    }
    let (Some(token), Some(access)) = (v["token"].as_str(), v["access"].as_str()) else { return Err("failed".into()) };
    let computer = Computer {
        id: v["deviceId"].as_str().unwrap_or(&nonce).to_string(),
        name: v["computerName"].as_str().unwrap_or(&name).to_string(),
        addrs: addrs.iter().map(|a| Addr { addr: a.clone(), kind: kind_of(a).into() }).collect(),
        token: token.to_string(),
        access: access.to_string(),
        added: now(),
    };
    store.add(computer)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_local_private_and_tailscale_hosts_are_allowed() {
        for ok in ["127.0.0.1:7423", "10.0.2.2:7433", "192.168.1.20:7423", "172.16.0.5:80", "100.88.14.7:7423", "100.127.255.1:1", "mac.tail1234.ts.net:7423", "localhost:7423", "169.254.1.1:80", "[::1]:7423", "[fd00::1]:7423"] {
            assert!(allowed_host(ok), "{ok}");
        }
        for bad in ["8.8.8.8:7423", "100.128.0.1:7423", "172.32.0.1:80", "example.com:7423", "evil.ts.net.example.com:80", "192.168.1.20", "192.168.1.20:notaport", "", ":7423", "foo bar.ts.net:80", "[2001:db8::1]:80"] {
            assert!(!allowed_host(bad), "{bad}");
        }
    }

    #[test]
    fn address_kinds() {
        assert_eq!(kind_of("100.88.14.7:7423"), "tailscale");
        assert_eq!(kind_of("mac.tail1234.ts.net:7423"), "tailscale");
        assert_eq!(kind_of("192.168.1.20:7423"), "lan");
        assert_eq!(kind_of("10.0.2.2:7433"), "lan");
    }

    /// The same vector playdown-remote's own test uses: both ends must agree.
    #[test]
    fn the_confirmation_digits_match_the_companion() {
        // Fixed vector, also asserted in playdown-remote: sha256("K7Q29XMF:nonce-a")
        // first four bytes, big-endian, mod 1e6.
        let a = confirm_code("K7Q2-9XMF", "nonce-a");
        assert_eq!(a, "129724");
        assert_eq!(a, confirm_code(" k7q29xmf ", "nonce-a"));
        assert_ne!(a, confirm_code("K7Q2-9XMF", "nonce-b"));
        // The vector in playdown-remote's README ("For apps").
        assert_eq!(confirm_code("K7Q2-9XMF", "0123456789abcdef0123456789abcdef"), "302636");
    }
}
