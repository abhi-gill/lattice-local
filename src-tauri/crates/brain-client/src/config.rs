//! Brain configuration record and its secret-free summaries. No field can hold a secret value;
//! the credential reference is derived (`brain:<id>`), never stored.

use crate::error::BrainError;
use crate::id::BrainId;
use crate::types::{Health, Slot};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Transport {
    Http,
    Stdio,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AuthKind {
    None,
    Bearer,
    #[serde(rename = "oauth")]
    OAuth,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LocalScope {
    Read,
    Write,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Lifecycle {
    Auto,
    Initialize,
    Discover,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StdioSpec {
    pub command: String,
    pub args: Vec<String>,
    /// Name of the env var that receives the credential at spawn; never its value.
    pub credential_env: Option<String>,
}

const MAX_COMMAND_CHARS: usize = 1024;
const MAX_ARGS: usize = 32;
const MAX_ARG_CHARS: usize = 1024;
const DENIED_ENV: [&str; 7] = ["PATH", "HOME", "USER", "SHELL", "TMPDIR", "LD_PRELOAD", "LD_LIBRARY_PATH"];

fn absolute_command(c: &str) -> bool {
    if c.starts_with('/') {
        return true;
    }
    let b = c.as_bytes();
    b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/')
}

fn env_name_ok(n: &str) -> bool {
    let b = n.as_bytes();
    !b.is_empty()
        && b.len() <= 64
        && b[0].is_ascii_uppercase()
        && b.iter().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || *c == b'_')
        && !DENIED_ENV.contains(&n)
        && !n.starts_with("DYLD_")
        && !n.starts_with("LATTICE_")
}

impl StdioSpec {
    /// The command must be an absolute program path (never resolved via PATH or a shell); the
    /// credential variable name is constrained so it cannot be used to alter loader behavior.
    pub fn validate(&self) -> Result<(), BrainError> {
        let c = &self.command;
        if c.is_empty() || c.chars().count() > MAX_COMMAND_CHARS || c.chars().any(char::is_control) {
            return Err(BrainError::Invalid("invalid command"));
        }
        if !absolute_command(c) {
            return Err(BrainError::Invalid("command must be an absolute path"));
        }
        if self.args.len() > MAX_ARGS {
            return Err(BrainError::Invalid("too many arguments"));
        }
        if self.args.iter().any(|a| a.chars().count() > MAX_ARG_CHARS || a.contains('\0')) {
            return Err(BrainError::Invalid("invalid argument"));
        }
        if let Some(n) = &self.credential_env {
            if !env_name_ok(n) {
                return Err(BrainError::Invalid("invalid credential variable name"));
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrainConfig {
    pub id: BrainId,
    pub name: String,
    pub endpoint: String,
    pub transport: Transport,
    pub auth: AuthKind,
    pub scopes: Vec<LocalScope>,
    pub oauth_scopes: Vec<String>,
    pub enabled: bool,
    pub preset_id: Option<String>,
    pub slot_overrides: BTreeMap<Slot, String>,
    pub lifecycle: Option<Lifecycle>,
    pub allow_private_network: bool,
    /// Normalized origin the stored credential was issued for (not a secret).
    pub credential_origin: Option<String>,
    pub stdio: Option<StdioSpec>,
}

fn bad_name_char(c: char) -> bool {
    c.is_control() || matches!(c, '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
}

impl BrainConfig {
    /// Keychain account id for this brain's credential, derived from the id.
    pub fn auth_ref(&self) -> String {
        format!("brain:{}", self.id)
    }

    pub fn validate_basic(&self) -> Result<(), BrainError> {
        let n = self.name.chars().count();
        if n == 0 || n > 80 || self.name.chars().any(bad_name_char) {
            return Err(BrainError::Invalid("invalid name"));
        }
        if self.scopes.len() > 16 {
            return Err(BrainError::Invalid("too many scopes"));
        }
        match (self.transport, &self.stdio) {
            (Transport::Http, Some(_)) => return Err(BrainError::Invalid("stdio config on http brain")),
            (Transport::Stdio, None) => return Err(BrainError::Invalid("stdio config missing")),
            _ => {}
        }
        if let Some(spec) = &self.stdio {
            spec.validate()?;
        }
        if self.transport == Transport::Http {
            if let Some(rest) = self.endpoint.split_once("://").map(|(_, r)| r) {
                let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
                if authority.contains('@') {
                    return Err(BrainError::Invalid("endpoint must not contain credentials"));
                }
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrainSummary {
    pub id: BrainId,
    pub name: String,
    pub endpoint: String,
    pub transport: Transport,
    pub auth: AuthKind,
    pub scopes: Vec<LocalScope>,
    pub enabled: bool,
    pub preset_id: Option<String>,
    pub allow_private_network: bool,
    pub has_credential: bool,
    pub health: Health,
    pub slot_overrides: BTreeMap<Slot, String>,
}

impl BrainSummary {
    pub fn from_config(c: &BrainConfig, has_credential: bool, health: Health) -> Self {
        Self {
            id: c.id.clone(),
            name: c.name.clone(),
            endpoint: c.endpoint.clone(),
            transport: c.transport,
            auth: c.auth,
            scopes: c.scopes.clone(),
            enabled: c.enabled,
            preset_id: c.preset_id.clone(),
            allow_private_network: c.allow_private_network,
            has_credential,
            health,
            slot_overrides: c.slot_overrides.clone(),
        }
    }
}

/// Request to add a brain. Carries no id (generated) and never a secret; the credential is
/// supplied through a separate keychain-bound command.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewBrain {
    pub name: String,
    pub endpoint: String,
    pub transport: Transport,
    pub auth: AuthKind,
    pub scopes: Vec<LocalScope>,
    pub oauth_scopes: Vec<String>,
    pub preset_id: Option<String>,
    pub allow_private_network: bool,
    pub stdio: Option<StdioSpec>,
}

/// Partial update. Cannot carry an id or transport.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BrainPatch {
    pub name: Option<String>,
    pub endpoint: Option<String>,
    pub auth: Option<AuthKind>,
    pub scopes: Option<Vec<LocalScope>>,
    pub oauth_scopes: Option<Vec<String>>,
    pub enabled: Option<bool>,
    pub slot_overrides: Option<BTreeMap<Slot, String>>,
    pub lifecycle: Option<Lifecycle>,
    pub allow_private_network: Option<bool>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg() -> BrainConfig {
        BrainConfig {
            id: BrainId::parse("gb").unwrap(),
            name: "Gbrain".into(),
            endpoint: "https://brain.example.com/mcp".into(),
            transport: Transport::Http,
            auth: AuthKind::OAuth,
            scopes: vec![LocalScope::Read, LocalScope::Write],
            oauth_scopes: vec!["mcp".into()],
            enabled: true,
            preset_id: Some("gbrain".into()),
            slot_overrides: BTreeMap::from([(Slot::Search, "query".to_string())]),
            lifecycle: Some(Lifecycle::Auto),
            allow_private_network: false,
            credential_origin: Some("https://brain.example.com".into()),
            stdio: None,
        }
    }

    fn keys(v: &serde_json::Value) -> Vec<String> {
        let mut k: Vec<String> = v.as_object().unwrap().keys().cloned().collect();
        k.sort();
        k
    }

    #[test]
    fn config_round_trip_camel_case() {
        let c = cfg();
        let v = serde_json::to_value(&c).unwrap();
        assert_eq!(
            keys(&v),
            [
                "allowPrivateNetwork", "auth", "credentialOrigin", "enabled", "endpoint", "id", "lifecycle", "name",
                "oauthScopes", "presetId", "scopes", "slotOverrides", "stdio", "transport"
            ]
        );
        assert_eq!(v["auth"], "oauth");
        let back: BrainConfig = serde_json::from_value(v).unwrap();
        assert_eq!(back, c);
    }

    #[test]
    fn config_has_no_secret_keys() {
        let v = serde_json::to_string(&cfg()).unwrap().to_lowercase();
        for bad in ["\"password\"", "\"secret\"", "\"bearer\":", "\"credential\":", "\"token\""] {
            assert!(!v.contains(bad), "{bad}");
        }
    }

    #[test]
    fn auth_ref_derived() {
        assert_eq!(cfg().auth_ref(), "brain:gb");
    }

    #[test]
    fn summary_has_no_secret_fields() {
        let s = BrainSummary::from_config(&cfg(), true, Health::Connected);
        let v = serde_json::to_value(&s).unwrap();
        assert_eq!(
            keys(&v),
            [
                "allowPrivateNetwork", "auth", "enabled", "endpoint", "hasCredential", "health", "id", "name",
                "presetId", "scopes", "slotOverrides", "transport"
            ]
        );
        assert!(v.get("credentialOrigin").is_none());
    }

    #[test]
    fn validate_ok() {
        assert!(cfg().validate_basic().is_ok());
    }

    #[test]
    fn validate_name_rules() {
        for n in ["", &"x".repeat(81), "a\u{0007}b", "a\u{202E}b", "a\nb"] {
            let mut c = cfg();
            c.name = n.into();
            assert!(c.validate_basic().is_err(), "{n:?}");
        }
        let mut c = cfg();
        c.name = "x".repeat(80);
        assert!(c.validate_basic().is_ok());
    }

    #[test]
    fn validate_scopes_limit() {
        let mut c = cfg();
        c.scopes = vec![LocalScope::Read; 17];
        assert!(c.validate_basic().is_err());
    }

    #[test]
    fn validate_stdio_consistency() {
        let spec = StdioSpec { command: "/bin/x".into(), args: vec![], credential_env: None };
        let mut c = cfg();
        c.stdio = Some(spec.clone());
        assert!(c.validate_basic().is_err());
        let mut c = cfg();
        c.transport = Transport::Stdio;
        assert!(c.validate_basic().is_err());
        c.stdio = Some(spec);
        assert!(c.validate_basic().is_ok());
    }

    fn spec(cmd: &str, args: &[&str], env: Option<&str>) -> StdioSpec {
        StdioSpec { command: cmd.into(), args: args.iter().map(|a| a.to_string()).collect(), credential_env: env.map(String::from) }
    }

    #[test]
    fn stdio_spec_validation() {
        assert!(spec("/usr/bin/node", &["a.mjs"], Some("MY_TOKEN")).validate().is_ok());
        assert!(spec("C:\\x\\y.exe", &[], None).validate().is_ok());
        for bad in ["node", "./x", "", "/a\0b", "/a\nb"] {
            assert!(spec(bad, &[], None).validate().is_err(), "{bad:?}");
        }
        assert!(spec(&format!("/{}", "a".repeat(1024)), &[], None).validate().is_err());
        assert!(spec("/x", &["a\0b"], None).validate().is_err());
        assert!(spec("/x", &["a"; 33], None).validate().is_err());
        assert!(spec("/x", &[&"a".repeat(1025)], None).validate().is_err());
        for bad in ["PATH", "HOME", "USER", "SHELL", "TMPDIR", "LD_PRELOAD", "LD_LIBRARY_PATH", "DYLD_FOO", "LATTICE_X", "lower", "1X", "A-B", ""] {
            assert!(spec("/x", &[], Some(bad)).validate().is_err(), "{bad:?}");
        }
    }

    #[test]
    fn relative_command_rejected() {
        assert!(spec("node", &[], None).validate().is_err());
        let mut c = cfg();
        c.transport = Transport::Stdio;
        c.stdio = Some(spec("bin/node", &[], None));
        assert!(c.validate_basic().is_err());
    }

    #[test]
    fn validate_rejects_userinfo() {
        let mut c = cfg();
        c.endpoint = "https://user:pw@brain.example.com/mcp".into();
        assert!(c.validate_basic().is_err());
        c.endpoint = "https://brain.example.com/a@b".into();
        assert!(c.validate_basic().is_ok());
    }

    #[test]
    fn patch_cannot_carry_id_or_transport() {
        assert!(serde_json::from_str::<BrainPatch>("{\"id\":\"x\"}").is_err());
        assert!(serde_json::from_str::<BrainPatch>("{\"transport\":\"stdio\"}").is_err());
        assert!(serde_json::from_str::<BrainPatch>("{\"name\":\"n\"}").is_ok());
    }
}
