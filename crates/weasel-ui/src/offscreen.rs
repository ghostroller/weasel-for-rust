// SPDX-FileCopyrightText: RIME Developers
// SPDX-FileCopyrightText: 2026 jonathannzhao
// SPDX-License-Identifier: GPL-3.0-only
//! Renders a window into memory instead of onto the screen, with the same layout and drawing
//! code. Used by the examples and tests; nothing is shown and no window is created.

use crate::geom::Rect;

use crate::layout::{self, Layout, Screen};
use crate::paint::{self, Reversal, Scene};
use crate::raster::{self, Pixels, Shapes};
use crate::text::TextEngine;
use weasel_ipc::types::{Context, Status, UIStyle};

/// What the window would look like under these circumstances.
#[derive(Clone, Copy, Debug)]
pub struct View {
    pub dpi: u32,
    /// Work area of the monitor; only the full-screen layouts look at it.
    pub screen: (i32, i32),
    pub icon_size: i32,
    pub in_server: bool,
    /// Lines in reverse order, as above the caret with `vertical_auto_reverse`.
    pub reversed: bool,
    pub hover: Option<usize>,
}

impl Default for View {
    fn default() -> Self {
        View {
            dpi: 96,
            screen: (1920, 1040),
            icon_size: 32,
            in_server: false,
            reversed: false,
            hover: None,
        }
    }
}

/// Premultiplied 0xAARRGGBB, top row first.
pub struct Picture {
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<u32>,
}

pub struct Offscreen {
    shapes: Shapes,
    text: TextEngine,
    grid_width: i32,
}

impl Default for Offscreen {
    fn default() -> Self {
        Offscreen::new()
    }
}

impl Offscreen {
    pub fn new() -> Self {
        Offscreen { shapes: Shapes::default(), text: TextEngine::new(), grid_width: 0 }
    }

    /// Forgets the font sizes the last full-screen search ended with.
    pub fn forget_fonts(&mut self) {
        self.text.reset();
    }

    fn layout(&mut self, style: &UIStyle, ctx: &Context, status: &Status, view: &View) -> Layout {
        self.text.configure(style, view.dpi);
        let screen = Screen {
            scale: (f64::from(view.dpi) / 96.0) as f32,
            icon: view.icon_size,
            work_area: Rect::new(0, 0, view.screen.0, view.screen.1),
        };
        let layout = layout::compute_with_grid_width(style, ctx, status, &screen, &mut self.text, self.grid_width);
        self.grid_width = layout.grid.as_ref().map_or(0, |_| layout.size.cx);
        layout
    }

    /// The rectangles of the layout in a fixed order, for comparison with the original:
    /// window size, offsets, mark, content, preedit, auxiliary text, their parts, icon, page
    /// arrows, then line, label, text and comment of every candidate and the corner flags.
    pub fn numbers(
        &mut self,
        style: &UIStyle,
        ctx: &Context,
        status: &Status,
        view: &View,
    ) -> Vec<i32> {
        let l = self.layout(style, ctx, status, view);
        numbers(&l)
    }

    pub fn render(
        &mut self,
        style: &UIStyle,
        ctx: &Context,
        status: &Status,
        view: &View,
    ) -> Picture {
        let layout = self.layout(style, ctx, status, view);
        let scale = (f64::from(view.dpi) / 96.0) as f32;
        let reversal = Reversal::new(&layout, ctx);
        let scene = Scene {
            style,
            ctx,
            status,
            layout: &layout,
            scale,
            icon_size: view.icon_size,
            reversal: (view.reversed && paint::can_reverse(style)).then_some(&reversal),
            hover: view.hover,
            bar_scale: 1.0,
        };
        let (w, h) = (layout.size.cx.clamp(1, 8192), layout.size.cy.clamp(1, 8192));
        let blank = paint::is_blank(style, ctx, status, view.in_server, scale);
        let mut pixels = vec![0; (w * h) as usize];
        let px = Pixels { data: &mut pixels, stride: w as usize, width: w, height: h };
        raster::draw(px, &mut self.shapes, Some(&mut self.text), style, scale, |frame| {
            if !blank {
                scene.paint(frame);
            }
        });
        Picture { width: w as usize, height: h as usize, pixels }
    }
}

/// See `Offscreen::numbers`.
pub(crate) fn numbers(l: &Layout) -> Vec<i32> {
    let mut out = vec![
        l.size.cx, l.size.cy, l.offset_x, l.offset_y, l.mark_width, l.mark_height, l.mark_gap,
    ];
    let mut rect = |r: Rect| out.extend([r.left, r.top, r.right, r.bottom]);
    for r in [
        l.content,
        l.preedit,
        l.aux,
        l.preedit_parts.before,
        l.preedit_parts.hilite,
        l.preedit_parts.after,
        l.aux_parts.before,
        l.aux_parts.hilite,
        l.aux_parts.after,
        l.status_icon,
        l.prev_page,
        l.next_page,
    ] {
        rect(r);
    }
    for c in &l.candidates {
        rect(c.rect);
        rect(c.label);
        rect(c.text);
        rect(c.comment);
    }
    let flags = |r: &layout::RoundInfo| {
        i32::from(r.top_left)
            | i32::from(r.bottom_left) << 1
            | i32::from(r.top_right) << 2
            | i32::from(r.bottom_right) << 3
            | i32::from(r.hemispherical) << 4
    };
    out.push(flags(&l.text_round));
    out.extend(l.candidates.iter().map(|c| flags(&c.round)));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use weasel_ipc::{ALIGNED_GRID, ALIGNED_VERTICAL_GRID, CandidateGrid, INLINE_PREEDIT_CAPABLE, LayoutType, Text, w};

    #[test]
    fn numbered_band_follows_the_full_or_partial_row_or_column() {
        let _guard = crate::tests::alone();
        let mut renderer = Offscreen::new();
        let status = Status { composing: true, ..Status::default() };
        let mut style = UIStyle {
            inline_preedit: true,
            client_caps: INLINE_PREEDIT_CAPABLE | ALIGNED_GRID,
            font_face: w("Microsoft YaHei"),
            label_font_face: w("Consolas"),
            font_point: 12,
            label_font_point: 10,
            label_text_format: w("%s"),
            margin_x: 12,
            margin_y: 12,
            candidate_spacing: 12,
            hilite_padding_x: 6,
            hilite_padding_y: 6,
            back_color: -1,
            candidate_back_color: -1,
            hilited_candidate_back_color: 0xffaaaaaau32 as i32,
            hilited_mark_color: 0xffff0000u32 as i32,
            ..UIStyle::default()
        };
        let mut ctx = Context::default();
        let grid = CandidateGrid { first_row: 10, columns: 10, expanded: true, token: 1 };
        ctx.cinfo.grid = Some(grid);
        ctx.cinfo.current_page = 1;
        ctx.cinfo.candies = vec![Text::new(w("候选")); 24];
        for layout_type in [LayoutType::Vertical, LayoutType::Horizontal] {
            style.layout_type = layout_type;
            for dpi in [96, 120, 144, 168, 192] {
                let view = View { dpi, ..View::default() };
                for index in [0, 15, 23] {
                    let numbered = grid.row(index, 24);
                    ctx.cinfo.highlighted = index as i32;
                    ctx.cinfo.labels = vec![Text::default(); 24];
                    for (i, item) in ctx.cinfo.labels[numbered.clone()].iter_mut().enumerate() {
                        *item = Text::new(w(&((i + 1) % 10).to_string()));
                    }
                    let layout = renderer.layout(&style, &ctx, &status, &view);
                    let pic = renderer.render(&style, &ctx, &status, &view);
                    let pixel = |x: i32, y: i32| pic.pixels[y as usize * pic.width + x as usize];
                    for i in 0..24 {
                        let hit = paint::candidate_box(&layout, None, i);
                        let x = (hit.left + hit.right) / 2;
                        let y = (hit.top + hit.bottom) / 2;
                        // Transparent text leaves only the band, selection and marker.
                        let expected = if i == index { 0xffaaaaaa } else if numbered.contains(&i) { 0xfff3f3f3 } else { 0xffffffff };
                        assert_eq!(pixel(x, y), expected, "{layout_type:?} at {dpi} DPI, index={index}, cell={i}");
                        if i == index {
                            assert_eq!(pixel(hit.left - 1, y), 0xff0000ff);
                            assert_eq!(pixel(hit.left + 1, y), 0xff0000ff);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn biesu_keeps_words_aligned_and_the_comment_visible_as_numbers_move() {
        let _guard = crate::tests::alone();
        let mut renderer = Offscreen::new();
        let status = Status { composing: true, ..Status::default() };
        let mut style = UIStyle {
            layout_type: LayoutType::VerticalText,
            vertical_text_left_to_right: true,
            inline_preedit: true,
            client_caps: INLINE_PREEDIT_CAPABLE | ALIGNED_VERTICAL_GRID,
            font_face: w("Microsoft YaHei"),
            label_font_face: w("Consolas"),
            comment_font_face: w("Microsoft YaHei"),
            font_point: 12,
            label_font_point: 10,
            comment_font_point: 10,
            label_text_format: w("%s"),
            comment_text_color: -1,
            hilited_comment_text_color: -1,
            hilited_mark_color: -1,
            margin_x: 8,
            margin_y: 8,
            hilite_padding_x: 6,
            hilite_padding_y: 6,
            candidate_spacing: 12,
            ..UIStyle::default()
        };
        let mut ctx = Context { preedit: Text::new(w("biesu")), ..Context::default() };
        ctx.cinfo.grid = Some(CandidateGrid { first_row: 10, columns: 10, expanded: true, token: 1 });
        ctx.cinfo.current_page = 1;
        ctx.cinfo.candies = [
            "别墅", "别说", "别署", "别", "憋", "鳖", "瘪", "蹩", "郊", "蔽",
            "别处", "别", "别的", "别了", "别名", "别看", "别走", "别再", "别急", "别去",
            "别怕", "别让", "别忘", "别动", "别闹", "别想", "别问", "别扭", "别样", "憋",
        ]
        .map(|word| Text::new(w(word)))
        .into();
        ctx.cinfo.comments = vec![Text::default(); 30];
        ctx.cinfo.comments[1] = Text::new(w("bie suo"));
        for dpi in [96, 120, 144, 168, 192] {
            let view = View { dpi, ..View::default() };
            for gap in [6, 0] {
                style.hilite_spacing = gap;
                let mut size = None;
                for index in [1, 11, 21, 0] {
                    let active = index / 10;
                    ctx.cinfo.highlighted = index as i32;
                    ctx.cinfo.labels = vec![Text::default(); 30];
                    for (i, label) in ctx.cinfo.labels[10 * active..10 * active + 10].iter_mut().enumerate() {
                        *label = Text::new(w(&((i + 1) % 10).to_string()));
                    }
                    let l = renderer.layout(&style, &ctx, &status, &view);
                    assert_eq!(*size.get_or_insert(l.size), l.size, "index={index}, dpi={dpi}, gap={gap}");
                    for (i, row) in l.candidates.chunks(10).enumerate() {
                        for c in row {
                            assert!(c.text.height() > 0);
                            assert_eq!(c.text.top, row[0].text.top, "row={i}, index={index}, dpi={dpi}");
                            assert_eq!(c.label.height() > 0, i == active);
                        }
                    }
                    let word = l.candidates[1];
                    assert!(word.comment.width() > 0 && word.comment.height() > 0);
                    assert!(word.text.bottom <= word.comment.top && word.comment.bottom <= word.rect.bottom);
                }
            }
        }
    }

    #[test]
    fn aligned_highlight_is_inset_and_mark_straddles_its_top_edge() {
        let _guard = crate::tests::alone();
        let mut renderer = Offscreen::new();
        let status = Status { composing: true, ..Status::default() };
        let mut style = UIStyle {
            layout_type: LayoutType::VerticalText,
            vertical_text_left_to_right: true,
            inline_preedit: true,
            client_caps: INLINE_PREEDIT_CAPABLE | ALIGNED_VERTICAL_GRID,
            font_face: w("Microsoft YaHei"),
            label_font_face: w("Consolas"),
            font_point: 12,
            label_font_point: 10,
            margin_x: 8,
            margin_y: 12,
            candidate_spacing: 12,
            hilite_padding_y: 6,
            back_color: -1,
            hilited_candidate_back_color: 0xffaaaaaau32 as i32,
            hilited_mark_color: 0xffff0000u32 as i32, // ABGR, rendered as opaque blue
            ..UIStyle::default()
        };
        for dpi in [96, 120, 144, 168, 192] {
            let view = View { dpi, ..View::default() };
            for (n, index, ltr) in [
                (10, 4, true),
                (30, 10, true), (30, 17, true), (30, 19, true),
                (24, 20, false), (24, 22, false), (24, 23, false),
            ] {
                style.vertical_text_left_to_right = ltr;
                let expanded = n > 10;
                let mut ctx = Context::default();
                ctx.cinfo.is_last_page = n == 24;
                let grid = CandidateGrid { first_row: 10, columns: 10, expanded, token: 1 };
                ctx.cinfo.grid = Some(grid);
                ctx.cinfo.current_page = i32::from(expanded);
                ctx.cinfo.highlighted = index as i32;
                ctx.cinfo.candies = vec![Text::new(w("候选")); n];
                ctx.cinfo.labels = vec![Text::default(); n];
                for (i, item) in ctx.cinfo.labels[grid.row(index, n)].iter_mut().enumerate() {
                    *item = Text::new(w(&((i + 1) % 10).to_string()));
                }
                for padding in [1, 6] {
                    style.hilite_padding_x = padding;
                    let l = renderer.layout(&style, &ctx, &status, &view);
                    let hit = l.candidates[index].rect.inflated(l.px.hilite_padding_x, l.px.hilite_padding_y);
                    assert_eq!(paint::candidate_box(&l, None, index), hit);
                    let pic = renderer.render(&style, &ctx, &status, &view);
                    // Measure solid pixels, excluding the antialiased rounded ends.
                    let bounds = |color: u32| {
                        let mut rc = Rect::new(pic.width as i32, pic.height as i32, 0, 0);
                        for (i, &p) in pic.pixels.iter().enumerate() {
                            if p == color {
                                let (x, y) = ((i % pic.width) as i32, (i / pic.width) as i32);
                                rc.left = rc.left.min(x);
                                rc.right = rc.right.max(x + 1);
                                rc.top = rc.top.min(y);
                                rc.bottom = rc.bottom.max(y + 1);
                            }
                        }
                        assert!(rc.width() > 0 && rc.height() > 0, "missing {color:x} at {dpi} DPI");
                        rc
                    };
                    let gray = bounds(0xffaaaaaa);
                    let blue = bounds(0xff0000ff);
                    let inset = layout::scale_px(2, dpi as f32 / 96.0).min(l.px.hilite_padding_x);
                    assert_eq!((gray.left, gray.right), (hit.left + inset, hit.right - inset));
                    if expanded {
                        // Scan through the straight sides of the band. Its ends
                        // must match inset tiles, even on a short reversed row.
                        let row = grid.row(index, n);
                        let a = paint::candidate_box(&l, None, row.start);
                        let b = paint::candidate_box(&l, None, row.end - 1);
                        let band = a.left.min(b.left) + inset..a.right.max(b.right) - inset;
                        let y = ((hit.top + hit.bottom) / 2) as usize;
                        let line = &pic.pixels[y * pic.width..(y + 1) * pic.width];
                        for (x, &pixel) in line.iter().enumerate() {
                            let x = x as i32;
                            let expected = if (gray.left..gray.right).contains(&x) {
                                0xffaaaaaa
                            } else if band.contains(&x) {
                                0xfff3f3f3 // black at 12/255 opacity on white
                            } else {
                                0xffffffff
                            };
                            assert_eq!(pixel, expected, "band at x={x}, index={index}, dpi={dpi}");
                        }
                    }
                    assert!(blue.top < hit.top && hit.top < blue.bottom);
                    // Twice the centre coordinates preserve half-pixel differences.
                    assert!((blue.left + blue.right - hit.left - hit.right).abs() <= 1);
                    assert!((blue.top + blue.bottom - 2 * hit.top).abs() <= 1);
                }
            }
        }
    }

    #[test]
    fn upright_panel_has_one_pixel_edge_and_no_light_halo() {
        let _guard = crate::tests::alone();
        let mut renderer = Offscreen::new();
        let style = UIStyle {
            layout_type: LayoutType::VerticalText,
            inline_preedit: true,
            client_caps: INLINE_PREEDIT_CAPABLE | ALIGNED_VERTICAL_GRID,
            font_face: w("Microsoft YaHei"),
            font_point: 12,
            label_font_point: 10,
            margin_x: 8, margin_y: 8, candidate_spacing: 12, border: 4,
            shadow_radius: 8, shadow_offset_y: 3, round_corner_ex: 8,
            back_color: -1, border_color: -1, shadow_color: -1,
            label_text_color: 0xff444444u32 as i32,
            ..UIStyle::default()
        };
        let mut ctx = Context::default();
        let status = Status { composing: true, ..Status::default() };
        for dpi in [96, 120, 144, 192] {
            let view = View { dpi, ..View::default() };
            for expanded in [false, true] {
                let n = if expanded { 30 } else { 10 };
                ctx.cinfo.grid = Some(CandidateGrid { first_row: 10, columns: 10, expanded, token: 1 });
                ctx.cinfo.candies = vec![Text::new(w("候选")); n];
                ctx.cinfo.labels = vec![Text::default(); n];
                let pic = renderer.render(&style, &ctx, &status, &view);
                let center = pic.height / 2 * pic.width;
                let row = &pic.pixels[center..center + pic.width / 2];
                let rim = row.iter().position(|p| p >> 24 == 255).unwrap();
                assert!(row[..rim].iter().all(|p| p & 0xffffff == 0 && p >> 24 <= 29));
                assert_ne!(row[rim - 1], 0);
                assert_ne!(row[rim], 0xffffffff);
                assert_eq!(row[rim + 1], 0xffffffff);
            }
        }
    }
}
