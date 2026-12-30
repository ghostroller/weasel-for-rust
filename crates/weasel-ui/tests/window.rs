// SPDX-FileCopyrightText: RIME Developers
// SPDX-FileCopyrightText: 2026 jonathannzhao
// SPDX-License-Identifier: GPL-3.0-only
//! The real window under real messages. It is shifted far outside of the desktop, so nobody
//! sees it, and whether it ever takes the focus is part of what is tested.

#[path = "../examples/support/mod.rs"]
mod support;

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};
use support::*;
use weasel_ipc::types::*;
use weasel_ui::{Ui, UiEvent};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromPoint,
};
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetActiveWindow, GetFocus};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, DispatchMessageW, GWL_EXSTYLE, GetForegroundWindow,
    GetWindowLongW, GetWindowRect, IsWindow, IsWindowVisible, MA_NOACTIVATE, MSG, PM_REMOVE,
    PeekMessageW, SW_SHOWNA, SendMessageW, ShowWindow, WINDOW_EX_STYLE, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_MOUSEWHEEL, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};
use windows::core::w as wide;

// Move left. On a 4K monitor adding 30,000 at the right edge exceeds
// SetWindowPos's signed 16-bit coordinate range and the test hits the clamp.
const ASIDE: i32 = -30_000;
const NOBODY: HWND = HWND(std::ptr::null_mut());

// Rectangle offsets in offscreen::numbers, also reported by Ui::test_facts.
const PREV: usize = 7 + 10 * 4;
const NEXT: usize = PREV + 4;
const FIRST: usize = NEXT + 4;

struct Stage {
    ui: Ui,
    events: Rc<RefCell<Vec<UiEvent>>>,
}

fn plain_style() -> UIStyle {
    let yaml = Yaml::load(&project_file("testdata/shared19/weasel.yaml"));
    with_layout(style(&yaml, "aqua"), LayoutType::Vertical)
}

fn caret(x: i32, y: i32) -> RECT {
    RECT { left: x, top: y, right: x + 1, bottom: y + 20 }
}

fn pump() {
    let mut msg = MSG::default();
    unsafe {
        while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
            DispatchMessageW(&msg);
        }
    }
}

/// Physical pixels, as the window itself uses them.
fn work_area() -> RECT {
    unsafe {
        let _ = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let monitor = MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY);
        let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        assert!(GetMonitorInfoW(monitor, &mut info).as_bool(), "no monitor");
        info.rcWork
    }
}

impl Stage {
    fn new(change: impl FnOnce(&mut UIStyle)) -> Stage {
        let mut style = plain_style();
        change(&mut style);
        Self::styled(style)
    }

    fn styled(style: UIStyle) -> Stage {
        warm_up();
        let work = work_area();
        let mut ui = Ui::new(false);
        *ui.style_mut() = style;
        let events = Rc::new(RefCell::new(Vec::new()));
        let sink = events.clone();
        ui.set_callback(Some(Box::new(move |e| sink.borrow_mut().push(e))));
        assert!(ui.create(NOBODY, false), "no window");
        ui.set_test_shift(ASIDE, 0);
        ui.update_input_position(caret(work.left + 200, work.top + 100));
        Stage { ui, events }
    }

    fn show(&mut self, ctx: &Context) {
        self.ui.update(ctx, &composing());
        self.ui.show();
        assert!(self.ui.is_shown(), "not shown");
        pump();
    }

    fn frames(&self) -> u64 {
        self.ui.test_facts().0
    }

    fn rect(&self, index: usize) -> RECT {
        let n = self.ui.test_facts().1;
        let r = &n[index..index + 4];
        RECT { left: r[0], top: r[1], right: r[2], bottom: r[3] }
    }

    fn candidate(&self, i: usize) -> (i32, i32) {
        middle(self.rect(FIRST + 16 * i))
    }

    /// Size of the picture; the window may have some room to spare.
    fn size(&self) -> (i32, i32) {
        let n = self.ui.test_facts().1;
        (n[0], n[1])
    }

    fn place(&self) -> (i32, i32) {
        let mut r = RECT::default();
        unsafe { GetWindowRect(self.ui.hwnd(), &mut r) }.expect("window");
        let (w, h) = self.size();
        assert!(r.right - r.left >= w && r.bottom - r.top >= h, "the picture does not fit");
        (r.left - ASIDE, r.top)
    }

    fn send(&self, msg: u32, wp: usize, (x, y): (i32, i32)) -> LRESULT {
        let lp = (y as u32) << 16 | x as u32 & 0xffff;
        unsafe { SendMessageW(self.ui.hwnd(), msg, Some(WPARAM(wp)), Some(LPARAM(lp as isize))) }
    }

    fn take(&self) -> Vec<UiEvent> {
        self.events.take()
    }
}

fn middle(r: RECT) -> (i32, i32) {
    ((r.left + r.right) / 2, (r.top + r.bottom) / 2)
}

fn hover(i: usize) -> UiEvent {
    UiEvent { hover: Some(i), ..UiEvent::default() }
}

#[test]
fn a_click_selects_a_candidate() {
    let mut s = Stage::new(|_| {});
    s.show(&page(&PLAIN, 0));
    let second = s.candidate(1);
    s.send(WM_LBUTTONDOWN, 1, second);
    // The service moves the highlight in reply to the first event.
    assert_eq!(s.take(), [hover(1)]);
    s.show(&page(&PLAIN, 1));
    s.send(WM_LBUTTONUP, 0, second);
    assert_eq!(s.take(), [UiEvent { select: Some(1), ..UiEvent::default() }]);
    assert!(s.ui.is_shown());

    // Pressed inside, released outside: nothing is chosen, but the mark is redrawn.
    s.send(WM_LBUTTONDOWN, 1, second);
    s.send(WM_LBUTTONUP, 0, (1, 1));
    // Neither does a click beside the candidates do anything.
    s.send(WM_LBUTTONDOWN, 1, (1, 1));
    s.send(WM_LBUTTONUP, 0, (1, 1));
    assert_eq!(s.take(), []);

    // Once the composition is over a click takes the window away.
    s.ui.update(&page(&PLAIN, 1), &Status { schema_id: w("x"), ..Status::default() });
    let second = s.candidate(1);
    s.send(WM_LBUTTONDOWN, 1, second);
    s.send(WM_LBUTTONUP, 0, second);
    assert_eq!(s.take().len(), 1);
    assert!(!s.ui.is_shown() && s.ui.hwnd().is_invalid());
}

#[test]
fn page_arrows_and_wheel() {
    let mut s = Stage::new(|style| (style.prevpage_color, style.nextpage_color) = (-1, -1));
    let mut ctx = page(&PLAIN, 0);
    ctx.cinfo.current_page = 1;
    s.show(&ctx);
    let (prev, next) = (middle(s.rect(PREV)), middle(s.rect(NEXT)));
    let turn = |next| UiEvent { next_page: Some(next), ..UiEvent::default() };
    s.send(WM_LBUTTONDOWN, 1, prev);
    s.send(WM_LBUTTONDOWN, 1, next);
    assert_eq!(s.take(), [turn(false), turn(true)]);
    // There is nothing before the first page and nothing after the last one.
    ctx.cinfo.current_page = 0;
    ctx.cinfo.is_last_page = true;
    s.show(&ctx);
    s.send(WM_LBUTTONDOWN, 1, prev);
    s.send(WM_LBUTTONDOWN, 1, next);
    assert_eq!(s.take(), []);

    let notch = |delta: i16| usize::from(delta as u16) << 16;
    s.send(WM_MOUSEWHEEL, notch(-120), (0, 0));
    s.send(WM_MOUSEWHEEL, notch(120), (0, 0));
    let scroll = |down| UiEvent { scroll_next: Some(down), ..UiEvent::default() };
    assert_eq!(s.take(), [scroll(true), scroll(false)]);
}

fn grid_style() -> UIStyle {
    UIStyle {
        layout_type: LayoutType::Horizontal,
        inline_preedit: true,
        client_caps: INLINE_PREEDIT_CAPABLE,
        font_face: w("Microsoft YaHei"),
        label_font_face: w("Consolas"),
        font_point: 12,
        label_font_point: 10,
        candidate_text_color: -1,
        back_color: 0xff222222u32 as i32,
        margin_x: 8,
        margin_y: 8,
        hilite_padding_x: 6,
        hilite_padding_y: 6,
        ..UIStyle::default()
    }
}

fn vertical_grid_stage(ltr: bool, work: RECT) -> Stage {
    let mut s = Stage::styled(UIStyle {
        layout_type: LayoutType::VerticalText,
        vertical_text_left_to_right: ltr,
        align_type: LayoutAlignType::Center,
        label_text_format: w("%s"),
        hilite_spacing: 6,
        candidate_spacing: 12,
        spacing: 13,
        ..grid_style()
    });
    s.ui.update_input_position(caret(work.right - 5, work.bottom - 30));
    s
}

fn numbered_row(ctx: &mut Context, row: std::ops::Range<usize>, index: usize) {
    ctx.cinfo.highlighted = index as i32;
    ctx.cinfo.labels = vec![Text::default(); ctx.cinfo.candies.len()];
    for (i, label) in ctx.cinfo.labels[row].iter_mut().enumerate() {
        *label = Text::new(w(&((i + 1) % 10).to_string()));
    }
}

/// The server answers the press before the release. Its new numbered row must
/// not move the target away from the pointer, or invalidate the pending click.
fn choose_after_hover(s: &mut Stage, ctx: &mut Context, row: std::ops::Range<usize>, index: usize) {
    let boxes: Vec<_> = (0..ctx.cinfo.candies.len()).map(|i| s.rect(FIRST + 16 * i)).collect();
    let cell = s.candidate(index);
    s.send(WM_LBUTTONDOWN, 1, cell);
    assert_eq!(s.take(), [hover(index)]);
    numbered_row(ctx, row.clone(), index);
    s.show(ctx);
    for (i, before) in boxes.into_iter().enumerate() {
        let at = FIRST + 16 * i;
        assert_eq!(before, s.rect(at), "candidate {i} moved with the highlight");
        let label = s.rect(at + 4);
        assert_eq!(label.right > label.left && label.bottom > label.top, row.contains(&i), "label {i}");
    }
    s.send(WM_LBUTTONUP, 0, cell);
    assert_eq!(s.take(), [UiEvent { select: Some(index), ..UiEvent::default() }]);
}

#[test]
fn grid_arrows_clicks_and_stale_releases() {
    let mut s = Stage::styled(grid_style());
    let work = work_area();
    s.ui.update_input_position(caret(work.right - 5, work.bottom - 30));
    let grid = CandidateGrid { first_row: 5, columns: 5, expanded: false, token: 1 };
    let mut ctx = page(&PLAIN, 0);
    ctx.cinfo.grid = Some(grid);
    s.show(&ctx);
    let compact = s.size();
    let next = middle(s.rect(NEXT));
    let turn = |next| UiEvent { next_page: Some(next), ..UiEvent::default() };
    assert_eq!(s.send(WM_MOUSEACTIVATE, 0, next).0, MA_NOACTIVATE as isize);
    s.send(WM_LBUTTONDOWN, 1, next);
    assert_eq!(s.take(), [turn(true)]);

    ctx.cinfo.grid = Some(CandidateGrid { expanded: true, token: 2, ..grid });
    ctx.cinfo.current_page = 1;
    ctx.cinfo.candies.extend(vec![Text::new(w("你好")); 20]);
    numbered_row(&mut ctx, 0..5, 0);
    s.show(&ctx);
    assert_eq!(s.size().0, compact.0);
    assert_eq!(s.place(), (work.right - compact.0, work.bottom - 36 - s.size().1));
    assert_ne!(unsafe { GetFocus() }, s.ui.hwnd());
    s.send(WM_LBUTTONUP, 0, s.candidate(0));
    assert!(s.take().is_empty(), "releasing the arrow must not select a candidate");
    let prev = middle(s.rect(PREV));
    assert_eq!(prev, next);
    s.send(WM_LBUTTONDOWN, 1, prev);
    s.send(WM_LBUTTONDOWN, 1, middle(s.rect(NEXT)));
    s.send(WM_MOUSEWHEEL, usize::from(-120i16 as u16) << 16, next);
    assert_eq!(
        s.take(),
        [turn(false), turn(true), UiEvent { scroll_next: Some(true), ..UiEvent::default() }]
    );

    let cell = s.candidate(19);
    s.send(WM_LBUTTONDOWN, 1, cell);
    s.send(WM_LBUTTONUP, 0, cell);
    assert_eq!(s.take(), [hover(19), UiEvent { select: Some(19), ..UiEvent::default() }]);
    choose_after_hover(&mut s, &mut ctx, 15..20, 19);
    s.send(WM_LBUTTONDOWN, 1, cell);
    ctx.cinfo.grid.as_mut().unwrap().token += 1;
    s.show(&ctx);
    s.send(WM_LBUTTONUP, 0, cell);
    assert!(s.take().is_empty(), "a new screen invalidates the old press");

    // Continuing to type can replace a short list by another with no grid token.
    let mut short = page(&PLAIN, 0);
    short.cinfo.is_last_page = true;
    s.show(&short);
    let first = s.candidate(0);
    s.send(WM_LBUTTONDOWN, 1, first);
    short.cinfo.candies[0] = Text::new(w("好啊"));
    s.show(&short);
    s.send(WM_LBUTTONUP, 0, first);
    assert!(s.take().is_empty());
    s.send(WM_LBUTTONDOWN, 1, first);
    short.cinfo.current_page += 1;
    s.show(&short);
    s.send(WM_LBUTTONUP, 0, first);
    assert!(s.take().is_empty(), "a duplicate on another page must be clicked again");
}

#[test]
fn vertical_text_grid_in_both_column_orders() {
    let work = work_area();
    let turn = |next| UiEvent { next_page: Some(next), ..UiEvent::default() };
    for ltr in [true, false] {
        let mut s = vertical_grid_stage(ltr, work);
        let grid = CandidateGrid { first_row: 10, columns: 6, expanded: false, token: 1 };
        let mut ctx = page(&PLAIN.repeat(2), 0);
        s.show(&ctx);
        let native_size = s.size();
        let native: Vec<_> = (0..10).map(|i| s.candidate(i)).collect();
        ctx.cinfo.grid = Some(grid);
        s.show(&ctx);
        let width = s.size().0;
        let arrow_width = width - native_size.0;
        assert!(arrow_width > 0);
        assert_eq!(s.size().1, native_size.1);
        let strip: Vec<_> = (0..10).map(|i| s.candidate(i)).collect();
        for (i, (x, y)) in native.into_iter().enumerate() {
            assert_eq!(strip[i], (if ltr { x } else { x + arrow_width }, y));
        }
        assert_eq!(s.rect(7 + 4), RECT::default(), "no separate preedit");
        let label = s.rect(FIRST + 4);
        let text = s.rect(FIRST + 8);
        assert!(label.top < label.bottom && label.bottom <= text.top, "number above the word");
        assert!(text.bottom - text.top > text.right - text.left, "two upright ideographs");
        let next = middle(s.rect(NEXT));
        assert_eq!(next.0 > strip[9].0, ltr, "arrow follows the last column");
        assert_eq!(s.send(WM_MOUSEACTIVATE, 0, next).0, MA_NOACTIVATE as isize);
        s.send(WM_LBUTTONDOWN, 1, next);
        assert_eq!(s.take(), [turn(true)]);

        ctx.cinfo.grid = Some(CandidateGrid { expanded: true, token: 2, ..grid });
        ctx.cinfo.current_page = 1;
        ctx.cinfo.candies.extend(vec![Text::new(w("你好")); 24]);
        numbered_row(&mut ctx, 0..10, 0);
        s.show(&ctx);
        s.send(WM_LBUTTONUP, 0, s.candidate(0));
        assert!(s.take().is_empty());
        let (x, y) = s.place();
        assert_eq!(width, s.size().0);
        assert!(x >= work.left && x + width <= work.right);
        assert!(y >= work.top && y + s.size().1 <= work.bottom - 30);
        assert_ne!(unsafe { GetFocus() }, s.ui.hwnd());
        assert_eq!(strip, (0..10).map(|i| s.candidate(i)).collect::<Vec<_>>());
        assert_eq!(middle(s.rect(PREV)), next);
        assert_eq!(s.rect(FIRST + 16 * 10 + 4), RECT::default(), "only the active row is numbered");
        let word = s.rect(FIRST + 16 * 10 + 8);
        assert!(word.bottom - word.top > word.right - word.left, "grid entries stay vertical");
        for start in [0, 10, 16, 22, 28] {
            let row = s.candidate(start).1;
            if start > 0 {
                assert!(row > s.candidate(start - 1).1);
            }
            let count = if start == 0 { 10 } else { 6 };
            for i in start..start + count {
                let (x, y) = s.candidate(i);
                assert_eq!(y, row);
                if i != start {
                    assert_eq!(x > s.candidate(i - 1).0, ltr);
                }
                s.send(WM_LBUTTONDOWN, 1, (x, y));
                s.send(WM_LBUTTONUP, 0, (x, y));
                let pick = UiEvent { select: Some(i), ..UiEvent::default() };
                if i == 0 {
                    assert_eq!(s.take(), [pick]);
                } else {
                    assert_eq!(s.take(), [hover(i), pick]);
                }
            }
        }
        choose_after_hover(&mut s, &mut ctx, 10..16, 12);
        choose_after_hover(&mut s, &mut ctx, 28..34, 33);
        s.send(WM_LBUTTONDOWN, 1, middle(s.rect(NEXT)));
        s.send(WM_MOUSEWHEEL, 120 << 16, next);
        assert_eq!(s.take(), [turn(true), UiEvent { scroll_next: Some(false), ..UiEvent::default() }]);
        s.send(WM_LBUTTONDOWN, 1, s.candidate(10));
        assert_eq!(s.take(), [hover(10)]);
        ctx.cinfo.current_page = 2;
        ctx.cinfo.grid = Some(CandidateGrid { first_row: 6, expanded: true, token: 3, ..grid });
        ctx.cinfo.is_last_page = true;
        ctx.cinfo.candies = vec![Text::new(w("你好")); 26];
        numbered_row(&mut ctx, 24..26, 24);
        s.show(&ctx);
        assert_eq!(s.size().0, width, "keep the width after the original strip scrolls away");
        assert_eq!(s.candidate(0).0, s.candidate(6).0);
        s.send(WM_LBUTTONUP, 0, s.candidate(10));
        assert!(s.take().is_empty(), "ignore a release that belongs to the previous page");
        assert_eq!(s.rect(NEXT), RECT::default());
        choose_after_hover(&mut s, &mut ctx, 0..6, 1);
        s.send(WM_LBUTTONDOWN, 1, middle(s.rect(PREV)));
        assert_eq!(s.take(), [turn(false)]);
    }
}

#[test]
fn aligned_rows_and_columns_keep_clicks_and_numbers_together_above_the_caret() {
    let work = work_area();
    for layout_type in [LayoutType::Vertical, LayoutType::Horizontal] {
        let mut s = Stage::styled(UIStyle {
            layout_type,
            client_caps: INLINE_PREEDIT_CAPABLE | ALIGNED_GRID,
            vertical_auto_reverse: true,
            label_text_format: w("%s"),
            hilite_spacing: 5,
            candidate_spacing: 12,
            ..grid_style()
        });
        s.ui.update_input_position(caret(work.right - 5, work.bottom - 30));
        let grid = CandidateGrid { first_row: 10, columns: 10, expanded: false, token: 1 };
        let mut compact = page(&PLAIN.repeat(2), 0);
        compact.cinfo.grid = Some(grid);
        s.show(&compact);
        let wheel = |next| UiEvent { scroll_next: Some(next), ..UiEvent::default() };
        s.send(WM_MOUSEWHEEL, usize::from(-120i16 as u16) << 16, s.candidate(0));
        assert_eq!(s.take(), [wheel(true)]);

        let mut ctx = page(&PLAIN.repeat(6)[..24], 0);
        ctx.cinfo.current_page = 1;
        ctx.cinfo.grid = Some(CandidateGrid { expanded: true, token: 2, ..grid });
        numbered_row(&mut ctx, 0..10, 0);
        s.show(&ctx);
        let (x, y) = s.place();
        assert!(x >= work.left && x + s.size().0 <= work.right);
        assert!(y >= work.top && y + s.size().1 <= work.bottom - 30);
        assert_eq!(s.rect(PREV), RECT::default());
        assert_eq!(s.rect(NEXT), RECT::default());
        let (x0, y0) = s.candidate(0);
        if layout_type == LayoutType::Vertical {
            assert_eq!(s.candidate(9).0, x0);
            assert_eq!(s.candidate(20).1, y0);
            assert!(s.candidate(9).1 > y0 && s.candidate(20).0 > x0);
        } else {
            assert_eq!(s.candidate(9).1, y0);
            assert_eq!(s.candidate(20).0, x0);
            assert!(s.candidate(9).0 > x0 && s.candidate(20).1 > y0);
        }
        assert_eq!(s.send(WM_MOUSEACTIVATE, 0, s.candidate(0)).0, MA_NOACTIVATE as isize);
        for index in [19, 20, 23, 0, 9] {
            let start = index / 10 * 10;
            choose_after_hover(&mut s, &mut ctx, start..(start + 10).min(24), index);
        }
        s.send(WM_MOUSEWHEEL, 120 << 16, s.candidate(23));
        assert_eq!(s.take(), [wheel(false)]);
        assert_ne!(unsafe { GetFocus() }, s.ui.hwnd());
    }
}

#[test]
fn aligned_vertical_grid_uses_three_rows_and_no_arrows() {
    let work = work_area();
    let wheel = |down| UiEvent { scroll_next: Some(down), ..UiEvent::default() };
    for ltr in [true, false] {
        let mut s = vertical_grid_stage(ltr, work);
        let mut compact = page(&PLAIN.repeat(2), 0);
        s.show(&compact);
        let width = s.size().0;
        let grid = CandidateGrid { first_row: 10, columns: 10, expanded: false, token: 1 };
        s.ui.style_mut().client_caps |= ALIGNED_VERTICAL_GRID;
        compact.cinfo.grid = Some(grid);
        s.show(&compact);
        let check = |s: &Stage, active: usize| {
            assert_eq!(s.rect(PREV), RECT::default());
            assert_eq!(s.rect(NEXT), RECT::default());
            assert_eq!(s.size().0, width);
            let (x, y) = s.place();
            assert!(x >= work.left && x + width <= work.right);
            assert!(y >= work.top && y + s.size().1 <= work.bottom - 30);
            assert_eq!(s.candidate(0).0 < s.candidate(9).0, ltr);
            let numbered = s.rect(FIRST + 16 * active);
            for i in 0..s.ui.ctx().cinfo.candies.len() {
                let at = FIRST + 16 * i;
                let (cell, label, word) = (s.rect(at), s.rect(at + 4), s.rect(at + 8));
                assert_eq!(middle(cell).0, s.candidate(i % 10).0, "column {i}");
                if i >= 10 {
                    assert!(cell.top >= s.rect(at - 16 * 10).bottom);
                }
                let first_word = s.rect(FIRST + 16 * (i / 10 * 10) + 8);
                assert_eq!(word.top, first_word.top, "word {i} out of line");
                assert!(word.top >= cell.top && word.bottom <= cell.bottom);
                if i / 10 == active / 10 {
                    assert!(label.top < label.bottom && label.bottom <= word.top, "label {i}");
                } else {
                    assert_eq!(label, RECT::default());
                    assert!(cell.bottom - cell.top < numbered.bottom - numbered.top);
                }
            }
        };
        check(&s, 0);
        assert_eq!(s.send(WM_MOUSEACTIVATE, 0, s.candidate(0)).0, MA_NOACTIVATE as isize);
        s.send(WM_MOUSEWHEEL, usize::from(-120i16 as u16) << 16, s.candidate(0));
        assert_eq!(s.take(), [wheel(true)]);

        let mut open = page(&PLAIN.repeat(6), 0);
        open.cinfo.grid = Some(CandidateGrid { expanded: true, token: 2, ..grid });
        open.cinfo.current_page = 1;
        numbered_row(&mut open, 0..10, 0);
        s.show(&open);
        check(&s, 0);

        // Pressing another row makes it taller. Release at the original
        // physical point even if the panel moved to stay above the caret.
        let pick = |s: &mut Stage, ctx: &mut Context, i: usize| {
            let (x, y) = s.candidate(i);
            let (left, top) = s.place();
            s.send(WM_LBUTTONDOWN, 1, (x, y));
            assert_eq!(s.take(), [hover(i)]);
            let start = i / 10 * 10;
            let end = (start + 10).min(ctx.cinfo.candies.len());
            numbered_row(ctx, start..end, i);
            s.show(ctx);
            check(s, i);
            let (new_left, new_top) = s.place();
            s.send(WM_LBUTTONUP, 0, (x + left - new_left, y + top - new_top));
            assert_eq!(s.take(), [UiEvent { select: Some(i), ..UiEvent::default() }]);
            assert_ne!(unsafe { GetFocus() }, s.ui.hwnd());
        };
        for i in [19, 20, 9, 29, 10] {
            pick(&mut s, &mut open, i);
        }
        s.send(WM_LBUTTONDOWN, 1, s.candidate(10));
        s.send(WM_MOUSEWHEEL, usize::from(-120i16 as u16) << 16, s.candidate(10));
        assert_eq!(s.take(), [wheel(true)]);
        open.cinfo.current_page = 2;
        open.cinfo.grid.as_mut().unwrap().token += 1;
        open.cinfo.candies.truncate(22);
        open.cinfo.comments.truncate(22);
        open.cinfo.is_last_page = true;
        numbered_row(&mut open, 10..20, 10);
        s.show(&open);
        s.send(WM_LBUTTONUP, 0, s.candidate(10));
        assert!(s.take().is_empty(), "scrolling invalidates the press");
        pick(&mut s, &mut open, 21);
        let blank = (s.candidate(9).0, s.candidate(20).1);
        s.send(WM_LBUTTONDOWN, 1, blank);
        s.send(WM_LBUTTONUP, 0, blank);
        assert!(s.take().is_empty(), "empty columns of the last row");
        s.send(WM_MOUSEWHEEL, 120 << 16, s.candidate(21));
        assert_eq!(s.take(), [wheel(false)]);
    }
}

#[test]
fn grid_can_switch_to_horizontal_text_until_folded() {
    let work = work_area();
    let mut s = vertical_grid_stage(true, work);
    let grid = CandidateGrid { first_row: 10, columns: 6, expanded: false, token: 1 };
    let mut folded = page(&PLAIN.repeat(2), 0);
    folded.cinfo.grid = Some(grid);
    s.show(&folded);
    let size = s.size();
    let word = s.rect(FIRST + 8);
    assert!(s.rect(FIRST + 4).bottom <= word.top);
    s.send(WM_LBUTTONDOWN, 1, middle(s.rect(NEXT)));
    assert_eq!(s.take(), [UiEvent { next_page: Some(true), ..UiEvent::default() }]);

    // The same HWND is reused. Updating the style must also change DirectWrite's
    // reading direction, including glyphs already measured for the first row.
    let mut open = folded.clone();
    open.cinfo.grid = Some(CandidateGrid { expanded: true, token: 2, ..grid });
    open.cinfo.current_page = 1;
    open.cinfo.candies.extend(vec![Text::new(w("你好")); 24]);
    numbered_row(&mut open, 0..10, 0);
    s.ui.style_mut().layout_type = LayoutType::Horizontal;
    s.show(&open);
    s.send(WM_LBUTTONUP, 0, s.candidate(0));
    assert!(s.take().is_empty());
    let horizontal = s.rect(FIRST + 8);
    assert!(s.rect(FIRST + 4).right <= horizontal.left);
    assert!(horizontal.right - horizontal.left > word.right - word.left);
    assert!(s.place().0 + s.size().0 <= work.right);
    choose_after_hover(&mut s, &mut open, 16..22, 20);
    s.send(WM_LBUTTONDOWN, 1, middle(s.rect(PREV)));
    assert_eq!(s.take(), [UiEvent { next_page: Some(false), ..UiEvent::default() }]);

    s.ui.style_mut().layout_type = LayoutType::VerticalText;
    folded.cinfo.grid.as_mut().unwrap().token = 3;
    s.show(&folded);
    assert_eq!(s.size(), size);
    assert_eq!(s.rect(FIRST + 8), word);
    s.send(WM_LBUTTONUP, 0, s.candidate(0));
    assert!(s.take().is_empty());
}

#[test]
fn hovering() {
    for (kind, events, frames) in [
        (HoverType::None, vec![], 0),
        (HoverType::SemiHilite, vec![], 2),
        (HoverType::Hilite, vec![hover(2)], 0),
    ] {
        let mut s = Stage::new(|style| style.hover_type = kind);
        s.show(&page(&PLAIN, 0));
        let before = s.frames();
        let third = s.candidate(2);
        s.send(WM_MOUSEMOVE, 0, third);
        // Windows repeats the message for a pointer that has not moved.
        s.send(WM_MOUSEMOVE, 0, third);
        s.send(WM_MOUSEMOVE, 0, (1, 1));
        assert_eq!(s.take(), events, "{kind:?}");
        assert_eq!(s.frames() - before, frames, "{kind:?}");
    }
}

#[test]
fn a_tip_goes_away_by_itself() {
    let mut s = Stage::new(|_| {});
    let tip = Context { aux: Text::new(w("tip")), ..Context::default() };
    s.ui.update(&tip, &Status::default());
    s.ui.show_with_timeout(50);
    assert!(s.ui.is_shown() && s.ui.is_counting_down());
    let start = Instant::now();
    while s.ui.is_shown() && start.elapsed() < Duration::from_secs(10) {
        pump();
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(start.elapsed() >= Duration::from_millis(40), "{:?}", start.elapsed());
    assert!(!s.ui.is_shown() && !s.ui.is_counting_down());
}

#[test]
fn it_never_takes_the_focus() {
    let mut s = Stage::new(|_| {});
    let foreground = unsafe { GetForegroundWindow() };
    for i in 0..3 {
        s.show(&page(&PLAIN, i));
        s.ui.hide();
        s.show(&page(&PLAIN, i));
        let hwnd = s.ui.hwnd();
        let third = s.candidate(2);
        assert_eq!(s.send(WM_MOUSEACTIVATE, 0, (0, 0)).0, MA_NOACTIVATE as isize);
        s.send(WM_LBUTTONDOWN, 1, third);
        s.send(WM_LBUTTONUP, 0, third);
        pump();
        unsafe {
            assert_ne!(GetForegroundWindow(), hwnd);
            assert_ne!(GetActiveWindow(), hwnd);
            assert_ne!(GetFocus(), hwnd);
        }
    }
    let style = WINDOW_EX_STYLE(unsafe { GetWindowLongW(s.ui.hwnd(), GWL_EXSTYLE) } as u32);
    for bit in [WS_EX_NOACTIVATE, WS_EX_TOPMOST, WS_EX_TOOLWINDOW, WS_EX_LAYERED] {
        assert!(style.contains(bit), "{bit:?} is missing from {style:?}");
    }
    println!("foreground window before {foreground:?}, after {:?}", unsafe {
        GetForegroundWindow()
    });
}

#[test]
fn placement_at_the_edges_of_the_screen() {
    let work = work_area();
    let mut s = Stage::new(|style| style.shadow_radius = 0);
    s.show(&page(&PLAIN, 0));
    // Below the caret, with its left edge in line.
    assert_eq!(s.place(), (work.left + 200, work.top + 100 + 20 + 6));

    // No room below: above, and there it stays while the page gets shorter.
    let low = caret(work.left + 200, work.bottom - 60);
    s.ui.update_input_position(low);
    assert_eq!(s.place(), (low.left, low.top - s.size().1 - 6));
    let long = s.size().1;
    s.show(&page(&PLAIN[..1], 0));
    assert!(s.size().1 < long);
    assert_eq!(s.place(), (low.left, low.top - s.size().1 - 6));
    assert!(!s.ui.is_reposition());

    // At the right edge it moves to the left.
    s.ui.update_input_position(caret(work.right - 5, work.top + 100));
    let (x, _) = s.place();
    assert_eq!(x + s.size().0, work.right);

    // A caret that only got a little taller does not make it jump.
    let place = s.place();
    let frames = s.frames();
    let mut taller = caret(work.right - 5, work.top + 100);
    taller.bottom += 3;
    s.ui.update_input_position(taller);
    assert_eq!((s.place(), s.frames()), (place, frames));
}

#[test]
fn lines_in_reverse_order_above_the_caret() {
    let work = work_area();
    let mut s = Stage::new(|style| {
        style.shadow_radius = 0;
        style.vertical_auto_reverse = true;
    });
    s.show(&page(&PLAIN, 0));
    assert!(!s.ui.is_reposition());
    let frames = s.frames();
    s.ui.update_input_position(caret(work.left + 200, work.bottom - 60));
    assert!(s.ui.is_reposition());
    assert_eq!(s.frames(), frames + 1, "the reversed picture has to be drawn");
    // The preedit has taken the place at the bottom, and the first candidate is the next line.
    let line = s.rect(FIRST).top - s.rect(7 + 4).top;
    let (x, y) = s.candidate(4);
    s.send(WM_LBUTTONDOWN, 1, (x, y - line));
    s.send(WM_LBUTTONUP, 0, (x, y - line));
    assert_eq!(s.take(), [UiEvent { select: Some(0), ..UiEvent::default() }]);
    s.send(WM_LBUTTONDOWN, 1, (x, y));
    s.send(WM_LBUTTONUP, 0, (x, y));
    assert_eq!(s.take(), []);
    s.ui.update_input_position(caret(work.left + 200, work.top + 100));
    assert!(!s.ui.is_reposition());
}

#[test]
fn nothing_is_drawn_twice() {
    let mut s = Stage::new(|_| {});
    let ctx = page(&PLAIN, 0);
    // A hidden window only takes notes.
    s.ui.update(&ctx, &composing());
    assert_eq!(s.frames(), 0);
    s.show(&ctx);
    assert_eq!(s.frames(), 1);
    for _ in 0..5 {
        s.show(&ctx);
        s.ui.refresh();
    }
    assert_eq!(s.frames(), 1);
    // Moving the window does not need a new picture either.
    let work = work_area();
    s.ui.update_input_position(caret(work.left + 300, work.top + 100));
    assert_eq!((s.frames(), s.place().0), (1, work.left + 300 - offset(&s)));
    s.show(&page(&PLAIN, 1));
    assert_eq!(s.frames(), 2);
    // Hidden and shown again without a change.
    s.ui.hide();
    s.ui.show();
    assert_eq!(s.frames(), 2);
}

/// How far the visible panel is inside of the picture, if a shadow needs room.
fn offset(s: &Stage) -> i32 {
    if s.ui.style().shadow_radius == 0 { 0 } else { s.ui.test_facts().1[2] }
}

#[test]
fn a_window_serves_again_for_the_same_owner() {
    unsafe {
        let mut s = Stage::new(|_| {});
        s.show(&page(&PLAIN, 0));
        let first = s.ui.hwnd();
        s.ui.destroy(false);
        assert!(s.ui.hwnd().is_invalid() && !s.ui.is_shown());
        assert!(!IsWindowVisible(first).as_bool());
        // Whatever is still on its way to the window has no effect.
        SendMessageW(first, WM_LBUTTONDOWN, Some(WPARAM(1)), Some(LPARAM(0x0030_0030)));
        s.ui.show();
        assert!(!IsWindowVisible(first).as_bool());

        assert!(s.ui.create(NOBODY, false));
        assert_eq!(s.ui.hwnd(), first);
        s.show(&page(&PLAIN, 1));

        // Another owner needs another window, and takes it along when it goes.
        let owner = owner();
        s.ui.destroy(false);
        assert!(s.ui.create(owner, false));
        let second = s.ui.hwnd();
        assert!(second != first && !IsWindow(Some(first)).as_bool());
        s.show(&page(&PLAIN, 2));
        DestroyWindow(owner).expect("destroy");
        assert!(!IsWindow(Some(second)).as_bool());
        assert!(!s.ui.is_shown() && s.ui.hwnd().is_invalid());
        s.ui.update(&page(&PLAIN, 3), &composing());
        s.ui.update_input_position(caret(1, 1));
        s.ui.show();
        s.ui.hide();
        assert!(s.ui.create(NOBODY, false));
        s.show(&page(&PLAIN, 4));

        let last = s.ui.hwnd();
        s.ui.destroy(true);
        assert!(!IsWindow(Some(last)).as_bool());
        // A retired window does not outlive its `Ui` either.
        assert!(s.ui.create(NOBODY, false));
        let last = s.ui.hwnd();
        s.ui.destroy(false);
        drop(s);
        assert!(!IsWindow(Some(last)).as_bool());
    }
}

fn owner() -> HWND {
    unsafe {
        let hwnd = CreateWindowExW(
            WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
            wide!("STATIC"),
            wide!("owner"),
            WS_POPUP,
            ASIDE,
            500,
            300,
            100,
            None,
            None,
            None,
            None,
        )
        .expect("owner");
        let _ = ShowWindow(hwnd, SW_SHOWNA);
        hwnd
    }
}

#[test]
fn the_callback_may_destroy_the_window() {
    let mut s = Stage::new(|_| {});
    s.show(&page(&PLAIN, 0));
    let hwnd = s.ui.hwnd();
    let gone = hwnd.0 as usize;
    s.ui.set_callback(Some(Box::new(move |_| {
        let _ = unsafe { DestroyWindow(HWND(gone as *mut _)) };
    })));
    let second = s.candidate(1);
    s.send(WM_LBUTTONDOWN, 1, second);
    assert!(s.ui.hwnd().is_invalid());
    assert!(s.ui.create(NOBODY, false));
    s.show(&page(&PLAIN, 0));
}

#[test]
fn the_preview_sits_above_its_dialog() {
    let mut s = Stage::new(|_| {});
    s.ui.destroy(true);
    let owner = owner();
    assert!(s.ui.create(owner, true));
    s.show(&page(&PLAIN, 0));
    let mut r = RECT::default();
    unsafe { GetWindowRect(s.ui.hwnd(), &mut r) }.expect("window");
    let (w, h) = s.size();
    assert_eq!((r.left, r.top), (ASIDE + (300 - w) / 2, 500 - h));
    // Clicks do not choose anything here.
    let second = s.candidate(1);
    s.send(WM_MOUSEWHEEL, 120 << 16, second);
    assert_eq!(s.take(), []);
    let style = WINDOW_EX_STYLE(unsafe { GetWindowLongW(s.ui.hwnd(), GWL_EXSTYLE) } as u32);
    assert!(!style.contains(WS_EX_TOPMOST));
    let _ = unsafe { DestroyWindow(owner) };
}

#[test]
fn every_layout_comes_to_the_screen() {
    for layout in 0..6 {
        let mut s = Stage::new(|style| {
            style.layout_type = LayoutType::from(layout);
            style.shadow_radius = 6;
            style.shadow_color = 0x8000_0000u32 as i32;
        });
        for words in [&PLAIN, &MIXED] {
            s.show(&page(words, 3));
        }
        assert_eq!(s.frames(), 2, "layout {layout}");
        let (w, h) = s.size();
        assert!(w > 20 && h > 20, "layout {layout}: {w}x{h}");
    }
}

#[test]
fn a_slip_in_the_configuration_does_no_harm() {
    let slips: [fn(&mut UIStyle); 8] = [
        |s| s.border = 100_000,
        |s| (s.border, s.border_color) = (900, -1),
        |s| (s.round_corner, s.round_corner_ex) = (1_000_000, 1_000_000),
        |s| (s.shadow_radius, s.shadow_color) = (100_000, -1),
        |s| (s.shadow_radius, s.shadow_color, s.round_corner_ex) = (300, -1, 100_000),
        |s| (s.margin_x, s.margin_y, s.spacing) = (i32::MAX, i32::MAX, i32::MAX),
        |s| (s.min_width, s.min_height) = (60_000, 60_000),
        |s| (s.font_point, s.label_font_point) = (2_000, i32::MIN),
    ];
    for (i, slip) in slips.into_iter().enumerate() {
        let mut s = Stage::new(slip);
        s.ui.update(&page(&PLAIN, 1), &composing());
        s.ui.show();
        s.ui.update(&page(&PLAIN, 2), &composing());
        pump();
        // Corrected, the window is back at once.
        *s.ui.style_mut() = plain_style();
        s.show(&page(&PLAIN, 3));
        let (w, h) = s.size();
        assert!((50..1000).contains(&w) && (50..1000).contains(&h), "slip {i}: {w}x{h}");
    }
}

#[test]
fn threads_do_not_take_the_window_class_from_each_other() {
    warm_up();
    std::thread::scope(|scope| {
        for thread in 0..8 {
            scope.spawn(move || {
                for round in 0..150 {
                    let mut ui = Ui::new(false);
                    assert!(ui.create(NOBODY, false), "thread {thread}, round {round}: no window");
                    ui.destroy(true);
                }
            });
        }
    });
}
