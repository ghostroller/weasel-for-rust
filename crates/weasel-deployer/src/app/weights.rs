// SPDX-FileCopyrightText: 2026 jonathannzhao
// SPDX-License-Identifier: GPL-3.0-only
//! Rules for the final ranking of candidates in AI Pinyin.
mod ice_import;
mod preview;

use super::parts::card;
use super::*;
use crate::control::WeightError;
use rime_config::candidate_weights::{Placement, parse_score, valid_code, valid_text};

type Rule = (String, String, f32);
type Placements = HashMap<String, Placement>;

#[derive(PartialEq)]
struct Rules {
    scores: Vec<Rule>,
    placements: Placements,
    undoable: usize,
}

impl Rules {
    fn read(control: &Control) -> Self {
        Self { scores: control.candidate_weights(), placements: control.placements(), undoable: control.pin_import_count() }
    }
}

enum Removed {
    Score(Rule),
    Placement(String, Placement),
}

const UNPIN: Label = Label::new("取消置顶", "取消置頂", "Unpin");
const RESTORE: Label = Label::new("恢复", "恢復", "Restore");
const ROWS: usize = 5;
const CODE: Label = Label::new("输入字母", "輸入字母", "Letters");
const WORD: Label = Label::new("候选词", "候選詞", "Candidate");
const SCORE: Label = Label::new("调整分数", "調整分數", "Score adjustment");
const CANCEL: Label = Label::new("取消编辑", "取消編輯", "Cancel edit");
const REMOVE: Label = Label::new("删除规则", "刪除規則", "Delete rule");
const EDIT: Label = Label::new("编辑规则", "編輯規則", "Edit rule");
const EXAMPLE: Label = Label::new("试试给 kk 的「看看」加 5 分", "試試給 kk 的「看看」加 5 分", "Try adding 5 points to 看看 for kk");

#[derive(Default)]
struct Draft {
    original: Option<(String, String)>,
    code: String,
    text: String,
    score: String,
}

#[derive(Default)]
pub(super) struct Weights {
    preview: preview::Preview,
    managing: bool,
    draft: Draft,
    search: String,
    page: usize,
    error: Option<Label>,
    removed: Option<Removed>,
    show_placements: bool,
    import: Option<ice_import::Import>,
    notice: Option<ice_import::Notice>,
    // Rebuild the list only when the settings change.
    rules: Option<Rules>,
}

enum Action {
    Preview,
    Manage,
    Apply,
    Save,
    Edit(Rule),
    Step(Rule, f32),
    Delete(Rule),
    ClearPlacement(String, String),
    Undo,
    ShowImport,
    CancelImport,
    ImportPins,
    UndoPinImport,
}

fn failure(error: WeightError) -> Label {
    match error {
        WeightError::Invalid => Label::new("请检查输入字母、候选词和分数", "請檢查輸入字母、候選詞和分數", "Check the letters, candidate and score."),
        WeightError::Duplicate => Label::new("这条规则已存在，请在下方编辑", "這條規則已存在，請在下方編輯", "This rule already exists. Edit it in the list below."),
        WeightError::Missing => Label::new("原规则已更改，请重新打开设置", "原規則已更改，請重新打開設置", "The rule changed. Reopen settings."),
        WeightError::Save => Label::new("未能保存，请检查配置文件并重新打开设置", "未能儲存，請檢查設定檔並重新打開設置", "Could not save. Check the configuration file and reopen settings."),
    }
}

impl App {
    pub(super) fn weights_page(&mut self, ui: &mut Ui) {
        let w = &mut self.weights;
        let lang = self.lang;
        let rules = w.rules.get_or_insert_with(|| Rules::read(&self.control));
        let failed = self.work.status.lock().deploy_failed;
        let action = if let Some(import) = &mut w.import {
            import.draw(ui, lang, rules.undoable, w.error)
        } else if w.managing {
            let enabled = self.control.is_on("mind.on") && self.control.list("type.schemas").iter().any(|s| s == "smart_pinyin");
            let form = w.form(ui, lang, enabled, failed);
            form.or(w.list(ui, lang))
        } else {
            w.preview.draw(ui, lang, &self.work, rules, w.error.or_else(|| failed.then_some(DEPLOY_FAILED)))
        };
        if let Some(action) = action {
            w.error = w.handle(action, &mut self.control, &self.ctx).err();
            if self.control.waiting.is_some() {
                self.mind = Default::default();
            }
            self.apply_pending();
            ui.more();
        }
    }
}

impl Weights {
    pub(super) fn revisit(&mut self) {
        self.preview.refresh();
    }

    pub(super) fn reload(&mut self, control: &Control) {
        // Even an unrelated command-line /get sends a reload to the window.
        if self.rules.as_ref().is_some_and(|rules| *rules != Rules::read(control)) {
            *self = Self::default();
        }
    }

    pub(super) fn cancel(&mut self) -> bool {
        if self.import.take().is_some() {
            self.error = None;
        } else if !self.managing {
            self.error = None;
            return self.preview.cancel();
        } else if self.draft.original.is_some() || !self.draft.code.is_empty() || !self.draft.text.is_empty() || !self.draft.score.is_empty() {
            self.draft = Draft::default();
            self.error = None;
        } else if !self.search.is_empty() {
            self.search.clear();
            self.page = 0;
        } else {
            self.managing = false;
        }
        true
    }

    fn handle(&mut self, action: Action, control: &mut Control, ctx: &Context) -> Result<(), Label> {
        let d = &mut self.draft;
        let editing = d.original.as_ref().map(|(c, t)| (c.as_str(), t.as_str()));
        let mut removed = None;
        self.notice = None;
        match action {
            Action::ShowImport => {
                let source = crate::ice::load(ctx).map_err(ice_import::read_error)?;
                let rules = self.rules.as_ref().ok_or(failure(WeightError::Missing))?;
                self.import = Some(ice_import::Import::new(source, &rules.placements, &self.preview));
                return Ok(());
            }
            Action::CancelImport => {
                self.import = None;
                return Ok(());
            }
            Action::ImportPins => {
                let import = self.import.as_ref().ok_or(failure(WeightError::Missing))?;
                let selected = import.selected();
                let count = control.import_pins(&selected).map_err(failure)?;
                self.notice = Some(ice_import::Notice::Imported(count));
                self.import = None;
                self.show_placements = true;
                self.search.clear();
                self.page = 0;
                self.rules = None;
            }
            Action::UndoPinImport => {
                let count = control.undo_pin_import().map_err(failure)?;
                self.notice = Some(ice_import::Notice::Undone(count));
                self.rules = None;
            }
            Action::Manage => {
                self.preview.refresh();
                self.show_placements = self.rules.as_ref().is_some_and(|r| r.scores.is_empty() && !r.placements.is_empty());
                self.page = 0;
                self.managing = true;
                return Ok(());
            }
            Action::Preview => {
                self.managing = false;
                return Ok(());
            }
            Action::Apply => {
                self.preview.save(control)?;
                self.rules = None;
                self.removed = None;
                return Ok(());
            }
            Action::Edit((code, text, score)) => {
                *d = Draft { original: Some((code.clone(), text.clone())), code, text, score: format!("{score:+}") };
                return Ok(());
            }
            Action::Save => {
                let (code, text) = (d.code.trim(), d.text.trim());
                if !valid_code(code) {
                    return Err(Label::new("输入字母只接受小写 a–z", "輸入字母只接受小寫 a–z", "Use lowercase letters a–z only."));
                }
                if !valid_text(text) {
                    return Err(Label::new("请填写有效的候选词", "請填寫有效的候選詞", "Enter a valid candidate."));
                }
                let score = parse_score(&d.score).ok_or(Label::new("分数请填数字，例如 5 或 -1.5", "分數請填數字，例如 5 或 -1.5", "Enter a score such as 5 or -1.5."))?;
                control.change_weight(editing, Some((code, text, score))).map_err(failure)?;
                self.search.clear();
                self.show_placements = false;
                let rules = Rules::read(control);
                self.page = rules.scores.iter().position(|r| r.0 == code && r.1 == text).unwrap_or(0) / ROWS;
                self.rules = Some(rules);
                *d = Draft::default();
            }
            Action::Delete((code, text, score)) => {
                let key = (code.as_str(), text.as_str());
                control.change_weight(Some(key), None).map_err(failure)?;
                if editing == Some(key) {
                    *d = Draft::default();
                }
                removed = Some(Removed::Score((code, text, score)));
                self.rules = None;
            }
            Action::Step((code, text, score), step) => {
                let key = (code.as_str(), text.as_str());
                control.change_weight(Some(key), Some((&code, &text, score + step))).map_err(failure)?;
                if editing == Some(key) {
                    d.score = format!("{:+}", score + step);
                }
                self.rules = None;
            }
            Action::ClearPlacement(code, word) => {
                let prev = self.rules.as_ref().and_then(|r| r.placements.get(&code)).ok_or(failure(WeightError::Missing))?;
                let mut next = prev.clone();
                next.pinned.retain(|w| *w != word);
                next.hidden.retain(|w| *w != word);
                control.set_ranking(&code, &[], &next).map_err(failure)?;
                removed = Some(Removed::Placement(code, prev.clone()));
                self.rules = None;
            }
            Action::Undo => {
                match &self.removed {
                    Some(Removed::Score((code, text, score))) => {
                        control.change_weight(None, Some((code, text, *score))).map_err(failure)?;
                    }
                    Some(Removed::Placement(code, prev)) => {
                        control.set_ranking(code, &[], prev).map_err(failure)?;
                    }
                    None => return Ok(()),
                }
                self.rules = None;
            }
        }
        self.removed = removed;
        Ok(())
    }

    fn form(&mut self, ui: &mut Ui, lang: UiLang, enabled: bool, deploy_failed: bool) -> Option<Action> {
        let t = ui.theme;
        let a = Area { h: 176.0, ..PAGE };
        card(ui, a);
        let d = &mut self.draft;
        let editing = d.original.is_some();
        let heading = if editing { EDIT } else { Label::new("新增规则", "新增規則", "New rule") };
        ui.say(Area::new(a.x + 22.0, a.y + 14.0, 160.0, 24.0), heading.get(lang), Type::bold(16.0), Align::Left, t.text);
        let import = ice_import::buttons(ui, lang, self.rules.as_ref()?.undoable);
        let back = Area::new(a.x + a.w - 155.0, a.y + 12.0, 136.0, 28.0);
        let preview = link(ui, back, "show_preview", Label::new("返回候选预览", "返回候選預覽", "Back to preview").get(lang));
        if editing {
            let cancel = Area::new(490.0, back.y, 104.0, 28.0);
            if link(ui, cancel, "cancel_weight", CANCEL.get(lang)) {
                *d = Draft::default();
                self.error = None;
                ui.more();
            }
        }
        let mut enter = false;
        let fields = [
            (22.0, 186.0, CODE, &mut d.code, Label::new("例如 kk", "例如 kk", "e.g. kk"), Label::new("小写字母，支持全拼和简拼", "小寫字母，支援全拼和簡拼", "Type full or abbreviated Pinyin in lowercase.")),
            (224.0, 242.0, WORD, &mut d.text, Label::new("例如 看看", "例如 看看", "e.g. 看看"), Label::new("按原词填写，英文区分大小写", "按原詞填寫，英文區分大小寫", "Use the exact candidate, including case.")),
            (482.0, 144.0, SCORE, &mut d.score, Label::new("例如 5 或 -1.5", "例如 5 或 -1.5", "e.g. 5 or -1.5"), Label::new("支持正数、负数和小数，0 表示不调整", "支援正數、負數和小數，0 表示不調整", "Positive or negative, including decimals. Zero has no effect.")),
        ];
        for (i, (x, w, label, value, placeholder, hint)) in fields.into_iter().enumerate() {
            let field = Area::new(a.x + x, a.y + 78.0, w, 40.0);
            ui.say(Area { y: a.y + 51.0, h: 20.0, ..field }, label.get(lang), Type::new(13.0), Align::Left, t.dim);
            let key = id("weight_field", i);
            enter |= if i == 1 {
                ui.edit(key, field, value, placeholder.get(lang))
            } else {
                ui.edit_ascii(key, field, value, placeholder.get(lang))
            };
            ui.hint(field, hint.get(lang));
        }
        let save = Area::new(a.x + 642.0, a.y + 78.0, 136.0, 40.0);
        let touch = ui.touch(id("save_weight", 0), save);
        let (icon, label) = if editing {
            (Icon::Check, Label::new("保存修改", "儲存修改", "Save"))
        } else {
            (Icon::Plus, Label::new("添加规则", "新增規則", "Add rule"))
        };
        ui.p.fill(save, 9.0, t.accent.mix(t.text, touch.warm * 0.1));
        ui.p.icon(icon, save.x + 30.0, save.y + 20.0, 18.0, t.on_accent);
        ui.say(Area { x: save.x + 23.0, w: save.w - 23.0, ..save }, label.get(lang), Type::bold(14.0), Align::Center, t.on_accent);
        ui.hint(save, Label::new("保存到 smart_pinyin.custom.yaml 并自动部署", "儲存到 smart_pinyin.custom.yaml 並自動部署", "Save to smart_pinyin.custom.yaml and redeploy.").get(lang));
        let note;
        let (message, color) = if let Some(error) = self.error {
            (error.get(lang), t.bad)
        } else if deploy_failed {
            (DEPLOY_FAILED.get(lang), t.bad)
        } else if let Some(notice) = self.notice {
            note = notice.text(lang);
            (note.as_str(), t.good)
        } else if !enabled {
            (Label::new("可先保存规则，启用 AI 拼音和 AI 选词后生效", "可先儲存規則，啟用 AI 拼音和 AI 選詞後生效", "Enable AI Pinyin and AI ranking to apply saved rules.").get(lang), t.dim)
        } else {
            (Label::new("只调整已有候选词，最终顺序仍会随上下文变化", "只調整已有候選詞，最終順序仍會隨上下文變化", "Applies to existing candidates only. Their order still depends on context.").get(lang), t.dim)
        };
        ui.p.icon(Icon::Info, a.x + 30.0, a.y + 146.0, 16.0, color);
        ui.say(Area::new(a.x + 46.0, a.y + 135.0, 730.0, 22.0), message, Type::new(12.5), Align::Left, color);
        if import.is_some() { import } else if preview { Some(Action::Preview) } else { (touch.clicked || enter).then_some(Action::Save) }
    }

    fn list(&mut self, ui: &mut Ui, lang: UiLang) -> Option<Action> {
        let t = ui.theme;
        let a = Area::new(PAGE.x, PAGE.y + 192.0, PAGE.w, PAGE.h - 192.0);
        card(ui, a);
        let saved = self.rules.as_ref()?;
        let rules = &saved.scores;
        let n = saved.placements.values().map(|p| p.pinned.len() + p.hidden.len()).sum::<usize>();
        for (i, (label, count)) in [
            (Label::new("分数调整", "分數調整", "Scores"), rules.len()),
            (Label::new("置顶与隐藏", "置頂與隱藏", "Pinned & hidden"), n),
        ].into_iter().enumerate() {
            let tab = Area::new(a.x + 18.0 + i as f32 * 156.0, a.y + 15.0, 151.0, 36.0);
            let touch = ui.touch(id("weight_tab", i), tab);
            let on = self.show_placements == (i == 1);
            ui.p.fill(tab, 8.0, t.soft.fade(if on { 1.0 } else { touch.warm * 0.55 }));
            let title = format!("{}  {count}", label.get(lang));
            ui.say(tab, &title, Type::bold(13.5), Align::Center, if on { t.accent } else { t.dim });
            ui.hint(tab, &title);
            if touch.clicked && !on {
                self.show_placements = i == 1;
                self.page = 0;
                ui.more();
            }
        }

        let search = Area::new(a.x + a.w - 282.0, a.y + 14.0, 260.0, 38.0);
        let hint = Label::new("搜索字母或候选词", "搜尋字母或候選詞", "Search letters or candidates");
        let previous = self.search.clone();
        ui.edit(id("weight_search", 0), search, &mut self.search, hint.get(lang));
        ui.hint(search, hint.get(lang));
        if self.search != previous {
            self.page = 0;
        }
        let query = self.search.trim();
        let mut entries = Vec::new();
        if self.show_placements {
            for (code, p) in &saved.placements {
                for (i, word) in p.pinned.iter().chain(&p.hidden).enumerate() {
                    if query.is_empty() || code.contains(query) || word.contains(query) {
                        entries.push((code, word, (i < p.pinned.len()).then_some(i + 1)));
                    }
                }
            }
            entries.sort_by_key(|e| e.0);
        }
        let filtered = || rules.iter().filter(|(c, w, _)| query.is_empty() || c.contains(query) || w.contains(query));
        let total = if self.show_placements { entries.len() } else { filtered().count() };
        let pages = total.div_ceil(ROWS).max(1);
        if ui.input.inside && a.has(ui.input.x, ui.input.y) && ui.input.wheel != 0.0 {
            self.page = self.page.saturating_add_signed(ui.input.wheel.signum() as isize);
        }
        self.page = self.page.min(pages - 1);

        let head = Area::new(a.x + 14.0, a.y + 66.0, a.w - 28.0, 36.0);
        ui.p.fill(head, 8.0, t.back);
        let actions = Label::new("操作", "操作", "Actions");
        let kind = if self.show_placements { Label::new("状态", "狀態", "Status") } else { SCORE };
        for (x, w, label, align) in [
            (32.0, 180.0, CODE, Align::Left), (224.0, 236.0, WORD, Align::Left),
            (474.0, 178.0, kind, Align::Center), (686.0, 88.0, actions, Align::Center),
        ] {
            ui.say(Area::new(a.x + x, head.y, w, head.h), label.get(lang), Type::new(12.5), align, t.dim);
        }
        let mut action = None;
        for (i, (code, word, rank)) in entries.into_iter().skip(self.page * ROWS).take(ROWS).enumerate() {
            let y = a.y + 106.0 + 51.0 * i as f32;
            if i > 0 {
                ui.p.fill(Area::new(a.x + 24.0, y - 1.0, a.w - 48.0, 1.0), 0.0, t.line.fade(0.7));
            }
            for (x, w, label, font) in [
                (32.0, 172.0, code, Type::new(15.0)), (224.0, 232.0, word, Type::bold(15.0)),
            ] {
                let field = Area::new(a.x + x, y, w, 50.0);
                ui.p.text(field, label, font, Align::Left, t.text);
                ui.hint(field, label);
            }
            let (status, remove, color) = if let Some(rank) = rank {
                (format!("{} {rank}", Label::new("置顶", "置頂", "Pinned").get(lang)), UNPIN, t.accent)
            } else {
                (Label::new("已隐藏", "已隱藏", "Hidden").get(lang).into(), RESTORE, t.dim)
            };
            let badge = Area::new(a.x + 512.0, y + 10.0, 102.0, 30.0);
            ui.p.fill(badge, 8.0, t.card.mix(color, if t.dark { 0.22 } else { 0.09 }));
            ui.p.text(badge, &status, Type::bold(13.0), Align::Center, color);
            let name = format!("clear_placement:{code}:{word}");
            if link(ui, Area::new(a.x + 686.0, y + 7.0, 88.0, 36.0), &name, remove.get(lang)) {
                action = Some(Action::ClearPlacement(code.clone(), word.clone()));
            }
        }
        for (i, rule) in filtered().skip(self.page * ROWS).take(if self.show_placements { 0 } else { ROWS }).enumerate() {
            let y = a.y + 106.0 + 51.0 * i as f32;
            let row = Area::new(head.x, y, head.w, 50.0);
            let selected = self.draft.original.as_ref().is_some_and(|(k, w)| k == &rule.0 && w == &rule.1);
            if selected {
                ui.p.fill(row, 8.0, t.soft);
            } else if i > 0 {
                ui.p.fill(Area::new(a.x + 24.0, y - 1.0, a.w - 48.0, 1.0), 0.0, t.line.fade(0.7));
            }
            let letters = Area::new(a.x + 32.0, y, 172.0, row.h);
            let word = Area::new(a.x + 224.0, y, 232.0, row.h);
            ui.p.text(letters, &rule.0, Type::new(15.0), Align::Left, t.text);
            ui.p.text(word, &rule.1, Type::bold(15.0), Align::Left, t.text);
            ui.hint(letters, &rule.0);
            ui.hint(word, &rule.1);
            let score = format!("{:+}", rule.2);
            let color = if rule.2 > 0.0 { t.accent } else if rule.2 < 0.0 { t.bad } else { t.dim };
            let badge = Area::new(a.x + 522.0, y + 10.0, 82.0, 30.0);
            ui.p.fill(badge, 8.0, t.card.mix(color, if t.dark { 0.22 } else { 0.09 }));
            ui.p.text(badge, &score, Type::bold(14.0), Align::Center, color);
            ui.hint(badge, &score);
            // Repeating Delete must not act on the next rule that moves into this row.
            let row_id = format!("weight_row:{}:{}", rule.0, rule.1);
            for (j, (x, icon, hint)) in [
                (480.0, Icon::Minus, Label::new("减 1 分", "減 1 分", "Subtract 1 point")),
                (612.0, Icon::Plus, Label::new("加 1 分", "加 1 分", "Add 1 point")),
                (690.0, Icon::Pencil, EDIT),
                (736.0, Icon::Trash, REMOVE),
            ].into_iter().enumerate() {
                let b = Area::new(a.x + x, y + 8.0, 34.0, 34.0);
                if icon_button(ui, id(&row_id, j), b, icon, hint.get(lang), j == 3) {
                    action = Some(match j {
                        0 => Action::Step(rule.clone(), -1.0),
                        1 => Action::Step(rule.clone(), 1.0),
                        2 => Action::Edit(rule.clone()),
                        _ => Action::Delete(rule.clone()),
                    });
                }
            }
        }
        if total == 0 {
            let no_rules = if self.show_placements { n == 0 } else { rules.is_empty() };
            let empty = if no_rules {
                Label::new("还没有规则", "還沒有規則", "No saved rules")
            } else {
                Label::new("没有匹配的规则", "沒有符合的規則", "No matching rules")
            };
            ui.p.icon(Icon::Layers, a.center().0, a.y + 180.0, 36.0, t.faint);
            ui.say(Area { y: a.y + 210.0, h: 24.0, ..a }, empty.get(lang), Type::bold(15.0), Align::Center, t.dim);
            let b = Area::new(a.center().0 - 130.0, a.y + 242.0, 260.0, 34.0);
            if no_rules && self.show_placements {
                if link(ui, b, "placement_example", Label::new("去预览页置顶或隐藏候选", "去預覽頁置頂或隱藏候選", "Pin or hide in preview").get(lang)) {
                    action = Some(Action::Preview);
                }
            } else if no_rules {
                if link(ui, b, "weight_example", EXAMPLE.get(lang)) {
                    self.draft = Draft { code: "kk".into(), text: "看看".into(), score: "+5".into(), ..Default::default() };
                    self.error = None;
                    ui.more();
                }
            } else if link(ui, b, "weight_clear", Label::new("清空搜索", "清空搜尋", "Clear search").get(lang)) {
                self.search.clear();
                ui.more();
            }
        }
        let footer = a.y + a.h - 44.0;
        if self.removed.is_some() {
            let undo = Label::new("已删除，撤销", "已刪除，復原", "Rule deleted. Undo");
            if link(ui, Area::new(a.x + 16.0, footer, 144.0, 32.0), "weight_undo", undo.get(lang)) {
                action = Some(Action::Undo);
            }
        }
        if pages > 1 {
            let pos = Area::new(a.x + a.w - 138.0, footer, 86.0, 32.0);
            ui.p.text(pos, &format!("{} / {pages}", self.page + 1), Type::new(13.0), Align::Center, t.dim);
            let prev = Label::new("上一页", "上一頁", "Previous page");
            let next = Label::new("下一页", "下一頁", "Next page");
            for (j, (x, icon, hint, target)) in [
                (pos.x - 32.0, Icon::ChevronLeft, prev, self.page.saturating_sub(1)),
                (pos.x + pos.w, Icon::ChevronRight, next, (self.page + 1).min(pages - 1)),
            ].into_iter().enumerate() {
                let b = Area::new(x, footer, 32.0, 32.0);
                if target == self.page {
                    ui.p.icon(icon, x + 16.0, footer + 16.0, 17.0, t.faint);
                } else if icon_button(ui, id("weight_pager", j), b, icon, hint.get(lang), false) {
                    self.page = target;
                    ui.more();
                }
            }
        }
        action
    }
}

const DEPLOY_FAILED: Label = Label::new("配置已保存，部署失败。请检查方案后重新部署", "設定已儲存，部署失敗。請檢查方案後重新部署", "Saved, but deployment failed. Check your schema and redeploy.");

fn link(ui: &mut Ui, a: Area, name: &str, label: &str) -> bool {
    let touch = ui.touch(id(name, 0), a);
    ui.p.fill(a, 8.0, ui.theme.soft.fade(touch.warm));
    ui.say(a, label, Type::new(13.0), Align::Center, ui.theme.accent);
    ui.hint(a, label);
    touch.clicked
}

fn icon_button(ui: &mut Ui, key: u64, a: Area, icon: Icon, hint: &str, danger: bool) -> bool {
    let t = ui.theme;
    let touch = ui.touch(key, a);
    let color = if danger { t.bad } else { t.accent };
    ui.p.fill(a, 8.0, color.fade(touch.warm * 0.12));
    let (x, y) = a.center();
    ui.p.icon(icon, x, y, 17.0, t.dim.mix(color, touch.warm));
    ui.hint(a, hint);
    touch.clicked
}
