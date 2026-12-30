// SPDX-FileCopyrightText: 2026 jonathannzhao
// SPDX-License-Identifier: BSD-3-Clause
//! Per-input ranking adjustments shared by the settings editor and AI Pinyin.
use crate::Map;

pub const PATH: &str = "translator/choice/candidate_weights";

pub fn valid_code(code: &str) -> bool {
    !code.is_empty() && code.bytes().all(|b| b.is_ascii_lowercase())
}

pub fn valid_text(text: &str) -> bool {
    // These two keys are compiler directives even inside nested maps.
    !matches!(text, "" | "__include" | "__patch") && text.trim() == text && !text.contains(char::is_control)
}

pub fn parse_score(score: &str) -> Option<f32> {
    score.trim().parse::<f32>().ok().filter(|s| s.is_finite())
}

/// Candidate texts are literal map keys, even if they contain a slash.
/// A malformed entry does not prevent its neighbours from taking effect.
pub fn entries(weights: &Map) -> impl Iterator<Item = (&str, &str, f32)> {
    weights.iter().filter(|(code, _)| valid_code(code)).flat_map(|(code, words)| {
        words.as_map().into_iter().flatten().filter_map(move |(text, score)| {
            let score = parse_score(score.as_str()?)?;
            valid_text(text).then_some((code, text, score))
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Config;

    #[test]
    fn accepts_signed_scores_and_literal_candidate_keys() {
        let config = Config::from_yaml(r#"kk: {看看: +5, KK: -1.25, kk: 0, "a/b c": -0.5, "null": 1}"#).unwrap();
        let saved = Config::from_yaml(&config.to_yaml()).unwrap();
        let root = saved.root();
        let rules: Vec<_> = entries(root.as_map().unwrap()).collect();
        assert_eq!(rules, [("kk", "KK", -1.25), ("kk", "a/b c", -0.5), ("kk", "kk", 0.0), ("kk", "null", 1.0), ("kk", "看看", 5.0)]);
    }

    #[test]
    fn ignores_bad_entries_individually() {
        let config = Config::from_yaml(
            r#"
kk: {看看: 5, bad: NaN, other: -inf, huge: 1e99, word: 1pt, " ": 2, __include: 3, __patch: 4}
KK: {word: 1}
k2: {word: 2}
oops: [1, 2]
"#,
        ).unwrap();
        let root = config.root();
        assert_eq!(entries(root.as_map().unwrap()).collect::<Vec<_>>(), [("kk", "看看", 5.0)]);
        assert!(!valid_code(""));
        assert!(!valid_text("a\nb"));
    }
}
