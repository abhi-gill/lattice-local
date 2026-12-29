use vault_index::scan_note;

const CASES: &str = include_str!("../../../../fixtures/grammar-golden/cases.json");

fn corpus() -> Vec<serde_json::Value> {
    serde_json::from_str(CASES).expect("cases.json")
}

#[test]
fn golden_corpus_matches() {
    // Path check: the corpus is the shared one under fixtures/grammar-golden.
    assert!(std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../fixtures/grammar-golden/cases.json")
        .exists());
    let cases = corpus();
    let mut failures = Vec::new();
    for c in &cases {
        let id = c["id"].as_str().unwrap();
        let input = c["input"].as_str().unwrap();
        let got = serde_json::to_value(scan_note(input)).unwrap();
        if got != c["expect"] {
            failures.push(format!("{id}\n  got:    {got}\n  expect: {}", c["expect"]));
        }
    }
    println!("golden cases: {}", cases.len());
    assert!(
        failures.is_empty(),
        "{} of {} failed:\n{}",
        failures.len(),
        cases.len(),
        failures.join("\n")
    );
}

#[test]
fn truncated_prefixes_never_panic() {
    for c in corpus() {
        let input = c["input"].as_str().unwrap();
        for (i, _) in input
            .char_indices()
            .chain(std::iter::once((input.len(), ' ')))
        {
            let _ = scan_note(&input[..i]);
        }
    }
}

#[test]
fn hostile_inputs_are_linear_and_safe() {
    let a = "[[".repeat(20_000);
    let b = "#".repeat(50_000);
    let c = "[x](".repeat(20_000);
    let d = format!("---\n{}\n---\n", "a: [".repeat(1000));
    for s in [a, b, c, d] {
        let _ = scan_note(&s);
    }
}

#[test]
fn parity_rules_from_ts_extractor() {
    let m = scan_note("[[a [[b]]\n");
    assert_eq!(m.links.len(), 1);
    assert_eq!(m.links[0].original, "[[b]]");
    let m = scan_note("---\na: 1\na: 2\n---\n");
    assert!(m.frontmatter_error);
    let m = scan_note("---\n- a\n---\n");
    assert!(m.frontmatter_error);
    let m = scan_note("#2024/1 #2024\n");
    assert_eq!(m.tags.len(), 1);
    assert_eq!(m.tags[0].tag, "#2024/1");
}
