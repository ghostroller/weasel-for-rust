// SPDX-FileCopyrightText: 2026 jonathannzhao
// SPDX-License-Identifier: GPL-3.0-only
//! A personal weasel.yaml takes precedence over the installed one. The built-in swatches
//! still need to work in both the settings preview and the configuration read by the server.
mod common;
use common::{clean_up, our_context};
use rime_config::{Config, build_config};
use std::fs;
use weasel_deployer::app::{App, Page};
use weasel_deployer::context::Context;
use weasel_deployer::control::{Control, Effect};
use weasel_deployer::{engine, work};
use weasel_ipc::{LayoutType, UIStyle};
use weasel_style::{UiLang, load_base_style, update_ui_style_color};
use weasel_ui::kit::{Input, Still};

const PERSONAL: &str = r#"
config_version: "1.0"
style:
  horizontal: true
  vertical_text: true
  vertical_text_left_to_right: true
preset_color_schemes:
  nord:
    name: Nord
    color_format: rgba
    back_color: 0xf9f9f9
    hilited_candidate_back_color: 0xe2e2e2
    hilited_mark_color: 0x0067c0
"#;
const PATCH: &str = r#"
patch:
  style/color_scheme: nord
  style/color_scheme_dark: nord
  style/expand_on_page: true
  style/expanded_horizontal: false
  style/inline_preedit: true
  own/key: 7
"#;

fn personal_look(name: &str) -> Context {
    let ctx = our_context(name);
    fs::write(ctx.dirs.user.join("weasel.yaml"), PERSONAL).unwrap();
    fs::write(ctx.dirs.user.join("weasel.custom.yaml"), PATCH).unwrap();
    fs::write(ctx.dirs.user.join("default.custom.yaml"), "patch:\n  menu/page_size: 10\n").unwrap();
    build_config(&ctx.dirs, "default").unwrap();
    build_config(&ctx.dirs, "weasel").unwrap();
    ctx
}

fn assert_look(ctx: &Context, color: &str) -> Config {
    let c = Control::open(ctx);
    for (key, value) in [
        ("look.count", "10"), ("look.layout", "upright"), ("look.ltr", "on"),
        ("look.expand", "on"), ("look.expanded_horizontal", "off"), ("look.inline", "on"),
        ("look.color", color),
    ] {
        assert_eq!(c.get(key).as_deref(), Some(value), "{key}");
    }
    assert_eq!(fs::read_to_string(ctx.dirs.user.join("weasel.yaml")).unwrap(), PERSONAL);
    let built = Config::load(&ctx.dirs.staging.join("weasel.yaml")).unwrap();
    assert_eq!(built.get_int("own/key"), Some(7));
    assert_eq!(built.get_bool("style/expand_on_page"), Some(true));
    assert_eq!(built.get_bool("style/expanded_horizontal"), Some(false));
    assert_eq!(built.get_str("preset_color_schemes/nord/name"), Some("Nord"));
    for dark in [false, true] {
        let style = load_base_style(&built, dark);
        assert_eq!(style.layout_type, LayoutType::VerticalText);
        assert!(style.vertical_text_left_to_right && style.inline_preedit);
        assert_eq!(style, c.style(dark, &[]));
    }
    built
}

fn assert_nord(ctx: &Context) {
    let built = assert_look(ctx, "nord");
    for dark in [false, true] {
        let style = load_base_style(&built, dark);
        assert_eq!(style.back_color as u32, 0xfff9_f9f9);
        assert_eq!(style.hilited_candidate_back_color as u32, 0xffe2_e2e2);
        assert_eq!(style.hilited_mark_color as u32, 0xffc0_6700);
    }
}

fn teal(ctx: &Context) -> i32 {
    let installed = Config::load(&ctx.dirs.shared.join("weasel.yaml")).unwrap();
    let mut style = UIStyle::default();
    assert!(update_ui_style_color(&installed, &mut style, Some("ours_teal_light")));
    assert_ne!(style.hilited_candidate_back_color, style.back_color);
    style.hilited_candidate_back_color
}

fn assert_teal(ctx: &Context) {
    let built = assert_look(ctx, "teal");
    for key in ["style/color_scheme", "style/color_scheme_dark"] {
        let name = built.get_str(key).unwrap();
        assert!(built.get_map(&format!("preset_color_schemes/{name}")).is_some(), "unresolved scheme {name}");
    }
    assert_eq!(load_base_style(&built, false).hilited_candidate_back_color, teal(ctx));
}

#[test]
fn preview_and_apply_a_builtin_color_over_a_personal_weasel_yaml() {
    let ctx = personal_look("appearance_color");
    assert_nord(&ctx);
    let c = Control::open(&ctx);
    let preview = c.style(false, &[("look.color", "teal")]);
    assert_eq!(preview.hilited_candidate_back_color, teal(&ctx));
    assert_eq!(c.get("look.color").as_deref(), Some("nord"));
    assert_eq!(c.waiting, None);
    assert_eq!(fs::read_to_string(ctx.dirs.user.join("weasel.custom.yaml")).unwrap(), PATCH);
    assert_nord(&ctx);

    let mut levers = engine::open(&ctx, &ctx.dirs.user.join("log"));
    for color in ["teal", "nord"] {
        let mut c = Control::open(&ctx);
        c.set("look.color", color).unwrap();
        assert_eq!(c.waiting, Some(Effect::Look));
        c.save();
        assert!(work::apply(&ctx, &mut levers, Effect::Look));
        if color == "teal" {
            assert_teal(&ctx);
        } else {
            assert_nord(&ctx);
        }
    }
    drop(levers);
    clean_up(&ctx);
}

#[test]
fn clicking_a_swatch_deploys_its_preview_with_a_personal_weasel_yaml() {
    let ctx = personal_look("appearance_swatch");
    let mut app = App::new(&ctx, UiLang::Hans, Page::Look);
    app.dark = Some(false);
    let mut still = Still::new("zh-cn");
    still.wait(&mut app, &Input::default(), 1.0, 0.4);
    assert_eq!(fs::read_to_string(ctx.dirs.user.join("weasel.custom.yaml")).unwrap(), PATCH);
    still.click(&mut app, 663.0, 426.0, 1.0);
    drop(app); // wait for the settings worker to finish the deployment
    assert_teal(&ctx);
    clean_up(&ctx);
}

#[test]
fn keep_custom_swatches_and_distinguish_the_official_ink_scheme() {
    let ctx = personal_look("appearance_custom");
    // The personal source changed since the last build. It defines one of the two variants.
    let source = format!("{PERSONAL}\n  ours_teal_light: {{hilited_candidate_back_color: 0x332211}}\n  ink: {{back_color: 0x443322}}\n");
    fs::write(ctx.dirs.user.join("weasel.yaml"), &source).unwrap();
    let mut control = Control::open(&ctx);
    let official = control.other_schemes().into_iter().find(|(_, name)| name == "ink").unwrap().0;
    control.set("look.color", &official).unwrap();
    assert_eq!(control.active_scheme(false), "ink");
    assert_eq!(control.style(false, &[]).back_color as u32, 0xff44_3322);
    control.set("look.color", "teal").unwrap();
    control.set("look.theme", "auto").unwrap();
    control.save();
    let built = build_config(&ctx.dirs, "weasel").unwrap();
    let patch = Config::load(&ctx.dirs.user.join("weasel.custom.yaml")).unwrap().get_item("patch");
    assert!(patch.get("preset_color_schemes/ours_teal_light").is_null());
    assert!(patch.get("preset_color_schemes/ours_teal_dark").is_map());
    assert_eq!(fs::read_to_string(ctx.dirs.user.join("weasel.yaml")).unwrap(), source);
    let day = load_base_style(&built, false);
    let night = load_base_style(&built, true);
    assert_eq!(day.hilited_candidate_back_color as u32, 0xff33_2211);
    assert_ne!(night.hilited_candidate_back_color, day.hilited_candidate_back_color);
    assert_eq!(control.style(true, &[]), night);
    clean_up(&ctx);
}

#[test]
fn change_direction_and_paging_without_changing_the_palette() {
    let ctx = personal_look("appearance_controls");
    let mut app = App::new(&ctx, UiLang::Hans, Page::Look);
    let mut still = Still::new("zh-cn");
    still.wait(&mut app, &Input::default(), 1.0, 0.4);
    still.click(&mut app, 610.0, 318.0, 1.0); // collapse just this preview
    assert_eq!(fs::read_to_string(ctx.dirs.user.join("weasel.custom.yaml")).unwrap(), PATCH);
    for (x, y, setting, value) in [
        (331.0, 318.0, "look.ltr", "off"),
        (331.0, 318.0, "look.ltr", "on"),
        (472.0, 318.0, "look.expanded_horizontal", "on"),
        (472.0, 318.0, "look.expanded_horizontal", "off"),
        (245.0, 318.0, "look.expand", "off"),
        (245.0, 318.0, "look.expand", "on"),
        (404.0, 630.0, "look.count", "9"),
        (510.0, 630.0, "look.count", "10"),
    ] {
        still.click(&mut app, x, y, 1.0);
        assert_eq!(Control::open(&ctx).get(setting).as_deref(), Some(value), "{setting}");
    }
    drop(app);
    assert_nord(&ctx);
    clean_up(&ctx);
}

#[test]
fn list_and_row_can_preview_paging_without_touching_the_upright_preference() {
    let ctx = personal_look("appearance_grids");
    let mut app = App::new(&ctx, UiLang::Hans, Page::Look);
    let mut still = Still::new("zh-cn");
    still.wait(&mut app, &Input::default(), 1.0, 0.4);
    let stage = |s: &Still| {
        s.pixels.chunks_exact(s.size.0 as usize).skip(120).take(160)
            .flat_map(|row| row[145..880].iter().copied()).collect::<Vec<_>>()
    };
    let patch = ctx.dirs.user.join("weasel.custom.yaml");
    for (x, layout, direction) in [(180.0, "vertical", "向右"), (325.0, "horizontal", "向下")] {
        still.click(&mut app, x, 441.0, 1.0);
        assert!(still.hint(&mut app, 175.0, 318.0, 1.0).unwrap().contains(direction));
        let c = Control::open(&ctx);
        assert_eq!(c.get("look.layout").as_deref(), Some(layout));
        assert!(c.is_on("look.expand") && !c.is_on("look.expanded_horizontal"));
        let before = fs::read(&patch).unwrap();
        still.wait(&mut app, &Input::default(), 1.0, 0.2);
        let expanded = stage(&still);
        for folded in [true, false] {
            still.click(&mut app, 335.0, 318.0, 1.0);
            still.wait(&mut app, &Input::default(), 1.0, 0.2);
            assert_eq!(stage(&still) != expanded, folded, "{layout}");
            assert_eq!(fs::read(&patch).unwrap(), before);
        }
    }
    drop(app);
    clean_up(&ctx);
}
