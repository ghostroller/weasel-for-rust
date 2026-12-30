// SPDX-FileCopyrightText: 2026 jonathannzhao
// SPDX-License-Identifier: GPL-3.0-only
//! Preview the engine's unadjusted scores. Only the ranking strip moves while typing:
//! a field and its +/- buttons always stay under the user's caret or mouse.
use super::*;
use std::sync::mpsc::{self, Receiver, TryRecvError};

const PER_PAGE: usize = 6;
const STRIP: usize = 5;
const QUERY: Label = Label::new("小写字母，支持全拼和简拼，最多 40 个字母", "小寫字母，支援全拼和簡拼，最多 40 個字母", "Full or abbreviated Pinyin, up to 40 lowercase letters.");
const OFFLINE: Label = Label::new("未能读取候选词，请检查输入法服务后重试", "未能讀取候選詞，請檢查輸入法服務後重試", "Could not load candidates. Check the input service and retry.");
const INVALID: Label = Label::new("请填写有效分数，例如 5 或 -1.5", "請填寫有效分數，例如 5 或 -1.5", "Enter a valid score such as 5 or -1.5.");
const MANAGE: Label = Label::new("管理规则", "管理規則", "Manage rules");
const RAW: Label = Label::new("原始分", "原始分", "Base score");
const FINAL: Label = Label::new("调整后", "調整後", "New score");
const ORDER: Label = Label::new("预览名次", "預覽名次", "New rank");
const SAVE: Label = Label::new("保存调整", "儲存調整", "Save changes");

struct Row {
    word: String,
    raw: f32,
    saved: f32,
    draft: String,
}

fn signed(score: f32) -> String {
    if score == 0.0 { "0".into() } else { format!("{score:+}") }
}

impl Row {
    fn changed(&self) -> bool {
        parse_score(&self.draft) != Some(self.saved)
    }

    fn score(&self) -> f32 {
        self.raw + parse_score(&self.draft).unwrap_or(self.saved)
    }
}

struct Results {
    code: String,
    total: usize,
    rows: Vec<Row>,
    page: usize,
    strip: usize,
}

type Drafts = HashMap<String, HashMap<String, (f32, String)>>;

impl Results {
    fn read(code: &str, reply: &str, rules: &[Rule], drafts: &mut Drafts) -> Result<Self, Label> {
        let mut lines = reply.lines();
        let header = lines.next().ok_or(OFFLINE)?;
        if header == "disabled" {
            return Err(Label::new("请先启用 AI 拼音和 AI 选词，再刷新预览", "請先啟用 AI 拼音和 AI 選詞，再重新整理預覽", "Enable AI Pinyin and AI ranking, then refresh."));
        }
        let total = header.strip_prefix("weights\t").and_then(|n| n.parse::<usize>().ok()).ok_or(OFFLINE)?;
        let saved: HashMap<_, _> = rules.iter().filter(|r| r.0 == code).map(|r| (r.1.as_str(), r.2)).collect();
        let mut rows = Vec::new();
        for line in lines {
            let (word, raw) = line.split_once('\t').ok_or(OFFLINE)?;
            let raw = parse_score(raw).ok_or(OFFLINE)?;
            if !valid_text(word) || rows.len() >= total {
                return Err(OFFLINE);
            }
            let saved = saved.get(word).copied().unwrap_or_default();
            rows.push(Row { word: word.into(), raw, saved, draft: signed(saved) });
        }
        if rows.is_empty() {
            return Err(Label::new("没有可评分的候选词，试试其他输入", "沒有可評分的候選詞，試試其他輸入", "No scored candidates. Try different letters."));
        }
        // A later manual change takes precedence over an older unsaved preview.
        if let Some(changes) = drafts.get_mut(code) {
            for row in &mut rows {
                if let Some((old, draft)) = changes.remove(&row.word) && row.saved == old {
                    row.draft = draft;
                }
            }
        }
        Ok(Self { code: code.into(), total, rows, page: 0, strip: 0 })
    }

    fn order(&self) -> Vec<usize> {
        // Parse once per row. Keep the engine's order for ties, including
        // scores that look identical when rounded for display.
        let scores: Vec<_> = self.rows.iter().map(Row::score).collect();
        let mut order: Vec<_> = (0..self.rows.len()).collect();
        order.sort_by(|&a, &b| scores[b].total_cmp(&scores[a]));
        order
    }

    fn changes(&self) -> Result<Vec<(&str, f32)>, Label> {
        self.rows.iter().filter(|row| row.changed()).map(|r| Ok((r.word.as_str(), parse_score(&r.draft).ok_or(INVALID)?))).collect()
    }

    fn reset(&mut self) {
        for row in &mut self.rows {
            row.draft = signed(row.saved);
        }
        self.strip = 0;
    }
}

#[derive(Default)]
enum Query {
    #[default]
    Idle,
    Delay(f64),
    Waiting(Receiver<Option<String>>),
    Ready(Results),
    Failed(Label),
}

#[derive(Default)]
pub(super) struct Preview {
    started: bool,
    code: String,
    query: Query,
    drafts: Drafts,
    saved: bool,
}

impl Preview {
    pub(super) fn refresh(&mut self) {
        if let Query::Ready(results) = std::mem::take(&mut self.query) {
            for row in results.rows.into_iter().filter(Row::changed) {
                self.drafts.entry(results.code.clone()).or_default().insert(row.word, (row.saved, row.draft));
            }
        }
        self.saved = false;
    }

    pub(super) fn cancel(&mut self) -> bool {
        if let Query::Ready(results) = &mut self.query && results.rows.iter().any(Row::changed) {
            results.reset();
        } else if !self.code.is_empty() {
            self.refresh();
            self.code.clear();
        } else {
            return false;
        }
        true
    }

    pub(super) fn save(&mut self, control: &mut Control) -> Result<(), Label> {
        if let Query::Ready(results) = &mut self.query {
            control.set_weights(&results.code, &results.changes()?).map_err(failure)?;
            for row in &mut results.rows {
                row.saved = parse_score(&row.draft).unwrap_or(row.saved);
            }
            results.reset();
            self.saved = true;
        }
        Ok(())
    }

    fn poll(&mut self, ui: &mut Ui, work: &Work, rules: &[Rule]) {
        let code = self.code.trim();
        if code.is_empty() {
            return;
        }
        if !valid_code(code) || code.len() > 40 {
            self.query = Query::Failed(QUERY);
            return;
        }
        if matches!(self.query, Query::Idle) {
            self.query = Query::Delay(ui.now + 0.15);
        }
        if let Query::Delay(due) = self.query {
            if ui.now < due {
                ui.after((due - ui.now) as f32);
                return;
            }
            let (send, receive) = mpsc::channel();
            work.add(Job::Candidates(code.into(), send));
            self.query = Query::Waiting(receive);
        }
        if let Query::Waiting(reply) = &self.query {
            self.query = match reply.try_recv() {
                Err(TryRecvError::Empty) => return ui.after(0.04),
                Ok(Some(text)) => match Results::read(code, &text, rules, &mut self.drafts) {
                    Ok(results) => Query::Ready(results),
                    Err(message) => Query::Failed(message),
                },
                _ => Query::Failed(OFFLINE),
            };
        }
    }

    pub(super) fn draw(&mut self, ui: &mut Ui, lang: UiLang, work: &Work, rules: &[Rule], error: Option<Label>) -> Option<Action> {
        let t = ui.theme;
        card(ui, Area { h: 130.0, ..PAGE });
        let body = Area::new(PAGE.x, 246.0, PAGE.w, 454.0);
        card(ui, body);
        if !self.started {
            self.started = true;
            if let Some(rule) = rules.first() {
                self.code.clone_from(&rule.0);
            }
        }
        let label = |y| Area::new(136.0, y, 82.0, 40.0);
        ui.say(label(116.0), CODE.get(lang), Type::bold(14.0), Align::Left, t.text);
        let field = Area::new(220.0, 116.0, 215.0, 40.0);
        let before = self.code.clone();
        let enter = ui.edit_ascii(id("preview_letters", 0), field, &mut self.code, Label::new("例如 kk", "例如 kk", "e.g. kk").get(lang));
        ui.hint(field, QUERY.get(lang));
        let refresh = icon_button(ui, id("preview_refresh", 0), Area::new(443.0, 118.0, 36.0, 36.0), Icon::RefreshCw,
            Label::new("重新读取候选词和原始分", "重新讀取候選詞和原始分", "Refresh candidates and base scores").get(lang), false);
        if before != self.code || enter || refresh {
            self.refresh();
        }
        let manage = Area::new(759.0, 116.0, 133.0, 40.0);
        let touch = ui.touch(id("manage_weights", 0), manage);
        ui.p.fill(manage, 9.0, t.soft.mix(t.accent, touch.warm * 0.12));
        ui.say(manage, MANAGE.get(lang), Type::bold(14.0), Align::Center, t.accent);
        ui.hint(manage, Label::new("手动添加、编辑或删除已保存的规则", "手動新增、編輯或刪除已儲存的規則", "Add, edit or delete saved rules manually.").get(lang));
        if touch.clicked {
            return Some(Action::Manage);
        }
        self.poll(ui, work, rules);
        let live = Label::new("实时排序", "即時排序", "Preview");
        ui.say(label(174.0), live.get(lang), Type::bold(14.0), Align::Left, t.text);
        let heads = [
            (176.0, 130.0, WORD, Align::Left), (320.0, 120.0, RAW, Align::Center),
            (466.0, 208.0, SCORE, Align::Center), (682.0, 100.0, FINAL, Align::Center), (790.0, 100.0, ORDER, Align::Center),
        ];
        ui.p.fill(Area::new(128.0, 260.0, 772.0, 38.0), 8.0, t.back);
        for (x, w, title, align) in heads {
            ui.say(Area::new(x, 260.0, w, 38.0), title.get(lang), Type::new(13.0), align, t.dim);
        }
        ui.p.fill(Area::new(136.0, 619.0, 756.0, 1.0), 0.0, t.line);

        if let Query::Ready(results) = &mut self.query {
            let count = if results.total > results.rows.len() {
                format!("{} / {}", results.rows.len(), results.total)
            } else {
                results.total.to_string()
            };
            let title = Label::new("个候选词 · 无前文", "個候選詞 · 無前文", "candidates · No prior text");
            let count_box = Area::new(492.0, 116.0, 250.0, 40.0);
            ui.p.text(count_box, &format!("{count} {}", title.get(lang)), Type::new(13.0), Align::Left, t.dim);
            if results.total > results.rows.len() {
                ui.hint(count_box, Label::new("仅预览返回的部分候选词", "僅預覽傳回的部分候選詞", "Only the returned candidates are previewed.").get(lang));
            }
            results.table(ui, lang);
            let dirty = results.rows.iter().any(Row::changed);
            let valid = results.rows.iter().all(|r| parse_score(&r.draft).is_some());
            self.saved &= !dirty;
            let (tip, color) = if !valid {
                (INVALID, t.bad)
            } else if let Some(error) = error {
                (error, t.bad)
            } else if dirty {
                (Label::new("仅预览，保存后生效。填 0 可移除加减分", "僅預覽，儲存後生效。填 0 可移除加減分", "Preview only. Save to apply. Set to 0 to remove."), t.dim)
            } else if self.saved {
                (Label::new("调整已保存", "調整已儲存", "Changes saved"), t.good)
            } else {
                (Label::new("按原始分排列。输入分数或点 − / + 调整", "按原始分排列。輸入分數或點 − / + 調整", "In base order. Type a score or use − / +."), t.dim)
            };
            ui.say(Area::new(304.0, 643.0, 340.0, 40.0), tip.get(lang), Type::new(12.5), Align::Left, color);
            if dirty && link(ui, Area::new(648.0, 643.0, 86.0, 40.0), "preview_reset", Label::new("撤销调整", "復原調整", "Revert").get(lang)) {
                results.reset();
                ui.more();
            } else if save_button(ui, lang, dirty && valid) {
                return Some(Action::Apply);
            }
        } else {
            let message = match self.query {
                Query::Idle => Label::new("输入字母，查看候选词和原始分", "輸入字母，查看候選詞和原始分", "Type letters to see candidates and their base scores."),
                Query::Failed(message) => message,
                _ => Label::new("正在读取候选词…", "正在讀取候選詞…", "Loading candidates…"),
            };
            ui.p.text(Area::new(220.0, 174.0, 650.0, 40.0), "—", Type::new(16.0), Align::Left, t.faint);
            ui.p.icon(Icon::Layers, body.center().0, 402.0, 36.0, t.faint);
            ui.say(Area { y: 434.0, h: 28.0, ..body }, message.get(lang), Type::bold(15.0), Align::Center, t.dim);
            if matches!(self.query, Query::Idle) && link(ui, Area::new(413.0, 474.0, 202.0, 34.0), "preview_example", Label::new("试试输入 kk", "試試輸入 kk", "Try kk").get(lang)) {
                self.code = "kk".into();
                ui.more();
            }
            let info = Label::new("原始分不含手动加减分。预览时不带前文，实际顺序会随上下文变化", "原始分不含手動加減分。預覽時不帶前文，實際順序會隨上下文變化", "Base scores exclude manual adjustments. Predictions here use no preceding text.");
            ui.say(Area::new(136.0, 643.0, 600.0, 40.0), info.get(lang), Type::new(12.5), Align::Left, t.dim);
            save_button(ui, lang, false);
        }
        None
    }
}

fn save_button(ui: &mut Ui, lang: UiLang, enabled: bool) -> bool {
    let t = ui.theme;
    let a = Area::new(746.0, 643.0, 146.0, 40.0);
    let touch = enabled.then(|| ui.touch(id("preview_save", 0), a));
    ui.p.fill(a, 9.0, touch.as_ref().map_or(t.back, |v| t.accent.mix(t.text, v.warm * 0.1)));
    ui.say(a, SAVE.get(lang), Type::bold(14.0), Align::Center, if enabled { t.on_accent } else { t.dim });
    ui.hint(a, Label::new("保存到 smart_pinyin.custom.yaml 并自动部署", "儲存到 smart_pinyin.custom.yaml 並自動部署", "Save to smart_pinyin.custom.yaml and redeploy.").get(lang));
    touch.is_some_and(|v| v.clicked)
}

impl Results {
    fn table(&mut self, ui: &mut Ui, lang: UiLang) {
        let t = ui.theme;
        let pages = self.rows.len().div_ceil(PER_PAGE);
        if ui.input.inside && Area::new(128.0, 300.0, 772.0, 315.0).has(ui.input.x, ui.input.y) && ui.input.wheel != 0.0 {
            self.page = self.page.saturating_add_signed(ui.input.wheel.signum() as isize).min(pages - 1);
        }
        let start = self.page * PER_PAGE;
        for (i, row) in self.rows.iter_mut().enumerate().skip(start).take(PER_PAGE) {
            let y = 306.0 + (i - start) as f32 * 50.0;
            if i != start {
                ui.p.fill(Area::new(136.0, y, 756.0, 1.0), 0.0, t.line.fade(0.7));
            }
            let number = Area::new(137.0, y, 30.0, 50.0);
            let word = Area::new(176.0, y, 143.0, 50.0);
            ui.p.text(number, &(i + 1).to_string(), Type::new(12.5), Align::Left, t.dim);
            ui.p.text(word, &row.word, Type::bold(16.0), Align::Left, t.text);
            ui.hint(word, &row.word);
            let base = Area::new(320.0, y, 120.0, 50.0);
            ui.p.text(base, &format!("{:.3}", row.raw), Type::new(14.0), Align::Center, t.dim);
            ui.hint(base, &row.raw.to_string());
            let name = format!("adjust:{}:{}", self.code, row.word);
            let a = Area::new(516.0, y + 7.0, 108.0, 36.0);
            let before = row.draft.clone();
            ui.edit_ascii(id(&name, 0), a, &mut row.draft, "0");
            ui.hint(a, Label::new("支持正数、负数和小数。填 0 可移除调整", "支援正數、負數和小數。填 0 可移除調整", "Enter a signed number. Use 0 to remove the adjustment.").get(lang));
            for (j, (x, icon, hint, step)) in [
                (474.0, Icon::Minus, Label::new("减 1 分", "減 1 分", "Subtract 1 point"), -1.0),
                (632.0, Icon::Plus, Label::new("加 1 分", "加 1 分", "Add 1 point"), 1.0),
            ].into_iter().enumerate() {
                if icon_button(ui, id(&name, j + 1), Area::new(x, y + 7.0, 36.0, 36.0), icon, hint.get(lang), false) {
                    row.draft = signed(parse_score(&row.draft).unwrap_or(row.saved) + step);
                }
            }
            if row.draft != before {
                self.strip = 0;
                ui.more();
            }
            let score = Area::new(682.0, y, 100.0, 50.0);
            if let Some(delta) = parse_score(&row.draft) {
                let color = if delta > 0.0 { t.accent } else if delta < 0.0 { t.bad } else { t.text };
                ui.p.text(score, &format!("{:.3}", row.score()), Type { size: 14.0, bold: delta != 0.0 }, Align::Center, color);
                ui.hint(score, &row.score().to_string());
            } else {
                ui.p.stroke(a, 8.0, 1.5, t.bad);
                ui.p.text(score, "—", Type::new(14.0), Align::Center, t.bad);
            }
        }

        let order = self.order();
        for (rank, &index) in order.iter().enumerate() {
            if (start..start + PER_PAGE).contains(&index) {
                let box_ = Area::new(808.0, 316.0 + (index - start) as f32 * 50.0, 64.0, 30.0);
                let (arrow, color) = if rank < index { ("↑ ", t.good) } else if rank > index { ("↓ ", t.bad) } else { ("", t.dim) };
                if rank != index {
                    ui.p.fill(box_, 8.0, t.card.mix(color, if t.dark { 0.2 } else { 0.09 }));
                }
                ui.p.text(box_, &format!("{arrow}{}", rank + 1), Type::bold(14.0), Align::Center, color);
            }
        }
        for (slot, &index) in order.iter().skip(self.strip * STRIP).take(STRIP).enumerate() {
            let position = self.strip * STRIP + slot;
            let a = Area::new(220.0 + slot as f32 * 118.0, 173.0, 110.0, 42.0);
            let row = &self.rows[index];
            let hit = ui.touch(id("preview_result", index), a);
            let top = position == 0;
            ui.p.fill(a, 9.0, if top { t.accent } else { t.back.mix(t.soft, hit.warm) });
            let digit = Area { x: a.x + 5.0, w: 29.0, ..a };
            let word = Area { x: a.x + 35.0, w: a.w - 42.0, ..a };
            ui.p.text(digit, &(position + 1).to_string(), Type::new(12.0), Align::Center, if top { t.on_accent } else { t.dim });
            ui.p.text(word, &row.word, Type::bold(15.0), Align::Left, if top { t.on_accent } else { t.text });
            ui.hint(a, &format!("{}  ·  {}", row.word, Label::new("定位到候选词", "定位到候選詞", "Go to candidate").get(lang)));
            if hit.clicked {
                self.page = index / PER_PAGE;
                ui.more();
            }
        }
        pager(ui, lang, "sorted_pager", &mut self.strip, order.len().div_ceil(STRIP), Area::new(820.0, 177.0, 72.0, 34.0));
        let a = Area::new(136.0, 646.0, 150.0, 34.0);
        ui.p.text(a, &format!("{} / {pages}", self.page + 1), Type::new(13.0), Align::Center, t.dim);
        pager(ui, lang, "raw_pager", &mut self.page, pages, a);
    }
}

fn pager(ui: &mut Ui, lang: UiLang, name: &str, page: &mut usize, pages: usize, a: Area) {
    for (j, (x, icon, hint, next)) in [
        (a.x, Icon::ChevronLeft, Label::new("上一页", "上一頁", "Previous page"), page.saturating_sub(1)),
        (a.x + a.w - 34.0, Icon::ChevronRight, Label::new("下一页", "下一頁", "Next page"), (*page + 1).min(pages - 1)),
    ].into_iter().enumerate() {
        if *page == next {
            ui.p.icon(icon, x + 17.0, a.y + 17.0, 17.0, ui.theme.faint);
        } else if icon_button(ui, id(name, j), Area { x, w: 34.0, ..a }, icon, hint.get(lang), false) {
            *page = next;
            ui.more();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const REPLY: &str = "weights\t3\nKK\t-5\nkk\t-6\n看看\t-7\n";

    #[test]
    fn drafts_replace_saved_scores_and_do_not_reorder_the_fields() {
        let rules = [("kk".into(), "看看".into(), 5.0), ("kan".into(), "KK".into(), 9.0)];
        let mut r = Results::read("kk", REPLY, &rules, &mut Drafts::new()).unwrap();
        assert_eq!((r.rows[2].raw, r.rows[2].score()), (-7.0, -2.0));
        assert_eq!(r.order(), [2, 0, 1]);
        assert!(r.changes().unwrap().is_empty());
        r.rows[2].draft = "0".into();
        r.rows[0].draft = "-1.5".into();
        assert_eq!(r.order(), [1, 0, 2]);
        assert_eq!(r.changes().unwrap(), [("KK", -1.5), ("看看", 0.0)]);
        r.rows[0].draft = "-".into();
        assert!(r.changes().is_err());
        assert_eq!(r.rows[0].draft, "-");
        r.reset();
        assert_eq!(r.order(), [2, 0, 1]);
        assert_eq!(r.rows[2].draft, "+5");
    }

    #[test]
    fn ties_keep_engine_order_and_rounding_never_decides() {
        let mut r = Results::read("kk", REPLY, &[], &mut Drafts::new()).unwrap();
        r.rows[2].draft = "2".into();
        assert_eq!(r.order(), [0, 2, 1]);
        r.rows[2].draft = "2.0001".into();
        assert_eq!(r.order(), [2, 0, 1]);
    }

    #[test]
    fn typing_again_drops_late_replies_and_keeps_each_inputs_edits_separate() {
        let (tx, rx) = mpsc::channel();
        let mut preview = Preview { code: "k".into(), query: Query::Waiting(rx), ..Default::default() };
        preview.refresh();
        assert!(tx.send(Some(REPLY.into())).is_err());
        let mut kk = Results::read("kk", REPLY, &[], &mut preview.drafts).unwrap();
        kk.rows[0].draft = "-2".into();
        preview.query = Query::Ready(kk);
        preview.refresh();
        let other = Results::read("kkan", REPLY, &[], &mut preview.drafts).unwrap();
        assert!(other.changes().unwrap().is_empty());
        let kk = Results::read("kk", REPLY, &[], &mut preview.drafts).unwrap();
        assert_eq!(kk.changes().unwrap(), [("KK", -2.0)]);
        preview.query = Query::Ready(kk);
        preview.refresh();
        let after_manual_edit = [("kk".into(), "KK".into(), 3.0)];
        let kk = Results::read("kk", REPLY, &after_manual_edit, &mut preview.drafts).unwrap();
        assert!(kk.changes().unwrap().is_empty());
        assert_eq!(kk.rows[0].draft, "+3");
    }

    #[test]
    fn failed_or_unsupported_queries_never_offer_edits() {
        for text in ["", "disabled\n", "weights\t0\n", "weights\t1\nkk\tNaN\n", "weights\t1\nkk"] {
            assert!(Results::read("kk", text, &[], &mut Drafts::new()).is_err());
        }
    }
}
