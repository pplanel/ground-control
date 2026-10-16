//! Fuzzy matching, as fzf and helix do it, for the room switcher and
//! completion.

use nucleo_matcher::pattern::{CaseMatching, Normalization, Pattern};
use nucleo_matcher::{Config, Matcher, Utf32Str};

/// `items` that match `query`, best first; with an empty query, all of
/// them in their order. Each item is matched by its text, and ties keep
/// the items' order.
///
/// ```ignore
/// let ranked = rank("gr", vec![("help", "help"), ("rerun", "gh rerun")]);
/// assert_eq!(ranked, ["rerun"]);
/// ```
pub(crate) fn rank<T>(query: &str, items: Vec<(T, String)>) -> Vec<T> {
    if query.trim().is_empty() {
        return items.into_iter().map(|(item, _)| item).collect();
    }
    let pattern = Pattern::parse(query, CaseMatching::Ignore, Normalization::Smart);
    let mut matcher = Matcher::new(Config::DEFAULT);
    let mut buf = Vec::new();
    let mut scored: Vec<(u32, usize, T)> = items
        .into_iter()
        .enumerate()
        .filter_map(|(i, (item, text))| {
            let score = pattern.score(Utf32Str::new(&text, &mut buf), &mut matcher)?;
            Some((score, i, item))
        })
        .collect();
    // Best first; ties in the items' order.
    scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    scored.into_iter().map(|(_, _, item)| item).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(query: &str, items: &[&str]) -> Vec<String> {
        rank(
            query,
            items
                .iter()
                .map(|s| (s.to_string(), s.to_string()))
                .collect(),
        )
    }

    #[test]
    fn fuzzy_matches_rank_starts_of_words_first() {
        assert_eq!(names("gr", &["help", "gh rerun", "quit"]), ["gh rerun"]);
        assert_eq!(
            names("cm", &["airshell", "claude-mesh", "crush_ui"]),
            ["claude-mesh"]
        );
        let an = names("an", &["duncan", "ana"]);
        assert_eq!(
            an.first().map(String::as_str),
            Some("ana"),
            "a start beats a middle"
        );
    }

    #[test]
    fn an_empty_query_keeps_everything_in_order() {
        assert_eq!(names(" ", &["b", "a"]), ["b", "a"]);
    }
}
