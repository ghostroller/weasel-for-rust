// SPDX-FileCopyrightText: 2026 jonathannzhao
// SPDX-License-Identifier: BSD-3-Clause
//! Adjusting the final order for one exact sequence of letters.
use super::{Config, FxHashMap, Item, Str};

#[derive(Default)]
pub struct CandidateWeights(FxHashMap<Str, Scores>);

#[derive(Default)]
pub(super) struct Scores(FxHashMap<Str, f32>);

impl CandidateWeights {
    pub fn load(config: &Config, path: &str) -> Self {
        let mut table = Self::default();
        if let Some(map) = config.find(path).and_then(rime_config::Item::as_map) {
            for (code, text, score) in rime_config::candidate_weights::entries(map) {
                if score != 0.0 {
                    table.0.entry(code.into()).or_default().0.insert(text.into(), score);
                }
            }
        }
        table
    }

    pub(super) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(super) fn for_input(&self, input: &str, end: usize) -> Option<&Scores> {
        if end == input.len() { self.0.get(input) } else { None }
    }
}

impl Scores {
    /// Give a rare exact match a chance to compete even when outside the
    /// normal rating limit. A penalty must never promote an unrated word.
    pub(super) fn include(&self, rated: &mut Vec<Item>, rest: &mut Vec<Item>) {
        rated.extend(rest.extract_if(.., |i| self.0.get(&i.text).is_some_and(|&w| w > 0.0)));
    }

    pub(super) fn score(&self, item: &Item) -> f32 {
        item.score + self.0.get(&item.text).copied().unwrap_or(0.0)
    }

    pub(super) fn rank(&self, items: &mut [Item]) {
        items.sort_by(|a, b| self.score(b).total_cmp(&self.score(a)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rime_config::candidate_weights::PATH;

    fn table() -> CandidateWeights {
        let config = Config::from_yaml(
            r#"
translator:
  choice:
    candidate_weights:
      kk: {看看: 5, KK: -1.5, 快快: 0}
      kan: {看: -2}
"#,
        ).unwrap();
        CandidateWeights::load(&config, PATH)
    }

    fn item(text: &str, score: f32) -> Item {
        Item {
            text: text.into(),
            hash: word_choice::hash_text(text),
            score,
            spelling: 0.0,
            commits: 0,
            reading: 0,
            found: None,
            line: None,
            frequency: None,
            mixed: None,
            code: Default::default(),
        }
    }

    #[test]
    fn only_adjusts_an_exact_full_input_and_keeps_learning_scores() {
        let table = table();
        for (letters, end) in [("k", 1), ("KK", 2), ("kk", 1), ("kkan", 2), ("kkan", 4), ("kankan", 6)] {
            assert!(table.for_input(letters, end).is_none());
        }
        let weights = table.for_input("kk", 2).unwrap();
        let mut items = [item("KK", -9.5), item("kk", -10.0), item("看看", -11.6)];
        weights.rank(&mut items);
        assert_eq!(items.each_ref().map(|i| i.text.as_str()), ["看看", "kk", "KK"]);
        assert_eq!(items.each_ref().map(|i| i.score), [-11.6, -10.0, -9.5]);
        assert_eq!(weights.score(&items[2]), -11.0);
        assert_eq!(table.for_input("kan", 3).unwrap().score(&item("看", -3.0)), -5.0);
    }

    #[test]
    fn stronger_context_and_existing_tie_order_are_respected() {
        let table = table();
        let weights = table.for_input("kk", 2).unwrap();
        let mut items = [item("KK", -2.0), item("快快", -4.0), item("看看", -9.0)];
        weights.rank(&mut items);
        assert_eq!(items.each_ref().map(|i| i.text.as_str()), ["KK", "快快", "看看"]);
    }

    #[test]
    fn only_positive_rules_bring_rare_words_into_the_rated_group() {
        let table = table();
        let weights = table.for_input("kk", 2).unwrap();
        let mut rated = vec![item("开口", 0.0)];
        let mut rest = vec![item("KK", 0.0), item("看看", 0.0), item("快快", 0.0), item("可靠", 0.0)];
        weights.include(&mut rated, &mut rest);
        let names = |items: Vec<Item>| items.into_iter().map(|i| i.text).collect::<Vec<_>>();
        assert_eq!(names(rated), ["开口", "看看"]);
        assert_eq!(names(rest), ["KK", "快快", "可靠"]);
    }
}
