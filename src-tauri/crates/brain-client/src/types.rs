//! IPC DTOs: the single definition of every shape crossing the webview boundary (plan 04-05).
//! All camelCase; carry no credentials.

use crate::id::BrainId;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

use crate::config::{AuthKind, LocalScope};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Slot {
    Search,
    Recall,
    Remember,
    GetPage,
    ListPages,
    Skills,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Health {
    Disconnected,
    Connecting,
    Connected,
    AuthRequired,
    Offline,
    Error,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrainHealth {
    pub brain_id: BrainId,
    pub state: Health,
    pub detail: Option<String>,
    pub protocol: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ItemKind {
    Search,
    Fact,
    Page,
    Skill,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrainItem {
    pub brain_id: BrainId,
    pub brain_name: String,
    pub id: String,
    pub title: String,
    pub snippet: String,
    pub uri: Option<String>,
    pub score: Option<f64>,
    pub rank: u32,
    pub kind: ItemKind,
    pub stale: bool,
    pub degraded: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum BrainSearchEvent {
    Start { id: String, brain_id: BrainId },
    Batch { id: String, brain_id: BrainId, items: Vec<BrainItem> },
    BrainDone { id: String, brain_id: BrainId, ok: bool, stale: bool, degraded: bool, error: Option<String> },
    Done { id: String },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolInfo {
    pub name: String,
    pub description: Option<String>,
    pub input_schema: serde_json::Value,
    pub read_only_hint: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourceInfo {
    pub uri: String,
    pub name: String,
    pub description: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PromptInfo {
    pub name: String,
    pub description: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SlotSource {
    Override,
    Preset,
    Suggested,
    ResourceFallback,
    PromptFallback,
    None,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SlotResolution {
    pub slot: Slot,
    pub tool: Option<String>,
    pub source: SlotSource,
    pub confirmed: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CapabilityProfile {
    pub brain_id: BrainId,
    pub tools: Vec<ToolInfo>,
    pub resources: Vec<ResourceInfo>,
    pub prompts: Vec<PromptInfo>,
    pub slots: Vec<SlotResolution>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum QueueState {
    #[serde(rename = "pending")]
    Pending,
    #[serde(rename = "sending")]
    Sending,
    #[serde(rename = "sent")]
    Sent,
    #[serde(rename = "failed")]
    Failed,
    #[serde(rename = "uncertain")]
    Uncertain,
    #[serde(rename = "held")]
    Held,
    #[serde(rename = "blocked_auth")]
    BlockedAuth,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QueueItem {
    pub id: i64,
    pub brain_id: BrainId,
    pub client_request_id: String,
    pub tool: String,
    pub state: QueueState,
    pub attempts: u32,
    pub last_error: Option<String>,
    pub created_at: i64,
    pub preview: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RememberReceipt {
    pub brain_id: BrainId,
    pub brain_name: String,
    pub queue_id: i64,
    pub state: QueueState,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PageRef {
    pub id: String,
    pub title: String,
    pub uri: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PagesPage {
    pub items: Vec<PageRef>,
    pub next_cursor: Option<String>,
    /// Served from the local cache because the brain is unreachable.
    pub stale: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrainPage {
    pub id: String,
    pub title: String,
    pub body: String,
    pub uri: Option<String>,
    pub truncated: bool,
    /// Served from the local cache because the brain is unreachable.
    pub stale: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrainSkill {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    pub body: Option<String>,
    /// Served from the local cache because the brain is unreachable.
    pub stale: bool,
}

/// Result of one allowlisted read-only tool call (`brain_read`). The text is the tool's text
/// content, scrubbed and capped; the raw MCP result never crosses the boundary.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrainReadResult {
    pub tool: String,
    pub text: String,
    pub is_error: bool,
    pub truncated: bool,
    /// Always false for now (tool reads are not cached).
    pub stale: bool,
}

/// Unauthenticated public information about a brain's server (`brain_public_info`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrainPublicInfo {
    pub endpoint: String,
    pub health: Option<PublicHealth>,
    pub auth_servers: Vec<String>,
    pub scopes_supported: Vec<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PublicHealth {
    pub status: String,
    pub version: Option<String>,
    pub engine: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PresetSummary {
    pub id: String,
    pub name: String,
    pub endpoint: String,
    pub auth: AuthKind,
    pub scopes: Vec<LocalScope>,
    pub slot_map: BTreeMap<Slot, String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    fn id() -> BrainId {
        BrainId::parse("b1").unwrap()
    }

    fn keys(v: &Value) -> Vec<String> {
        let mut k: Vec<String> = v.as_object().unwrap().keys().cloned().collect();
        k.sort();
        k
    }

    fn item() -> BrainItem {
        BrainItem {
            brain_id: id(),
            brain_name: "B".into(),
            id: "i".into(),
            title: "t".into(),
            snippet: "s".into(),
            uri: None,
            score: Some(0.5),
            rank: 1,
            kind: ItemKind::Fact,
            stale: false,
            degraded: false,
        }
    }

    #[test]
    fn slot_and_health_strings() {
        assert_eq!(serde_json::to_value(Slot::GetPage).unwrap(), "getPage");
        assert_eq!(serde_json::to_value(Slot::ListPages).unwrap(), "listPages");
        assert_eq!(serde_json::to_value(Health::AuthRequired).unwrap(), "authRequired");
    }

    #[test]
    fn brain_health_keys() {
        let v = serde_json::to_value(BrainHealth { brain_id: id(), state: Health::Connected, detail: None, protocol: None }).unwrap();
        assert_eq!(keys(&v), ["brainId", "detail", "protocol", "state"]);
    }

    #[test]
    fn brain_item_keys() {
        let v = serde_json::to_value(item()).unwrap();
        assert_eq!(
            keys(&v),
            ["brainId", "brainName", "degraded", "id", "kind", "rank", "score", "snippet", "stale", "title", "uri"]
        );
        assert_eq!(v["kind"], "fact");
    }

    #[test]
    fn search_event_batch_tagged() {
        let v = serde_json::to_value(BrainSearchEvent::Batch { id: "q".into(), brain_id: id(), items: vec![item()] }).unwrap();
        assert_eq!(v["kind"], "batch");
        assert_eq!(keys(&v), ["brainId", "id", "items", "kind"]);
    }

    #[test]
    fn search_event_other_variants() {
        let s = serde_json::to_value(BrainSearchEvent::Start { id: "q".into(), brain_id: id() }).unwrap();
        assert_eq!(keys(&s), ["brainId", "id", "kind"]);
        let d = serde_json::to_value(BrainSearchEvent::BrainDone { id: "q".into(), brain_id: id(), ok: true, stale: false, degraded: false, error: None }).unwrap();
        assert_eq!(d["kind"], "brainDone");
        assert_eq!(keys(&d), ["brainId", "degraded", "error", "id", "kind", "ok", "stale"]);
        let e = serde_json::to_value(BrainSearchEvent::Done { id: "q".into() }).unwrap();
        assert_eq!(e, json!({"kind":"done","id":"q"}));
    }

    #[test]
    fn capability_profile_keys() {
        let p = CapabilityProfile {
            brain_id: id(),
            tools: vec![ToolInfo { name: "n".into(), description: None, input_schema: json!({}), read_only_hint: Some(true) }],
            resources: vec![ResourceInfo { uri: "u".into(), name: "n".into(), description: None }],
            prompts: vec![PromptInfo { name: "n".into(), description: None }],
            slots: vec![SlotResolution { slot: Slot::Search, tool: Some("search".into()), source: SlotSource::ResourceFallback, confirmed: false }],
        };
        let v = serde_json::to_value(p).unwrap();
        assert_eq!(keys(&v), ["brainId", "prompts", "resources", "slots", "tools"]);
        assert_eq!(keys(&v["tools"][0]), ["description", "inputSchema", "name", "readOnlyHint"]);
        assert_eq!(keys(&v["slots"][0]), ["confirmed", "slot", "source", "tool"]);
        assert_eq!(v["slots"][0]["source"], "resourceFallback");
    }

    #[test]
    fn queue_state_strings() {
        let all = [
            (QueueState::Pending, "pending"),
            (QueueState::Sending, "sending"),
            (QueueState::Sent, "sent"),
            (QueueState::Failed, "failed"),
            (QueueState::Uncertain, "uncertain"),
            (QueueState::Held, "held"),
            (QueueState::BlockedAuth, "blocked_auth"),
        ];
        for (s, w) in all {
            assert_eq!(serde_json::to_value(s).unwrap(), w);
        }
    }

    #[test]
    fn queue_item_and_receipt_keys() {
        let q = QueueItem {
            id: 1,
            brain_id: id(),
            client_request_id: "c".into(),
            tool: "remember".into(),
            state: QueueState::Held,
            attempts: 0,
            last_error: None,
            created_at: 5,
            preview: "p".into(),
        };
        assert_eq!(
            keys(&serde_json::to_value(q).unwrap()),
            ["attempts", "brainId", "clientRequestId", "createdAt", "id", "lastError", "preview", "state", "tool"]
        );
        let r = RememberReceipt { brain_id: id(), brain_name: "B".into(), queue_id: 1, state: QueueState::Pending };
        assert_eq!(keys(&serde_json::to_value(r).unwrap()), ["brainId", "brainName", "queueId", "state"]);
    }

    #[test]
    fn page_skill_preset_keys() {
        let p = PagesPage { items: vec![PageRef { id: "a".into(), title: "t".into(), uri: None }], next_cursor: None, stale: false };
        let v = serde_json::to_value(p).unwrap();
        assert_eq!(keys(&v), ["items", "nextCursor", "stale"]);
        assert_eq!(keys(&v["items"][0]), ["id", "title", "uri"]);
        let b = BrainPage { id: "a".into(), title: "t".into(), body: "b".into(), uri: None, truncated: false, stale: false };
        assert_eq!(keys(&serde_json::to_value(b).unwrap()), ["body", "id", "stale", "title", "truncated", "uri"]);
        let s = BrainSkill { id: "a".into(), name: "n".into(), description: None, body: None, stale: false };
        assert_eq!(keys(&serde_json::to_value(s).unwrap()), ["body", "description", "id", "name", "stale"]);
        let mut m = BTreeMap::new();
        m.insert(Slot::Search, "search".to_string());
        let ps = PresetSummary { id: "gbrain".into(), name: "G".into(), endpoint: "https://x".into(), auth: AuthKind::Bearer, scopes: vec![LocalScope::Read], slot_map: m };
        let v = serde_json::to_value(ps).unwrap();
        assert_eq!(keys(&v), ["auth", "endpoint", "id", "name", "scopes", "slotMap"]);
        assert_eq!(v["slotMap"]["search"], "search");
    }

    #[test]
    fn read_result_and_public_info_keys() {
        let r = BrainReadResult { tool: "whoami".into(), text: "t".into(), is_error: false, truncated: false, stale: false };
        assert_eq!(keys(&serde_json::to_value(r).unwrap()), ["isError", "stale", "text", "tool", "truncated"]);
        let p = BrainPublicInfo {
            endpoint: "https://x/mcp".into(),
            health: Some(PublicHealth { status: "ok".into(), version: None, engine: None }),
            auth_servers: vec![],
            scopes_supported: vec![],
            error: None,
        };
        let v = serde_json::to_value(p).unwrap();
        assert_eq!(keys(&v), ["authServers", "endpoint", "error", "health", "scopesSupported"]);
        assert_eq!(keys(&v["health"]), ["engine", "status", "version"]);
    }
}
