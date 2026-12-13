//! Builds FTS5 queries from typed text. Each word becomes a quoted prefix
//! term, so punctuation and FTS operators typed by the user are inert.

/// `"north star"` → `"north"* "star"*`. `None` when nothing searchable remains.
pub(crate) fn fts_query(text: &str) -> Option<String> {
    let terms: Vec<String> = words(text).map(|word| format!("\"{word}\"*")).collect();
    (!terms.is_empty()).then(|| terms.join(" "))
}

/// A `LIKE` pattern matching titles that start with the typed text.
pub(crate) fn title_prefix_pattern(text: &str) -> String {
    let mut pattern = String::new();
    for ch in text.trim().chars() {
        if matches!(ch, '%' | '_' | '\\') {
            pattern.push('\\');
        }
        pattern.push(ch);
    }
    pattern.push('%');
    pattern
}

fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .take(8)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_become_prefix_terms() {
        assert_eq!(fts_query("north").as_deref(), Some("\"north\"*"));
        assert_eq!(
            fts_query(" Maya  Chen ").as_deref(),
            Some("\"Maya\"* \"Chen\"*")
        );
    }

    #[test]
    fn operators_and_quotes_are_inert() {
        assert_eq!(
            fts_query("a\" OR b*").as_deref(),
            Some("\"a\"* \"OR\"* \"b\"*")
        );
        assert_eq!(fts_query("—  \"*"), None);
        assert_eq!(fts_query(""), None);
    }

    #[test]
    fn like_wildcards_are_escaped() {
        assert_eq!(title_prefix_pattern("50%_"), "50\\%\\_%");
    }
}
