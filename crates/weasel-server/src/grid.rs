// SPDX-License-Identifier: GPL-3.0-only
//! A panel belongs to one session and one segment. The engine uses absolute
//! indices, the panel uses visible indices, and selection keys address one row.
//! In ordinary vertical lists a logical row is displayed as a column.
use rime_core::composition::Menu;
use rime_core::key::*;
use rime_core::session::{ContextView, Session};
use std::rc::Weak;
use weasel_ipc::{
    ALIGNED_GRID_CAPABLE, CandidateGrid, GRID_CAPABLE, GridAction, LayoutType, ROW_PAGING_CAPABLE, UIStyle,
};

const ALIGNED_ROWS: usize = 3;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Layout {
    #[default]
    Disabled,
    Upright { rtl: bool },
    SwitchToHorizontal,
    Horizontal { fits: bool },
    Vertical,
}

/// Resolved for the DLL that actually owns the candidate window.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Mode {
    #[default]
    Disabled,
    Standard,
    Aligned,
}

#[derive(Default)]
pub(crate) struct Grid {
    layout: Layout,
    mode: Mode,
    menu: Option<Weak<Menu>>,
    token: u32,
    first: usize,
    /// First visible row, or None while folded.
    top: Option<usize>,
    visible: usize,
    /// Absolute index in the segment.
    highlight: usize,
    last: bool,
}

impl Grid {
    /// The schema and the configured presentation determine the geometry.
    /// The host still has to opt in separately on each key.
    pub fn configure(&mut self, s: &Session, style: &UIStyle, expand_on_page: bool, expanded_horizontal: bool) {
        // Respect the panel's 100-item limit without truncating a schema row.
        let fits = s.schema().page_size <= 100 / ALIGNED_ROWS;
        let layout = match style.layout_type {
            _ if !expand_on_page => Layout::Disabled,
            LayoutType::VerticalText if expanded_horizontal => Layout::SwitchToHorizontal,
            LayoutType::VerticalText if fits => Layout::Upright { rtl: !style.vertical_text_left_to_right },
            LayoutType::Horizontal => Layout::Horizontal { fits },
            LayoutType::Vertical if fits => Layout::Vertical,
            _ => Layout::Disabled,
        };
        if self.layout != layout {
            self.reset(s);
            self.layout = layout;
        }
    }

    // Old row-paging DLLs draw at most six items in each extra horizontal
    // row and have no grid at all for a vertical list.
    fn negotiate(&self, capabilities: u32) -> Mode {
        let required = GRID_CAPABLE | ROW_PAGING_CAPABLE;
        let aligned = capabilities & ALIGNED_GRID_CAPABLE != 0;
        match self.layout {
            _ if capabilities & required != required => Mode::Disabled,
            Layout::SwitchToHorizontal => Mode::Standard,
            Layout::Upright { .. } => Mode::Aligned,
            Layout::Horizontal { .. } if !aligned => Mode::Standard,
            Layout::Horizontal { fits: true } | Layout::Vertical if aligned => Mode::Aligned,
            _ => Mode::Disabled,
        }
    }

    pub fn aligned_style(&self, has_grid: bool) -> bool {
        // Keep native single-page lists (including auto-reversal) unchanged.
        matches!(self.layout, Layout::Upright { .. }) || has_grid && self.mode == Mode::Aligned
    }

    fn rows(&self) -> usize {
        if self.mode == Mode::Aligned { ALIGNED_ROWS } else { 5 }
    }

    fn columns(&self) -> usize {
        if self.mode == Mode::Aligned { self.first } else { self.first.min(6) }
    }

    fn row(&self, index: usize) -> usize {
        if index < self.first { 0 } else { 1 + (index - self.first) / self.columns() }
    }

    fn start(&self, row: usize) -> usize {
        if row == 0 { 0 } else { self.first + (row - 1) * self.columns() }
    }

    fn offset(&self) -> usize {
        self.start(self.top.unwrap_or(0))
    }

    fn selection_row(&self) -> (usize, usize) {
        let row = self.row(self.highlight);
        let start = self.start(row);
        (start, self.start(row + 1).min(self.offset() + self.visible) - start)
    }

    /// Keep queued clicks valid when only the numbered row changes.
    fn show(&mut self, top: Option<usize>) {
        if self.top != top {
            self.top = top;
            self.token = self.token.wrapping_add(1);
        }
    }

    fn current(&self, s: &Session) -> bool {
        self.menu.as_ref().is_some_and(|m| s.menu_id().is_some_and(|id| id.ptr_eq(m)))
    }

    fn invalidate(&mut self) {
        self.menu = None;
        self.top = None;
        self.token = self.token.wrapping_add(1);
    }

    pub fn reset(&mut self, s: &Session) {
        if self.top.is_some() && self.current(s) {
            self.fold(s);
        }
        self.invalidate();
        self.mode = Mode::Disabled;
    }

    fn fold(&mut self, s: &Session) {
        if self.highlight >= self.first {
            s.highlight_candidate(0);
        }
        s.set_paging(false);
        self.show(None);
    }

    /// Scroll only when the new highlight would leave the visible rows.
    fn move_to(&mut self, s: &Session, index: usize) -> bool {
        if !s.highlight_candidate(index) {
            return false;
        }
        if let Some(top) = self.top {
            let row = self.row(index);
            self.show(Some(top.clamp(row.saturating_sub(self.rows() - 1), row)));
        }
        true
    }

    fn page(&mut self, s: &Session, backward: bool) -> bool {
        if self.top.is_none() {
            if backward || self.last {
                return false;
            }
            // Opening the panel leaves the original highlight alone.
            self.show(Some(0));
            s.set_paging(true);
            return true;
        }
        let row = self.row(self.highlight);
        if backward && row == 0 {
            self.fold(s);
            return true;
        }
        if !backward && self.last {
            return false;
        }
        self.move_to(s, self.start(if backward { row - 1 } else { row + 1 }))
    }

    fn absolute(&self, i: usize) -> Option<usize> {
        (i < self.visible).then(|| self.offset() + i)
    }

    pub fn action(&mut self, s: &Session, token: u32, action: GridAction) -> bool {
        if token != self.token || !self.current(s) {
            return false;
        }
        match action {
            GridAction::Select(i) => {
                let Some(index) = self.absolute(i as usize) else { return false };
                self.invalidate();
                s.select_candidate(index)
            }
            GridAction::Highlight(i) => self.absolute(i as usize).is_some_and(|index| s.highlight_candidate(index)),
            GridAction::Page { backward } => self.page(s, backward),
            GridAction::Collapse => {
                self.fold(s);
                true
            }
        }
    }

    #[allow(non_upper_case_globals)] // X11 key names
    fn navigate(&mut self, s: &Session, code: u32) -> bool {
        // Map physical directions to the logical row used for paging.
        let code = match (self.layout, code) {
            (Layout::Vertical, XK_Up | XK_KP_Up) => XK_Left,
            (Layout::Vertical, XK_Down | XK_KP_Down) => XK_Right,
            (Layout::Vertical, XK_Left | XK_KP_Left) => XK_Up,
            (Layout::Vertical, XK_Right | XK_KP_Right) => XK_Down,
            (Layout::Upright { rtl: true }, XK_Left | XK_KP_Left) => XK_Right,
            (Layout::Upright { rtl: true }, XK_Right | XK_KP_Right) => XK_Left,
            _ => code,
        };
        let i = self.highlight;
        let row = self.row(i);
        let col = i - self.start(row);
        let to = match code {
            XK_Escape => {
                self.fold(s);
                return true;
            }
            XK_Home | XK_KP_Home => {
                s.highlight_candidate(0);
                self.fold(s);
                return true;
            }
            // End never walks an unbounded lazy translation.
            XK_End | XK_KP_End => self.offset() + self.visible - 1,
            XK_Left | XK_KP_Left => i.saturating_sub(1),
            XK_Right | XK_KP_Right => i + 1,
            XK_Up | XK_KP_Up => self.start(row.saturating_sub(1)) + col,
            XK_Down | XK_KP_Down if self.last => return true,
            XK_Down | XK_KP_Down => {
                let target = self.start(row + 1) + col.min(self.columns() - 1);
                // The last row may be short, including when it is just off screen.
                if s.has_candidate(target) {
                    target
                } else {
                    let Some(menu) = self.menu.as_ref().and_then(Weak::upgrade) else { return true };
                    menu.candidate_count() - 1
                }
            }
            _ => return false,
        };
        self.move_to(s, to);
        true
    }

    pub fn process(&mut self, s: &Session, key: KeyEvent, capabilities: u32) -> bool {
        let mode = self.negotiate(capabilities);
        if self.mode != mode {
            self.reset(s);
            self.mode = mode;
        }
        if mode == Mode::Disabled || !self.current(s) {
            return s.process_key(key);
        }
        if self.top.is_some() && key.modifier & !LOCK == 0 && self.navigate(s, key.keycode) {
            return true;
        }
        // Let the schema decide which keys turn pages, including conditional
        // bindings such as bracketleft when paging.
        let (handled, page) = s.process_key_with_paging(key, self.top.map(|_| self.selection_row()));
        if let Some(backward) = page
            && self.current(s)
        {
            self.page(s, backward);
        }
        handled
    }

    pub fn view(&mut self, s: &Session) -> (ContextView, Option<CandidateGrid>) {
        if self.mode == Mode::Disabled {
            return (s.context(), None);
        }
        if !self.current(s) {
            self.invalidate();
        }
        let mut view = if let Some(top) = self.top {
            let start = self.start(top);
            let grid = s.context_for_grid(start, self.start(top + self.rows()) - start);
            if grid.menu.is_some() {
                grid
            } else {
                self.invalidate();
                s.context()
            }
        } else {
            s.context()
        };
        let Some(m) = &mut view.menu else { return (view, None) };
        let Some(menu) = s.menu_id() else { return (view, None) };
        if self.top.is_none() {
            // A conventional page reached by another selector command keeps
            // its original labels. Probe at most one item beyond page zero.
            if m.page_no != 0 || m.is_last_page || !s.has_candidate(m.page_size) {
                if m.page_no == 0 {
                    m.is_last_page = true;
                }
                self.invalidate();
                return (view, None);
            }
        }
        self.menu = Some(menu);
        self.first = m.page_size;
        self.visible = m.candidates.len();
        self.highlight = self.offset() + m.highlighted;
        if let Some(top) = self.top {
            m.page_no = 1 + top;
            // There can be another active row even when the entire remaining
            // menu fits in the window.
            m.is_last_page &= self.row(self.highlight) == self.row(self.offset() + self.visible - 1);
        }
        self.last = m.is_last_page;
        let grid = CandidateGrid {
            first_row: if self.top.unwrap_or(0) == 0 { self.first } else { self.columns() } as u32,
            columns: self.columns() as u32,
            expanded: self.top.is_some(),
            token: self.token,
        };
        (view, Some(grid))
    }
}
