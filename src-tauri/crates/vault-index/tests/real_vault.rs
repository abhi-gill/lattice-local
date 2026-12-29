//! Real-vault and scale checks. Logs counts only, never file names or note text (T-00-21 / T-01-39).
use std::path::Path;
use std::time::Instant;
use vault_fs::VaultRoot;
use vault_index::{scan_note, Index};
use walkdir::WalkDir;

const SCAN_BUDGET_MS: u128 = 2_000;
const SCALE_BUDGET_MS: u128 = 5_000;
const UPSERT_BUDGET_MS: u128 = 50;

/// Sorted (relative path, size, mtime) listing of everything under `dir`, `.git` included.
fn listing(dir: &Path) -> Vec<(String, u64, std::time::SystemTime)> {
    let mut v: Vec<_> = WalkDir::new(dir)
        .follow_links(false)
        .into_iter()
        .flatten()
        .filter(|e| e.file_type().is_file())
        .map(|e| {
            let md = e.metadata().unwrap();
            (
                e.path()
                    .strip_prefix(dir)
                    .unwrap()
                    .to_string_lossy()
                    .into_owned(),
                md.len(),
                md.modified().unwrap(),
            )
        })
        .collect();
    v.sort();
    v
}

#[test]
fn real_vault_scan_is_fast_and_read_only() {
    let Ok(dir) = std::env::var("LATTICE_FIXTURE_VAULT") else {
        println!("partial: real vault skipped (LATTICE_FIXTURE_VAULT unset)");
        return;
    };
    let dir = Path::new(&dir);
    let before = listing(dir);
    let root = VaultRoot::new(dir).unwrap();
    let t = Instant::now();
    let idx = Index::from_scan(&root).unwrap();
    let elapsed = t.elapsed().as_millis();

    let md_paths: Vec<&String> = idx.files().paths().filter(|p| p.ends_with(".md")).collect();
    let mut missing = 0;
    let mut fm_errors = 0;
    let mut links = 0;
    let mut tags = 0;
    let mut headings = 0;
    for p in &md_paths {
        match idx.metadata(p) {
            None => missing += 1,
            Some(m) => {
                fm_errors += usize::from(m.frontmatter_error);
                links += m.links.len() + m.embeds.len();
                tags += m.tags.len();
                headings += m.headings.len();
            }
        }
    }
    let unresolved: usize = idx
        .unresolved_links()
        .values()
        .map(|m| m.values().sum::<u32>() as usize)
        .sum();
    let resolved: usize = idx
        .resolved_links()
        .values()
        .map(|m| m.values().sum::<u32>() as usize)
        .sum();
    println!(
        "real vault: notes={} scanned={} missing_metadata={missing} frontmatter_errors={fm_errors} links={links} \
         resolved={resolved} unresolved={unresolved} tags={tags} headings={headings} distinct_tags={} scan_ms={elapsed}",
        md_paths.len(),
        idx.note_count(),
        idx.tags().len()
    );
    assert!(!md_paths.is_empty(), "zero notes found in fixture vault");
    assert_eq!(missing, 0, "every md file must produce CachedMetadata");
    assert!(links > 0, "no links found in a real vault");
    assert!(elapsed < SCAN_BUDGET_MS, "scan took {elapsed} ms");
    assert_eq!(before, listing(dir), "the scanner modified the vault");
}

#[test]
fn synthetic_5000_notes_scale() {
    const N: usize = 5_000;
    let tmp = tempfile::tempdir().unwrap();
    for i in 0..N {
        let folder = tmp.path().join(format!("f{}", i % 20));
        std::fs::create_dir_all(&folder).unwrap();
        let body = format!(
            "---\ntags: [t{}]\n---\n# Note {i}\n\nLinks [[note{}]] [[note{}]] [[note{}]] #topic{}\n",
            i % 10,
            (i + 1) % N,
            (i + 7) % N,
            (i + 13) % N,
            i % 25
        );
        std::fs::write(folder.join(format!("note{i}.md")), body).unwrap();
    }
    let root = VaultRoot::new(tmp.path()).unwrap();
    let t = Instant::now();
    let mut idx = Index::from_scan(&root).unwrap();
    let elapsed = t.elapsed().as_millis();
    println!("synthetic: notes={} scan_ms={elapsed}", idx.note_count());
    assert_eq!(idx.note_count(), N);
    assert!(
        elapsed < SCALE_BUDGET_MS,
        "scan of {N} notes took {elapsed} ms"
    );
    assert!(idx.unresolved_links().is_empty());

    let t = Instant::now();
    let delta = idx.upsert(
        "f0/extra.md",
        0,
        10,
        Some(scan_note("[[note1]] [[Brand New]]")),
    );
    let up = t.elapsed().as_millis();
    println!(
        "synthetic: upsert_ms={up} touched={}",
        delta.touched_sources()
    );
    assert!(up < UPSERT_BUDGET_MS, "upsert took {up} ms");
    let t = Instant::now();
    let delta = idx.upsert("f1/Brand New.md", 0, 1, Some(scan_note("x")));
    let up = t.elapsed().as_millis();
    assert!(up < UPSERT_BUDGET_MS, "creating a target took {up} ms");
    assert_eq!(delta.touched_sources(), 1);
}
