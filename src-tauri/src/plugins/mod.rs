//! Plugin-compat layer (Phase 5). This plan (05-01) lands ONLY the S1 spike: the hash-pinned custom
//! URI scheme loader that proves plugin code can run under the hardened CSP with no eval relaxation
//! (D-02). The shim, broker surface and grant table are built by later Phase 5 plans.

pub mod scheme;
