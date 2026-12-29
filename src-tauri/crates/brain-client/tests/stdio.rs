//! Plan 04-24: stdio transport env isolation against the Node fixture child.
use brain_client::auth::BrainAuth;
use brain_client::config::{AuthKind, BrainConfig, StdioSpec, Transport};
use brain_client::session::BrainSession;
use brain_client::BrainId;
use secrets::SecretString;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Duration;

fn node() -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path).map(|d| d.join("node")).find(|p| p.is_file())
}

fn fixture() -> String {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../fixtures/brain/stdio-server.mjs")
        .canonicalize()
        .unwrap()
        .to_string_lossy()
        .into_owned()
}

fn cfg(id: &str, node: &std::path::Path, env: Option<&str>) -> BrainConfig {
    BrainConfig {
        id: BrainId::parse(id).unwrap(),
        name: id.into(),
        endpoint: "stdio:node".into(),
        transport: Transport::Stdio,
        auth: if env.is_some() { AuthKind::Bearer } else { AuthKind::None },
        scopes: vec![],
        oauth_scopes: vec![],
        enabled: true,
        preset_id: None,
        slot_overrides: BTreeMap::new(),
        lifecycle: None,
        allow_private_network: false,
        credential_origin: None,
        stdio: Some(StdioSpec {
            command: node.to_string_lossy().into_owned(),
            args: vec![fixture()],
            credential_env: env.map(String::from),
        }),
    }
}

async fn env_of(c: &BrainConfig, cred: Option<&str>, dir: &std::path::Path) -> (BrainSession, BTreeMap<String, String>) {
    let auth = match cred {
        Some(t) => BrainAuth::Bearer(SecretString::from(t.to_string())),
        None => BrainAuth::None,
    };
    let s = BrainSession::connect_stdio(c, auth, &dir.join("cwd"), None, Duration::from_secs(15)).await.unwrap();
    let r = s.call_tool("env_dump", None).await.unwrap();
    let v = r.structured_content.expect("structured env");
    let env: BTreeMap<String, String> = serde_json::from_value(v["env"].clone()).unwrap();
    (s, env)
}

macro_rules! need_node {
    () => {
        match node() {
            Some(n) => n,
            None => {
                eprintln!("SKIP: node not on PATH");
                return;
            }
        }
    };
}

#[tokio::test(flavor = "multi_thread")]
async fn child_env_has_only_path_and_own_credential() {
    let n = need_node!();
    let d = tempfile::tempdir().unwrap();
    let (s, env) = env_of(&cfg("st-a", &n, Some("MY_BRAIN_KEY")), Some("tok-STDIO-a"), d.path()).await;
    // the OS/node may add PWD-like vars or macOS __CF_USER_TEXT_ENCODING; none come from the app.
    assert_eq!(env.get("MY_BRAIN_KEY").map(String::as_str), Some("tok-STDIO-a"));
    assert!(env.contains_key("PATH"));
    let extra: Vec<_> = env.keys().filter(|k| !matches!(k.as_str(), "PATH" | "MY_BRAIN_KEY" | "PWD" | "SHLVL" | "_" | "OLDPWD" | "__CF_USER_TEXT_ENCODING")).collect();
    assert!(extra.is_empty(), "unexpected env keys: {extra:?}");
    s.close();
}

#[tokio::test(flavor = "multi_thread")]
async fn app_env_not_inherited() {
    let n = need_node!();
    std::env::set_var("LATTICE_APP_SENTINEL", "sentinel-value-xyz");
    let d = tempfile::tempdir().unwrap();
    let (s, env) = env_of(&cfg("st-b", &n, None), None, d.path()).await;
    assert!(!env.contains_key("LATTICE_APP_SENTINEL"));
    assert!(!env.values().any(|v| v.contains("sentinel-value-xyz")));
    assert!(!env.contains_key("HOME"));
    s.close();
}

#[tokio::test(flavor = "multi_thread")]
async fn two_brains_do_not_share_env() {
    let n = need_node!();
    let d = tempfile::tempdir().unwrap();
    let (sa, ea) = env_of(&cfg("st-c", &n, Some("KEY_ONE")), Some("secret-one"), d.path()).await;
    let (sb, eb) = env_of(&cfg("st-d", &n, Some("KEY_TWO")), Some("secret-two"), d.path()).await;
    assert_eq!(ea.get("KEY_ONE").map(String::as_str), Some("secret-one"));
    assert!(!ea.contains_key("KEY_TWO") && !ea.values().any(|v| v == "secret-two"));
    assert_eq!(eb.get("KEY_TWO").map(String::as_str), Some("secret-two"));
    assert!(!eb.contains_key("KEY_ONE") && !eb.values().any(|v| v == "secret-one"));
    sa.close();
    sb.close();
}

fn alive(pid: u32) -> bool {
    std::process::Command::new("kill").args(["-0", &pid.to_string()]).output().map(|o| o.status.success()).unwrap_or(false)
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn child_killed_on_close() {
    let n = need_node!();
    let d = tempfile::tempdir().unwrap();
    let (s, _) = env_of(&cfg("st-e", &n, None), None, d.path()).await;
    let pid = s.child_pid().expect("pid");
    assert!(alive(pid));
    s.close();
    drop(s);
    let mut gone = false;
    for _ in 0..50 {
        if !alive(pid) {
            gone = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(gone, "child {pid} still running after close");
}

#[tokio::test(flavor = "multi_thread")]
async fn relative_command_rejected() {
    let n = need_node!();
    let mut c = cfg("st-f", &n, None);
    c.stdio.as_mut().unwrap().command = "node".into();
    let d = tempfile::tempdir().unwrap();
    let r = BrainSession::connect_stdio(&c, BrainAuth::None, &d.path().join("cwd"), None, Duration::from_secs(5)).await;
    assert!(r.is_err());
}
