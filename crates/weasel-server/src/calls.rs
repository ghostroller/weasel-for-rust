// SPDX-FileCopyrightText: 2026 jonathannzhao
// SPDX-License-Identifier: GPL-3.0-only
//! What other programs of ours can ask besides typing, in one way for everything: `Request::Call` with a word and what belongs
//! to it, tabs in between; the answer is lines of the same kind. A program that wants something new needs a new word, not a new
//! kind of message.
//!
//! | asked | answered |
//! |---|---|
//! | `look` | reads weasel.yaml again; the next key of every program shows the new look |
//! | `stats` | `keys`, `microseconds` (all keys together), `chosen`, `lifted` (see `Tally`), `network` (1 if there is one), `today` and `all` (characters typed), `week` (the last seven days, today last) |
//! | `think` text letters | for each word that would come first with or without the network: text, score, score without it |
//! | `weights` letters | `weights`, count, then rows of text and AI score before manual changes, or `disabled` |
//! | `rank` letters + draft | `rank`, count, then text, optional AI base score and actual position (0 if absent) |
//! | `menu` | shows the menu beside the mouse; with x and y, there |
use crate::answer::utf16;
use crate::server::{MenuState, Server};
use rime_config::candidate_weights::{RANK_LIMIT, RankQuery, valid_code, valid_text};
use rime_core::env::Env;
use rime_core::gear::script::WeightPreview;
use rime_core::key::KeyEvent;
use rime_core::session::{MenuView, Session};
use rime_core::sym;
use std::collections::{HashMap, HashSet};
use std::fmt::Write;
use std::rc::Rc;
use std::time::Instant;
use weasel_ipc::Response;
use weasel_ipc::types::{CandidateInfo, Text};

/// Beside a word that is first only because the network has read what stands before it.
const LIFTED: &str = "✦";
/// So many words of each kind are told by `think`.
const TOLD: usize = 6;
/// Letters that `think` and `weights` take; more would keep the user waiting.
const LETTERS: usize = 40;
/// Keep complete rows within the client's first 16 KiB response buffer.
/// Call replies use 4 bytes each for the result and string length, plus flags.
const WEIGHT_UNITS: usize = (16 * 1024 - 9) / 2;
const WEIGHT_ROWS: usize = RANK_LIMIT;
const SCRIPTS: [&str; 4] = ["zh_hans", "zh_hant", "zh_hant_hk", "zh_hant_tw"];

/// Marks the first word if the network has brought it there.
pub fn mark_lifted(info: &mut CandidateInfo, menu: Option<&MenuView>, env: &Rc<Env>) {
    let Some(first) = menu
        .filter(|m| m.page_no == 0 || (info.grid.is_some() && m.page_no == 1))
        .and_then(|m| m.candidates.first()) else { return };
    let free = info.comments.first().is_some_and(|c| c.is_empty());
    if free && env.choosers().iter().any(|c| c.borrow().is_lifted(&first.text())) {
        info.comments[0] = Text::new(utf16(LIFTED));
    }
}

impl Server {
    /// Counts a key and the time it takes.
    pub(crate) fn timed(&mut self, key: impl FnOnce(&mut Server) -> Response) -> Response {
        let began = Instant::now();
        let answer = key(self);
        if answer.result != 0 {
            self.keys = (self.keys.0 + 1, self.keys.1 + began.elapsed().as_micros() as u64);
        }
        answer
    }
    pub(crate) fn call(&mut self, id: u32, text: &str) -> Option<String> {
        let mut words = text.split('\t');
        match (words.next()?, words.next(), words.next()) {
            ("look", None, None) => {
                self.reload_look();
                Some(String::new())
            }
            ("stats", None, None) => {
                let choosers = self.env().map(|e| e.choosers()).unwrap_or_default();
                let tally = choosers.first().map(|c| c.borrow().tally).unwrap_or_default();
                let network = !choosers.is_empty() as u8;
                let today = crate::days::today();
                let week: Vec<String> = (0..7).rev().map(|back| self.days.on(today - back).to_string()).collect();
                Some(format!(
                    "keys\t{}\nmicroseconds\t{}\nchosen\t{}\nlifted\t{}\nnetwork\t{network}\ntoday\t{}\nall\t{}\nweek\t{}\n",
                    self.keys.0,
                    self.keys.1,
                    tally.chosen,
                    tally.lifted,
                    self.days.on(today),
                    self.days.all(),
                    week.join(" ")
                ))
            }
            ("think", Some(before), Some(letters)) => self.think(before, letters),
            ("rank", ..) => {
                let q = RankQuery::parse(text)?;
                self.with_preview(|preview| {
                    let words = preview.rank(&q.code, &q.scores, &q.placement, RANK_LIMIT);
                    rank_rows(&q, words, preview.scores(&q.code))
                })
            }
            ("weights", Some(letters), None) if letters.len() <= LETTERS && valid_code(letters) => {
                self.with_preview(|preview| weight_rows(preview.scores(letters)))
            }
            ("menu", None, None) => {
                let mut p = Default::default();
                let _ = unsafe { windows::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut p) };
                self.ask_for_menu(id, (p.x, p.y));
                Some(String::new())
            }
            ("menu", Some(x), Some(y)) => {
                self.ask_for_menu(id, (x.parse().ok()?, y.parse().ok()?));
                Some(String::new())
            }
            _ => None,
        }
    }
    fn with_preview(&mut self, query: impl FnOnce(&mut WeightPreview) -> String) -> Option<String> {
        if self.weight_preview.is_none() {
            let Some(preview) = WeightPreview::new(self.env()?) else { return Some("disabled\n".into()) };
            self.weight_preview = Some((Instant::now(), preview));
        }
        let (last, preview) = self.weight_preview.as_mut()?;
        let answer = query(preview);
        *last = Instant::now();
        Some(answer)
    }
    pub(crate) fn ask_for_menu(&mut self, id: u32, at: (i32, i32)) {
        let mut state = MenuState { at, ..Default::default() };
        if let Some(e) = self.engine_of(id) {
            state.ascii_mode = e.get_option(sym!("ascii_mode"));
            state.full_shape = e.get_option(sym!("full_shape"));
            state.traditional = SCRIPTS[1..].iter().any(|s| e.get_option(rime_core::sym::Sym::new(s)));
        }
        self.show_menu(state);
    }
    /// Simplified or traditional characters, in the way of the schema that is in use.
    pub fn set_script(&mut self, traditional: bool) {
        let wanted = SCRIPTS[traditional as usize];
        for s in SCRIPTS {
            self.set_option(0, s, s == wanted);
        }
    }
    /// Types the letters after that text, in a session of its own that learns nothing.
    fn think(&mut self, before: &str, letters: &str) -> Option<String> {
        if letters.len() > LETTERS || !letters.bytes().all(|b| b.is_ascii_lowercase()) {
            return None;
        }
        let env = self.env()?.clone();
        let session = Session::new(&env, Rc::new(|_, _| {}));
        session.active().set_option("private_mode", true);
        let chooser = env.choosers().first()?.clone();
        session.set_text_before(Some(before));
        while session.prepare() {}
        let began = Instant::now();
        for (i, b) in letters.bytes().enumerate() {
            if i + 1 == letters.len() {
                chooser.borrow_mut().reasons = Some(Vec::new());
            }
            session.process_key(KeyEvent::new(b as u32, 0));
            let _ = session.context();
        }
        let took = began.elapsed().as_micros();
        let list = chooser.borrow_mut().reasons.take().unwrap_or_default();
        session.clear_composition();
        let mut plain: Vec<usize> = (0..list.len()).collect();
        plain.sort_by(|&a, &b| list[b].plain.total_cmp(&list[a].plain));
        let mut out = format!("microseconds\t{took}\n");
        for i in (0..list.len()).filter(|i| *i < TOLD || plain[..TOLD.min(plain.len())].contains(i)) {
            let _ = writeln!(out, "{}\t{:.3}\t{:.3}", list[i].text, list[i].score, list[i].plain);
        }
        Some(out)
    }
}

/// The engine decides the order, including unscored custom phrases. Keep hidden
/// or missing rules editable without giving them a place in the candidate strip.
fn rank_rows(q: &RankQuery, words: Vec<String>, scores: Vec<(String, f32)>) -> String {
    let scores: HashMap<_, _> = scores.into_iter().collect();
    let mut seen = HashSet::new();
    let mut rows = Vec::new();
    for (position, word) in words.iter().enumerate() {
        if !valid_text(word) || !seen.insert(word) {
            // A custom phrase can contain a control character or have the
            // same text as a different candidate. Keep later ranks intact.
            continue;
        }
        rows.push((word, position + 1));
    }
    for word in q.placement.pinned.iter().chain(&q.placement.hidden).chain(q.scores.iter().map(|r| &r.0)) {
        if seen.insert(word) {
            rows.push((word, 0));
        }
    }
    let mut out = format!("rank\t{}\n", rows.len());
    let mut left = WEIGHT_UNITS - out.len();
    for (word, rank) in rows {
        let raw = scores.get(word).filter(|s| s.is_finite()).map(f32::to_string).unwrap_or_default();
        let row = format!("{word}\t{raw}\t{rank}\n");
        let Some(rest) = left.checked_sub(row.encode_utf16().count()) else { break };
        left = rest;
        out.push_str(&row);
    }
    out
}

fn weight_rows(mut scores: Vec<(String, f32)>) -> String {
    scores.retain(|(text, score)| valid_text(text) && score.is_finite());
    let mut out = format!("weights\t{}\n", scores.len());
    let mut left = WEIGHT_UNITS - out.len();
    for (text, score) in scores.into_iter().take(WEIGHT_ROWS) {
        // Display formatting is lossless for f32, so the editor can reproduce
        // the final order even if two scores differ by less than 0.001.
        let row = format!("{text}\t{score}\n");
        let Some(rest) = left.checked_sub(row.encode_utf16().count()) else { break };
        left = rest;
        out.push_str(&row);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merged_order_includes_unscored_phrases_and_absent_rules() {
        let q = RankQuery::parse("rank\tm\np\t吗\nh\t呣\ns\t吗\t10\ns\t呣\t-3\n").unwrap();
        let words = vec!["吗".into(), "呒".into(), "没".into()];
        let scores = vec![("没".into(), -1.0), ("吗".into(), -3.25)];
        assert_eq!(rank_rows(&q, words, scores), "rank\t4\n吗\t-3.25\t1\n呒\t\t2\n没\t-1\t3\n呣\t\t0\n");
    }

    #[test]
    fn one_uneditable_phrase_does_not_hide_the_rest_of_the_menu() {
        let q = RankQuery::parse("rank\tm\n").unwrap();
        let words = vec!["呒".into(), "a\tb".into(), "呒".into(), "吗".into()];
        assert_eq!(rank_rows(&q, words, vec![]), "rank\t2\n呒\t\t1\n吗\t\t4\n");
    }

    #[test]
    fn preview_preserves_scores_and_reports_the_untruncated_count() {
        let scores = (0..220).map(|i| (format!("词{i}"), -1.234_567_8 - i as f32)).collect();
        let reply = weight_rows(scores);
        let mut lines = reply.lines();
        assert_eq!(lines.next(), Some("weights\t220"));
        let rows: Vec<_> = lines.collect();
        assert_eq!(rows.len(), WEIGHT_ROWS);
        assert_eq!(rows[0].split_once('\t').unwrap().1.parse::<f32>().unwrap(), -1.234_567_8);
        assert!(rows[199].starts_with("词199\t"));
    }

    #[test]
    fn preview_sends_only_valid_complete_rows_that_fit_in_utf16() {
        let scores = vec![
            ("甲\n乙".into(), 1.0), ("invalid".into(), f32::NAN), ("A B".into(), -0.5),
            ("𠀀".repeat(WEIGHT_UNITS / 2), -2.0),
        ];
        assert_eq!(weight_rows(scores), "weights\t2\nA B\t-0.5\n");
    }
}
