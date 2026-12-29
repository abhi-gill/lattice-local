//! Query grammar: `foo "bar baz" -qux path:Notes file:alpha tag:#todo /re.x/`.
//! Plain terms are ANDed; quotes make a phrase; `-` negates; `/.../` is a regex term.

pub const MAX_QUERY_LEN: usize = 512;
pub const MAX_TERMS: usize = 16;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Term {
    Plain(String),
    Phrase(String),
    Regex(String),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Query {
    pub terms: Vec<Term>,
    pub negated: Vec<String>,
    /// Case-insensitive substrings of the vault-relative path.
    pub path: Vec<String>,
    /// Case-insensitive substrings of the file name.
    pub file: Vec<String>,
    /// Tags without `#`, lowercased.
    pub tags: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum QueryError {
    #[error("query is too long")]
    QueryTooLong,
    #[error("query has too many terms")]
    TooManyTerms,
}

struct Word {
    text: String,
    starts_quoted: bool,
    balanced: bool,
}

/// Split on whitespace; a `"` toggles quote mode so spaces inside quotes stay in the word.
fn words(input: &str) -> Vec<Word> {
    let mut out = Vec::new();
    let mut chars = input.chars().peekable();
    while let Some(&c) = chars.peek() {
        if c.is_whitespace() {
            chars.next();
            continue;
        }
        let mut w = Word { text: String::new(), starts_quoted: c == '"', balanced: true };
        let mut in_q = false;
        while let Some(&c) = chars.peek() {
            if c == '"' {
                in_q = !in_q;
            } else if c.is_whitespace() && !in_q {
                break;
            } else {
                w.text.push(c);
            }
            chars.next();
        }
        w.balanced = !in_q;
        out.push(w);
    }
    out
}

fn value_of<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    let head = text.get(..key.len())?;
    if head.eq_ignore_ascii_case(key) && text[key.len()..].starts_with(':') {
        let v = &text[key.len() + 1..];
        (!v.is_empty()).then_some(v)
    } else {
        None
    }
}

pub fn parse_query(input: &str) -> Result<Query, QueryError> {
    if input.chars().count() > MAX_QUERY_LEN {
        return Err(QueryError::QueryTooLong);
    }
    let mut q = Query::default();
    let mut count = 0usize;
    for w in words(input) {
        if !w.balanced {
            // Unbalanced quotes degrade to plain terms (quote characters are dropped).
            for piece in w.text.split_whitespace() {
                q.terms.push(Term::Plain(piece.to_string()));
                count += 1;
            }
            continue;
        }
        if w.text.is_empty() {
            continue;
        }
        count += 1;
        if w.starts_quoted {
            q.terms.push(Term::Phrase(w.text));
            continue;
        }
        let t = w.text.as_str();
        if let Some(rest) = t.strip_prefix('-').filter(|r| !r.is_empty()) {
            q.negated.push(rest.to_string());
        } else if let Some(v) = value_of(t, "path") {
            q.path.push(v.to_lowercase());
        } else if let Some(v) = value_of(t, "file") {
            q.file.push(v.to_lowercase());
        } else if let Some(v) = value_of(t, "tag") {
            let v = v.trim_start_matches('#').to_lowercase();
            if !v.is_empty() {
                q.tags.push(v);
            }
        } else if t.len() >= 3 && t.starts_with('/') && t.ends_with('/') {
            q.terms.push(Term::Regex(t[1..t.len() - 1].to_string()));
        } else {
            q.terms.push(Term::Plain(t.to_string()));
        }
    }
    if count > MAX_TERMS {
        return Err(QueryError::TooManyTerms);
    }
    Ok(q)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_grammar() {
        let q = parse_query("foo \"bar baz\" -qux path:Notes file:alpha tag:#todo /re.x/").unwrap();
        assert_eq!(
            q,
            Query {
                terms: vec![Term::Plain("foo".into()), Term::Phrase("bar baz".into()), Term::Regex("re.x".into())],
                negated: vec!["qux".into()],
                path: vec!["notes".into()],
                file: vec!["alpha".into()],
                tags: vec!["todo".into()],
            }
        );
    }

    #[test]
    fn unbalanced_quote_degrades_to_plain_terms() {
        let q = parse_query("alpha \"beta gamma").unwrap();
        assert_eq!(
            q.terms,
            vec![Term::Plain("alpha".into()), Term::Plain("beta".into()), Term::Plain("gamma".into())]
        );
    }

    #[test]
    fn length_and_term_caps() {
        assert_eq!(parse_query(&"a".repeat(513)), Err(QueryError::QueryTooLong));
        assert!(parse_query(&"a".repeat(512)).is_ok());
        let many = (0..17).map(|i| format!("t{i}")).collect::<Vec<_>>().join(" ");
        assert_eq!(parse_query(&many), Err(QueryError::TooManyTerms));
        let ok = (0..16).map(|i| format!("t{i}")).collect::<Vec<_>>().join(" ");
        assert!(parse_query(&ok).is_ok());
    }

    #[test]
    fn lone_dash_and_empty_filters_are_plain() {
        let q = parse_query("- path: //").unwrap();
        assert_eq!(q.terms.len(), 3);
        assert!(q.path.is_empty() && q.negated.is_empty());
    }

    #[test]
    fn quoted_filter_value_keeps_spaces() {
        let q = parse_query("x path:\"My Notes\"").unwrap();
        assert_eq!(q.path, vec!["my notes".to_string()]);
    }
}
