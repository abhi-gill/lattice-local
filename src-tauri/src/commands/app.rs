use serde::Serialize;
use tauri::{AppHandle, Manager, Runtime};

/// Process-wide startup mode, resolved once from CLI args (`--local-only` / `--local`) or
/// `LATTICE_LOCAL_ONLY=1|true|yes` before the Tauri builder runs.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RuntimeMode {
    pub local_only: bool,
}

impl RuntimeMode {
    pub fn from_env_and_args() -> Self {
        let env_val = std::env::var("LATTICE_LOCAL_ONLY").ok();
        Self {
            local_only: parse_local_only(std::env::args().skip(1), env_val.as_deref()),
        }
    }
}

/// Pure parser for local-only startup switches (`--local-only`, `--local`, or `LATTICE_LOCAL_ONLY`).
pub fn parse_local_only<I, S>(args: I, env_val: Option<&str>) -> bool
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    if args
        .into_iter()
        .any(|a| matches!(a.as_ref(), "--local-only" | "--local"))
    {
        return true;
    }
    env_val.is_some_and(|v| {
        let t = v.trim();
        t == "1" || t.eq_ignore_ascii_case("true") || t.eq_ignore_ascii_case("yes")
    })
}

#[derive(Debug, Serialize)]
pub struct AppInfo {
    pub name: String,
    pub version: String,
    pub identifier: String,
    #[serde(rename = "localOnly")]
    pub local_only: bool,
}

#[tauri::command]
pub fn app_info<R: Runtime>(app: AppHandle<R>) -> AppInfo {
    let pkg = app.package_info();
    let local_only = app
        .try_state::<RuntimeMode>()
        .is_some_and(|m| m.local_only);
    AppInfo {
        name: pkg.name.clone(),
        version: pkg.version.to_string(),
        identifier: app.config().identifier.clone(),
        local_only,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_local_only_from_cli_flags_and_env() {
        assert!(!parse_local_only(["--other"], None));
        assert!(!parse_local_only(["--other"], Some("0")));
        assert!(!parse_local_only(["--other"], Some("false")));
        assert!(parse_local_only(["--local-only"], None));
        assert!(parse_local_only(["--foo", "--local"], None));
        assert!(parse_local_only(Vec::<&str>::new(), Some("1")));
        assert!(parse_local_only(Vec::<&str>::new(), Some("true")));
        assert!(parse_local_only(Vec::<&str>::new(), Some("YES")));
    }
}
