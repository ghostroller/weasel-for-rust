// SPDX-FileCopyrightText: 2026 jonathannzhao
// SPDX-License-Identifier: BSD-3-Clause
//! Per-input ranking adjustments shared by the settings editor and AI Pinyin.
use crate::{Config, Item, Map};
use std::collections::{HashMap, HashSet};
use std::fmt::Write;

pub const PATH: &str = "translator/choice/candidate_weights";
pub const PINS: &str = "translator/choice/candidate_pins";
pub const HIDDEN: &str = "translator/choice/candidate_hidden";
pub const RANK_LIMIT: usize = 200;

/// Literal candidate texts, scoped to one exact input. The first pin wins.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Placement {
    pub pinned: Vec<String>,
    pub hidden: Vec<String>,
}

impl Placement {
    pub fn valid(&self) -> bool {
        let mut seen = HashSet::new();
        self.pinned.iter().chain(&self.hidden).all(|text| valid_text(text) && seen.insert(text))
    }
}

pub fn placements(config: &Config) -> HashMap<String, Placement> {
    read_placements(&config.get_item(PINS), &config.get_item(HIDDEN))
}

/// Also used for the uncompiled patch, where each slash path is a single key.
pub fn read_placements(pins: &Item, hidden: &Item) -> HashMap<String, Placement> {
    let mut result = HashMap::<String, Placement>::new();
    for (items, hide) in [(hidden, true), (pins, false)] {
        for (code, words) in items.as_map().into_iter().flatten().filter(|(k, _)| valid_code(k)) {
            let mut seen = HashSet::new();
            for word in words.as_list().into_iter().flatten().filter_map(Item::as_str) {
                if !valid_text(word) || !seen.insert(word) {
                    continue;
                }
                let rule = result.entry(code.to_owned()).or_default();
                if hide {
                    rule.hidden.push(word.to_owned());
                } else if !rule.hidden.iter().any(|s| s == word) {
                    rule.pinned.push(word.to_owned());
                }
            }
        }
    }
    result
}

// A preview always carries the entire draft for one code, including an empty
// draft when the last rule is removed. An old service rejects this new verb.
#[derive(Debug, Default)]
pub struct RankQuery {
    pub code: String,
    pub scores: Vec<(String, f32)>,
    pub placement: Placement,
}

const QUERY_UNITS: usize = 8000;

pub fn rank_query(code: &str, scores: &[(String, f32)], placement: &Placement) -> Option<String> {
    if !valid_code(code) || code.len() > 40 || !placement.valid() {
        return None;
    }
    let mut out = format!("rank\t{code}\n");
    for word in &placement.pinned {
        writeln!(out, "p\t{word}").ok()?;
    }
    for word in &placement.hidden {
        writeln!(out, "h\t{word}").ok()?;
    }
    let mut seen = HashSet::new();
    for (word, score) in scores {
        if !valid_text(word) || !score.is_finite() || !seen.insert(word) {
            return None;
        }
        if *score != 0.0 {
            writeln!(out, "s\t{word}\t{score}").ok()?;
        }
    }
    (out.encode_utf16().count() <= QUERY_UNITS).then_some(out)
}

impl RankQuery {
    pub fn parse(request: &str) -> Option<Self> {
        if request.encode_utf16().count() > QUERY_UNITS {
            return None;
        }
        let mut lines = request.lines();
        let code = lines.next()?.strip_prefix("rank\t")?;
        if !valid_code(code) || code.len() > 40 {
            return None;
        }
        let mut q = Self { code: code.into(), ..Self::default() };
        let mut seen = HashSet::new();
        for line in lines {
            let (kind, text) = line.split_once('\t')?;
            match kind {
                "p" => q.placement.pinned.push(text.into()),
                "h" => q.placement.hidden.push(text.into()),
                "s" => {
                    let (word, score) = text.split_once('\t')?;
                    if !valid_text(word) || !seen.insert(word) {
                        return None;
                    }
                    q.scores.push((word.into(), parse_score(score)?));
                }
                _ => return None,
            }
        }
        q.placement.valid().then_some(q)
    }
}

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
    fn placement_lists_keep_order_and_hidden_takes_precedence() {
        let c = Config::from_yaml("translator:\n  choice:\n    candidate_pins: {m: [吗, 嘛, 吗, 呣], K: [词]}\n    candidate_hidden: {m: [呣, 呒, 呣]}").unwrap();
        let rules = placements(&c);
        assert_eq!(rules.len(), 1);
        assert_eq!(rules["m"].pinned, ["吗", "嘛"]);
        assert_eq!(rules["m"].hidden, ["呣", "呒"]);
    }

    #[test]
    fn draft_round_trip_and_validation() {
        let placement = Placement { pinned: vec!["好 / 好".into(), "吗".into()], hidden: vec!["呣".into()] };
        let scores = vec![("吗".into(), 10.0), ("a/b".into(), -0.125)];
        let q = RankQuery::parse(&rank_query("m", &scores, &placement).unwrap()).unwrap();
        assert_eq!(q.placement, placement);
        assert_eq!(q.scores, scores);
        assert_eq!(rank_query("m", &[], &Placement::default()).unwrap(), "rank\tm\n");
        for request in ["rank\tM", "rank\tm\np\t吗\nh\t吗", "rank\tm\ns\tx\tNaN", "rank\tm\np\t", "rank\tm\nx\t吗"] {
            assert!(RankQuery::parse(request).is_none());
        }
    }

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
