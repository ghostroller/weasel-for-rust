// SPDX-FileCopyrightText: 2026 jonathannzhao
// SPDX-License-Identifier: GPL-3.0-only
//! Every setting: that it can be read, changed and read again, that it lands in the files of the user as librime expects it,
//! and that nonsense is refused.
mod common;
use common::*;
use rime_config::Config;
use weasel_deployer::context::Context;
use weasel_deployer::control::{Control, Effect, Kind, SETTINGS, WeightError};

#[test]
fn every_setting_goes_there_and_back() {
    let ctx = our_context("settings");
    for s in SETTINGS {
        let mut c = Control::open(&ctx);
        let before = c.get(s.name).unwrap_or_else(|| panic!("{} cannot be read", s.name));
        let values: Vec<String> = match s.kind {
            Kind::Switch => vec!["off".into(), "on".into()],
            Kind::Number(from, to) => (from..=to).map(|n| n.to_string()).collect(),
            Kind::One(all) => all.iter().map(|a| a.to_string()).collect(),
            Kind::Some(all) => vec![all.join(","), all[1].into(), String::new()],
            Kind::Text if s.name == "look.color" => vec!["teal".into(), "aqua".into(), "ink".into()],
            Kind::Text => vec!["KaiTi".into()],
            Kind::Names => vec!["luna_pinyin,smart_pinyin".into(), "smart_pinyin".into()],
        };
        for v in values.iter().chain([&before]) {
            c.set(s.name, v).unwrap();
            assert_eq!(c.get(s.name).as_ref(), Some(v), "{} at once", s.name);
            assert_eq!(c.waiting, Some(s.effect));
            c.save();
            c = Control::open(&ctx);
            assert_eq!(c.get(s.name).as_ref(), Some(v), "{} from the file", s.name);
        }
        for nonsense in ["\n", "no such thing", "-1", "99"] {
            // a font may have any name
            if (s.name != "look.font" || nonsense == "\n") && !(matches!(s.kind, Kind::Some(_)) && nonsense == "\n") {
                assert!(c.set(s.name, nonsense).is_err(), "{} = {nonsense:?}", s.name);
            }
        }
        assert_eq!(c.waiting, None, "what was refused changes nothing");
    }
    let mut c = Control::open(&ctx);
    assert!(c.get("look.nothing").is_none() && c.set("look.nothing", "on").is_err());
    clean_up(&ctx);
}

#[test]
fn files_have_the_format_of_rime() {
    let ctx = our_context("format");
    std::fs::write(ctx.dirs.user.join("smart_pinyin.custom.yaml"), "patch:\n  \"speller/algebra/+\": [\"derive/^my/own/\"]\n  own/key: 7\n").unwrap();
    let mut c = Control::open(&ctx);
    for (name, value) in [("type.fuzzy", "n-l,in-ing"), ("look.color", "violet"), ("look.theme", "auto"), ("look.count", "7"), ("type.switch", "shift_l")] {
        c.set(name, value).unwrap();
    }
    c.save();
    let read = |f: &str| Config::load(&ctx.dirs.user.join(f)).unwrap().get_map("patch").unwrap();
    let smart = read("smart_pinyin.custom.yaml");
    let rules: Vec<String> = smart.get("speller/algebra/+").unwrap().as_list().unwrap().iter().map(|r| r.as_str().unwrap().into()).collect();
    assert_eq!(rules, ["derive/^my/own/", "derive/^n/l/", "derive/^l/n/", "derive/in$/ing/", "derive/ing$/in/"], "somebody's own rules stay");
    assert_eq!(smart.get("own/key").unwrap().as_int(), Some(7));
    let look = read("weasel.custom.yaml");
    let text = |k: &str| look.get(k).unwrap().as_str().unwrap().to_string();
    assert_eq!((text("style/color_scheme"), text("style/color_scheme_dark")), ("ours_violet_light".into(), "ours_violet_dark".into()));
    let default = read("default.custom.yaml");
    assert_eq!(default.get("menu/page_size").unwrap().as_int(), Some(7));
    assert_eq!(default.get("ascii_composer/switch_key/Shift_R").unwrap().as_str(), Some("noop"));
    clean_up(&ctx);
}

#[test]
fn schemas_that_are_not_there_are_not_in_the_way() {
    let ctx = our_context("missing");
    std::fs::write(ctx.dirs.user.join("default.custom.yaml"), "patch:\n  schema_list: [{schema: smart_pinyin}, {schema: no_such}]\n").unwrap();
    assert_eq!(Control::open(&ctx).get("type.schemas").unwrap(), "smart_pinyin");
    clean_up(&ctx);
}

#[test]
fn upright_layout_keeps_the_column_direction_and_expansion_independent() {
    let ctx = our_context("upright");
    let initial = Control::open(&ctx);
    assert!(!initial.is_on("look.ltr"));
    assert!(!initial.is_on("look.expand"));
    assert!(initial.is_on("look.expanded_horizontal"));

    std::fs::write(ctx.dirs.shared.join("weasel.yaml"), r#"
style:
  horizontal: true
  vertical_text: true
  vertical_text_left_to_right: true
  expand_on_page: true
  expanded_horizontal: false
"#).unwrap();
    std::fs::write(ctx.dirs.shared.join("default.yaml"), "menu: {page_size: 10}\n").unwrap();
    std::fs::write(ctx.dirs.user.join("weasel.custom.yaml"), "patch:\n  own/key: 7\n").unwrap();
    let mut c = Control::open(&ctx);
    assert_eq!(c.get("look.layout").as_deref(), Some("upright"));
    assert!(c.is_on("look.ltr") && c.is_on("look.expand"));
    assert!(!c.is_on("look.expanded_horizontal"));
    assert_eq!(c.number("look.count"), 10);
    c.set("look.layout", "upright").unwrap();
    c.set("look.expand", "off").unwrap();
    assert_eq!(c.waiting, Some(Effect::Look));
    c.save();
    let built = rime_config::build_config(&ctx.dirs, "weasel").unwrap();
    assert_eq!(built.get_bool("style/horizontal"), Some(true));
    assert_eq!(built.get_bool("style/vertical_text_left_to_right"), Some(true));
    assert_eq!(built.get_bool("style/expand_on_page"), Some(false));
    assert_eq!(built.get_bool("style/expanded_horizontal"), Some(false));
    assert_eq!(built.get_int("own/key"), Some(7));

    let mut c = Control::open(&ctx);
    assert!(c.set("look.count", "2").is_err() && c.set("look.count", "11").is_err());
    c.set("look.count", "10").unwrap();
    c.set("look.ltr", "off").unwrap();
    c.set("look.expanded_horizontal", "on").unwrap();
    assert_eq!(c.waiting, Some(Effect::Engine));
    c.save();
    let c = Control::open(&ctx);
    assert!(!c.style(false, &[]).vertical_text_left_to_right);
    assert!(!c.is_on("look.expand") && c.is_on("look.expanded_horizontal"));
    assert_eq!(rime_config::build_config(&ctx.dirs, "default").unwrap().get_int("menu/page_size"), Some(10));
    clean_up(&ctx);
}

#[test]
fn layout_overrides_agree_with_the_renderer_before_and_after_editing() {
    use weasel_ipc::LayoutType;
    let ctx = our_context("layout");
    std::fs::write(ctx.dirs.shared.join("weasel.yaml"), r#"
style:
  horizontal: true
  text_orientation: vertical
  vertical_text_left_to_right: true
  layout: {type: horizontal+fullscreen, spacing: 8}
"#).unwrap();
    let mut c = Control::open(&ctx);
    assert_eq!(c.get("look.layout").as_deref(), Some("horizontal"));
    for (name, layout) in [
        ("upright", LayoutType::VerticalTextFullscreen),
        ("vertical", LayoutType::VerticalFullscreen),
        ("horizontal", LayoutType::HorizontalFullscreen),
    ] {
        assert_eq!(c.style(false, &[("look.layout", name)]).layout_type, layout);
        c.set("look.layout", name).unwrap();
        c.save();
        let built = rime_config::build_config(&ctx.dirs, "weasel").unwrap();
        assert_eq!(built.get_int("style/layout/spacing"), Some(8));
        c = Control::open(&ctx);
        assert_eq!(c.get("look.layout").as_deref(), Some(name));
        assert_eq!(c.style(false, &[]).layout_type, layout);
        assert!(c.is_on("look.ltr"));
    }
    clean_up(&ctx);
}

#[test]
fn looks_differ_from_each_other() {
    let ctx = our_context("looks");
    let mut c = Control::open(&ctx);
    let (day, night) = (c.style(false, &[]), c.style(true, &[]));
    assert_ne!(day.back_color, night.back_color, "it is dark when Windows is");
    assert!(c.style(false, &[("look.layout", "horizontal")]) != day);
    c.set("look.theme", "light").unwrap();
    assert_eq!(c.style(true, &[]).back_color, day.back_color);
    assert_eq!(c.waiting, Some(Effect::Look));
    c.set("look.count", "3").unwrap();
    assert_eq!(c.waiting, Some(Effect::Engine), "the larger one counts");
    assert!(c.other_schemes().len() > 20 && c.other_schemes().iter().all(|s| !s.0.starts_with("ours_")));
    assert!(c.schemas().iter().any(|s| s.0 == "smart_pinyin"));
    clean_up(&ctx);
}

fn weight_context(name: &str) -> Context {
    let root = std::env::temp_dir().join(format!("weasel-weights-{}-{name}", std::process::id()));
    let ctx = Context::sandbox(&root);
    std::fs::create_dir_all(&ctx.dirs.shared).unwrap();
    std::fs::create_dir_all(&ctx.dirs.user).unwrap();
    std::fs::write(
        ctx.dirs.shared.join("smart_pinyin.schema.yaml"),
        "schema: {schema_id: smart_pinyin}\ntranslator: {choice: {model: test.model}}\n__patch:\n  - smart_pinyin.custom:/patch?\n",
    ).unwrap();
    ctx
}

#[test]
fn candidate_weights_survive_editing_and_deployment() {
    let ctx = weight_context("edit");
    let mut c = Control::open(&ctx);
    c.change_weight(None, Some(("kk", "看看", 5.0))).unwrap();
    assert_eq!(c.waiting.take(), Some(Effect::Engine));
    assert_eq!(Control::open(&ctx).candidate_weights(), [("kk".into(), "看看".into(), 5.0)]);
    c.change_weight(None, Some(("kk", "KK", -2.0))).unwrap();
    c.change_weight(Some(("kk", "KK")), Some(("kk", "KK", -1.25))).unwrap();
    c.change_weight(None, Some(("ab", "a/b", 0.5))).unwrap();
    c.change_weight(Some(("ab", "a/b")), Some(("cd", "c/d", 0.25))).unwrap();
    let expected = [("cd".into(), "c/d".into(), 0.25), ("kk".into(), "KK".into(), -1.25), ("kk".into(), "看看".into(), 5.0)];
    assert_eq!(c.candidate_weights(), expected);
    rime_config::build_config(&ctx.dirs, "smart_pinyin.schema").unwrap();
    let schema = rime_config::load_deployed(&ctx.dirs, "smart_pinyin.schema").unwrap();
    let rules = schema.get_item("translator/choice/candidate_weights");
    assert_eq!(rules.get("cd").get("c/d").as_double(), Some(0.25));
    assert_eq!(rules.get("kk").get("KK").as_double(), Some(-1.25));
    assert_eq!(rules.get("kk").get("看看").as_double(), Some(5.0));
    assert_eq!(schema.get_str("translator/choice/model"), Some("test.model"));
    let mut c = Control::open(&ctx);
    assert_eq!(c.candidate_weights(), expected);
    for (code, text, _) in &expected {
        c.change_weight(Some((code, text)), None).unwrap();
    }
    assert!(Control::open(&ctx).candidate_weights().is_empty());
    let schema = rime_config::build_config(&ctx.dirs, "smart_pinyin.schema").unwrap();
    assert!(schema.get_item("translator/choice/candidate_weights").is_empty());
    std::fs::remove_dir_all(ctx.dirs.user.parent().unwrap()).unwrap();
}

#[test]
fn candidate_weights_save_only_the_preview_changes_together() {
    use WeightError::*;
    let ctx = weight_context("preview");
    let path = ctx.dirs.user.join("smart_pinyin.custom.yaml");
    let original = "patch:\n  own/key: 7\n  translator/choice/candidate_weights:\n    kk: {看看: +5, KK: -1, 快快: 1.5, other: unknown}\n    k: {看: 2}\n";
    std::fs::write(&path, original).unwrap();
    let mut c = Control::open(&ctx);
    let before = c.candidate_weights();
    assert_eq!(c.set_weights("KK", &[("看看", 1.0)]), Err(Invalid));
    assert_eq!(c.set_weights("kk", &[("看看", 0.0), ("KK", f32::INFINITY)]), Err(Invalid));
    assert_eq!(c.set_weights("kk", &[("看看", 8.0), ("看看", 1.0)]), Err(Duplicate));
    c.set_weights("kk", &[("看看", 5.0), ("不存在", 0.0)]).unwrap();
    assert_eq!(c.waiting, None);
    assert_eq!(c.candidate_weights(), before);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), original);

    c.set_weights("kk", &[("看看", 6.25), ("KK", 0.0), ("kk", -3.0)]).unwrap();
    assert_eq!(c.waiting.take(), Some(Effect::Engine));
    let expected = [("k".into(), "看".into(), 2.0), ("kk".into(), "kk".into(), -3.0), ("kk".into(), "快快".into(), 1.5), ("kk".into(), "看看".into(), 6.25)];
    assert_eq!(c.candidate_weights(), expected);
    assert_eq!(Control::open(&ctx).candidate_weights(), expected);
    let schema = rime_config::build_config(&ctx.dirs, "smart_pinyin.schema").unwrap();
    assert_eq!(schema.get_int("own/key"), Some(7));
    assert_eq!(schema.get_str("translator/choice/candidate_weights/kk/other"), Some("unknown"));

    c.set_weights("k", &[("看", 0.0)]).unwrap();
    assert_eq!(c.waiting.take(), Some(Effect::Engine));
    let patch = Config::load(&path).unwrap().get_item("patch");
    assert!(patch.get("translator/choice/candidate_weights").get("k").is_null());
    std::fs::remove_dir_all(ctx.dirs.user.parent().unwrap()).unwrap();
}

#[test]
fn candidate_weights_preserve_handwritten_settings_and_reject_invalid_changes() {
    use WeightError::*;
    let ctx = weight_context("errors");
    let path = ctx.dirs.user.join("smart_pinyin.custom.yaml");
    let original = "patch:\n  speller/algebra/+: [derive/^zh/z/]\n  translator/choice/candidate_weights:\n    kk: {看看: +5, KK: -1, other: unknown}\n";
    std::fs::write(&path, original).unwrap();
    let mut c = Control::open(&ctx);
    assert_eq!(c.candidate_weights(), [("kk".into(), "KK".into(), -1.0), ("kk".into(), "看看".into(), 5.0)]);
    let old = Some(("kk", "看看"));
    assert_eq!(c.change_weight(old, Some(("kk", "KK", 5.0))), Err(Duplicate));
    assert_eq!(c.change_weight(Some(("kk", "空")), None), Err(Missing));
    for bad in [("K", "看", 1.0), ("kk", "", 1.0), ("kk", "__patch", 1.0), ("kk", "看", f32::NAN)] {
        assert_eq!(c.change_weight(old, Some(bad)), Err(Invalid));
    }
    assert_eq!(c.waiting, None);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
    c.change_weight(old, Some(("kk", "看看", 6.0))).unwrap();
    let patch = Config::load(&path).unwrap().get_item("patch");
    assert_eq!(patch.get("speller/algebra/+").at(0).as_str(), Some("derive/^zh/z/"));
    assert_eq!(patch.get("translator/choice/candidate_weights").get("kk").get("other").as_str(), Some("unknown"));
    c.waiting = None;
    std::fs::write(&path, "patch: {another: 1}").unwrap();
    assert_eq!(c.change_weight(old, None), Err(Save));
    assert_eq!(c.waiting, None);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "patch: {another: 1}");
    std::fs::write(&path, "patch: [").unwrap();
    assert_eq!(Control::open(&ctx).change_weight(None, Some(("kk", "看看", 5.0))), Err(Save));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "patch: [");
    std::fs::remove_dir_all(ctx.dirs.user.parent().unwrap()).unwrap();
}
