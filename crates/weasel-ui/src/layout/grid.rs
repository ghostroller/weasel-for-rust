// SPDX-License-Identifier: GPL-3.0-only
//! Left-to-right text, with candidates arranged by row or by column.
//! Moving the numbers must not move click targets or resize the panel.
use super::{Candidate, Font, Job, LayoutType, Rect, Size, align, is_transparent, scale_px};
use weasel_ipc::types::CandidateGrid;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct GridLayout {
    /// X coordinates for a vertical list growing sideways, Y otherwise.
    pub separators: Vec<i32>,
    /// Display only. The full words stay available to TSF and to the engine.
    pub shortened: Vec<Option<Vec<u16>>>,
}

/// Give short words their measured width, then share the remainder between long
/// ones. Spare room (for a wide preedit or a minimum width) is shared equally.
pub(super) fn fit_widths(widths: &mut [i32], mut room: i32) {
    let mut order: Vec<_> = (0..widths.len()).collect();
    order.sort_unstable_by_key(|&i| widths[i]);
    let extra = (room - widths.iter().sum::<i32>()).max(0);
    let mut left = widths.len() as i32;
    for i in order {
        let bonus = (extra + left - 1) / widths.len() as i32;
        widths[i] = (widths[i] + bonus).min(room / left);
        room -= widths[i];
        left -= 1;
    }
}

impl Job<'_> {
    /// Comments visible only on the selected word also need space before it
    /// becomes selected. Otherwise hovering would move the next click target.
    pub(super) fn grid_comment(&self, i: usize) -> bool {
        self.comment_on != 0
            && !is_transparent(self.style.comment_text_color | self.style.hilited_comment_text_color)
            && self.ctx.cinfo.comments.get(i).is_some_and(|c| !c.is_empty())
    }

    fn grid_header(&mut self) -> (i32, i32) {
        let left = self.l.offset_x + self.l.margin_x;
        let (mut width, mut top) = (self.l.px.min_width, self.l.offset_y + self.l.margin_y);
        if self.has_preedit() {
            self.l.preedit = self.inline_rect(self.preedit_size, true, (0, 0), left, &mut width, &mut top);
        }
        if !self.ctx.aux.is_empty() {
            self.l.aux = self.inline_rect(self.aux_size, false, (0, 0), left, &mut width, &mut top);
        }
        (width, top)
    }

    fn finish_grid(&mut self, details: GridLayout, mut width: i32, bottom: i32) {
        let (ox, oy) = (self.l.offset_x, self.l.offset_y);
        self.l.grid = Some(details);
        let mut height = (bottom + self.l.margin_y - oy).max(self.l.px.min_height);
        self.place_status_icon(&mut width, &mut height);
        self.l.size = Size { cx: width + 2 * ox, cy: height + 2 * oy };
        self.finish_background();
        self.round_corners();
        self.split_texts();
    }

    /// Each schema page is one strip. The engine and the numbered shortcuts
    /// stay in page order even when the strips are columns instead of rows.
    pub(super) fn aligned_grid(&mut self, grid: CandidateGrid) {
        let vertical = self.style.layout_type == LayoutType::Vertical;
        let page = (grid.columns as usize).clamp(1, self.n);
        let pages = self.n.div_ceil(page);
        let axes = |within, group| if vertical { (group, within) } else { (within, group) };
        let (cols, rows) = axes(page, pages);
        let cell = |i| axes(i % page, i / page);
        let (ox, oy) = (self.l.offset_x, self.l.offset_y);
        let (mx, my) = (self.l.margin_x, self.l.margin_y);
        let px = self.l.px;
        let (minimum, top) = self.grid_header();
        let available = |extent: i32, limit: i32| if limit > 0 { extent.min(limit) } else { extent };
        let room_x = (available(self.screen.work_area.width() - 2 * ox, px.max_width) - 2 * mx).max(0);
        let limit_y = available(self.screen.work_area.height() - 2 * oy, px.max_height);
        let room_y = (limit_y - (top - oy) - my).max(0);
        self.l.px.min_height = px.min_height.min(limit_y);

        // Make room for a whole ideograph and a shortcut before spending the
        // remaining space on gaps. A bar straddles the padded edge.
        let em = self.m.measure(&['字' as u16], Font::Text).cx;
        let label = self.label_sizes.iter().map(|s| s.cx).max().unwrap_or(0);
        let rule = scale_px(2, self.screen.scale).max(1);
        let mut gap_x = if vertical {
            px.spacing.max(2 * px.hilite_padding_x + rule)
        } else {
            px.candidate_spacing.max(2 * px.hilite_padding_x)
        };
        let mut gap_y = if vertical {
            px.candidate_spacing.max(2 * px.hilite_padding_y)
        } else {
            px.spacing.max(2 * px.hilite_padding_y + rule)
        };
        if cols > 1 {
            gap_x = gap_x.min((room_x / cols as i32 - em - label).max(0));
            self.l.px.hilite_padding_x = px.hilite_padding_x.min(gap_x / 2);
        }
        let mut mark = self.mark_metrics();
        if self.style.mark_text.is_empty() {
            mark = (mark - self.l.px.hilite_padding_x).max(0);
        }
        let prefix = mark + label + px.hilite_spacing * self.label_on;
        let mut widths = vec![0; cols];
        let mut heights = vec![0; rows];
        for i in 0..self.n {
            let (col, row) = cell(i);
            let mut w = prefix + self.text_sizes[i].cx;
            let mut h = self.text_sizes[i].cy.max(self.label_sizes[i].cy);
            if self.grid_comment(i) {
                w += px.hilite_spacing + self.comment_sizes[i].cx;
                h = h.max(self.comment_sizes[i].cy);
            }
            widths[col] = widths[col].max(w);
            heights[row] = heights[row].max(h);
        }
        // In a vertical list a wide preedit sets the original column's width.
        // After scrolling, the minimum refers to the entire previous panel.
        if vertical && self.ctx.cinfo.current_page <= 1 {
            widths[0] = widths[0].max(minimum - 2 * mx);
        }
        let gaps = gap_x * (cols as i32 - 1);
        let span = (widths.iter().sum::<i32>() + gaps).max(minimum - 2 * mx).min(room_x);
        fit_widths(&mut widths, span - gaps);
        let total = heights.iter().sum::<i32>();
        if rows > 1 {
            gap_y = gap_y.min((room_y - total).max(0) / (rows as i32 - 1));
            self.l.px.hilite_padding_y = px.hilite_padding_y.min(gap_y / 2);
        }
        if total > room_y {
            fit_widths(&mut heights, room_y);
        }

        let positions = |sizes: &[i32], start: i32, gap: i32| {
            let mut p = start;
            sizes.iter().map(|&size| {
                let at = p;
                p += size + gap;
                at
            }).collect::<Vec<_>>()
        };
        let lefts = positions(&widths, ox + mx, gap_x);
        let tops = positions(&heights, top, gap_y);
        let mut details = GridLayout { shortened: vec![None; self.n], ..GridLayout::default() };
        // The highlight band already separates the numbered strip from its neighbours.
        let active = self.id / page;
        for p in 1..pages {
            if p != active && p - 1 != active {
                details.separators.push(if vertical { lefts[p] - gap_x / 2 } else { tops[p] - gap_y / 2 });
            }
        }
        for i in 0..self.n {
            let (col, row) = cell(i);
            let rect = Rect::at(lefts[col], tops[row], Size { cx: widths[col], cy: heights[row] });
            self.grid_cell(i, rect, mark, label, &mut details);
            // This setting reverses the parts within each list item, not the page order.
            if vertical && self.style.vertical_right_to_left {
                let c = &mut self.l.candidates[i];
                for part in [&mut c.label, &mut c.text, &mut c.comment] {
                    if !part.is_null() {
                        part.offset(rect.left + mark + rect.right - part.left - part.right, 0);
                    }
                }
            }
        }
        self.finish_grid(details, span + 2 * mx, top + total.min(room_y) + gap_y * (rows as i32 - 1));
    }

    /// The original strip above a grid with shorter rows and a paging button.
    pub(super) fn grid(&mut self, grid: CandidateGrid) {
        let first = (grid.first_row as usize).clamp(1, self.n);
        let cols = (grid.columns as usize).clamp(1, super::MAX_CANDIDATES);
        let ox = self.l.offset_x;
        let mx = self.l.margin_x;
        let px = self.l.px;
        let left = ox + mx;
        let (mut width, mut top) = self.grid_header();

        let em = self.m.measure(&['字' as u16], Font::Text).cx;
        let arrow = scale_px(24, self.screen.scale).max(em);
        let screen = self.screen.work_area.width() - ox * 2;
        let limit = if px.max_width > 0 { screen.min(px.max_width) } else { screen };
        let available = (limit - mx * 2 - arrow).max(0);
        let count = first.max(cols) as i32;
        let gap = px.candidate_spacing.max(2 * px.hilite_padding_x).min(available / count / 3);
        self.l.px.hilite_padding_x = px.hilite_padding_x.min(gap / 2);
        let pad = self.l.px.hilite_padding_x;
        let mut mark = self.mark_metrics();
        if self.style.mark_text.is_empty() {
            // A bar, unlike a glyph, starts at the padded edge.
            mark = (mark - pad).max(0);
        }
        let mut widths: Vec<_> = (0..first)
            .map(|i| {
                let mut w = mark + self.text_sizes[i].cx;
                if self.label_sizes[i].cx > 0 {
                    w += self.label_sizes[i].cx + px.hilite_spacing;
                }
                if self.grid_comment(i) {
                    w += self.comment_sizes[i].cx + px.hilite_spacing;
                }
                w
            })
            .collect();
        let gaps = gap * (first as i32 - 1);
        let strip = widths.iter().sum::<i32>() + gaps;
        // Leave room for two ideographs even when all the numbered words are short.
        let label = self.label_sizes.iter().map(|s| s.cx).max().unwrap_or(0);
        let body = (2 * em + label + px.hilite_spacing * self.label_on + mark + gap) * cols as i32 - gap;
        let span = strip.max(body).max(width - mx * 2 - arrow).min(available);
        fit_widths(&mut widths, span - gaps);
        width = span + mx * 2 + arrow;
        let right = left + span + pad;
        let mut details = GridLayout { shortened: vec![None; self.n], ..GridLayout::default() };
        let mut start = 0;
        while start < self.n {
            let header = start == 0;
            let end = if header { first } else { (start + cols).min(self.n) };
            if !header {
                let spacing = px.spacing.max(2 * px.hilite_padding_y + 1);
                details.separators.push(top + spacing / 2);
                top += spacing;
            }
            let height = (start..end)
                .map(|i| {
                    let comment = if self.grid_comment(i) { self.comment_sizes[i].cy } else { 0 };
                    self.text_sizes[i].cy.max(self.label_sizes[i].cy).max(comment)
                })
                .max()
                .unwrap_or(0);
            let mut x = left;
            for i in start..end {
                let edge = if header && self.ctx.cinfo.current_page <= 1 {
                    x + widths[i]
                } else {
                    left + (span + gap) * (i + 1 - start) as i32 / cols as i32 - gap
                };
                let rect = Rect::new(x, top, edge, top + height);
                self.grid_cell(i, rect, mark, self.label_sizes[i].cx, &mut details);
                x = edge + gap;
            }
            let button = Rect::new(
                right,
                top - px.hilite_padding_y,
                right + arrow,
                top + height + px.hilite_padding_y,
            );
            if header && grid.expanded {
                self.l.prev_page = button;
            } else if end == self.n && !self.ctx.cinfo.is_last_page {
                self.l.next_page = button;
            }
            top += height;
            start = end;
        }
        self.finish_grid(details, width, top);
    }

    fn grid_cell(&mut self, i: usize, rect: Rect, mark: i32, slot: i32, grid: &mut GridLayout) {
        let align_type = self.style.align_type;
        let at = |x: i32, size: Size| Rect::at(x, rect.top + align(align_type, rect.height(), size.cy), size);
        let mut c = Candidate { rect, ..Candidate::default() };
        let mut x = rect.left + mark;
        let gap = self.l.px.hilite_spacing;
        let label = self.label_sizes[i];
        if slot > 0 && slot < rect.right - x {
            if self.ctx.cinfo.labels.get(i).is_some_and(|t| !t.is_empty()) {
                c.label = at(x, label);
            }
            x += slot;
            x += gap.min((rect.right - x - self.text_sizes[i].cx).max(0));
        }
        let text = self.fit_grid_text(i, rect.right - x, grid);
        if text.cx > 0 {
            c.text = at(x, text);
            if self.grid_comment(i) && c.text.right + gap + self.comment_sizes[i].cx <= rect.right {
                c.comment = at(c.text.right + gap, self.comment_sizes[i]);
            }
        }
        self.l.candidates[i] = c;
    }

    pub(super) fn fit_grid_text(&mut self, i: usize, room: i32, grid: &mut GridLayout) -> Size {
        let extent = |size: Size| if self.vertical_text { size.cy } else { size.cx };
        let mut text = self.text_sizes[i];
        if extent(text) > room {
            // Measure whole prefixes, including the ellipsis. Never split a UTF-16 pair.
            let word = &self.ctx.cinfo.candies[i].str;
            let (mut lo, mut hi) = (0, word.len());
            let mut short = Vec::new();
            text = Size::default();
            while lo < hi {
                let mid = (lo + hi) / 2;
                let split = if (0xdc00..=0xdfff).contains(&word[mid]) { mid.saturating_sub(1) } else { mid };
                short.clear();
                short.extend_from_slice(&word[..split]);
                short.push('…' as u16);
                let size = self.m.measure(&short, Font::Text);
                if extent(size) <= room {
                    text = size;
                    grid.shortened[i] = Some(short.clone());
                    lo = mid + 1;
                } else {
                    hi = mid;
                }
            }
        }
        text
    }
}
