// SPDX-FileCopyrightText: 2026 jonathannzhao
// SPDX-License-Identifier: GPL-3.0-only
//! Preview the local Rime Ice pins before importing. One checkbox represents
//! one exact input and its ordered list of words.
use super::*;
use crate::ice::{Group, ReadError, Source};

const IMPORT: Label = Label::new("导入雾凇规则", "匯入霧凇規則", "Import Rime Ice");
const GROUPS: [(Group, Label); 3] = [
    (Group::Single, Label::new("单字母", "單字母", "One letter")),
    (Group::Full, Label::new("全拼", "全拼", "Full")),
    (Group::Short, Label::new("简拼", "簡拼", "Short")),
];
const PER_PAGE: usize = 7;

pub(super) fn read_error(error: ReadError) -> Label {
    match error {
        ReadError::Missing => Label::new("未找到本机雾凇拼音方案，请先在 Rime 中部署雾凇拼音", "未找到本機霧凇拼音方案，請先在 Rime 中部署霧凇拼音", "Rime Ice was not found. Deploy Rime Ice in Rime first."),
        ReadError::Invalid => Label::new("无法读取雾凇拼音方案，请检查方案文件", "無法讀取霧凇拼音方案，請檢查方案檔案", "Could not read the Rime Ice schema. Check the schema file."),
        ReadError::Empty => Label::new("雾凇拼音方案中没有可导入的置顶规则", "霧凇拼音方案中沒有可匯入的置頂規則", "No candidate pins were found in Rime Ice."),
    }
}

#[derive(Clone, Copy)]
pub(super) enum Notice {
    Imported(usize),
    Undone(usize),
}

impl Notice {
    pub(super) fn text(self, lang: UiLang) -> String {
        match (self, lang) {
            (Self::Imported(n), UiLang::Hans) => format!("已导入 {n} 条雾凇置顶规则，原有置顶、隐藏和分数调整均已保留"),
            (Self::Imported(n), UiLang::Hant) => format!("已匯入 {n} 條霧凇置頂規則，原有置頂、隱藏和分數調整均已保留"),
            (Self::Imported(n), UiLang::English) => format!("Imported {n} Rime Ice rules. Existing pins, hidden words and scores were kept."),
            (Self::Undone(n), UiLang::Hans) => format!("已撤销 {n} 条导入规则，导入后另行编辑的规则已保留"),
            (Self::Undone(n), UiLang::Hant) => format!("已復原 {n} 條匯入規則，匯入後另行編輯的規則已保留"),
            (Self::Undone(n), UiLang::English) => format!("Removed {n} imported rules. Rules edited after import were kept."),
        }
    }
}

pub(super) fn buttons(ui: &mut Ui, lang: UiLang, undoable: usize) -> Option<Action> {
    let t = ui.theme;
    let a = Area::new(610.0, 111.0, 142.0, 32.0);
    let touch = ui.touch(id("ice_open", 0), a);
    ui.p.fill(a, 8.0, t.soft.mix(t.accent, touch.warm * 0.12));
    ui.say(a, IMPORT.get(lang), Type::bold(13.0), Align::Center, t.accent);
    ui.hint(a, Label::new("预览并选择本机雾凇拼音的置顶规则", "預覽並選擇本機霧凇拼音的置頂規則", "Preview and select pins from your local Rime Ice schema.").get(lang));
    if undoable > 0 {
        let undo = Label::new("撤销上次导入", "復原上次匯入", "Undo last import");
        let area = Area::new(300.0, 111.0, 180.0, 32.0);
        let clicked = link(ui, area, "ice_undo", &format!("{}  ({undoable})", undo.get(lang)));
        ui.hint(area, Label::new("仅撤销上次导入后未编辑的置顶规则", "僅復原上次匯入後未編輯的置頂規則", "Undo only the rules that have not been edited since the last import.").get(lang));
        if clicked {
            return Some(Action::UndoPinImport);
        }
    }
    touch.clicked.then_some(Action::ShowImport)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Choice {
    Include(bool),
    Saved,
    Draft,
}

pub(super) struct Import {
    source: Source,
    choices: Vec<Choice>,
    search: String,
    page: usize,
}

impl Import {
    pub(super) fn new(mut source: Source, saved: &Placements, preview: &preview::Preview) -> Self {
        source.rules.sort_by_key(|r| match r.group { Group::Single => 0, Group::Full => 1, Group::Short => 2 });
        let choices = source.rules.iter().map(|r| {
            if saved.contains_key(&r.code) {
                Choice::Saved
            } else if preview.edits_placement(&r.code) {
                Choice::Draft
            } else {
                Choice::Include(r.group == Group::Single)
            }
        }).collect();
        Self { source, choices, search: String::new(), page: 0 }
    }

    pub(super) fn selected(&self) -> Vec<crate::ice::Rule> {
        self.source.rules.iter().zip(&self.choices)
            .filter(|(_, choice)| **choice == Choice::Include(true))
            .map(|(rule, _)| rule.clone()).collect()
    }

    fn counts(&self, group: Option<Group>) -> (usize, usize) {
        let mut available = 0;
        let mut selected = 0;
        for (rule, choice) in self.source.rules.iter().zip(&self.choices) {
            if group.is_none_or(|g| g == rule.group) && let Choice::Include(on) = choice {
                available += 1;
                selected += usize::from(*on);
            }
        }
        (selected, available)
    }

    fn groups(&mut self, ui: &mut Ui, lang: UiLang) {
        let t = ui.theme;
        for (i, (group, label)) in GROUPS.iter().copied().enumerate() {
            let (n, total) = self.counts(Some(group));
            let area = Area::new(136.0 + 162.0 * i as f32, 176.0, 150.0, 38.0);
            let touch = (total > 0).then(|| ui.touch(id("ice_group", i), area));
            let fill = if n > 0 { t.soft } else { t.back };
            let ink = if n > 0 { t.accent } else if total == 0 { t.faint } else { t.text };
            ui.p.fill(area, 9.0, fill.mix(t.accent, 0.12 * touch.as_ref().map_or(0.0, |v| v.warm)));
            check(ui, area.x + 19.0, 195.0, n > 0, n != total, total > 0);
            let title = format!("{}  {n}/{total}", label.get(lang));
            ui.say(Area { x: area.x + 36.0, w: 110.0, ..area }, &title, Type::bold(13.0), Align::Left, ink);
            let hint = Label::new("选择或清空整组，包括其他页和搜索范围外的规则", "選擇或清空整組，包括其他頁和搜尋範圍外的規則", "Select or clear the entire group, including other pages and entries outside the search.");
            ui.hint(area, hint.get(lang));
            if touch.is_some_and(|v| v.clicked) {
                for (rule, choice) in self.source.rules.iter().zip(&mut self.choices) {
                    if rule.group == group && let Choice::Include(on) = choice {
                        *on = n != total;
                    }
                }
                ui.more();
            }
        }
    }

    pub(super) fn draw(&mut self, ui: &mut Ui, lang: UiLang, undoable: usize, error: Option<Label>) -> Option<Action> {
        let t = ui.theme;
        card(ui, Area { h: 128.0, ..PAGE });
        card(ui, Area::new(PAGE.x, 244.0, PAGE.w, 456.0));
        ui.say(Area::new(136.0, 111.0, 150.0, 32.0), IMPORT.get(lang), Type::bold(16.0), Align::Left, t.text);
        let path = Area::new(298.0, 111.0, 482.0, 32.0);
        let name = self.source.path.to_string_lossy();
        ui.p.text(path, &name, Type::new(12.0), Align::Left, t.dim);
        ui.hint(path, &name);
        let cancel = Label::new("取消", "取消", "Cancel");
        let cancelled = link(ui, Area::new(790.0, 111.0, 102.0, 32.0), "ice_cancel", cancel.get(lang));
        self.groups(ui, lang);
        let (_, total) = self.counts(None);
        let kept = self.source.rules.len() - total;
        let invalid = self.source.skipped;
        let info = match lang {
            UiLang::Hans => format!("已保留 {kept} 条个人置顶或隐藏规则，跳过 {invalid} 条重复或无效规则。原有分数调整不变。"),
            UiLang::Hant => format!("已保留 {kept} 條個人置頂或隱藏規則，跳過 {invalid} 條重複或無效規則。原有分數調整不變。"),
            UiLang::English => format!("Kept {kept} inputs with pins or hidden words and all score adjustments. Skipped {invalid} duplicate or invalid rules."),
        };
        ui.say(Area::new(136.0, 141.0, 756.0, 25.0), &info, Type::new(12.5), Align::Left, t.dim);
        let search = Area::new(628.0, 176.0, 264.0, 38.0);
        let hint = Label::new("搜索字母或候选词", "搜尋字母或候選詞", "Search letters or candidates");
        let before = self.search.clone();
        ui.edit(id("ice_search", 0), search, &mut self.search, hint.get(lang));
        ui.hint(search, hint.get(lang));
        if before != self.search {
            self.page = 0;
        }
        self.rows(ui, lang);
        let (selected, _) = self.counts(None);
        let summary = match lang {
            UiLang::Hans => format!("已选 {selected} 条，可导入 {total} 条"),
            UiLang::Hant => format!("已選 {selected} 條，可匯入 {total} 條"),
            UiLang::English => format!("{selected} selected out of {total} available"),
        };
        let note = Area::new(310.0, 643.0, 422.0, 40.0);
        if let Some(error) = error {
            ui.say(note, error.get(lang), Type::new(12.5), Align::Left, t.bad);
            ui.hint(note, error.get(lang));
        } else {
            let warn = undoable > 0;
            ui.say(Area { h: if warn { 20.0 } else { 40.0 }, ..note }, &summary, Type::bold(13.0), Align::Left, t.text);
            if warn {
                let warning = Label::new("再次导入会替换上一次的撤销记录", "再次匯入會取代上一次的復原記錄", "Importing replaces the previous undo history.");
                ui.say(Area { y: 663.0, h: 20.0, ..note }, warning.get(lang), Type::new(12.0), Align::Left, t.dim);
            }
        }
        let apply = Area::new(746.0, 643.0, 146.0, 40.0);
        let touch = (selected > 0).then(|| ui.touch(id("ice_import", 0), apply));
        ui.p.fill(apply, 9.0, touch.as_ref().map_or(t.back, |v| t.accent.mix(t.text, v.warm * 0.1)));
        let title = Label::new("确认导入", "確認匯入", "Import selected");
        ui.say(apply, title.get(lang), Type::bold(14.0), Align::Center, if selected > 0 { t.on_accent } else { t.dim });
        ui.hint(apply, Label::new("保存所有勾选的置顶规则并自动部署", "儲存所有勾選的置頂規則並自動部署", "Save all selected pins and redeploy.").get(lang));
        if cancelled { Some(Action::CancelImport) } else { touch.is_some_and(|v| v.clicked).then_some(Action::ImportPins) }
    }

    fn rows(&mut self, ui: &mut Ui, lang: UiLang) {
        let t = ui.theme;
        let head = Area::new(128.0, 258.0, 772.0, 36.0);
        ui.p.fill(head, 8.0, t.back);
        for (x, w, label) in [
            (182.0, 113.0, CODE),
            (297.0, 91.0, Label::new("分组", "分組", "Group")),
            (396.0, 380.0, Label::new("置顶顺序", "置頂順序", "Pin order")),
            (790.0, 104.0, Label::new("状态", "狀態", "Status")),
        ] {
            ui.say(Area { x, w, ..head }, label.get(lang), Type::new(12.5), Align::Left, t.dim);
        }
        let query = self.search.trim();
        let matching = self.source.rules.iter().enumerate().filter(|(_, r)| {
            query.is_empty() || r.code.contains(query) || r.words.iter().any(|w| w.contains(query))
        });
        let count = matching.clone().count();
        let pages = count.div_ceil(PER_PAGE).max(1);
        if ui.input.inside && Area::new(128.0, 258.0, 772.0, 365.0).has(ui.input.x, ui.input.y) && ui.input.wheel != 0.0 {
            self.page = self.page.saturating_add_signed(ui.input.wheel.signum() as isize);
        }
        self.page = self.page.min(pages - 1);
        let pager = Area::new(136.0, 646.0, 150.0, 34.0);
        preview::pager(ui, lang, "ice_pager", &mut self.page, pages, pager);
        ui.p.text(pager, &format!("{} / {pages}", self.page + 1), Type::new(13.0), Align::Center, t.dim);
        ui.p.fill(Area::new(136.0, 626.0, 756.0, 1.0), 0.0, t.line);
        if count == 0 {
            let empty = Label::new("没有匹配的规则", "沒有符合的規則", "No matching rules");
            ui.say(Area::new(128.0, 430.0, 772.0, 40.0), empty.get(lang), Type::bold(15.0), Align::Center, t.dim);
        }
        for (slot, (i, rule)) in matching.skip(self.page * PER_PAGE).take(PER_PAGE).enumerate() {
            let row = Area::new(128.0, 299.0 + slot as f32 * 46.0, 772.0, 46.0);
            if slot > 0 {
                ui.p.fill(Area::new(136.0, row.y, 756.0, 1.0), 0.0, t.line.fade(0.7));
            }
            let choice = &mut self.choices[i];
            if let Choice::Include(on) = choice {
                let touch = ui.touch(id("ice_rule", i), row);
                ui.p.fill(row, 8.0, t.soft.fade(touch.warm * 0.6));
                if touch.clicked {
                    *on = !*on;
                    ui.more();
                }
            }
            let enabled = matches!(choice, Choice::Include(_));
            let on = *choice == Choice::Include(true);
            check(ui, 155.0, row.center().1, on, false, enabled);
            let color = if enabled { t.text } else { t.dim };
            let group = GROUPS.iter().find(|(g, _)| *g == rule.group).unwrap().1;
            let words = rule.words.join("  ·  ");
            let (status, ink) = match choice {
                Choice::Saved => (Label::new("已有规则", "已有規則", "Rule kept"), t.dim),
                Choice::Draft => (Label::new("已有草稿", "已有草稿", "Draft kept"), t.dim),
                Choice::Include(true) => (Label::new("待导入", "待匯入", "Selected"), t.accent),
                Choice::Include(false) => (Label::new("未选择", "未選擇", "Not selected"), t.dim),
            };
            ui.p.text(Area { x: 182.0, w: 108.0, ..row }, &rule.code, Type::bold(14.5), Align::Left, color);
            ui.p.text(Area { x: 297.0, w: 91.0, ..row }, group.get(lang), Type::new(13.0), Align::Left, t.dim);
            ui.p.text(Area { x: 396.0, w: 380.0, ..row }, &words, Type::new(15.0), Align::Left, color);
            ui.p.text(Area { x: 790.0, w: 104.0, ..row }, status.get(lang), Type::new(13.0), Align::Left, ink);
            ui.hint(row, &format!("{}  ·  {}\n{words}", rule.code, status.get(lang)));
        }
    }
}

fn check(ui: &mut Ui, x: f32, y: f32, on: bool, partial: bool, enabled: bool) {
    let t = ui.theme;
    let a = Area::new(x - 8.0, y - 8.0, 16.0, 16.0);
    if on {
        ui.p.fill(a, 4.0, t.accent);
        ui.p.icon(if partial { Icon::Minus } else { Icon::Check }, x, y, 13.0, t.on_accent);
    } else {
        ui.p.stroke(a, 4.0, 1.4, if enabled { t.faint } else { t.line });
    }
}
