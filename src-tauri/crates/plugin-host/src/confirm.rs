//! Native confirmation for grant elevation (D-06). A fresh install carries only its manifest-declared
//! minimum; WIDENING the grant set requires an explicit native OK/Cancel dialog (precedent: 04-24
//! "Run local program?"). `grant_prompt` builds that dialog's copy. This mirrors the app's existing
//! `Confirm` trait (D-07 reuse) so the command layer can hand the host its native confirmer. 05-06
//! edits ONLY this file + `grants.rs` (never crate `lib.rs`).

use crate::grants::GrantRule;

/// Asks the owner to confirm a privileged change. Production is a native blocking OK/Cancel dialog;
/// tests use a fixed-answer double. Messages carry only plugin NAME + the effect, never paths/secrets.
pub trait Confirm: Send + Sync {
    fn confirm(&self, title: &str, message: &str) -> bool;
}

/// Fixed-answer confirmer for tests and for the fresh-install path (no elevation requested).
pub struct AutoConfirm(pub bool);

impl Confirm for AutoConfirm {
    fn confirm(&self, _title: &str, _message: &str) -> bool {
        self.0
    }
}

/// Disclosed whenever `exec.git` is granted: a repo's `.git/config`/hooks can run on ordinary git
/// commands, so this grant is effectively arbitrary code execution (D-08, accepted + disclosed).
pub const GIT_ARBITRARY_CODE_DISCLOSURE: &str =
    "Note: git can run arbitrary code via repository hooks and .git/config — this permission grants code execution.";

/// Honest-model consent line (D-01): a grant narrows a WELL-BEHAVED plugin's expected behavior; it is
/// NOT a defense against hostile curated code, and must say so in the consent copy.
pub const HONEST_MODEL_LINE: &str =
    "A permission limits a plugin's expected behavior — it is not a guarantee against a malicious plugin.";

/// Human description of one grant rule for the native consent dialog. Carries only the already-curated
/// host/glob the plugin declared, never a secret or an absolute path.
fn describe(rule: &GrantRule) -> String {
    match rule {
        GrantRule::FsVaultRead => "Read notes in your vault".to_string(),
        GrantRule::FsVaultWrite => "Write files in your vault".to_string(),
        GrantRule::FsAdapter { glob } => format!("Access plugin files: {glob}"),
        GrantRule::NetHost { host } => format!("Network: {host}"),
        GrantRule::ExecGit => "Run git".to_string(),
        GrantRule::Clipboard => "Read and write the clipboard".to_string(),
        GrantRule::OpenExternal => "Open external links and files".to_string(),
    }
}

/// Build the native OK/Cancel dialog `(title, body)` for granting `added` to plugin `id` (D-06). The
/// body lists each newly-added resource in human terms, discloses `exec.git`'s arbitrary-code power
/// (D-08), and always carries the honest-model line (D-01). Called ONLY on a widening delta.
pub fn grant_prompt(id: &str, added: &[GrantRule]) -> (String, String) {
    let title = format!("Allow new permissions for \"{id}\"?");
    let mut body = String::from("This plugin is requesting:\n");
    for rule in added {
        body.push_str("  \u{2022} ");
        body.push_str(&describe(rule));
        body.push('\n');
    }
    if added.iter().any(|r| matches!(r, GrantRule::ExecGit)) {
        body.push('\n');
        body.push_str(GIT_ARBITRARY_CODE_DISCLOSURE);
        body.push('\n');
    }
    body.push('\n');
    body.push_str(HONEST_MODEL_LINE);
    (title, body)
}
