//! Vault metadata index: per-note CachedMetadata extraction and whole-vault link resolution.
//! Reads only (through `vault_fs`), never writes to the vault.
#![forbid(unsafe_code)]

mod frontmatter;
mod index;
mod position;
mod resolve;
mod scan;

pub use index::{Delta, Index, TagInfo};
pub use resolve::{resolve_linkpath, FileSet};
pub use scan::scan_note;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Loc {
    pub line: usize,
    pub col: usize,
    pub offset: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pos {
    pub start: Loc,
    pub end: Loc,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkCache {
    pub link: String,
    pub original: String,
    pub display_text: String,
    pub position: Pos,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TagCache {
    pub tag: String,
    pub position: Pos,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HeadingCache {
    pub heading: String,
    pub level: u8,
    pub position: Pos,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BlockCache {
    pub id: String,
    pub position: Pos,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CachedMetadata {
    pub links: Vec<LinkCache>,
    pub embeds: Vec<LinkCache>,
    pub tags: Vec<TagCache>,
    pub headings: Vec<HeadingCache>,
    pub blocks: Vec<BlockCache>,
    pub frontmatter_position: Option<Pos>,
    pub frontmatter: Option<serde_json::Value>,
    pub frontmatter_tags: Vec<String>,
    pub frontmatter_error: bool,
}
