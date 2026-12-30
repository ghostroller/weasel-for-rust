// SPDX-FileCopyrightText: 2026 jonathannzhao
// SPDX-License-Identifier: BSD-3-Clause
//! A read-only query of the AI translator, without going through a switcher,
//! session options, key processors, or the user's current composition.
use super::*;
use crate::env::Env;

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
        let translator = make(&ticket, Some(&model));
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
}

#[cfg(test)]
#[path = "../../../../word-choice/tests/common/mod.rs"]
mod model;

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
        assert_eq!(top(), "刊");
        assert_eq!(&*session.engine.input(), "kan");
        assert_eq!(f.env.user_config().borrow().to_yaml(), saved);
        assert_eq!(live.borrow().habits.changes(), changes);
        assert_eq!(live.borrow().tally, tally);
        assert_eq!(live.borrow().runs, runs);
        assert_eq!(live.borrow().reasons, Some(reasons));
    }
}
