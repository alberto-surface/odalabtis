use crate::config;
use crate::error::AppResult;
use rusqlite::Connection;
use serde::Serialize;

const SERVICE: &str = "odalabtis";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Backend {
    /// OS credential store: Secret Service on Linux, Keychain on macOS,
    /// Credential Manager on Windows.
    Keyring,
    /// Plain row in the app database. Only when the keyring is unreachable,
    /// and Impostazioni says so: both tokens grant wide access, silently
    /// dropping them into a readable file would be the wrong kind of quiet.
    Database,
    #[default]
    None,
}

#[derive(Debug, Clone, Copy)]
pub enum Service {
    Github,
    Asana,
}

impl Service {
    fn account(self) -> &'static str {
        match self {
            Service::Github => "github-token",
            Service::Asana => "asana-pat",
        }
    }

    fn fallback_key(self) -> &'static str {
        match self {
            Service::Github => "github_token_plain",
            Service::Asana => "asana_pat_plain",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Service::Github => "GitHub",
            Service::Asana => "Asana",
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct Secret {
    pub token: Option<String>,
    pub backend: Backend,
}

/// In-memory copy of both tokens, filled from the keyring at startup so a
/// poll run doesn't walk the D-Bus round trip for every request. The
/// keyring stays the source of truth.
#[derive(Debug, Default)]
pub struct Vault {
    pub github: Secret,
    pub asana: Secret,
}

impl Vault {
    pub fn get(&self, s: Service) -> &Secret {
        match s {
            Service::Github => &self.github,
            Service::Asana => &self.asana,
        }
    }

    pub fn get_mut(&mut self, s: Service) -> &mut Secret {
        match s {
            Service::Github => &mut self.github,
            Service::Asana => &mut self.asana,
        }
    }
}

fn entry(s: Service) -> Option<keyring::Entry> {
    keyring::Entry::new(SERVICE, s.account()).ok()
}

pub fn load_all(conn: &Connection) -> Vault {
    Vault {
        github: load(conn, Service::Github),
        asana: load(conn, Service::Asana),
    }
}

pub fn load(conn: &Connection, s: Service) -> Secret {
    if let Some(e) = entry(s) {
        // NoEntry is the ordinary "nothing saved yet"; any other error means
        // the keyring is there but unhappy. Either way the fallback is next.
        if let Ok(token) = e.get_password() {
            if !token.is_empty() {
                return Secret { token: Some(token), backend: Backend::Keyring };
            }
        }
    }
    match config::read(conn, s.fallback_key()) {
        Ok(Some(token)) if !token.is_empty() => {
            Secret { token: Some(token), backend: Backend::Database }
        }
        _ => Secret::default(),
    }
}

pub fn store(conn: &Connection, s: Service, token: &str) -> AppResult<Backend> {
    if let Some(e) = entry(s) {
        if e.set_password(token).is_ok() {
            // A token that used to live in the fallback must not linger
            // there once the keyring accepts it.
            let _ = config::delete(conn, s.fallback_key());
            return Ok(Backend::Keyring);
        }
    }
    config::write(conn, s.fallback_key(), token)?;
    Ok(Backend::Database)
}

pub fn clear(conn: &Connection, s: Service) -> AppResult<()> {
    if let Some(e) = entry(s) {
        let _ = e.delete_credential();
    }
    config::delete(conn, s.fallback_key())?;
    Ok(())
}
