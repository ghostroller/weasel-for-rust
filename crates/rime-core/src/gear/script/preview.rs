// SPDX-FileCopyrightText: 2026 jonathannzhao
// SPDX-License-Identifier: BSD-3-Clause
//! Read-only AI scores and the actual merged candidate order for a draft.
//! Neither query uses a switcher or touches the user's current composition.
use super::*;
use crate::env::Env;
use crate::schema::Schema;
use rime_config::{Item, Map, candidate_weights as weights};
use std::time::Duration;

struct Quiet;
impl Sink for Quiet {
    fn commit(&self, _: &str) {}
    fn message(&self, _: &str, _: &str) {}
}

pub struct WeightPreview {
    engine: Rc<Engine>,
    translator: Rc<ScriptTranslator>,
    model: String,
}

impl WeightPreview {
    /// Uses its own scorer and caches. No session is created, even when the
    /// user's current schema is something other than AI Pinyin.
    pub fn new(env: &Rc<Env>) -> Option<Self> {
        let schema = env.schema("smart_pinyin");
        let model = schema.config.get_string("translator/choice/model").filter(|m| !m.is_empty() && m != "none")?;
        let engine = Engine::new_passive(env.clone(), Rc::new(Quiet));
        engine.set_text_before(Some(""));
        let ticket = Ticket { schema, ..Ticket::new(&engine, "translator", "script_translator") };
        let translator = make(&ticket, Purpose::Preview(&model));
        translator.chooser.as_ref()?;
        Some(Self { engine, translator, model })
    }

    /// Distinct, scored texts for all the letters, before manual adjustments.
    pub fn scores(&self, letters: &str) -> Vec<(String, f32)> {
        let t = &self.translator;
        let (Some(c), Some(dict), Some((lookup, use_user))) = (&t.chooser, &t.shared.memory.dict, t.lookup(letters)) else {
            return Vec::new();
        };
        self.engine.set_input(letters);
        let Some(smart) = Smart::new(&t.shared, c, lookup, 0, use_user, &self.engine) else { return Vec::new() };
        let live = self.engine.env.live_chooser(&self.model, dict);
        smart.raw_scores(live.as_deref())
    }

    /// Re-run the typing pipeline with the entire unsaved draft for these
    /// letters. The draft replaces even a previously saved nonempty rule.
    /// Keep literal candidate texts out of config paths (they may contain '/').
    pub fn rank(&self, letters: &str, scores: &[(String, f32)], placement: &weights::Placement, limit: usize) -> Vec<String> {
        if !weights::valid_code(letters) || limit == 0 {
            return Vec::new();
        }
        let mut config = self.engine.env.schema("smart_pinyin").config.clone();
        let mut words = Map::new();
        for (text, score) in scores {
            words.set(text, score.to_string().into());
        }
        let list = |words: &[String]| Item::from(words.iter().map(Item::from).collect::<Vec<_>>());
        for (path, value) in [
            (weights::PATH, words.into()),
            (weights::PINS, list(&placement.pinned)),
            (weights::HIDDEN, list(&placement.hidden)),
        ] {
            config.set_item(&format!("{path}/{letters}"), value);
        }
        let schema = Rc::new(Schema::new("smart_pinyin", Some(config)));
        let ticket = Ticket { schema: schema.clone(), ..Ticket::new(&self.engine, "translator", "script_translator") };
        let draft = make(&ticket, Purpose::Draft(&self.translator));
        self.engine.set_option("private_mode", true);
        self.engine.preview_schema(schema, draft);
        let (Some(chooser), Some(dict)) = (&self.translator.chooser, &self.translator.shared.memory.dict) else {
            return Vec::new();
        };
        let live = self.engine.env.live_chooser(&self.model, dict);
        let _learning = smart::PreviewLearning::borrow(live.as_deref(), chooser);
        chooser.borrow_mut().begin_preview(String::new());
        // Feed the same prefixes as a typing session so sentence search,
        // corrections and English words have their usual incremental state.
        // Bound warmup on long pasted codes; always evaluate the full input.
        let until = Instant::now() + Duration::from_millis(20);
        let page_size = self.engine.schema().page_size.min(weights::RANK_LIMIT);
        for end in 1..letters.len() {
            if Instant::now() >= until {
                break;
            }
            self.engine.set_input(&letters[..end]);
            self.engine.compose();
            if let Some(menu) = self.engine.menu() {
                menu.prepare(page_size);
            }
        }
        self.engine.set_input(letters);
        self.engine.compose();
        let page = self.engine.menu().and_then(|menu| menu.create_page(limit.min(weights::RANK_LIMIT), 0));
        self.engine.clear();
        page.into_iter().flat_map(|p| p.candidates).map(|c| c.text_str().to_owned()).collect()
    }
}

#[cfg(test)]
#[path = "../../../../word-choice/tests/common/mod.rs"]
pub(super) mod model;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gear::table::fixture::Fixture;

    #[test]
    fn raw_scores_use_live_habits_without_touching_a_composition() {
        let f = Fixture::empty();
        f.dict("words", "看 kan 1000\n刊 kan 100\n坎 kan 50\n开 kai 200", "", &[], &[]);
        f.file("test.model", "");
        f.env.set_model_loader(Box::new(|_| {
            let mut pairs = model::Pairs::new(&["看", "刊", "坎", "开", "前", "\n"], 1);
            for row in &mut pairs.rows {
                row.copy_from_slice(&[-0.7, -2.0, -2.5, -1.8, -3.0, -3.0]);
            }
            Ok(Box::new(pairs))
        }));
        f.schema("smart_pinyin", r#"
engine:
  segmentors: [abc_segmentor]
  translators: [script_translator]
translator:
  dictionary: words
  enable_user_dict: false
  choice:
    model: test.model
    slips: {most: 0}
    candidate_weights:
      kan: {刊: 5}
"#);
        let preview = WeightPreview::new(&f.env).unwrap();
        assert!(f.env.choosers().is_empty());
        let scores = preview.scores("kan");
        assert_eq!(scores.iter().map(|r| r.0.as_str()).collect::<Vec<_>>(), ["看", "刊", "坎"]);
        assert!(scores.windows(2).all(|w| w[0].1 > w[1].1));
        let session = f.session("smart_pinyin");
        let live = f.env.choosers().pop().unwrap();
        live.borrow_mut().reasons = Some(Vec::new());
        session.set_text_before(Some(""));
        session.engine.set_input("kan");
        let top = || session.context().menu.unwrap().candidates[0].text();
        assert_eq!(top(), "刊");
        let reasons = live.borrow().reasons.clone().unwrap();
        assert_eq!((reasons[0].text.as_str(), reasons[0].score), ("刊", scores[1].1 + 5.0));
        let saved = f.env.user_config().borrow().to_yaml();
        let tally = live.borrow().tally;
        let runs = live.borrow().runs;
        live.borrow_mut().habits.reject(word_choice::hash_text("看"));
        let changes = live.borrow().habits.changes();
        assert_eq!(preview.scores("kai")[0].0, "开");
        assert_eq!(preview.scores("kan")[0].0, "刊");
        assert_eq!(preview.rank("kan", &[], &weights::Placement::default(), 1), ["刊"]);
        assert_eq!(top(), "刊");
        assert_eq!(&*session.engine.input(), "kan");
        assert_eq!(f.env.user_config().borrow().to_yaml(), saved);
        assert_eq!(live.borrow().habits.changes(), changes);
        assert_eq!(live.borrow().tally, tally);
        assert_eq!(live.borrow().runs, runs);
        assert_eq!(live.borrow().reasons, Some(reasons));
    }

    #[test]
    fn draft_uses_the_same_merged_menu_as_typing_and_can_undo_saved_rules() {
        let f = Fixture::empty();
        f.dict("words", "没 m 1000\n吗 m 100\n美 m 50", "", &[], &[]);
        f.file("custom_phrase.txt", "呣\tm\n呒\tm\n");
        f.file("test.model", "");
        f.env.set_model_loader(Box::new(|_| {
            let mut pairs = model::Pairs::new(&["没", "吗", "美", "\n"], 1);
            for row in &mut pairs.rows {
                row.copy_from_slice(&[-0.7, -2.0, -2.5, -3.0]);
            }
            Ok(Box::new(pairs))
        }));
        f.schema("smart_pinyin", r#"
engine:
  segmentors: [abc_segmentor]
  translators: ["table_translator@custom_phrase", script_translator]
  filters: [uniquifier]
custom_phrase:
  dictionary: ""
  user_dict: custom_phrase
  db_class: stabledb
  enable_completion: false
  enable_sentence: false
  initial_quality: 1
translator:
  dictionary: words
  enable_user_dict: false
  choice:
    model: test.model
    slips: {most: 0}
    candidate_weights: {m: {吗: 10}}
    candidate_pins: {m: [美, 呣]}
    candidate_hidden: {m: [呒]}
"#);
        let preview = WeightPreview::new(&f.env).unwrap();
        let saved = f.env.schema("smart_pinyin").config.to_yaml();
        let none = weights::Placement::default();
        let scores = [("吗".to_owned(), 10.)];
        assert_eq!(preview.rank("m", &scores, &none, 10), ["呒", "呣", "吗", "没", "美"]);
        assert_eq!(preview.rank("m", &[], &none, 10), ["呒", "呣", "没", "吗", "美"]);
        assert!(f.env.choosers().is_empty());
        let session = f.session("smart_pinyin");
        session.set_text_before(Some(""));
        session.engine.set_input("m");
        let actual: Vec<_> = session.context().menu.unwrap().candidates.iter().map(|c| c.text_str().to_owned()).collect();
        let placement = weights::Placement { pinned: vec!["美".into(), "呣".into()], hidden: vec!["呒".into()] };
        assert_eq!(actual, ["美", "呣", "吗", "没"]);
        assert_eq!(preview.rank("m", &scores, &placement, 10), actual);
        let pinned = weights::Placement { pinned: vec!["吗".into()], hidden: vec!["呣".into()] };
        assert_eq!(preview.rank("m", &[], &pinned, 3), ["吗", "呒", "没"]);
        assert_eq!(preview.rank("m", &scores, &placement, 10), actual);
        assert_eq!(f.env.schema("smart_pinyin").config.to_yaml(), saved);
        assert_eq!(session.context().menu.unwrap().candidates[0].text_str(), "美");
    }

    #[test]
    fn cold_preview_keeps_corrections_and_english_from_incremental_typing() {
        let f = Fixture::empty();
        f.dict("words", "别 bie 1000\n墅 su 100\n说 suo 300\n别墅 bie_su 500\n别说 bie_suo 500\n看 k 100\n看看 k_k 50", "", &[], &[]);
        f.file("test.model", "");
        f.file("words.txt", "KK\t50\nkk\t25\n");
        f.env.set_model_loader(Box::new(|_| {
            let mut pairs = model::Pairs::new(&[
                "别", "墅", "说", "别墅", "别说", "看", "看看", "k", "K", "kk", "KK", "b", "i", "e", "s", "u", " ", "\n",
            ], 1);
            for row in &mut pairs.rows {
                row.fill(-4.);
                row[3] = -2.;
                row[4] = -1.;
            }
            Ok(Box::new(pairs))
        }));
        f.schema("smart_pinyin", r#"
engine:
  segmentors: [abc_segmentor]
  translators: [script_translator]
  filters: [uniquifier]
menu: {page_size: 10}
translator:
  dictionary: words
  enable_user_dict: false
  choice:
    model: test.model
    words: words.txt
    slips: {most: 3, scale: 0.2, haste: 0}
"#);
        let preview = WeightPreview::new(&f.env).unwrap();
        let session = f.session("smart_pinyin");
        session.set_text_before(Some(""));
        for (letters, required) in [("biesu", "别说"), ("kk", "KK"), ("biesu", "别说")] {
            let shown = preview.rank(letters, &[], &weights::Placement::default(), 10);
            for ch in letters.chars() {
                session.engine.push_input_char(ch);
                session.context();
            }
            let actual: Vec<_> = session.context().menu.unwrap().candidates.iter().map(|c| c.text_str().to_owned()).collect();
            assert!(actual.iter().any(|s| s == required), "{letters}: {actual:?}");
            assert_eq!(shown, actual);
            session.clear_composition();
        }
    }
}
