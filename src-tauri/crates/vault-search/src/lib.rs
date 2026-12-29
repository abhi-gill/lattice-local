//! Vault-wide content search built on ripgrep's own libraries (grep-searcher + grep-regex), run in
//! parallel with rayon and cancellable. Bounded on every axis: query size, regex program size, file
//! size, matches per file/run, preview length. Queries and file contents are never logged.
#![forbid(unsafe_code)]

mod engine;
mod ignore;
mod query;

pub use engine::{
    search, validate, FileResult, Match, SearchError, SearchOptions, Summary, DEFAULT_LIMIT_MATCHES, MAX_BATCH_EVENTS,
    MAX_FILE_BYTES, MAX_MATCHES_PER_FILE, PREVIEW_CHARS,
};
pub use ignore::IgnoreFilters;
pub use query::{parse_query, Query, QueryError, Term, MAX_QUERY_LEN, MAX_TERMS};
