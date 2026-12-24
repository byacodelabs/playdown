//! The computers this app has been paired with. The device token lives here, in
//! app-private storage, and never travels to the page: JavaScript only ever sees
//! `ComputerView` (no token). The page asks Rust to connect, and Rust adds the
//! token itself (link.rs).

use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::Mutex;

#[derive(Clone, Serialize, Deserialize, Debug, PartialEq, Eq)]
pub struct Addr {
    pub addr: String,
    pub kind: String,
}

#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct Computer {
    pub id: String,
    pub name: String,
    pub addrs: Vec<Addr>,
    pub token: String,
    pub access: String,
    pub added: u64,
}

/// A computer as the page sees it.
#[derive(Clone, Serialize, Debug)]
pub struct ComputerView {
    pub id: String,
    pub name: String,
    pub addrs: Vec<Addr>,
    pub access: String,
    pub added: u64,
}

impl Computer {
    pub fn view(&self) -> ComputerView {
        ComputerView { id: self.id.clone(), name: self.name.clone(), addrs: self.addrs.clone(), access: self.access.clone(), added: self.added }
    }
}

/// How tokens are protected at rest. On Android they are wrapped with a key
/// that lives in the hardware-backed Android Keystore and never leaves it, so a
/// copy of `computers.json` (a backup, a file-manager exploit) is useless.
#[derive(Clone, Copy)]
pub struct Sealer {
    pub seal: fn(&str) -> Option<String>,
    pub unseal: fn(&str) -> Option<String>,
}

pub const NO_SEAL: Sealer = Sealer { seal: |_| None, unseal: |_| None };
const PREFIX: &str = "sealed:";

pub struct Store {
    path: Option<PathBuf>,
    list: Mutex<Vec<Computer>>,
    sealer: Sealer,
}

pub fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

impl Store {
    pub fn load(path: Option<PathBuf>) -> Store {
        Store::load_with(path, NO_SEAL)
    }

    /// A token that cannot be unsealed (the key is gone: restored to another
    /// device, or the Keystore was reset) drops that computer: it has to be
    /// paired again, which is the safe outcome.
    pub fn load_with(path: Option<PathBuf>, sealer: Sealer) -> Store {
        let mut list = path
            .as_ref()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|t| serde_json::from_str::<Vec<Computer>>(&t).ok())
            .unwrap_or_default();
        let mut migrate = false;
        list.retain_mut(|c| match c.token.strip_prefix(PREFIX) {
            Some(boxed) => match (sealer.unseal)(boxed) {
                Some(t) => {
                    c.token = t;
                    true
                }
                None => false,
            },
            None => {
                migrate = true; // an older file with plain tokens
                true
            }
        });
        let s = Store { path, list: Mutex::new(list), sealer };
        if migrate {
            let l = s.list.lock().unwrap();
            let _ = s.save(&l);
        }
        s
    }

    fn save(&self, list: &[Computer]) -> Result<(), String> {
        let Some(path) = &self.path else { return Ok(()) };
        use std::io::Write;
        #[cfg(unix)]
        use std::os::unix::fs::OpenOptionsExt;
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let tmp = path.with_extension("json.tmp");
        let mut o = std::fs::OpenOptions::new();
        o.write(true).create(true).truncate(true);
        #[cfg(unix)]
        o.mode(0o600);
        let mut f = o.open(&tmp).map_err(|e| e.to_string())?;
        let sealed: Vec<Computer> = list
            .iter()
            .map(|c| {
                let mut c = c.clone();
                if let Some(b) = (self.sealer.seal)(&c.token) {
                    c.token = format!("{PREFIX}{b}");
                }
                c
            })
            .collect();
        f.write_all(serde_json::to_string(&sealed).map_err(|e| e.to_string())?.as_bytes()).map_err(|e| e.to_string())?;
        f.sync_all().map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, path).map_err(|e| e.to_string())
    }

    pub fn list(&self) -> Vec<ComputerView> {
        self.list.lock().unwrap().iter().map(Computer::view).collect()
    }

    pub fn get(&self, id: &str) -> Option<Computer> {
        self.list.lock().unwrap().iter().find(|c| c.id == id).cloned()
    }

    /// Add a computer. Pairing again with the same computer (same name and a
    /// shared address) replaces the old entry instead of listing it twice.
    pub fn add(&self, c: Computer) -> Result<ComputerView, String> {
        let mut l = self.list.lock().unwrap();
        l.retain(|o| !(o.name == c.name && o.addrs.iter().any(|a| c.addrs.contains(a))));
        let v = c.view();
        l.push(c);
        self.save(&l)?;
        Ok(v)
    }

    /// The computer's own answer (`hello.view_only`) is the truth about what
    /// this device may do: Settings on the computer can switch a device between
    /// full and look-only at any time. True when the stored value changed.
    pub fn set_access(&self, id: &str, access: &str) -> bool {
        let mut l = self.list.lock().unwrap();
        let Some(c) = l.iter_mut().find(|c| c.id == id) else { return false };
        if c.access == access {
            return false;
        }
        c.access = access.to_string();
        // Not saved => the next hello says it again; never fail a connection for it.
        let _ = self.save(&l);
        true
    }

    pub fn forget(&self, id: &str) -> Result<(), String> {
        let mut l = self.list.lock().unwrap();
        l.retain(|c| c.id != id);
        self.save(&l)
    }
}

/// What a `hello` frame says this device may do: "view" or "full". None when
/// it does not say (an older companion).
pub fn access_from_hello(ev: &serde_json::Value) -> Option<&'static str> {
    ev.get("view_only").and_then(|v| v.as_bool()).map(|v| if v { "view" } else { "full" })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn computer(id: &str, name: &str, addr: &str) -> Computer {
        Computer {
            id: id.into(),
            name: name.into(),
            addrs: vec![Addr { addr: addr.into(), kind: "lan".into() }],
            token: "SECRET-TOKEN".into(),
            access: "full".into(),
            added: 1,
        }
    }

    #[test]
    fn the_computers_hello_corrects_what_pairing_stored() {
        let s = Store::load(None);
        s.add(computer("a", "Mac", "10.0.0.2:7423")).unwrap();
        // Switched to look-only on the computer after this device paired.
        assert!(s.set_access("a", "view"));
        assert_eq!(s.get("a").unwrap().access, "view");
        // Same answer again, an unknown computer: nothing changes.
        assert!(!s.set_access("a", "view"));
        assert!(!s.set_access("nope", "full"));
        assert!(s.set_access("a", "full"));
    }

    #[test]
    fn hello_view_only_maps_to_access() {
        use serde_json::json;
        assert_eq!(access_from_hello(&json!({"ev":"hello","view_only":true})), Some("view"));
        assert_eq!(access_from_hello(&json!({"ev":"hello","view_only":false})), Some("full"));
        // An older companion does not say: keep what is stored.
        assert_eq!(access_from_hello(&json!({"ev":"hello"})), None);
        assert_eq!(access_from_hello(&json!({"view_only":"yes"})), None);
    }

    #[test]
    fn the_page_never_sees_the_token() {
        let s = Store::load(None);
        let v = s.add(computer("a", "Mac", "10.0.0.2:7423")).unwrap();
        assert!(!serde_json::to_string(&v).unwrap().contains("SECRET"));
        assert!(!serde_json::to_string(&s.list()).unwrap().contains("SECRET"));
        assert_eq!(s.get("a").unwrap().token, "SECRET-TOKEN", "Rust still has it");
    }

    #[test]
    fn pairing_again_replaces_instead_of_duplicating() {
        let s = Store::load(None);
        s.add(computer("a", "Mac", "10.0.0.2:7423")).unwrap();
        s.add(computer("b", "Mac", "10.0.0.2:7423")).unwrap();
        s.add(computer("c", "Studio", "10.0.0.9:7423")).unwrap();
        let ids: Vec<_> = s.list().into_iter().map(|c| c.id).collect();
        assert_eq!(ids, vec!["b", "c"]);
        s.forget("b").unwrap();
        assert_eq!(s.list().len(), 1);
    }

    fn fake_seal(t: &str) -> Option<String> {
        Some(t.chars().rev().collect())
    }
    fn fake_unseal(t: &str) -> Option<String> {
        Some(t.chars().rev().collect())
    }
    fn no_unseal(_: &str) -> Option<String> {
        None
    }
    const FAKE: Sealer = Sealer { seal: fake_seal, unseal: fake_unseal };

    #[test]
    fn the_token_is_not_on_disk_in_the_clear() {
        let dir = std::env::temp_dir().join(format!("pdm-seal-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let p = dir.join("computers.json");
        Store::load_with(Some(p.clone()), FAKE).add(computer("a", "Mac", "10.0.0.2:7423")).unwrap();
        let raw = std::fs::read_to_string(&p).unwrap();
        assert!(!raw.contains("SECRET-TOKEN"));
        assert!(raw.contains("sealed:"));
        assert_eq!(Store::load_with(Some(p.clone()), FAKE).get("a").unwrap().token, "SECRET-TOKEN");
        // The key is gone: the computer must be paired again, never half-loaded.
        let gone = Sealer { seal: fake_seal, unseal: no_unseal };
        assert!(Store::load_with(Some(p), gone).get("a").is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn plain_tokens_from_an_older_file_are_sealed_on_first_load() {
        let dir = std::env::temp_dir().join(format!("pdm-migrate-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let p = dir.join("computers.json");
        Store::load(Some(p.clone())).add(computer("a", "Mac", "10.0.0.2:7423")).unwrap();
        assert!(std::fs::read_to_string(&p).unwrap().contains("SECRET-TOKEN"));
        let s = Store::load_with(Some(p.clone()), FAKE);
        assert_eq!(s.get("a").unwrap().token, "SECRET-TOKEN");
        assert!(!std::fs::read_to_string(&p).unwrap().contains("SECRET-TOKEN"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn it_survives_a_restart_and_the_file_is_private() {
        let dir = std::env::temp_dir().join(format!("pdm-store-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let p = dir.join("computers.json");
        Store::load(Some(p.clone())).add(computer("a", "Mac", "10.0.0.2:7423")).unwrap();
        assert_eq!(Store::load(Some(p.clone())).get("a").unwrap().name, "Mac");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&p).unwrap().permissions().mode() & 0o777, 0o600);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
