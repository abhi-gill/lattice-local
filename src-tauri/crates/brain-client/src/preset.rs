//! Brain presets as secret-free data (D-13). Never reads env vars or `.mcp.json`; the credential
//! is always supplied by the user through the keychain-bound command. Slot maps name only the
//! stable core tools; list/skills slots come from runtime capability discovery.

use crate::config::{AuthKind, LocalScope, NewBrain, Transport};
use crate::types::{PresetSummary, Slot};
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq)]
pub struct Preset {
    pub id: &'static str,
    pub name: &'static str,
    pub endpoint: &'static str,
    pub auth: AuthKind,
    pub scopes: Vec<LocalScope>,
    pub slot_map: BTreeMap<Slot, String>,
    /// Slots whose mapping is trusted without user confirmation (read slots only).
    pub confirmed: Vec<Slot>,
}

pub fn presets() -> Vec<Preset> {
    let slot_map = BTreeMap::from([
        (Slot::Search, "search".to_string()),
        (Slot::Recall, "recall".to_string()),
        (Slot::Remember, "remember".to_string()),
        (Slot::GetPage, "get_page".to_string()),
    ]);
    vec![Preset {
        id: "gbrain",
        name: "gbrain",
        endpoint: "http://127.0.0.1:8080/mcp",
        auth: AuthKind::Bearer,
        scopes: vec![LocalScope::Read, LocalScope::Write],
        slot_map,
        confirmed: vec![Slot::Search, Slot::Recall, Slot::GetPage],
    }]
}

pub fn find(id: &str) -> Option<Preset> {
    presets().into_iter().find(|p| p.id == id)
}

impl Preset {
    pub fn to_new_brain(&self, name_override: Option<&str>) -> NewBrain {
        NewBrain {
            name: name_override.unwrap_or(self.name).to_string(),
            endpoint: self.endpoint.to_string(),
            transport: Transport::Http,
            auth: self.auth,
            scopes: self.scopes.clone(),
            oauth_scopes: vec![],
            preset_id: Some(self.id.to_string()),
            allow_private_network: true,
            stdio: None,
        }
    }

    pub fn summary(&self) -> PresetSummary {
        PresetSummary {
            id: self.id.to_string(),
            name: self.name.to_string(),
            endpoint: self.endpoint.to_string(),
            auth: self.auth,
            scopes: self.scopes.clone(),
            slot_map: self.slot_map.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::netpolicy::validate_endpoint;

    #[test]
    fn preset_has_no_secret() {
        for p in presets() {
            let j = serde_json::to_string(&p.summary()).unwrap();
            let nb = serde_json::to_string(&p.to_new_brain(None)).unwrap();
            for s in [j, nb] {
                assert!(!s.contains("Bearer "), "{s}");
                let mut run = 0;
                for c in s.chars() {
                    if c.is_ascii_alphanumeric() || c == '+' || c == '/' || c == '=' {
                        run += 1;
                        assert!(run < 20, "token-like run in {s}");
                    } else {
                        run = 0;
                    }
                }
            }
        }
    }

    #[test]
    fn preset_endpoint_passes_policy() {
        for p in presets() {
            assert!(validate_endpoint(p.endpoint, true).is_ok());
        }
        assert_eq!(find("gbrain").unwrap().endpoint, "http://127.0.0.1:8080/mcp");
    }

    #[test]
    fn slot_map_resolves_against_gbrain_fixture() {
        let mut dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let fixture = loop {
            let f = dir.join("fixtures/brain/gbrain-capabilities.json");
            if f.exists() {
                break f;
            }
            assert!(dir.pop(), "fixtures/brain not found");
        };
        let v: serde_json::Value = serde_json::from_slice(&std::fs::read(fixture).unwrap()).unwrap();
        let names: Vec<&str> = v["tools"].as_array().unwrap().iter().filter_map(|t| t["name"].as_str()).collect();
        for p in presets() {
            for tool in p.slot_map.values() {
                assert!(names.contains(&tool.as_str()), "{tool}");
            }
        }
    }
}
