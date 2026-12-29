// SPDX-FileCopyrightText: RIME Developers
// SPDX-FileCopyrightText: 2026 jonathannzhao
// SPDX-License-Identifier: BSD-3-Clause
//! Port of the `Session` in service.{h,cc} plus what the C API derives from its context: the
//! interface that front ends use.
use crate::candidate::CandRef;
use crate::composition::{Menu, Preedit};
use crate::engine::{Engine, Paging, Sink};
use crate::env::Env;
use crate::key::KeyEvent;
use crate::schema::Schema;
use crate::sym;
use smallvec::SmallVec;
use std::cell::RefCell;
use std::rc::{Rc, Weak};

/// (message type, message value): "schema", "option", "property".
pub type Notify = Rc<dyn Fn(&str, &str)>;

struct Outlet {
    commit: RefCell<String>,
    notify: Notify,
}
impl Sink for Outlet {
    fn commit(&self, text: &str) {
        self.commit.borrow_mut().push_str(text);
    }
    fn message(&self, ty: &str, value: &str) {
        (self.notify)(ty, value);
    }
}

pub struct Session {
    pub engine: Rc<Engine>,
    outlet: Rc<Outlet>,
}

#[derive(Clone, Default, Debug, PartialEq)]
pub struct Status {
    pub schema_id: String,
    pub schema_name: String,
    pub is_composing: bool,
    pub is_ascii_mode: bool,
    pub is_full_shape: bool,
    pub is_simplified: bool,
    pub is_traditional: bool,
    pub is_ascii_punct: bool,
}

/// One page of candidates.
pub struct MenuView {
    pub schema: Rc<Schema>,
    pub page_size: usize,
    pub page_no: usize,
    pub is_last_page: bool,
    pub highlighted: usize,
    pub candidates: SmallVec<[CandRef; 10]>,
}
impl MenuView {
    /// Labels, if there is one for each candidate of a full page.
    pub fn select_labels(&self) -> &[String] {
        if self.page_size <= self.schema.select_labels.len() { &self.schema.select_labels[..self.page_size] } else { &[] }
    }
    pub fn select_keys(&self) -> &str {
        &self.schema.select_keys
    }
}
#[derive(Default)]
pub struct ContextView {
    /// Present while composing.
    pub preedit: Option<Preedit>,
    pub commit_text_preview: String,
    pub menu: Option<MenuView>,
}

impl Session {
    pub fn new(env: &Rc<Env>, notify: Notify) -> Session {
        let outlet = Rc::new(Outlet { commit: Default::default(), notify });
        Session { engine: Engine::new(env.clone(), outlet.clone()), outlet }
    }
    /// The engine whose context is shown: the schema menu has its own.
    pub fn active(&self) -> Rc<Engine> {
        self.engine.active_engine()
    }
    /// Returns whether the key was consumed.
    pub fn process_key(&self, key: KeyEvent) -> bool {
        self.engine.process_key(&key)
    }
    /// Same processor chain as `process_key`, but the front end turns pages. The second
    /// result is Some(true) for a previous page, Some(false) for a next page.
    /// `selection_row` limits number and alternative selection keys to the
    /// numbered row, given as (absolute start, number of candidates).
    pub fn process_key_with_paging(&self, key: KeyEvent, selection_row: Option<(usize, usize)>) -> (bool, Option<bool>) {
        let previous = self.engine.paging.replace(Some(Paging { selection_row, backward: None }));
        let handled = self.process_key(key);
        let paging = self.engine.paging.replace(previous);
        (handled, paging.and_then(|p| p.backward))
    }
    /// Text to insert into the document since the last call.
    pub fn take_commit(&self) -> Option<String> {
        let mut c = self.outlet.commit.borrow_mut();
        (!c.is_empty()).then(|| std::mem::take(&mut *c))
    }
    /// Hands the text to `f` and keeps the buffer.
    pub fn take_commit_with(&self, f: impl FnOnce(&str)) -> bool {
        let mut c = self.outlet.commit.borrow_mut();
        if c.is_empty() {
            return false;
        }
        f(&c);
        c.clear();
        true
    }
    /// What the document has before the caret; `None` if that cannot be found out.
    pub fn set_text_before(&self, text: Option<&str>) {
        self.engine.set_text_before(text);
    }
    /// To be called when there is time, after the answer to a key has been given: gets ready for
    /// the next one and writes down what has been learned. True if it should be called again; in
    /// between, a key that has come in goes first.
    pub fn prepare(&self) -> bool {
        self.active().prepare()
    }
    /// To be called once at the start: what is read or built when it is needed for the first time
    /// is there before the user types. Leaves nothing behind.
    pub fn warm_up(&self) {
        while self.prepare() {}
        for word in ["ni", "hao", "zhongguo", "w", "zg", "women"] {
            for b in word.bytes() {
                self.process_key(KeyEvent::new(b as u32, 0));
                let _ = self.context();
                while self.prepare() {}
            }
            self.clear_composition();
        }
        let _ = self.take_commit();
    }
    pub fn commit_composition(&self) -> bool {
        self.engine.commit();
        !self.outlet.commit.borrow().is_empty()
    }
    pub fn clear_composition(&self) {
        self.engine.abort_composition();
    }
    pub fn schema(&self) -> Rc<Schema> {
        self.active().schema()
    }
    pub fn select_schema(&self, id: &str) {
        self.engine.apply_schema(self.engine.env.schema(id));
    }
    pub fn status(&self) -> Status {
        let e = self.active();
        let schema = e.schema();
        Status {
            schema_id: schema.id.clone(),
            schema_name: schema.name.clone(),
            is_composing: e.is_composing(),
            is_ascii_mode: e.get_option(sym!("ascii_mode")),
            is_full_shape: e.get_option(sym!("full_shape")),
            is_simplified: e.get_option(sym!("simplification")),
            is_traditional: e.get_option(sym!("traditional")),
            is_ascii_punct: e.get_option(sym!("ascii_punct")),
        }
    }
    /// Everything `status` tells but for the schema: one bit each, in the order of its fields.
    pub fn status_bits(&self) -> u32 {
        let e = self.active();
        let options = [sym!("ascii_mode"), sym!("full_shape"), sym!("simplification"), sym!("traditional"), sym!("ascii_punct")];
        options.iter().rev().fold(0, |bits, o| bits << 1 | e.get_option(*o) as u32) << 1 | e.is_composing() as u32
    }
    fn text_context(e: &Engine) -> ContextView {
        let mut v = ContextView::default();
        if e.is_composing() {
            v.preedit = Some(e.preedit());
            v.commit_text_preview = e.commit_text();
        }
        v
    }
    pub fn context(&self) -> ContextView {
        let e = self.active();
        let mut v = Self::text_context(&e);
        let Some((menu, selected)) =
            e.composition.borrow().last().and_then(|s| Some((s.menu.clone()?, s.selected_index)))
        else {
            return v;
        };
        if menu.is_empty() {
            return v;
        }
        let schema = e.schema();
        let page_size = schema.page_size;
        if let Some(mut p) = menu.create_page(page_size, selected / page_size) {
            if e.get_option(sym!("_hide_candidate")) {
                p.candidates.clear();
            }
            v.menu = Some(MenuView {
                page_size,
                page_no: p.page_no,
                is_last_page: p.is_last_page,
                highlighted: selected % page_size,
                candidates: p.candidates,
                schema,
            });
        }
        v
    }
    /// As `context`, without also preparing the ordinary page of the selected candidate.
    pub fn context_for_grid(&self, start: usize, count: usize) -> ContextView {
        let mut v = Self::text_context(&self.active());
        v.menu = self.grid_menu(start, count);
        v
    }
    /// Identity of the visible input menu. A window can compare it with Weak::ptr_eq
    /// without retaining the entire translation after the next keystroke.
    pub fn menu_id(&self) -> Option<Weak<Menu>> {
        let e = &self.engine;
        if !Rc::ptr_eq(e, &self.active()) || e.get_option(sym!("_hide_candidate")) {
            return None;
        }
        let comp = e.composition.borrow();
        let s = comp.last()?;
        let menu = s.menu.as_ref()?;
        (!s.has_tag(sym!("raw")) && !menu.is_empty()).then(|| Rc::downgrade(menu))
    }
    /// Probe one position beyond the visible range, even if a lazy translator
    /// cannot tell in advance whether it will yield another candidate.
    pub fn has_candidate(&self, index: usize) -> bool {
        index.checked_add(1).is_some_and(|n| self.active().menu().is_some_and(|m| m.prepare(n) >= n))
    }
    /// A contiguous window of up to `count` candidates from the absolute index
    /// `start`. Only one candidate is read ahead to test for another row.
    pub fn grid_menu(&self, start: usize, count: usize) -> Option<MenuView> {
        let menu = self.menu_id()?.upgrade()?;
        let schema = self.engine.schema();
        let page_size = schema.page_size;
        let end = start.checked_add(count)?;
        let selected = self.engine.composition.borrow().last()?.selected_index;
        if !(start..end).contains(&selected) {
            return None;
        }
        let available = menu.prepare(end.checked_add(1)?);
        if selected >= available {
            return None;
        }
        let candidates = (start..end.min(available)).map(|i| menu.get(i)).collect::<Option<_>>()?;
        Some(MenuView {
            schema,
            page_size,
            page_no: start / page_size,
            is_last_page: available <= end,
            highlighted: selected - start,
            candidates,
        })
    }
    /// Keep schema bindings with `when: paging` in sync with the front end.
    pub fn set_paging(&self, on: bool) {
        if let Some(s) = self.active().composition.borrow_mut().last_mut() {
            if on {
                s.tags.insert(sym!("paging"));
            } else {
                s.tags.remove(sym!("paging"));
            }
        }
    }
    /// Uses an absolute index in the current segment, independent of its highlight.
    pub fn select_candidate(&self, index: usize) -> bool {
        index != usize::MAX && self.active().select(index)
    }
    /// Unlike Engine::highlight, reject an absent candidate instead of clamping.
    pub fn highlight_candidate(&self, index: usize) -> bool {
        self.has_candidate(index) && self.active().highlight(index)
    }
    /// Turns an index on the current page into one of the whole menu.
    fn on_page(&self, index: usize) -> Option<usize> {
        let e = self.active();
        let size = e.schema().page_size;
        if !e.has_menu() || index >= size {
            return None;
        }
        let selected = e.composition.borrow().last()?.selected_index;
        Some(selected / size * size + index)
    }
    pub fn select_candidate_on_current_page(&self, index: usize) -> bool {
        self.on_page(index).is_some_and(|i| self.active().select(i))
    }
    pub fn highlight_candidate_on_current_page(&self, index: usize) -> bool {
        self.on_page(index).is_some_and(|i| self.active().highlight(i))
    }
    pub fn delete_candidate_on_current_page(&self, index: usize) -> bool {
        self.on_page(index).is_some_and(|i| self.active().delete_candidate(i))
    }
    pub fn change_page(&self, backward: bool) -> bool {
        let e = self.active();
        if !e.has_menu() {
            return false;
        }
        let size = e.schema().page_size;
        let Some(current) = e.composition.borrow().last().map(|s| s.selected_index) else { return false };
        if let Some(s) = e.composition.borrow_mut().last_mut() {
            s.tags.insert(sym!("paging"));
        }
        e.highlight(if backward { current.saturating_sub(size) } else { current + size })
    }
}
