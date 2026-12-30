// SPDX-License-Identifier: BSD-3-Clause
//! Personal ordering of an exact input's merged candidate stream.
use crate::candidate::{CandRef, CandidateList, Str};
use crate::engine::{Engine, Filter};
use crate::translation::{BoxTranslation, Translation};
use rime_config::Config;
use rime_config::candidate_weights::{RANK_LIMIT, placements};
use rime_dict::hash::{FxHashMap, FxHashSet};
use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

#[derive(Default)]
pub(crate) struct Placements(FxHashMap<Str, PersonalOrder>);

struct PersonalOrder(Rc<Rules>);
struct Rules {
    pinned: FxHashMap<Str, usize>,
    hidden: FxHashSet<Str>,
}

impl Placements {
    pub(crate) fn load(config: &Config) -> Self {
        let mut result = Self::default();
        for (code, placement) in placements(config) {
            // The shared config reader has already resolved duplicates and
            // conflicts with hidden words, just as it does for the editor.
            let hidden = placement.hidden.into_iter().map(Str::from).collect();
            let pinned = placement.pinned.into_iter().enumerate().map(|(i, text)| (Str::from(text), i)).collect();
            result.0.insert(code.into(), PersonalOrder(Rc::new(Rules { pinned, hidden })));
        }
        result
    }

    pub(crate) fn get(&self, code: &str) -> Option<&dyn Filter> {
        if self.0.is_empty() {
            return None;
        }
        self.0.get(code).map(|rule| rule as &dyn Filter)
    }
}

impl Filter for PersonalOrder {
    fn apply(&self, _: &Engine, inner: BoxTranslation, _: &CandidateList) -> BoxTranslation {
        Box::new(Ordered(RefCell::new(Stream {
            inner,
            rules: self.0.clone(),
            find_pins: !self.0.pinned.is_empty(),
            ready: VecDeque::new(),
        })))
    }
}

struct Ordered(RefCell<Stream>);
struct Stream {
    inner: BoxTranslation,
    rules: Rc<Rules>,
    find_pins: bool,
    ready: VecDeque<CandRef>,
}

impl Stream {
    /// Look ahead only for an actual pin. Count distinct visible words to
    /// match the editor, and also bound the raw work on duplicate-heavy inputs.
    fn collect_pins(&mut self) {
        let mut seen = FxHashSet::default();
        let mut found = Vec::new();
        for _ in 0..RANK_LIMIT * 8 {
            let Some(c) = self.inner.take() else { break };
            if self.rules.hidden.contains(c.text_str()) {
                continue;
            }
            if seen.insert(c.text()) && let Some(&position) = self.rules.pinned.get(c.text_str()) {
                found.push((position, c));
            } else {
                // Leave duplicate sources for the schema's uniquifier to join:
                // learning and deleting a word can need all genuine candidates.
                self.ready.push_back(c);
            }
            if found.len() == self.rules.pinned.len() || seen.len() == RANK_LIMIT {
                break;
            }
        }
        found.sort_unstable_by_key(|p| p.0);
        for (_, c) in found.into_iter().rev() {
            self.ready.push_front(c);
        }
    }

    fn fill(&mut self) {
        if std::mem::take(&mut self.find_pins) {
            self.collect_pins();
        }
        if self.ready.is_empty() {
            while let Some(c) = self.inner.take() {
                if !self.rules.hidden.contains(c.text_str()) {
                    self.ready.push_back(c);
                    break;
                }
            }
        }
    }
}

impl Translation for Ordered {
    fn next(&mut self) -> bool {
        self.take().is_some()
    }
    fn peek(&mut self) -> Option<CandRef> {
        let s = self.0.get_mut();
        s.fill();
        s.ready.front().cloned()
    }
    fn exhausted(&self) -> bool {
        let mut s = self.0.borrow_mut();
        s.fill();
        s.ready.is_empty()
    }
    fn take(&mut self) -> Option<CandRef> {
        let s = self.0.get_mut();
        s.fill();
        s.ready.pop_front()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::candidate::Candidate;
    use crate::gear::table::fixture::{Fixture, bare_engine};
    use crate::sym;
    use crate::translation::FifoTranslation;
    use std::cell::Cell;

    #[test]
    fn placement_across_custom_phrases_and_pinyin_survives_paging_and_selection() {
        let f = Fixture::empty();
        f.dict("words", "没 m 100\n美 m 80\n吗 m 50\n嘛 m 40\n呣 m 20\n妈 ma 90\n吗 ma 10\n一 yi 10", "", &[], &[]);
        f.file("custom_phrase.txt", "呒\tm\t9\n呣\tm\t6\n嘛\tm\t3\n");
        f.schema("smart_pinyin", r#"
menu: {page_size: 2}
engine:
  processors: [speller, selector, express_editor]
  segmentors: [abc_segmentor]
  translators: ["table_translator@custom_phrase", script_translator]
  filters: [uniquifier]
custom_phrase:
  user_dict: custom_phrase
  db_class: stabledb
  enable_sentence: false
  enable_completion: false
  initial_quality: 99
translator:
  dictionary: words
  enable_user_dict: false
  enable_completion: false
  choice:
    candidate_pins: {m: [吗, 嘛, 呣, 不存在, 吗]}
    candidate_hidden: {m: [呣, 美], yi: [一]}
"#);
        let s = f.session("smart_pinyin");
        let words = || s.context().menu.unwrap().candidates.iter().map(|c| c.text().to_string()).collect::<Vec<_>>();
        s.engine.set_input("m");
        assert_eq!(words(), ["吗", "嘛"]);
        let grid = s.grid_menu(0, 10).unwrap();
        assert!(grid.is_last_page);
        assert!(grid.candidates.iter().map(|c| c.text_str()).eq(["吗", "嘛", "呒", "没"]));
        assert_eq!(Candidate::genuine_all(&grid.candidates[1]).len(), 2);
        assert!(s.change_page(false));
        assert_eq!(words(), ["呒", "没"]);
        assert!(s.select_candidate_on_current_page(0));
        assert_eq!(s.take_commit().as_deref(), Some("呒"));
        s.engine.set_input("m");
        assert!(s.select_candidate(0));
        assert_eq!(s.take_commit().as_deref(), Some("吗"));
        s.engine.set_input("ma");
        assert_eq!(words(), ["妈", "吗"]);
        s.engine.set_input("yi");
        assert!(s.context().menu.is_none());
        assert!(!s.select_candidate(0));
    }

    #[test]
    fn a_pin_moves_the_original_partial_match_and_keeps_the_remaining_input() {
        let f = Fixture::empty();
        f.dict("words", "你好 ni_hao 90\n你 ni 80\n好 hao 80", "", &[], &[]);
        f.schema("smart_pinyin", r#"
engine:
  processors: [speller, selector, express_editor]
  segmentors: [abc_segmentor]
  translators: [script_translator]
translator:
  dictionary: words
  enable_user_dict: false
  choice:
    candidate_pins: {nihao: [你]}
"#);
        let s = f.session("smart_pinyin");
        s.engine.set_input("nihao");
        let first = s.engine.selected_candidate().unwrap();
        assert_eq!(first.text(), "你");
        assert_eq!(first.end.get(), 2);
        assert!(s.select_candidate(0));
        assert_eq!(s.take_commit(), None);
        assert_eq!(s.engine.selected_candidate().unwrap().text(), "好");
        assert!(s.select_candidate(0));
        assert_eq!(s.take_commit().as_deref(), Some("你好"));
    }

    #[test]
    fn only_matching_pins_look_ahead_and_stop_at_the_preview_limit() {
        struct Counted(Rc<Cell<usize>>);
        impl Translation for Counted {
            fn next(&mut self) -> bool {
                self.0.set(self.0.get() + 1);
                true
            }
            fn peek(&mut self) -> Option<CandRef> {
                Some(Rc::new(Candidate::simple(sym!("phrase"), 0, 1, self.0.get().to_string())))
            }
            fn exhausted(&self) -> bool {
                false
            }
        }
        let rules = Placements::load(&Config::from_yaml(
            r#"translator:
  choice:
    candidate_pins: {a: ["2"], b: [absent]}
    candidate_hidden: {c: ["0"]}"#,
        ).unwrap());
        assert!(rules.get("ab").is_none());
        let e = bare_engine();
        for (code, first, count) in [("a", "2", 3), ("b", "0", RANK_LIMIT), ("c", "1", 2)] {
            let seen = Rc::new(Cell::new(0));
            let t = Box::new(Counted(seen.clone()));
            let mut result = rules.get(code).unwrap().apply(&e, t, &CandidateList::default());
            assert_eq!(seen.get(), 0);
            assert!(!result.exhausted());
            assert_eq!(result.peek().unwrap().text(), first);
            assert_eq!(result.take().unwrap().text(), first);
            assert_eq!(seen.get(), count);
        }
    }

    #[test]
    fn duplicate_and_hidden_words_do_not_use_up_the_window_and_the_tail_is_still_filtered() {
        let e = bare_engine();
        let words = Placements::load(&Config::from_yaml(
            "translator: {choice: {candidate_pins: {m: [pin, absent]}, candidate_hidden: {m: [hide]}}}",
        ).unwrap());
        let mut t = FifoTranslation::default();
        for i in 0..RANK_LIMIT - 1 {
            for text in ["hide".to_owned(), i.to_string(), i.to_string()] {
                t.append(Rc::new(Candidate::simple(sym!("phrase"), 0, 1, text)));
            }
        }
        let original = Rc::new(Candidate::simple_full(sym!("phrase"), 0, 1, "pin", "comment", "preedit"));
        t.append(original.clone());
        for text in ["hide", "last", "hide"] {
            t.append(Rc::new(Candidate::simple(sym!("phrase"), 0, 1, text)));
        }
        let shown = CandidateList::default();
        let mut result = words.get("m").unwrap().apply(&e, Box::new(t), &shown);
        assert!(Rc::ptr_eq(&result.peek().unwrap(), &original));
        assert!(result.next());
        for i in 0..RANK_LIMIT - 1 {
            for _ in 0..2 {
                assert_eq!(result.take().unwrap().text(), i.to_string());
            }
        }
        assert_eq!(result.take().unwrap().text(), "last");
        assert!(result.exhausted());
    }
}
