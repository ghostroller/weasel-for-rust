// SPDX-License-Identifier: GPL-3.0-only
//! The real pipe, selector and key binder, with a small deterministic dictionary.
mod common;
use common::*;
use rime_core::key::{XK_End, XK_Home, XK_KP_Left, XK_KP_Right, XK_Left, XK_Page_Up, XK_Right, XK_Up};
use weasel_ipc::*;

const CAPS: u32 = GRID_CAPABLE | ROW_PAGING_CAPABLE;
const ALIGNED_CAPS: u32 = CAPS | ALIGNED_GRID_CAPABLE;
const VERTICAL: &str = "vertical_text: true\n  vertical_text_left_to_right: true\n  expanded_horizontal: false";

fn site(name: &str) -> Site {
    site_with_layout(name, "horizontal: true", 5)
}

fn site_with_layout(name: &str, layout: &str, page_size: usize) -> Site {
    let style = format!("style:\n  {layout}\n  expand_on_page: true");
    let site = Site::with(name, &WEASEL.replace("style:", &style));
    let dir = &site.place.dirs.shared;
    let schema = dir.join("tiny.schema.yaml");
    let bindings = "\n    - {when: has_menu, accept: bracketright, send: Page_Down}\n    - {when: paging, accept: bracketleft, send: Page_Up}\n";
    let yaml = std::fs::read_to_string(&schema).unwrap() + bindings;
    std::fs::write(&schema, format!("{yaml}menu: {{page_size: {page_size}}}\n")).unwrap();
    let dict = dir.join("tiny.dict.yaml");
    let mut words = std::fs::read_to_string(&dict).unwrap();
    for i in 0..42 {
        words.push_str(&format!("字{i}\tz\n"));
    }
    std::fs::write(dict, words).unwrap();
    site.deploy_anew();
    site
}

fn key(t: &mut Typist, code: u32) -> Response {
    key_with_mask(t, code, CAPS)
}

fn key_with_mask(t: &mut Typist, code: u32, mask: u32) -> Response {
    let down = t.key(code, mask);
    let up = t.key(code, mask | RELEASE);
    assert_eq!(down.cinfo, up.cinfo, "key release changed the panel");
    down
}

fn panel(r: &Response) -> CandidateGrid {
    r.cinfo.as_ref().unwrap().grid.unwrap()
}

#[test]
fn vertical_strip_switches_to_horizontal_unless_configured_otherwise() {
    for (ltr, horizontal) in [(true, true), (false, true), (true, false), (false, false)] {
        let layout =
            format!("vertical_text: true\n  vertical_text_left_to_right: {ltr}\n  expanded_horizontal: {horizontal}");
        let site = site_with_layout(&format!("grid-vertical-{ltr}-{horizontal}"), &layout, 10);
        let server = site.start();
        let (mut t, welcome) = server.program_and_welcome("inline.exe");
        let style = welcome.style.unwrap();
        assert_eq!(style.layout_type, LayoutType::VerticalText);
        assert_eq!(style.vertical_text_left_to_right, ltr);
        assert_eq!(style.client_caps & ALIGNED_VERTICAL_GRID != 0, !horizontal);
        let first = key(&mut t, 'z' as u32);
        assert_eq!(labels(&first), ["1", "2", "3", "4", "5", "6", "7", "8", "9", "0"]);
        let opened = key(&mut t, ']' as u32);
        assert_eq!(opened.style.as_ref().map(|s| s.layout_type), horizontal.then_some(LayoutType::Horizontal));
        let grid = panel(&opened);
        assert!(grid.expanded);
        assert_eq!((grid.first_row, grid.columns), (10, if horizontal { 6 } else { 10 }));
        assert_eq!(&candidates(&opened)[..10], candidates(&first));
        assert_eq!(candidates(&opened).len(), if horizontal { 10 + 4 * 6 } else { 3 * 10 });
        assert!(labels(&opened)[10..].iter().all(String::is_empty));
        let (next, previous) = if horizontal || ltr { (XK_Right, XK_KP_Left) } else { (XK_Left, XK_KP_Right) };
        assert_eq!(key(&mut t, next).cinfo.unwrap().highlighted, 1);
        assert_eq!(key(&mut t, previous).cinfo.unwrap().highlighted, 0);
        assert_eq!(key(&mut t, DOWN).cinfo.unwrap().highlighted, 10);
        assert_eq!(key(&mut t, next).cinfo.unwrap().highlighted, 11);
        assert_eq!(key(&mut t, DOWN).cinfo.unwrap().highlighted, 11 + grid.columns as i32);
        assert_eq!(key(&mut t, XK_Up).cinfo.unwrap().highlighted, 11);
        let folded = key(&mut t, XK_Home);
        assert!(!panel(&folded).expanded);
        assert_eq!(folded.style.as_ref().map(|s| s.layout_type), horizontal.then_some(LayoutType::VerticalText));
        key(&mut t, PAGE_DOWN);
        assert_eq!(commit(&key(&mut t, '0' as u32)).as_deref(), Some("字9"));
    }
}

#[test]
fn aligned_groups_scroll_by_schema_page_and_number_the_partial_tail() {
    for (name, layout) in [("upright", VERTICAL), ("rows", "horizontal: true"), ("columns", "horizontal: false")] {
        let site = site_with_layout(&format!("grid-aligned-{name}"), layout, 10);
        check_aligned_groups(&site);
    }
}

fn check_aligned_groups(site: &Site) {
    let server = site.start();
    let mut t = server.program("inline.exe");
    let key = |t: &mut Typist, code| key_with_mask(t, code, ALIGNED_CAPS);
    let strip = key(&mut t, 'z' as u32);
    let opened = key(&mut t, PAGE_DOWN);
    let grid = panel(&opened);
    assert_eq!((grid.first_row, grid.columns), (10, 10));
    assert_eq!(candidates(&opened).len(), 30);
    assert_eq!(&candidates(&opened)[..10], candidates(&strip));
    for i in [10, 20] {
        let row = key(&mut t, ']' as u32);
        assert_eq!(panel(&row), grid);
        assert_eq!(row.cinfo.as_ref().unwrap().highlighted, i as i32);
        assert_eq!(&labels(&row)[i..i + 10], labels(&strip));
    }
    let scrolled = t.send(Request::Grid { token: grid.token, action: GridAction::Page { backward: false } });
    assert_ne!(panel(&scrolled).token, grid.token);
    assert_eq!((panel(&scrolled).first_row, panel(&scrolled).columns), (10, 10));
    assert_eq!(candidates(&scrolled)[0], "字10");
    assert_eq!(candidates(&scrolled)[29], "字39");
    assert_eq!(scrolled.cinfo.unwrap().highlighted, 20);
    let last = key(&mut t, PAGE_DOWN);
    let info = last.cinfo.as_ref().unwrap();
    assert_eq!((info.current_page, info.highlighted, info.candies.len()), (3, 20, 22));
    assert!(info.is_last_page);
    assert_eq!(candidates(&last)[0], "字20");
    assert_eq!(&labels(&last)[20..], ["1", "2"]);
    assert_eq!(key(&mut t, '0' as u32).cinfo, last.cinfo, "the last row has no tenth candidate");
    let previous = key(&mut t, XK_Page_Up);
    assert_eq!(panel(&previous), panel(&last));
    assert_eq!(&labels(&previous)[10..20], labels(&strip));
    assert_eq!(commit(&key(&mut t, '0' as u32)).as_deref(), Some("字39"));
}

#[test]
fn native_grids_keep_orientation_and_map_arrows_to_the_visible_axes() {
    for horizontal in [false, true] {
        let (layout, across, back, along, previous) = if horizontal {
            (LayoutType::Horizontal, DOWN, XK_Up, XK_Right, XK_KP_Left)
        } else {
            (LayoutType::Vertical, XK_KP_Right, XK_Left, DOWN, XK_Up)
        };
        for convert in [false, true] {
            let style = format!("horizontal: {horizontal}\n  expanded_horizontal: {convert}");
            let site = site_with_layout(&format!("grid-native-{horizontal}-{convert}"), &style, 10);
            let server = site.start();
            let (mut t, welcome) = server.program_and_welcome("inline.exe");
            let key = |t: &mut Typist, code| key_with_mask(t, code, ALIGNED_CAPS);
            assert_eq!(welcome.style.unwrap().client_caps & ALIGNED_GRID, 0);
            let first = key(&mut t, 'z' as u32);
            let style = first.style.as_ref().unwrap();
            assert_eq!(style.layout_type, layout);
            assert_ne!(style.client_caps & ALIGNED_GRID, 0);
            assert!(!panel(&first).expanded);
            let opened = key(&mut t, ']' as u32);
            assert!(opened.style.is_none(), "opening must keep the same layout");
            assert!(panel(&opened).expanded);
            for (code, index) in [(along, 1), (across, 11), (back, 1), (previous, 0), (across, 10)] {
                let moved = key(&mut t, code);
                assert_eq!(moved.cinfo.as_ref().unwrap().highlighted, index);
                assert_eq!(panel(&moved), panel(&opened));
            }
            let prev = key(&mut t, '[' as u32);
            assert_eq!(&labels(&prev)[..10], labels(&first));
            assert!(!panel(&key(&mut t, ESCAPE)).expanded);
            let click = |t: &mut Typist, r: &Response, action| t.send(Request::Grid { token: panel(r).token, action });
            let open = key(&mut t, PAGE_DOWN);
            let hover = click(&mut t, &open, GridAction::Highlight(22));
            assert_eq!(&labels(&hover)[20..], labels(&first));
            let chosen = click(&mut t, &hover, GridAction::Select(21));
            assert_eq!(commit(&chosen).as_deref(), Some("字21"));
            assert_eq!(chosen.style.unwrap().client_caps & ALIGNED_GRID, 0);
            assert!(key(&mut t, 'n' as u32).cinfo.unwrap().grid.is_none());
        }
    }
}

#[test]
fn native_grids_drop_stale_clicks_if_the_panel_loses_alignment_support() {
    for horizontal in [false, true] {
        let site = site_with_layout(&format!("grid-drop-{horizontal}"), &format!("horizontal: {horizontal}"), 10);
        let server = site.start();
        let mut t = server.program("inline.exe");
        key_with_mask(&mut t, 'z' as u32, ALIGNED_CAPS);
        let opened = key_with_mask(&mut t, PAGE_DOWN, ALIGNED_CAPS);
        key_with_mask(&mut t, PAGE_DOWN, ALIGNED_CAPS);
        let legacy = key(&mut t, 0);
        assert_eq!(legacy.style.as_ref().unwrap().client_caps & ALIGNED_GRID, 0);
        assert_eq!(candidates(&legacy)[0], "字0");
        let stale = Request::Grid { token: panel(&opened).token, action: GridAction::Select(3) };
        assert_eq!(t.send(stale).result, 0);
        let next = key(&mut t, PAGE_DOWN);
        if horizontal {
            assert_eq!(panel(&next).columns, 6);
            assert_eq!(candidates(&next).len(), 34);
        } else {
            assert!(next.cinfo.as_ref().unwrap().grid.is_none());
            assert_eq!(candidates(&next)[0], "字10");
        }
    }
}

#[test]
fn oversized_or_fullscreen_native_lists_still_page_normally() {
    for horizontal in [false, true] {
        for (fullscreen, size) in [(false, 34), (true, 10)] {
            let layout = format!("horizontal: {horizontal}\n  fullscreen: {fullscreen}");
            let site = site_with_layout(&format!("grid-fallback-{horizontal}-{size}"), &layout, size);
            let server = site.start();
            let mut t = server.program("inline.exe");
            assert!(key_with_mask(&mut t, 'z' as u32, ALIGNED_CAPS).cinfo.unwrap().grid.is_none());
            let next = key_with_mask(&mut t, PAGE_DOWN, ALIGNED_CAPS);
            assert!(next.cinfo.as_ref().unwrap().grid.is_none());
            assert_eq!(candidates(&next)[0], format!("字{size}"));
        }
    }
}

#[test]
fn vertical_alignment_preserves_schema_sizes_within_the_panel_limit() {
    for size in [5, 12, 33, 34] {
        let site = site_with_layout(&format!("grid-aligned-{size}"), VERTICAL, size);
        let server = site.start();
        let (mut t, welcome) = server.program_and_welcome("inline.exe");
        assert_eq!(welcome.style.unwrap().client_caps & ALIGNED_VERTICAL_GRID != 0, size <= 33);
        let strip = key(&mut t, 'z' as u32);
        assert_eq!(candidates(&strip).len(), size);
        let opened = key(&mut t, PAGE_DOWN);
        if size <= 33 {
            let grid = panel(&opened);
            assert_eq!((grid.first_row, grid.columns), (size as u32, size as u32));
            assert_eq!(candidates(&opened).len(), (3 * size).min(42));
        } else {
            assert!(opened.cinfo.as_ref().unwrap().grid.is_none());
            assert_eq!(candidates(&opened)[0], "字34");
        }
    }
}

#[test]
fn vertical_alignment_updates_with_the_active_look_and_schema() {
    let site = site_with_layout("grid-aligned-look", VERTICAL, 10);
    let server = site.start();
    let (mut t, welcome) = server.program_and_welcome("inline.exe");
    assert_ne!(welcome.style.unwrap().client_caps & ALIGNED_VERTICAL_GRID, 0);
    let mut settings = connect(&site.place.pipe);
    for (expand, horizontal) in [(true, true), (false, false), (true, false)] {
        let patch =
            format!("patch:\n  \"style/expand_on_page\": {expand}\n  \"style/expanded_horizontal\": {horizontal}\n");
        std::fs::write(site.place.dirs.user.join("weasel.custom.yaml"), patch).unwrap();
        site.deploy_anew();
        assert_eq!(settings.call("look").as_deref(), Some(""));
        let style = key(&mut t, 'z' as u32).style.unwrap();
        assert_eq!(style.layout_type, LayoutType::VerticalText);
        assert!(style.inline_preedit);
        assert_eq!(style.client_caps & ALIGNED_VERTICAL_GRID != 0, expand && !horizontal);
        let next = key(&mut t, PAGE_DOWN);
        assert_eq!(
            candidates(&next).len(),
            if !expand {
                10
            } else if horizontal {
                34
            } else {
                30
            }
        );
        t.send(Request::ClearComposition);
    }
    t.key('g' as u32, CONTROL | CAPS);
    let other = t.key('g' as u32, RELEASE | CAPS).style.unwrap();
    assert_eq!(other.layout_type, LayoutType::Horizontal);
    assert_eq!(other.client_caps & ALIGNED_VERTICAL_GRID, 0);
    assert!(key(&mut t, 'a' as u32).style.is_none());
}

#[test]
fn both_layouts_require_a_panel_that_can_number_the_active_row() {
    for (name, layout) in [("grid-vertical-caps", "vertical_text: true"), ("grid-horizontal-caps", "horizontal: true")]
    {
        let site = site_with_layout(name, layout, 10);
        let server = site.start();
        for mask in [0, GRID_CAPABLE, ROW_PAGING_CAPABLE] {
            let mut t = server.program("inline.exe");
            assert!(key_with_mask(&mut t, 'z' as u32, mask).cinfo.unwrap().grid.is_none());
            let second = key_with_mask(&mut t, PAGE_DOWN, mask);
            assert!(second.cinfo.as_ref().unwrap().grid.is_none());
            assert_eq!(candidates(&second)[0], "字10");
            assert_eq!(commit(&key_with_mask(&mut t, '2' as u32, mask)).as_deref(), Some("字11"));
        }
    }
}

#[test]
fn mapped_paging_numbers_the_active_row_and_scrolls_only_at_the_edge() {
    let site = site_with_layout("grid-mapped", "vertical_text: true", 10);
    let server = site.start();
    let mut t = server.program("inline.exe");
    key(&mut t, 'z' as u32);
    let first = key(&mut t, DOWN);
    assert!(!panel(&first).expanded);
    assert_eq!(first.cinfo.as_ref().unwrap().highlighted, 1);
    let expanded = key(&mut t, ']' as u32);
    assert!(panel(&expanded).expanded);
    assert_eq!(expanded.cinfo.as_ref().unwrap().highlighted, 1);
    for start in [10, 16, 22, 28] {
        let row = key(&mut t, ']' as u32);
        assert_eq!(panel(&row), panel(&expanded));
        assert_eq!(candidates(&row), candidates(&expanded));
        assert_eq!(row.cinfo.as_ref().unwrap().highlighted, start as i32);
        let numbers = labels(&row);
        assert_eq!(&numbers[start..start + 6], ["1", "2", "3", "4", "5", "6"]);
        assert_eq!(numbers.iter().filter(|s| !s.is_empty()).count(), 6);
    }
    let scrolled = key(&mut t, PAGE_DOWN);
    assert_ne!(panel(&scrolled).token, panel(&expanded).token);
    assert_eq!(panel(&scrolled).first_row, 6);
    let info = scrolled.cinfo.as_ref().unwrap();
    assert_eq!((info.current_page, info.highlighted, info.candies.len()), (2, 24, 30));
    assert_eq!(&labels(&scrolled)[24..], ["1", "2", "3", "4", "5", "6"]);
    assert_eq!(candidates(&scrolled)[24], "字34");
    for i in [18, 12, 6, 0] {
        let up = key(&mut t, '[' as u32);
        assert_eq!(panel(&up), panel(&scrolled));
        assert_eq!(up.cinfo.unwrap().highlighted, i);
    }
    let top = key(&mut t, XK_Page_Up);
    assert_eq!(candidates(&top), candidates(&expanded));
    assert_eq!(top.cinfo.unwrap().highlighted, 0);
    assert!(!panel(&key(&mut t, XK_Page_Up)).expanded);
    key(&mut t, PAGE_DOWN);
    key(&mut t, PAGE_DOWN);
    assert_eq!(commit(&key(&mut t, '0' as u32)), None, "no tenth candidate in a six-column row");
    assert_eq!(commit(&key(&mut t, '2' as u32)).as_deref(), Some("字11"));
}

#[test]
fn arrows_keep_the_column_and_stop_at_a_partial_last_row() {
    let site = site("grid-arrows");
    let server = site.start();
    let mut t = server.program("inline.exe");
    key(&mut t, 'z' as u32);
    key(&mut t, PAGE_DOWN);
    key(&mut t, DOWN);
    key(&mut t, XK_Right);
    key(&mut t, DOWN);
    assert_eq!(commit(&key(&mut t, ' ' as u32)).as_deref(), Some("字11"));
    key(&mut t, 'z' as u32);
    key(&mut t, PAGE_DOWN);
    key(&mut t, DOWN);
    t.send(Request::CommitComposition);
    assert_eq!(commit(&t.state()).as_deref(), Some("字5"));
    key(&mut t, 'z' as u32);
    key(&mut t, PAGE_DOWN);
    let end = key(&mut t, XK_End);
    assert_eq!(end.cinfo.unwrap().highlighted, 24, "End stays within the first five rows");
    let right = key(&mut t, XK_Right);
    assert_eq!(candidates(&right)[20], "字25");
    let left = key(&mut t, XK_Left);
    assert_eq!(left.cinfo.unwrap().highlighted, 19);
    for i in [29, 34, 39, 41] {
        let down = key(&mut t, DOWN);
        let info = down.cinfo.as_ref().unwrap();
        assert_eq!(candidates(&down)[info.highlighted as usize], format!("字{i}"));
        assert_eq!(info.is_last_page, i == 41);
    }
    let last = key(&mut t, DOWN);
    assert_eq!(last.cinfo, key(&mut t, PAGE_DOWN).cinfo);
    assert_eq!(commit(&key(&mut t, '3' as u32)), None);
    assert_eq!(commit(&key(&mut t, '1' as u32)).as_deref(), Some("字40"));
}

#[test]
fn mouse_actions_are_bound_to_the_visible_block() {
    let site = site("grid-mouse");
    let server = site.start();
    let mut t = server.program("inline.exe");
    let click = |t: &mut Typist, r: &Response, action| t.send(Request::Grid { token: panel(r).token, action });
    let first = key(&mut t, 'z' as u32);
    let expanded = click(&mut t, &first, GridAction::Page { backward: false });
    for i in [5, 10, 15, 20] {
        let row = click(&mut t, &expanded, GridAction::Page { backward: false });
        assert_eq!(panel(&row), panel(&expanded));
        assert_eq!(row.cinfo.unwrap().highlighted, i);
    }
    let next = click(&mut t, &expanded, GridAction::Page { backward: false });
    assert_eq!(candidates(&next)[0], "字5");
    assert_eq!(click(&mut t, &expanded, GridAction::Select(6)).result, 0);
    assert_eq!(click(&mut t, &next, GridAction::Select(u32::MAX)).result, 0);
    let moved = click(&mut t, &next, GridAction::Highlight(15));
    assert_eq!(moved.cinfo.as_ref().unwrap().highlighted, 15);
    assert_eq!(panel(&moved), panel(&next));
    let chosen = click(&mut t, &next, GridAction::Select(16));
    assert_eq!(commit(&chosen).as_deref(), Some("字21"));
    assert!(!status(&chosen).composing);
    key(&mut t, 'a' as u32);
    let short = key(&mut t, PAGE_DOWN);
    assert_eq!(candidates(&short).len(), 7);
    assert!(!short.cinfo.as_ref().unwrap().is_last_page);
    let last = click(&mut t, &short, GridAction::Page { backward: false });
    assert!(last.cinfo.as_ref().unwrap().is_last_page);
    assert_eq!(labels(&last), ["", "", "", "", "", "1", "2"]);
    let previous = click(&mut t, &last, GridAction::Page { backward: true });
    assert_eq!(previous.cinfo, short.cinfo);
    let folded = click(&mut t, &short, GridAction::Collapse);
    assert!(!panel(&folded).expanded);
    assert_eq!(click(&mut t, &short, GridAction::Select(1)).result, 0);
}

#[test]
fn escape_focus_and_new_input_invalidate_the_grid() {
    let site = site("grid-reset");
    let server = site.start();
    let mut t = server.program("inline.exe");
    let first = key(&mut t, 'a' as u32);
    let expanded = key(&mut t, PAGE_DOWN);
    key(&mut t, DOWN);
    let folded = key(&mut t, ESCAPE);
    assert_eq!(candidates(&folded), candidates(&first));
    assert!(!panel(&folded).expanded);
    assert!(status(&folded).composing);
    assert!(!status(&key(&mut t, ESCAPE)).composing);
    key(&mut t, 'a' as u32);
    let again = key(&mut t, PAGE_DOWN);
    assert_ne!(panel(&again).token, panel(&expanded).token);
    t.send(Request::FocusOut);
    let stale = |r: &Response| Request::Grid { token: panel(r).token, action: GridAction::Select(0) };
    assert_eq!(t.send(stale(&again)).result, 0);
    t.send(Request::FocusIn { client_caps: 0 });
    assert!(!panel(&t.key(0, CAPS)).expanded);
    let before = key(&mut t, PAGE_DOWN);
    let after = key(&mut t, 'n' as u32);
    assert!(after.cinfo.is_none_or(|c| c.grid.is_none_or(|g| !g.expanded)));
    assert_eq!(t.send(stale(&before)).result, 0);
    t.send(Request::ClearComposition);
    assert!(key(&mut t, 'n' as u32).cinfo.unwrap().grid.is_none(), "only three candidates");
}

#[test]
fn legacy_clients_and_disabled_setting_page_normally() {
    for (name, enabled, mask) in [("grid-old", true, 0), ("grid-off", false, CAPS)] {
        let site = Site::with(
            name,
            &WEASEL.replace("style:", &format!("style:\n  horizontal: true\n  expand_on_page: {enabled}")),
        );
        let server = site.start();
        let mut t = server.program("inline.exe");
        assert!(t.key('a' as u32, mask).cinfo.unwrap().grid.is_none());
        assert_eq!(candidates(&t.key(PAGE_DOWN, mask)), ["嗄", "腌"]);
    }
}
