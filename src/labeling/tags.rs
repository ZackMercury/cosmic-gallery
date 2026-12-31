//! Tag parsing and normalization for model output.

use std::collections::HashSet;

pub fn parse_tags(text: &str) -> Vec<String> {
    let text = text.rsplit("<channel|>").next().unwrap_or(text);
    let mut tags = Vec::new();
    let mut seen = HashSet::new();
    for part in text.split(|c| matches!(c, ',' | '\n' | ';' | '|')) {
        let cleaned = normalize_tag(part);
        if cleaned.is_empty() || cleaned.len() > 60 {
            continue;
        }
        if seen.insert(cleaned.clone()) {
            tags.push(cleaned);
        }
        if tags.len() >= 40 {
            break;
        }
    }
    tags
}

pub(super) fn normalize_tag(input: &str) -> String {
    let mut text = input.trim().to_lowercase();
    text = text
        .trim_start_matches(|c: char| {
            c.is_ascii_digit()
                || matches!(
                    c,
                    '-' | '*' | '•' | '·' | '.' | ')' | ' ' | '\t' | '"' | '\'' | '[' | ']' | '`'
                )
        })
        .to_string();
    if let Some(rest) = text.strip_prefix("tags:") {
        text = rest.trim().to_string();
    }
    text = text
        .trim_matches(|c: char| {
            matches!(
                c,
                '.' | ',' | ':' | ';' | '"' | '\'' | '`' | '[' | ']' | '(' | ')' | ' '
            )
        })
        .to_string();
    // Keep only readable tag characters.
    let filtered: String = text
        .chars()
        .filter(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_' | '/'))
        .collect();
    filtered.split_whitespace().collect::<Vec<_>>().join(" ")
}
