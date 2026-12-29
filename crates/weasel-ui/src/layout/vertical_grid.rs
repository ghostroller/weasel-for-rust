// SPDX-License-Identifier: GPL-3.0-only
//! Upright text. A column contains one label, word and comment. Columns
//! in the aligned grid share their width across rows, including a short last row.
use super::grid::fit_widths;
use super::{Candidate, GridLayout, Job, MAX_CANDIDATES, Rect, Size, aligned_vertical, scale_px};
use weasel_ipc::types::CandidateGrid;

impl Job<'_> {
    pub(super) fn vertical_grid(&mut self, grid: CandidateGrid) {
        let first = (grid.first_row as usize).clamp(1, self.n);
        let cols = (grid.columns as usize).clamp(1, MAX_CANDIDATES);
        let aligned = aligned_vertical(self.style);
        let ltr = self.style.vertical_text_left_to_right;
        let (ox, oy) = (self.l.offset_x, self.l.offset_y);
        let (mx, my) = (self.l.margin_x, self.l.margin_y);
        let px = self.l.px;
        let mark = self.mark_metrics();
        let mut top = oy + my;
        let (mut width, mut height) = (ox + mx, oy);
        if self.has_preedit() {
            self.l.preedit = self.inline_rect(self.preedit_size, true, (0, 0), top, &mut width, &mut height);
        }
        if !self.ctx.aux.is_empty() {
            self.l.aux = self.inline_rect(self.aux_size, false, (0, 0), top, &mut width, &mut height);
        }

        // The aligned strip has no arrow or invisible button at its edge.
        let arrow = if aligned { 0 } else { scale_px(24, self.screen.scale).max(1) };
        let cell_width = |i: usize| {
            let comment = if self.grid_comment(i) { self.comment_sizes[i].cx } else { 0 };
            self.label_sizes[i].cx.max(self.text_sizes[i].cx).max(comment)
        };
        let mut widths: Vec<_> = (0..first).map(cell_width).collect();
        if aligned {
            // Only the original strip sets the width. A rare wider glyph on
            // a later row should not resize the panel when it opens.
            let widest = widths.iter().copied().max().unwrap_or(0);
            widths.fill(widest);
        }
        let screen = self.screen.work_area.width() - 2 * ox;
        let limit = if px.max_width > 0 { screen.min(px.max_width) } else { screen };
        let fixed = width - ox + mx + arrow;
        let available = (limit - fixed).max(0);
        let mut gap = px.candidate_spacing.max(2 * px.hilite_padding_x);
        let words = widths.iter().sum::<i32>();
        if first > 1 {
            gap = gap.min((available - words).max(0) / (first as i32 - 1));
        }
        self.l.px.hilite_padding_x = px.hilite_padding_x.min(gap / 2);
        let pad = self.l.px.hilite_padding_x;
        let gaps = gap * (first as i32 - 1);
        let span = (words + gaps).max(px.min_width - fixed).min(available);
        if !aligned && words + gaps != span {
            fit_widths(&mut widths, span - gaps);
        }
        let left = if ltr { width } else { ox + mx + arrow };
        let button_x = if ltr { left + span + pad } else { left - pad - arrow };
        width += span + arrow + mx;

        // The native strip reserves a trailing comment gap even when no
        // comments are visible. Keep that gap when expanding in place.
        let n = self.n;
        let rows = std::iter::once(0..first).chain((first..n).step_by(cols).map(|i| i..(i + cols).min(n)));
        let spacing = if aligned {
            2 * px.hilite_padding_y + scale_px(2, self.screen.scale).max(1)
        } else {
            px.spacing.max(2 * px.hilite_padding_y + 1)
        };
        // The space for labels travels with the selected row. Its old row
        // shrinks by the same amount, so changing rows keeps the window still.
        let label_height = self.label_sizes.iter().map(|s| s.cy).max().unwrap_or(0);
        let label_space = mark + label_height + px.hilite_spacing * self.label_on;
        let (mut heights, bodies): (Vec<_>, Vec<_>) = rows
            .clone()
            .map(|row| {
                let mut word = 0;
                let mut comment = 0;
                for i in row.clone() {
                    let label = if aligned { 0 } else { self.label_sizes[i].cy };
                    word = word.max(label + self.text_sizes[i].cy);
                    if self.grid_comment(i) {
                        comment = comment.max(self.comment_sizes[i].cy);
                    }
                }
                if aligned {
                    let label = if row.contains(&self.id) { label_space } else { 0 };
                    let body = word + comment + if comment > 0 { px.hilite_spacing } else { 0 };
                    return (word + comment + px.hilite_spacing + label, body);
                }
                let extra = if row.start == 0 || comment > 0 { px.hilite_spacing } else { 0 };
                (mark + word + px.hilite_spacing * self.label_on + extra + comment, 0)
            })
            .unzip();
        let gaps = spacing * (heights.len() as i32 - 1);
        let minimum = (height - top).max(px.min_height - oy - my * 2);
        if aligned {
            let extra = (minimum - heights.iter().sum::<i32>() - gaps).max(0);
            heights[0] += extra;
        } else {
            heights[0] = heights[0].max(minimum);
        }
        let mut limit = self.screen.work_area.height() - 2 * oy;
        if aligned && px.max_height > 0 {
            limit = limit.min(px.max_height);
        }
        let room = (limit - 2 * my - gaps).max(0);
        if heights.iter().sum::<i32>() > room {
            fit_widths(&mut heights, room);
        }

        let mut details = GridLayout { shortened: vec![None; self.n], ..GridLayout::default() };
        for ((row, h), body) in rows.zip(heights).zip(bodies) {
            let header = row.start == 0;
            let numbered = !aligned || row.contains(&self.id);
            let count = if header { first } else { cols };
            if !header {
                if !aligned || (!numbered && !grid.row(row.start - 1, n).contains(&self.id)) {
                    details.separators.push(top + spacing / 2);
                }
                top += spacing;
            }
            let button = Rect::new(
                button_x,
                top - px.hilite_padding_y,
                button_x + arrow,
                top + h + px.hilite_padding_y,
            );
            if arrow > 0 && header && grid.expanded {
                self.l.prev_page = button;
            } else if arrow > 0 && row.end == self.n && !self.ctx.cinfo.is_last_page {
                self.l.next_page = button;
            }
            // Centre the whole unnumbered row, never individual words. A
            // comment can occupy the entire trailing gap, leaving no inset.
            let slack = if numbered { 0 } else { (h - body).max(0) / 2 };
            let inset = scale_px(1, self.screen.scale).min(slack);
            let word_top = if numbered { top + label_space } else { top + slack };
            let mut start = 0;
            for (col, i) in row.enumerate() {
                let end = if !aligned && header && self.ctx.cinfo.current_page <= 1 {
                    start + widths[i]
                } else {
                    (span + gap) * (col as i32 + 1) / count as i32 - gap
                };
                let x = left + if ltr { start } else { span - end };
                let rect = Rect::new(x, top + inset, x + end - start, top + h - inset);
                let y = if !aligned {
                    top + mark + self.label_sizes[i].cy + px.hilite_spacing * self.label_on
                } else if numbered && word_top + self.l.mark_height > rect.bottom {
                    rect.top
                } else {
                    word_top
                };
                self.vertical_grid_cell(i, rect, numbered, y, &mut details);
                start = end + gap;
            }
            top += h;
        }
        self.l.grid = Some(details);
        if !ltr {
            self.texts_to_the_right();
        }
        height = top + my;
        self.place_status_icon(&mut width, &mut height);
        self.l.size = Size { cx: width + ox, cy: height + oy };
        self.finish_background();
        self.split_texts();
        self.round_corners();
    }

    fn vertical_grid_cell(&mut self, i: usize, rect: Rect, numbered: bool, word_top: i32, details: &mut GridLayout) {
        let mut c = Candidate { rect, ..Candidate::default() };
        let gap = self.l.px.hilite_spacing;
        let label = self.label_sizes[i];
        let top = rect.top + self.l.mark_gap;
        let text = self.fit_grid_text(i, rect.bottom - word_top, details);
        let at = |y: i32, size: Size| Rect::at(rect.left + self.column_shift(rect.width(), size.cx), y, size);
        if numbered && word_top > top && self.ctx.cinfo.labels.get(i).is_some_and(|l| !l.is_empty()) && label.cy > 0 {
            c.label = at(top, label);
        }
        if text.cy > 0 {
            c.text = at(word_top, text);
            let comment = self.comment_sizes[i];
            if self.grid_comment(i) && c.text.bottom + gap + comment.cy <= rect.bottom {
                c.comment = at(rect.bottom - comment.cy, comment);
            }
        }
        self.l.candidates[i] = c;
    }
}
