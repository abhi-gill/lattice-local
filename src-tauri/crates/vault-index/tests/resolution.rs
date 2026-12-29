use vault_index::{resolve_linkpath, FileSet};

const CORPUS: &str = include_str!("../../../../fixtures/grammar-golden/resolution.json");

#[test]
fn resolution_corpus_matches() {
    let v: serde_json::Value = serde_json::from_str(CORPUS).unwrap();
    let files = FileSet::new(
        v["files"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f.as_str().unwrap().to_string()),
    );
    let cases = v["cases"].as_array().unwrap();
    let mut failures = Vec::new();
    for c in cases {
        let got = resolve_linkpath(
            &files,
            c["linktext"].as_str().unwrap(),
            c["source"].as_str().unwrap(),
        );
        let expect = c["expect"].as_str().map(str::to_string);
        if got != expect {
            failures.push(format!("{}: got {got:?}, expected {expect:?}", c["id"]));
        }
    }
    println!("resolution cases: {}", cases.len());
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

mod deltas {
    use vault_index::{scan_note, Index};

    fn put(idx: &mut Index, path: &str, text: &str) -> vault_index::Delta {
        let meta = if path.ends_with(".md") {
            Some(scan_note(text))
        } else {
            None
        };
        idx.upsert(path, 0, text.len() as u64, meta)
    }

    #[test]
    fn creating_a_target_moves_links_from_unresolved_to_resolved() {
        let mut idx = Index::new();
        put(&mut idx, "a.md", "[[Target]] and [[Target]]");
        put(&mut idx, "b.md", "[[target]]");
        assert_eq!(idx.unresolved_links()["a.md"]["Target"], 2);
        assert!(idx.resolved_links().get("a.md").is_none());
        let d = put(&mut idx, "dir/Target.md", "hello");
        assert_eq!(d.resolved["a.md"].as_ref().unwrap()["dir/Target.md"], 2);
        assert_eq!(d.resolved["b.md"].as_ref().unwrap()["dir/Target.md"], 1);
        assert!(d.unresolved["a.md"].as_ref().unwrap().is_empty());
        assert_eq!(idx.backlinks("dir/Target.md").len(), 2);
        assert!(idx.unresolved_links().is_empty());
    }

    #[test]
    fn deleting_a_target_does_the_reverse() {
        let mut idx = Index::new();
        put(&mut idx, "a.md", "[[T]]");
        put(&mut idx, "T.md", "x");
        assert_eq!(idx.backlinks("T.md")["a.md"], 1);
        let d = idx.remove("T.md");
        assert_eq!(d.removes, vec!["T.md".to_string()]);
        assert_eq!(d.unresolved["a.md"].as_ref().unwrap()["T"], 1);
        assert!(d.resolved["a.md"].as_ref().unwrap().is_empty());
        assert!(idx.backlinks("T.md").is_empty());
        assert!(idx.resolved_links().is_empty());
    }

    #[test]
    fn removing_a_source_emits_none_and_drops_backlinks() {
        let mut idx = Index::new();
        put(&mut idx, "a.md", "[[T]]");
        put(&mut idx, "T.md", "x");
        let d = idx.remove("a.md");
        assert_eq!(d.resolved.get("a.md"), Some(&None));
        assert_eq!(d.unresolved.get("a.md"), Some(&None));
        assert!(idx.backlinks("T.md").is_empty());
        assert_eq!(idx.note_count(), 1);
    }

    #[test]
    fn rename_is_remove_plus_upsert() {
        let mut idx = Index::new();
        put(&mut idx, "a.md", "[[Old]]");
        put(&mut idx, "Old.md", "x");
        idx.remove("Old.md");
        let d = put(&mut idx, "New.md", "x");
        assert!(d.resolved.is_empty(), "a.md links Old, not New");
        put(&mut idx, "Old.md", "x");
        assert_eq!(idx.backlinks("Old.md")["a.md"], 1);
    }

    #[test]
    fn self_links_embeds_and_duplicates_count() {
        let mut idx = Index::new();
        put(&mut idx, "a.md", "[[#H]] [[a]] ![[a]] [[a#^b]]\n# H");
        assert_eq!(idx.resolved_links()["a.md"]["a.md"], 4);
        assert_eq!(idx.backlinks("a.md")["a.md"], 4);
    }

    #[test]
    fn attachments_resolve_when_the_file_exists() {
        let mut idx = Index::new();
        put(&mut idx, "a.md", "![[pic.png]]");
        assert_eq!(idx.unresolved_links()["a.md"]["pic.png"], 1);
        let d = put(&mut idx, "img/pic.png", "");
        assert_eq!(d.resolved["a.md"].as_ref().unwrap()["img/pic.png"], 1);
        assert!(idx.files().contains("img/pic.png"));
        assert_eq!(idx.note_count(), 1, "attachments carry no metadata");
    }

    #[test]
    fn adding_a_file_touches_only_sources_that_mention_it() {
        let mut idx = Index::new();
        for i in 0..50 {
            put(
                &mut idx,
                &format!("n{i}.md"),
                &format!("[[n{}]] [[Missing{}]]", (i + 1) % 50, i),
            );
        }
        put(&mut idx, "hub.md", "[[Newcomer]]");
        let total = idx.note_count();
        let d = put(&mut idx, "Newcomer.md", "hi");
        let touched = d.touched_sources();
        assert!(touched < total, "touched {touched} of {total}");
        assert_eq!(touched, 1, "only hub.md changes resolution");
        assert!(d.resolved.contains_key("hub.md"));
    }

    #[test]
    fn closer_duplicate_basename_redirects_existing_links() {
        let mut idx = Index::new();
        put(&mut idx, "x/y/src.md", "[[Dup]]");
        put(&mut idx, "other/Dup.md", "1");
        assert!(idx.resolved_links()["x/y/src.md"].contains_key("other/Dup.md"));
        let d = put(&mut idx, "x/y/Dup.md", "2");
        assert!(d.resolved["x/y/src.md"]
            .as_ref()
            .unwrap()
            .contains_key("x/y/Dup.md"));
        assert!(idx.backlinks("other/Dup.md").is_empty());
    }

    #[test]
    fn tags_aggregate_case_insensitively() {
        let mut idx = Index::new();
        put(&mut idx, "a.md", "#Foo and #foo");
        put(&mut idx, "b.md", "---\ntags: [foo, bar]\n---\n");
        let tags = idx.tags();
        assert_eq!(tags["#foo"].count, 3);
        assert_eq!(tags["#foo"].tag, "#Foo");
        assert_eq!(tags["#foo"].files.len(), 2);
        assert_eq!(tags["#bar"].count, 1);
    }
}
