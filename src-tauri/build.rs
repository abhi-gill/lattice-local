use std::fs;

fn main() {
    println!("cargo:rerun-if-changed=commands.list");
    let raw = fs::read_to_string("commands.list").expect("commands.list must exist");
    let names: Vec<&'static str> = raw
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(|l| &*Box::leak(l.to_string().into_boxed_str()))
        .collect();
    let commands: &'static [&'static str] = Box::leak(names.into_boxed_slice());

    tauri_build::try_build(
        tauri_build::Attributes::new()
            .app_manifest(tauri_build::AppManifest::new().commands(commands)),
    )
    .expect("failed to run tauri-build");
}
