// SPDX-FileCopyrightText: 2026 jonathannzhao
// SPDX-License-Identifier: GPL-3.0-only
//! The settings window without a window: how much there is to read, and that every click does what the picture promises.
mod common;
use common::*;
use weasel_deployer::app::{App, Page};
use weasel_deployer::context::Context;
use weasel_deployer::control::Control;
use weasel_style::UiLang;
use weasel_ui::kit::{Input, Key, Still};

fn open(ctx: &Context, lang: UiLang, page: Page) -> (App, Still) {
    let mut app = App::new(ctx, lang, page);
    app.dark = Some(false);
    let mut still = Still::new("zh-cn");
    still.wait(&mut app, &Input::default(), 1.0, 0.4);
    (app, still)
}
fn value(ctx: &Context, name: &str) -> String {
    Control::open(ctx).get(name).unwrap()
}

/// At first there were 16 to 44 characters on a page, which was too bare. Enough to know
/// what everything is, and not so much that nobody reads it.
const WORDS: std::ops::RangeInclusive<usize> = 60..=150;

#[test]
fn enough_to_read_but_not_too_much() {
    let ctx = our_context("words");
    for lang in [UiLang::Hans, UiLang::Hant] {
        for page in Page::ALL {
            let (_, still) = open(&ctx, lang, page);
            assert!(WORDS.contains(&still.said), "{page:?} has {} characters", still.said);
        }
    }
    clean_up(&ctx);
}

/// Whatever can be clicked says what it does when the mouse rests on it, and nothing covers the page before that.
#[test]
fn everything_explains_itself() {
    let ctx = our_context("hints");
    let places: &[(Page, f32, f32, &str)] = &[
        (Page::Look, 761.0, 318.0, "拼音写在哪里"),
        (Page::Look, 810.0, 318.0, "跟着 Windows"),
        (Page::Look, 180.0, 441.0, "竖排"),
        (Page::Look, 663.0, 426.0, "青"),
        (Page::Look, 859.0, 484.0, "官方配色"),
        (Page::Look, 240.0, 630.0, "字号"),
        (Page::Look, 510.0, 630.0, "每页候选"),
        (Page::Look, 881.0, 608.0, "更多字体"),
        (Page::Type, 175.0, 160.0, "AI 拼音"),
        (Page::Type, 158.0, 425.0, "点一下，让这个键"),
        (Page::Type, 675.0, 315.0, "简体"),
        (Page::Type, 200.0, 539.0, "点亮以后，打 z 也能打出 zh"),
        (Page::Type, 684.0, 672.0, "纠错"),
        (Page::Type, 838.0, 673.0, "中英混输"),
        (Page::Learn, 330.0, 300.0, "导入文章"),
        (Page::Learn, 740.0, 300.0, "学到的词"),
        (Page::Mind, 874.0, 409.0, "AI 选词"),
        (Page::Mind, 240.0, 475.0, "同样打 shishi"),
        (Page::Mind, 240.0, 560.0, "今天输入"),
        (Page::Mind, 374.0, 640.0, "0 字"),
        (Page::Mind, 497.0, 640.0, "AI 挑对"),
        (Page::Mind, 667.0, 640.0, "反应速度"),
        (Page::Mind, 836.0, 640.0, "AI 标记"),
        (Page::Weights, 240.0, 136.0, "小写字母"),
        (Page::Weights, 825.0, 136.0, "手动添加"),
        (Page::Weights, 820.0, 663.0, "保存到 smart_pinyin.custom.yaml"),
        (Page::Backup, 240.0, 670.0, "在浏览器里打开项目主页"),
    ];
    let list = |first: &str| format!("patch:\n  schema_list:\n    - schema: {first}\n");
    std::fs::write(ctx.dirs.user.join("default.custom.yaml"), list("luna_pinyin_simp")).unwrap();
    let (mut app, mut still) = open(&ctx, UiLang::Hans, Page::Type);
    assert!(still.hint(&mut app, 200.0, 539.0, 1.0).is_some_and(|t| t.starts_with("只有 AI 拼音有这几样")), "why it is gray");
    std::fs::write(ctx.dirs.user.join("default.custom.yaml"), list("smart_pinyin")).unwrap();
    let (mut app, mut still) = open(&ctx, UiLang::Hans, Page::Look);
    for (page, x, y, begin) in places {
        app.open_page(*page);
        still.wait(&mut app, &Input::default(), 1.0, 1.0);
        let there = Input { x: *x, y: *y, inside: true, ..Default::default() };
        still.wait(&mut app, &there, 1.0, 0.2);
        assert_eq!(still.memory.told, None, "{page:?} {x} {y}: too early");
        let told = still.hint(&mut app, *x, *y, 1.0).unwrap_or_default();
        assert!(told.starts_with(begin), "{page:?} {x} {y}: {told:?} instead of {begin:?}");
        // whoever clicks knows already
        still.click(&mut app, 60.0, 700.0, 1.0);
        assert_eq!(still.memory.told, None);
    }
    clean_up(&ctx);
}

/// The window draws only what moves. That must never look different from drawing everything.
#[test]
fn parts_are_as_good_as_the_whole() {
    let ctx = our_context("parts");
    std::fs::write(ctx.dirs.user.join("default.custom.yaml"), "patch:\n  schema_list:\n    - schema: smart_pinyin\n").unwrap();
    let mut parts = 0;
    for page in Page::ALL {
        let (mut a, mut b) = (App::new(&ctx, UiLang::Hans, page), App::new(&ctx, UiLang::Hans, page));
        let (mut whole, mut thrifty) = (Still::new("zh-cn"), Still::new("zh-cn"));
        thrifty.thrifty = true;
        (a.dark, b.dark) = (Some(true), Some(true));
        // the mouse rests at some places, some of them controls, and then leaves
        for (x, y, inside) in [(0.0, 0.0, false), (175.0, 160.0, true), (300.0, 440.0, true), (838.0, 620.0, true), (520.0, 610.0, true), (0.0, 0.0, false)] {
            let input = Input { x, y, inside, ..Default::default() };
            for frame in 0..30 {
                whole.draw(&mut a, &input, 1.25, 0.04);
                thrifty.draw(&mut b, &input, 1.25, 0.04);
                let bad = whole.pixels.iter().zip(&thrifty.pixels).position(|(a, b)| a != b);
                assert_eq!(bad.map(|i| (i as i32 % whole.size.0, i as i32 / whole.size.0)), None, "{page:?}, mouse at {x} {y}, picture {frame}");
            }
        }
        parts += thrifty.parts;
    }
    assert!(parts > 200, "only {parts} of 900 pictures were drawn in parts");
    clean_up(&ctx);
}

#[test]
fn clicks_change_what_they_show() {
    let ctx = our_context("clicks");
    // in units of the window, as in the pictures of examples/pages.rs
    let clicks: &[(Page, f32, f32, &str, &str)] = &[
        (Page::Look, 325.0, 441.0, "look.layout", "horizontal"),
        (Page::Look, 468.0, 441.0, "look.layout", "upright"),
        (Page::Look, 180.0, 441.0, "look.layout", "vertical"),
        (Page::Look, 663.0, 426.0, "look.color", "teal"),
        (Page::Look, 663.0, 484.0, "look.color", "violet"),
        (Page::Look, 882.0, 318.0, "look.theme", "dark"),
        (Page::Look, 846.0, 318.0, "look.theme", "light"),
        (Page::Look, 810.0, 318.0, "look.theme", "auto"),
        (Page::Look, 761.0, 318.0, "look.inline", "on"),
        (Page::Look, 510.0, 630.0, "look.count", "6"),
        (Page::Look, 404.0, 630.0, "look.count", "5"),
        (Page::Look, 805.0, 608.0, "look.font", "KaiTi"),
        (Page::Type, 311.0, 160.0, "type.schemas", "luna_pinyin_simp,smart_pinyin"),
        (Page::Type, 175.0, 160.0, "type.schemas", "smart_pinyin,luna_pinyin_simp"),
        (Page::Type, 838.0, 315.0, "type.script", "zh_hant"),
        (Page::Type, 675.0, 417.0, "type.script", "zh_hant_hk"),
        (Page::Type, 675.0, 315.0, "type.script", "zh_hans"),
        (Page::Type, 158.0, 425.0, "type.switch", "shift_l,shift_r,caps,ctrl_l"),
        (Page::Type, 158.0, 333.0, "type.switch", "shift_l,shift_r,ctrl_l"),
        (Page::Type, 200.0, 539.0, "type.fuzzy", "z-zh"),
        (Page::Type, 200.0, 598.0, "type.fuzzy", "z-zh,n-l"),
        (Page::Type, 640.0, 672.0, "type.slips", "0"),
        (Page::Type, 684.0, 672.0, "type.slips", "2"),
        (Page::Type, 838.0, 673.0, "type.english", "off"),
        (Page::Mind, 874.0, 409.0, "mind.on", "off"),
        (Page::Mind, 836.0, 675.0, "mind.mark", "off"),
    ];
    std::fs::write(ctx.dirs.user.join("default.custom.yaml"), "patch:\n  schema_list:\n    - schema: smart_pinyin\n    - schema: luna_pinyin_simp\n").unwrap();
    let (mut app, mut still) = open(&ctx, UiLang::Hans, Page::Look);
    for (page, x, y, name, wanted) in clicks {
        app.open_page(*page);
        still.wait(&mut app, &Input::default(), 1.0, 0.2);
        still.click(&mut app, *x, *y, 1.0);
        assert_eq!(value(&ctx, name), *wanted, "{page:?} {x} {y} {name}");
    }
    // Let the settings worker finish deploying before removing its working directory.
    drop(app);
    clean_up(&ctx);
}

#[test]
fn slider_writes_when_it_is_let_go() {
    let ctx = our_context("slider");
    let (mut app, mut still) = open(&ctx, UiLang::Hans, Page::Look);
    let at = |x: f32, down, pressed, released| Input { x, y: 630.0, inside: true, down, pressed, released, ..Default::default() };
    still.draw(&mut app, &at(192.0, false, false, false), 1.0, 0.02);
    still.draw(&mut app, &at(192.0, true, true, false), 1.0, 0.02);
    still.draw(&mut app, &at(290.0, true, false, false), 1.0, 0.02);
    assert_eq!(value(&ctx, "look.size"), "13", "the file is not written at every step");
    still.draw(&mut app, &at(290.0, false, false, true), 1.0, 0.02);
    still.draw(&mut app, &at(290.0, false, false, false), 1.0, 0.02);
    assert!(value(&ctx, "look.size").parse::<i32>().unwrap() > 20);
    drop(app);
    clean_up(&ctx);
}

#[test]
fn candidate_weights_add_edit_filter_and_undo() {
    let ctx = our_context("weight_page");
    let (mut app, mut still) = open(&ctx, UiLang::Hans, Page::Look);
    let read = || Control::open(&ctx).candidate_weights();
    let edit = |still: &mut Still, app: &mut App, x, y, value: &str| {
        still.click(app, x, y, 1.0);
        still.draw(app, &Input { edit: Some(value.into()), ..Default::default() }, 1.0, 0.02);
    };
    still.click(&mut app, 44.0, 409.0, 1.0);
    still.click(&mut app, 825.0, 136.0, 1.0);
    edit(&mut still, &mut app, 175.0, 198.0, "kk");
    edit(&mut still, &mut app, 380.0, 198.0, "看看");
    edit(&mut still, &mut app, 650.0, 198.0, "+5");
    assert!(read().is_empty(), "typing is a draft");
    still.click(&mut app, 830.0, 198.0, 1.0);
    assert_eq!(read(), [("kk".into(), "看看".into(), 5.0)]);
    still.click(&mut app, 611.0, 423.0, 1.0);
    assert_eq!(read()[0].2, 4.0);
    still.click(&mut app, 743.0, 423.0, 1.0);
    assert_eq!(read()[0].2, 5.0);
    still.click(&mut app, 821.0, 423.0, 1.0);
    edit(&mut still, &mut app, 380.0, 198.0, "KK");
    edit(&mut still, &mut app, 650.0, 198.0, "NaN");
    let enter = Input { keys: vec![Key::Press], ..Default::default() };
    still.draw(&mut app, &enter, 1.0, 0.02);
    assert_eq!(read(), [("kk".into(), "看看".into(), 5.0)]);
    edit(&mut still, &mut app, 650.0, 198.0, "-1.25");
    still.draw(&mut app, &enter, 1.0, 0.02);
    let updated = [("kk".into(), "KK".into(), -1.25)];
    assert_eq!(read(), updated);
    edit(&mut still, &mut app, 780.0, 325.0, "看看");
    still.click(&mut app, 867.0, 423.0, 1.0);
    assert_eq!(read(), updated, "filtered out rows cannot be clicked");
    edit(&mut still, &mut app, 780.0, 325.0, "KK");
    still.click(&mut app, 867.0, 423.0, 1.0);
    assert!(read().is_empty());
    still.click(&mut app, 202.0, 664.0, 1.0);
    assert_eq!(read(), updated);
    edit(&mut still, &mut app, 175.0, 198.0, "wx");
    edit(&mut still, &mut app, 380.0, 198.0, "微信");
    edit(&mut still, &mut app, 650.0, 198.0, "2");
    still.draw(&mut app, &enter, 1.0, 0.02);
    assert_eq!(read().len(), 2);
    still.click(&mut app, 867.0, 423.0, 1.0);
    still.draw(&mut app, &enter, 1.0, 0.02);
    assert_eq!(read(), [("wx".into(), "微信".into(), 2.0)], "repeating Delete must not remove a second rule");
    drop(app);
    clean_up(&ctx);
}

#[test]
fn ice_import_previews_groups_preserves_local_edits_and_undo_survives_reopen() {
    use rime_config::candidate_weights::Placement;
    let root = our_context("ice_import_page");
    let mut ctx = root.clone();
    ctx.dirs.user = root.dirs.user.join("user");
    ctx.dirs.staging = ctx.dirs.user.join("build");
    let source = root.dirs.user.join("Rime/build/rime_ice.schema.yaml");
    std::fs::create_dir_all(source.parent().unwrap()).unwrap();
    std::fs::create_dir_all(&ctx.dirs.user).unwrap();
    let yaml = r#"pin_cand_filter:
  - "m\t吗 嘛 呣 呒"
  - "w\t我 万 往"
  - "n\t你"
  - "f\t发"
  - "b\t不"
  - "k\t看"
  - "t\t他"
  - "ma\t吗"
  - "na ge\t那个 哪个"
  - "kk\t看看"
  - "ty\t同意"
  - "bad"
"#;
    std::fs::write(&source, yaml).unwrap();
    let mut c = Control::open(&ctx);
    c.set_weights("m", &[("吗", 10.0)]).unwrap();
    c.set_ranking("w", &[], &Placement { hidden: vec!["万".into()], ..Default::default() }).unwrap();
    c.set_ranking("n", &[], &Placement { pinned: vec!["呢".into()], ..Default::default() }).unwrap();
    let before = c.placements();
    let read = || Control::open(&ctx);
    let (mut app, mut still) = open(&ctx, UiLang::Hans, Page::Weights);
    still.click(&mut app, 825.0, 136.0, 1.0);
    still.click(&mut app, 681.0, 127.0, 1.0);
    assert!(still.hint(&mut app, 155.0, 322.0, 1.0).unwrap().contains("待导入"));
    assert!(still.hint(&mut app, 155.0, 368.0, 1.0).unwrap().contains("已有规则"));
    still.click(&mut app, 373.0, 195.0, 1.0); // full spellings
    still.click(&mut app, 841.0, 127.0, 1.0); // cancel
    assert_eq!(read().placements(), before);
    still.click(&mut app, 681.0, 127.0, 1.0);
    still.click(&mut app, 155.0, 322.0, 1.0);
    still.draw(&mut app, &Input { keys: vec![Key::Escape], ..Default::default() }, 1.0, 0.02);
    assert_eq!(read().placements(), before);
    assert!(still.commands.is_empty());

    still.click(&mut app, 681.0, 127.0, 1.0);
    still.click(&mut app, 819.0, 663.0, 1.0);
    let imported = read().placements();
    assert_eq!(imported.len(), 7, "only single letters by default");
    assert_eq!(imported["m"].pinned, ["吗", "嘛", "呣", "呒"]);
    assert_eq!(imported["w"], before["w"]);
    assert_eq!(imported["n"], before["n"]);
    assert_eq!(read().candidate_weights(), [("m".into(), "吗".into(), 10.0)]);
    assert_eq!(read().pin_import_count(), 5);
    drop(app);

    let changed = Placement { pinned: vec!["别".into()], ..Default::default() };
    read().set_ranking("b", &[], &changed).unwrap();
    let (mut app, mut still) = open(&ctx, UiLang::Hans, Page::Weights);
    still.click(&mut app, 825.0, 136.0, 1.0);
    still.click(&mut app, 390.0, 127.0, 1.0);
    assert_eq!(read().pin_import_count(), 0);
    assert_eq!(read().placements().len(), 3);
    assert_eq!(read().placements()["b"], changed);

    still.click(&mut app, 681.0, 127.0, 1.0);
    still.click(&mut app, 211.0, 195.0, 1.0); // clear single letters
    still.click(&mut app, 819.0, 663.0, 1.0); // empty selection is a no-op
    still.click(&mut app, 373.0, 195.0, 1.0);
    still.click(&mut app, 535.0, 195.0, 1.0);
    still.click(&mut app, 269.0, 663.0, 1.0);
    still.click(&mut app, 155.0, 322.0, 1.0); // second page, skip ma
    still.draw(&mut app, &Input { x: 155.0, y: 322.0, inside: true, wheel: -1.0, ..Default::default() }, 1.0, 0.02);
    assert!(still.hint(&mut app, 155.0, 322.0, 1.0).unwrap().starts_with("m "));
    still.click(&mut app, 760.0, 195.0, 1.0);
    still.draw(&mut app, &Input { edit: Some("看看".into()), ..Default::default() }, 1.0, 0.02);
    still.click(&mut app, 155.0, 322.0, 1.0); // skip kk
    still.click(&mut app, 819.0, 663.0, 1.0);
    let selected = read().placements();
    assert_eq!(selected.len(), 6);
    for code in ["nage", "nag", "ty"] {
        assert!(selected.contains_key(code));
    }
    assert_eq!(std::fs::read_to_string(source).unwrap(), yaml);
    drop(app);
    clean_up(&root);
}

#[test]
fn schemes_open_above_the_page_and_close_again() {
    let ctx = our_context("above");
    let (mut app, mut still) = open(&ctx, UiLang::Hans, Page::Look);
    still.click(&mut app, 859.0, 484.0, 1.0);
    still.wait(&mut app, &Input::default(), 1.0, 0.4);
    still.click(&mut app, 200.0, 130.0, 1.0);
    let chosen = value(&ctx, "look.color");
    assert!(!["blue", ""].contains(&chosen.as_str()), "a scheme of the official Weasel: {chosen}");
    let escape = Input { keys: vec![Key::Escape], ..Default::default() };
    still.commands.clear();
    still.draw(&mut app, &escape, 1.0, 0.02);
    assert!(still.commands.is_empty(), "Escape closes the pictures first");
    still.draw(&mut app, &escape, 1.0, 0.02);
    assert_eq!(still.commands.len(), 1, "and then the window");
    drop(app);
    clean_up(&ctx);
}
