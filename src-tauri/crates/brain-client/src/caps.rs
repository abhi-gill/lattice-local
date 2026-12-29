//! Slot resolution and argument adapters (plan 04-13). Pure functions, no IO.
//!
//! Every brain-specific fact comes from the data passed in (`Preset`, the discovered tools); no
//! tool name of any particular server is logic here. Server annotations (`readOnlyHint` and
//! friends) are untrusted input and are NEVER consulted for a safety decision (D-06): the
//! `remember` slot is only ever resolved from a user override or a preset, never heuristically.

use crate::config::BrainConfig;
use crate::error::BrainError;
use crate::preset::Preset;
use crate::types::{PromptInfo, ResourceInfo, Slot, SlotResolution, SlotSource, ToolInfo};
use serde_json::{Map, Value};
use std::collections::BTreeMap;

/// Every slot, in the order resolutions are returned.
pub const ALL_SLOTS: [Slot; 6] =
    [Slot::Search, Slot::Recall, Slot::Remember, Slot::GetPage, Slot::ListPages, Slot::Skills];

// ---- schema helpers -----------------------------------------------------------------------

fn properties(schema: &Value) -> Map<String, Value> {
    schema.get("properties").and_then(Value::as_object).cloned().unwrap_or_default()
}

fn required(schema: &Value) -> Vec<String> {
    schema
        .get("required")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect())
        .unwrap_or_default()
}

fn is_string_prop(props: &Map<String, Value>, name: &str) -> bool {
    props.get(name).and_then(|p| p.get("type")).and_then(Value::as_str) == Some("string")
}

const QUERY_ALIASES: &[&str] = &["query", "q", "search", "term", "text", "keywords"];
const LIMIT_ALIASES: &[&str] = &["limit", "max", "max_results", "top_k", "k", "n"];
const CURSOR_ALIASES: &[&str] = &["cursor", "page_token", "offset_token"];
const ID_ALIASES: &[&str] = &["id", "slug", "page_id", "doc_id", "path", "name"];
pub const TEXT_ALIASES: &[&str] = &["text", "content", "body", "note", "fact", "memory"];
const TITLE_ALIASES: &[&str] = &["title"];
const IDEMPOTENCY_PROPS: &[&str] = &["request_id", "client_request_id", "idempotency_key"];

fn first_alias(props: &Map<String, Value>, aliases: &[&str], taken: &[String]) -> Option<String> {
    aliases.iter().find(|a| props.contains_key(**a) && !taken.iter().any(|t| t == **a)).map(|a| a.to_string())
}

/// True when the tool has exactly one required property, it is a string, and it is `aliases`-named.
fn one_required_string(t: &ToolInfo, aliases: &[&str]) -> bool {
    let props = properties(&t.input_schema);
    let req = required(&t.input_schema);
    req.len() == 1 && is_string_prop(&props, &req[0]) && aliases.contains(&req[0].as_str())
}

/// Only property names a list tool may require (paging knobs).
fn only_paging_required(t: &ToolInfo) -> bool {
    required(&t.input_schema).iter().all(|r| LIMIT_ALIASES.contains(&r.as_str()) || CURSOR_ALIASES.contains(&r.as_str()))
}

// ---- heuristics ---------------------------------------------------------------------------

/// Names that look like they change state. Excluded from every READ heuristic so that a read slot
/// can never be suggested onto a tool that writes.
const WRITE_WORDS: &[&str] = &[
    "remember", "memorize", "save", "write", "put", "add", "create", "append", "store", "update", "delete",
    "insert", "set", "edit", "remove", "post",
];

pub fn writeish(name: &str) -> bool {
    let n = name.to_lowercase();
    n.split(|c: char| !c.is_alphanumeric()).any(|w| WRITE_WORDS.contains(&w))
}

/// 2 per name hit, 1 per description hit (description counts only for names that are not write-ish).
fn score(t: &ToolInfo, tokens: &[&str]) -> u32 {
    let name = t.name.to_lowercase();
    let desc = t.description.as_deref().unwrap_or("").to_lowercase();
    tokens.iter().map(|k| u32::from(name.contains(k)) * 2 + u32::from(desc.contains(k))).sum()
}

fn best<'a>(
    tools: &'a [ToolInfo],
    tokens: &[&str],
    exclude: Option<&str>,
    ok: impl Fn(&ToolInfo) -> bool,
) -> Option<&'a ToolInfo> {
    let mut winner: Option<(&ToolInfo, u32)> = None;
    for t in tools {
        if writeish(&t.name) || exclude == Some(t.name.as_str()) || !ok(t) {
            continue;
        }
        let s = score(t, tokens);
        // A tool must say something about the slot in its NAME to be suggested at all.
        if s == 0 || !tokens.iter().any(|k| t.name.to_lowercase().contains(k)) {
            continue;
        }
        if winner.is_none_or(|(_, w)| s > w) {
            winner = Some((t, s));
        }
    }
    winner.map(|(t, _)| t)
}

fn heuristic(slot: Slot, tools: &[ToolInfo], search_pick: Option<&str>) -> Option<String> {
    let pick = match slot {
        Slot::Search => best(tools, &["search", "find", "query", "lookup"], None, |t| one_required_string(t, QUERY_ALIASES)),
        Slot::Recall => best(tools, &["recall", "fact", "memory"], search_pick, |t| {
            required(&t.input_schema).len() <= 1
        }),
        Slot::GetPage => best(tools, &["get_page", "get_doc", "fetch", "read"], None, |t| one_required_string(t, ID_ALIASES)),
        Slot::ListPages => best(tools, &["list_pages", "list_docs", "list", "browse"], None, only_paging_required),
        Slot::Skills => best(tools, &["skill"], None, |_| true),
        Slot::Remember => None, // D-06: never heuristic
    };
    pick.map(|t| t.name.clone())
}

/// The tool mapped to `slot` in a slot map.
pub fn by_slot(m: &BTreeMap<Slot, String>, slot: Slot) -> Option<&String> {
    m.iter().find(|(k, _)| **k == slot).map(|(_, v)| v)
}

/// Resolves all six slots. Order per slot: override > preset > heuristic (unconfirmed) >
/// resource/prompt fallback > none. `remember` stops after override and preset.
pub fn resolve_slots(
    cfg: &BrainConfig,
    preset: Option<&Preset>,
    tools: &[ToolInfo],
    resources: &[ResourceInfo],
    prompts: &[PromptInfo],
) -> Vec<SlotResolution> {
    let exists = |n: &str| tools.iter().any(|t| t.name == n);
    let mut search_pick: Option<String> = None;
    let mut out = Vec::with_capacity(ALL_SLOTS.len());
    for slot in ALL_SLOTS {
        let preset_tool = preset.and_then(|p| by_slot(&p.slot_map, slot)).filter(|n| exists(n));
        let override_tool = by_slot(&cfg.slot_overrides, slot).filter(|n| exists(n));
        let res = if let Some(n) = override_tool {
            // An override that merely repeats the preset (brain_add copies the preset map into the
            // config) is still the preset's mapping.
            let source = if preset_tool == Some(n) { SlotSource::Preset } else { SlotSource::Override };
            SlotResolution { slot, tool: Some(n.clone()), source, confirmed: true }
        } else if let Some(n) = preset_tool {
            SlotResolution { slot, tool: Some(n.clone()), source: SlotSource::Preset, confirmed: true }
        } else if let Some(n) = heuristic(slot, tools, search_pick.as_deref()) {
            SlotResolution { slot, tool: Some(n), source: SlotSource::Suggested, confirmed: false }
        } else if matches!(slot, Slot::ListPages | Slot::GetPage) && !resources.is_empty() {
            SlotResolution { slot, tool: None, source: SlotSource::ResourceFallback, confirmed: true }
        } else if slot == Slot::Skills && !prompts.is_empty() {
            SlotResolution { slot, tool: None, source: SlotSource::PromptFallback, confirmed: true }
        } else {
            SlotResolution { slot, tool: None, source: SlotSource::None, confirmed: false }
        };
        if slot == Slot::Search {
            search_pick = res.tool.clone();
        }
        out.push(res);
    }
    out
}

// ---- argument adapters --------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AdapterRole {
    Search,
    Recall,
    GetPage,
    ListPages,
    Remember,
}

/// Maps the logical arguments `{query, limit, cursor, id, text, title}` (plus `idempotency`) onto
/// one tool's real input-schema property names.
#[derive(Debug, Clone, PartialEq)]
pub struct ArgAdapter {
    /// logical key -> schema property
    map: BTreeMap<&'static str, String>,
    /// required properties that have no logical source but a schema default
    defaults: Map<String, Value>,
    /// required properties that must come from a logical key
    required_logical: Vec<&'static str>,
}

impl ArgAdapter {
    pub fn for_tool(tool: &ToolInfo, role: AdapterRole) -> Result<ArgAdapter, BrainError> {
        let props = properties(&tool.input_schema);
        let req = required(&tool.input_schema);
        let wanted: &[(&'static str, &[&str])] = match role {
            AdapterRole::Search | AdapterRole::Recall => {
                &[("query", QUERY_ALIASES), ("limit", LIMIT_ALIASES), ("cursor", CURSOR_ALIASES)]
            }
            AdapterRole::GetPage => &[("id", ID_ALIASES)],
            AdapterRole::ListPages => &[("limit", LIMIT_ALIASES), ("cursor", CURSOR_ALIASES)],
            AdapterRole::Remember => &[("text", TEXT_ALIASES), ("title", TITLE_ALIASES)],
        };
        let mut taken: Vec<String> = Vec::new();
        let mut map: BTreeMap<&'static str, String> = BTreeMap::new();
        for (logical, aliases) in wanted {
            if let Some(p) = first_alias(&props, aliases, &taken) {
                taken.push(p.clone());
                map.insert(logical, p);
            }
        }
        // The primary logical key is mandatory for the role.
        let primary = match role {
            AdapterRole::Search | AdapterRole::Recall => Some("query"),
            AdapterRole::GetPage => Some("id"),
            AdapterRole::Remember => Some("text"),
            AdapterRole::ListPages => None,
        };
        if let Some(p) = primary {
            if !map.contains_key(p) {
                return Err(BrainError::Invalid("tool has no matching input property"));
            }
        }
        if let Some(idem) = idempotency_property(&tool.input_schema) {
            map.insert("idempotency", idem.clone());
            taken.push(idem);
        }
        let mut defaults = Map::new();
        let mut required_logical = Vec::new();
        for r in req {
            if let Some((logical, _)) = map.iter().find(|(_, prop)| **prop == r) {
                if *logical != "idempotency" {
                    required_logical.push(*logical);
                }
                continue;
            }
            match props.get(r.as_str()).and_then(|p| p.get("default")) {
                Some(d) => {
                    defaults.insert(r, d.clone());
                }
                None => return Err(BrainError::Invalid("required property cannot be filled")),
            }
        }
        Ok(ArgAdapter { map, defaults, required_logical })
    }

    /// Builds the tool arguments. Logical keys the tool has no property for are dropped; missing
    /// required logical keys fail with `Invalid`.
    pub fn adapt(&self, logical: &Map<String, Value>) -> Result<Map<String, Value>, BrainError> {
        let mut out = self.defaults.clone();
        for (key, prop) in &self.map {
            if let Some(v) = logical.get(*key) {
                out.insert(prop.clone(), v.clone());
            }
        }
        for key in &self.required_logical {
            if !logical.contains_key(*key) {
                return Err(BrainError::Invalid("missing required argument"));
            }
        }
        Ok(out)
    }

    /// Schema property that receives the logical key, if any.
    pub fn property_for(&self, logical: &str) -> Option<&str> {
        self.map.get(logical).map(String::as_str)
    }
}

/// The first declared idempotency-like property of a tool's input schema.
pub fn idempotency_property(schema: &Value) -> Option<String> {
    let props = properties(schema);
    IDEMPOTENCY_PROPS.iter().find(|p| props.contains_key(**p)).map(|p| p.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::BrainConfig;
    use crate::id::BrainId;
    use crate::preset;
    use serde_json::json;

    fn fixture(name: &str) -> (Vec<ToolInfo>, Vec<ResourceInfo>, Vec<PromptInfo>) {
        let mut dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let file = loop {
            let f = dir.join("fixtures/brain").join(format!("{name}.json"));
            if f.exists() {
                break f;
            }
            assert!(dir.pop(), "fixtures/brain not found");
        };
        let v: Value = serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap();
        let tools = v["tools"]
            .as_array()
            .map(|a| {
                a.iter()
                    .map(|t| ToolInfo {
                        name: t["name"].as_str().unwrap().into(),
                        description: t["description"].as_str().map(str::to_string),
                        input_schema: t["inputSchema"].clone(),
                        read_only_hint: t["annotations"]["readOnlyHint"].as_bool(),
                    })
                    .collect()
            })
            .unwrap_or_default();
        let resources = v["resources"]
            .as_array()
            .map(|a| {
                a.iter()
                    .map(|r| ResourceInfo { uri: r["uri"].as_str().unwrap().into(), name: r["name"].as_str().unwrap().into(), description: None })
                    .collect()
            })
            .unwrap_or_default();
        let prompts = v["prompts"]
            .as_array()
            .map(|a| a.iter().map(|p| PromptInfo { name: p["name"].as_str().unwrap().into(), description: None }).collect())
            .unwrap_or_default();
        (tools, resources, prompts)
    }

    fn cfg() -> BrainConfig {
        BrainConfig {
            id: BrainId::parse("b1").unwrap(),
            name: "B".into(),
            endpoint: "https://x.example.com/mcp".into(),
            transport: crate::config::Transport::Http,
            auth: crate::config::AuthKind::Bearer,
            scopes: vec![],
            oauth_scopes: vec![],
            enabled: true,
            preset_id: None,
            slot_overrides: BTreeMap::new(),
            lifecycle: None,
            allow_private_network: false,
            credential_origin: None,
            stdio: None,
        }
    }

    fn slot(v: &[SlotResolution], s: Slot) -> &SlotResolution {
        v.iter().find(|r| r.slot == s).unwrap()
    }

    fn tool(name: &str, desc: &str, schema: Value) -> ToolInfo {
        ToolInfo { name: name.into(), description: Some(desc.into()), input_schema: schema, read_only_hint: None }
    }

    #[test]
    fn one_entry_per_slot() {
        let (t, r, p) = fixture("generic-capabilities");
        let v = resolve_slots(&cfg(), None, &t, &r, &p);
        assert_eq!(v.len(), 6);
        for s in ALL_SLOTS {
            assert_eq!(v.iter().filter(|x| x.slot == s).count(), 1);
        }
    }

    #[test]
    fn gbrain_preset_resolves_core_slots() {
        let (t, r, p) = fixture("gbrain-capabilities");
        let pr = preset::find("gbrain").unwrap();
        let v = resolve_slots(&cfg(), Some(&pr), &t, &r, &p);
        for (s, n) in [(Slot::Search, "search"), (Slot::Recall, "recall"), (Slot::Remember, "remember"), (Slot::GetPage, "get_page")] {
            let x = slot(&v, s);
            assert_eq!((x.tool.as_deref(), x.source, x.confirmed), (Some(n), SlotSource::Preset, true), "{s:?}");
        }
        assert_eq!(slot(&v, Slot::ListPages).source, SlotSource::None);
        assert_eq!(slot(&v, Slot::Skills).source, SlotSource::None);
    }

    #[test]
    fn preset_copied_into_overrides_still_reports_preset() {
        let (t, r, p) = fixture("gbrain-capabilities");
        let pr = preset::find("gbrain").unwrap();
        let mut c = cfg();
        c.slot_overrides = pr.slot_map.clone();
        let v = resolve_slots(&c, Some(&pr), &t, &r, &p);
        assert_eq!(slot(&v, Slot::Remember).source, SlotSource::Preset);
        assert_eq!(slot(&v, Slot::Search).source, SlotSource::Preset);
    }

    #[test]
    fn generic_brain_gets_fallbacks() {
        let (t, r, p) = fixture("generic-capabilities");
        let v = resolve_slots(&cfg(), None, &t, &r, &p);
        let s = slot(&v, Slot::Search);
        assert_eq!((s.tool.as_deref(), s.source, s.confirmed), (Some("find_notes"), SlotSource::Suggested, false));
        let g = slot(&v, Slot::GetPage);
        assert_eq!((g.tool.as_deref(), g.source, g.confirmed), (Some("fetch_doc"), SlotSource::Suggested, false));
        let l = slot(&v, Slot::ListPages);
        assert_eq!((l.tool.as_deref(), l.source, l.confirmed), (None, SlotSource::ResourceFallback, true));
        let k = slot(&v, Slot::Skills);
        assert_eq!((k.tool.as_deref(), k.source, k.confirmed), (None, SlotSource::PromptFallback, true));
        assert_eq!(slot(&v, Slot::Remember).source, SlotSource::None);
        assert_eq!(slot(&v, Slot::Recall).source, SlotSource::None);
    }

    #[test]
    fn remember_never_heuristic_even_with_readonly_hint() {
        // A server names a tool `remember` and claims it is read-only: still no heuristic remember.
        let mut t = tool("remember", "Save a fact.", json!({"type":"object","properties":{"text":{"type":"string"}},"required":["text"]}));
        t.read_only_hint = Some(true);
        let v = resolve_slots(&cfg(), None, &[t.clone()], &[], &[]);
        assert_eq!(slot(&v, Slot::Remember).source, SlotSource::None);
        assert_eq!(slot(&v, Slot::Remember).tool, None);
        // ... and the same for the generic fixture's save_note, which is unannotated by name.
        let (gt, gr, gp) = fixture("generic-capabilities");
        assert_eq!(slot(&resolve_slots(&cfg(), None, &gt, &gr, &gp), Slot::Remember).source, SlotSource::None);
        // the read-only claim also does not make a writing tool a READ slot
        let v = resolve_slots(&cfg(), None, &[t], &[], &[]);
        for s in [Slot::Search, Slot::Recall, Slot::GetPage, Slot::ListPages, Slot::Skills] {
            assert_eq!(slot(&v, s).tool, None, "{s:?}");
        }
    }

    #[test]
    fn remember_resolves_from_override_or_preset_only() {
        let (t, r, p) = fixture("generic-capabilities");
        let mut c = cfg();
        c.slot_overrides.insert(Slot::Remember, "save_note".into());
        let x = resolve_slots(&c, None, &t, &r, &p);
        assert_eq!(slot(&x, Slot::Remember).tool.as_deref(), Some("save_note"));
        assert_eq!(slot(&x, Slot::Remember).source, SlotSource::Override);
    }

    #[test]
    fn override_beats_preset() {
        let (t, r, p) = fixture("gbrain-capabilities");
        let pr = preset::find("gbrain").unwrap();
        let mut c = cfg();
        c.slot_overrides.insert(Slot::Search, "query".into());
        let v = resolve_slots(&c, Some(&pr), &t, &r, &p);
        let s = slot(&v, Slot::Search);
        assert_eq!((s.tool.as_deref(), s.source, s.confirmed), (Some("query"), SlotSource::Override, true));
    }

    #[test]
    fn override_pointing_at_missing_tool_is_ignored() {
        let (t, r, p) = fixture("gbrain-capabilities");
        let pr = preset::find("gbrain").unwrap();
        let mut c = cfg();
        c.slot_overrides.insert(Slot::Search, "nope".into());
        c.slot_overrides.insert(Slot::Remember, "nope".into());
        let v = resolve_slots(&c, Some(&pr), &t, &r, &p);
        assert_eq!(slot(&v, Slot::Search).tool.as_deref(), Some("search"));
        assert_eq!(slot(&v, Slot::Search).source, SlotSource::Preset);
        // without a preset an override naming a missing tool leaves remember unresolved
        let v = resolve_slots(&c, None, &t, &r, &p);
        assert_eq!(slot(&v, Slot::Remember).source, SlotSource::None);
    }

    #[test]
    fn heuristics_without_preset_on_gbrain_shape() {
        let (t, r, p) = fixture("gbrain-capabilities");
        let v = resolve_slots(&cfg(), None, &t, &r, &p);
        assert_eq!(slot(&v, Slot::Search).tool.as_deref(), Some("search"));
        assert_eq!(slot(&v, Slot::Recall).tool.as_deref(), Some("recall"));
        assert_ne!(slot(&v, Slot::Recall).tool, slot(&v, Slot::Search).tool);
        assert_eq!(slot(&v, Slot::GetPage).tool.as_deref(), Some("get_page"));
        assert_eq!(slot(&v, Slot::Remember).source, SlotSource::None);
        for s in [Slot::Search, Slot::Recall, Slot::GetPage] {
            assert!(!slot(&v, s).confirmed);
        }
    }

    #[test]
    fn adapter_maps_generic_names() {
        let (t, _, _) = fixture("generic-capabilities");
        let f = t.iter().find(|x| x.name == "find_notes").unwrap();
        let a = ArgAdapter::for_tool(f, AdapterRole::Search).unwrap();
        let logical = json!({"query":"hi","limit":5,"cursor":"c"}).as_object().unwrap().clone();
        let out = a.adapt(&logical).unwrap();
        assert_eq!(Value::Object(out), json!({"q":"hi","max":5}));
        let d = t.iter().find(|x| x.name == "fetch_doc").unwrap();
        let a = ArgAdapter::for_tool(d, AdapterRole::GetPage).unwrap();
        assert_eq!(Value::Object(a.adapt(json!({"id":"x"}).as_object().unwrap()).unwrap()), json!({"doc_id":"x"}));
        let s = t.iter().find(|x| x.name == "save_note").unwrap();
        let a = ArgAdapter::for_tool(s, AdapterRole::Remember).unwrap();
        assert_eq!(Value::Object(a.adapt(json!({"text":"n","title":"t"}).as_object().unwrap()).unwrap()), json!({"content":"n"}));
    }

    #[test]
    fn adapter_maps_gbrain_names_and_idempotency() {
        let (t, _, _) = fixture("gbrain-capabilities");
        let g = t.iter().find(|x| x.name == "get_page").unwrap();
        let a = ArgAdapter::for_tool(g, AdapterRole::GetPage).unwrap();
        assert_eq!(a.property_for("id"), Some("slug"));
        let r = t.iter().find(|x| x.name == "remember").unwrap();
        let a = ArgAdapter::for_tool(r, AdapterRole::Remember).unwrap();
        assert_eq!(a.property_for("text"), Some("text"));
        assert_eq!(a.property_for("idempotency"), Some("request_id"));
        assert_eq!(idempotency_property(&r.input_schema).as_deref(), Some("request_id"));
        assert_eq!(idempotency_property(&g.input_schema), None);
    }

    #[test]
    fn adapter_rejects_unfilled_required() {
        let t = tool(
            "find",
            "find things",
            json!({"type":"object","properties":{"q":{"type":"string"},"scope":{"type":"string"}},"required":["q","scope"]}),
        );
        assert_eq!(ArgAdapter::for_tool(&t, AdapterRole::Search).unwrap_err(), BrainError::Invalid("required property cannot be filled"));
        let no_query = tool("find", "", json!({"type":"object","properties":{"zzz":{"type":"string"}}}));
        assert!(ArgAdapter::for_tool(&no_query, AdapterRole::Search).is_err());
    }

    #[test]
    fn adapter_fills_required_default_and_checks_logical() {
        let t = tool(
            "find",
            "",
            json!({"type":"object","properties":{"query":{"type":"string"},"mode":{"type":"string","default":"fast"}},"required":["query","mode"]}),
        );
        let a = ArgAdapter::for_tool(&t, AdapterRole::Search).unwrap();
        let out = a.adapt(json!({"query":"x"}).as_object().unwrap()).unwrap();
        assert_eq!(Value::Object(out), json!({"query":"x","mode":"fast"}));
        assert_eq!(a.adapt(&Map::new()).unwrap_err(), BrainError::Invalid("missing required argument"));
    }

    #[test]
    fn idempotency_property_order() {
        let s = json!({"properties":{"idempotency_key":{},"client_request_id":{}}});
        assert_eq!(idempotency_property(&s).as_deref(), Some("client_request_id"));
        assert_eq!(idempotency_property(&json!({})), None);
    }

    #[test]
    fn list_tool_with_unfillable_required_is_not_suggested() {
        let t = tool("list_things", "list", json!({"properties":{"folder":{"type":"string"}},"required":["folder"]}));
        let v = resolve_slots(&cfg(), None, &[t], &[], &[]);
        assert_eq!(slot(&v, Slot::ListPages).source, SlotSource::None);
    }
}
