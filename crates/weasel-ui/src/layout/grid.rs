// SPDX-License-Identifier: GPL-3.0-only
//! A strip of variable-width words over a page of equal-width cells.
//! Moving the numbered row must not move click targets or resize the panel.
use super::{Candidate, Font, Job, Rect, Size, align, is_transparent, scale_px};
use weasel_ipc::types::CandidateGrid;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct GridLayout {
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

    pub(super) fn grid(&mut self, grid: CandidateGrid) {
        let first = (grid.first_row as usize).clamp(1, self.n);
        let cols = (grid.columns as usize).clamp(1, super::MAX_CANDIDATES);
        let (ox, oy) = (self.l.offset_x, self.l.offset_y);
        let (mx, my) = (self.l.margin_x, self.l.margin_y);
        let px = self.l.px;
        let left = ox + mx;
        let (mut width, mut top) = (px.min_width, oy + my);
        if self.has_preedit() {
            self.l.preedit = self.inline_rect(self.preedit_size, true, (0, 0), left, &mut width, &mut top);
        }
        if !self.ctx.aux.is_empty() {
            self.l.aux = self.inline_rect(self.aux_size, false, (0, 0), left, &mut width, &mut top);
        }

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
                self.grid_cell(i, rect, mark, &mut details);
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
        self.l.grid = Some(details);
        let mut height = (top + my - oy).max(px.min_height);
        self.place_status_icon(&mut width, &mut height);
        self.l.size = Size { cx: width + 2 * ox, cy: height + 2 * oy };
        self.finish_background();
        self.round_corners();
        self.split_texts();
    }

    fn grid_cell(&mut self, i: usize, rect: Rect, mark: i32, grid: &mut GridLayout) {
        let align_type = self.style.align_type;
        let at = |x: i32, size: Size| Rect::at(x, rect.top + align(align_type, rect.height(), size.cy), size);
        let mut c = Candidate { rect, ..Candidate::default() };
        let mut x = rect.left + mark;
        let gap = self.l.px.hilite_spacing;
        let label = self.label_sizes[i];
        if label.cx > 0 && label.cx < rect.right - x {
            if self.ctx.cinfo.labels.get(i).is_some_and(|t| !t.is_empty()) {
                c.label = at(x, label);
            }
            x += label.cx;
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
