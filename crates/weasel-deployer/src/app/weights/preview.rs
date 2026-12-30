// SPDX-FileCopyrightText: 2026 jonathannzhao
// SPDX-License-Identifier: GPL-3.0-only
//! Preview the final merged candidates. Only the ranking strip moves while editing:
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

const PENDING: Label = Label::new("正在更新排序…", "正在更新排序…", "Updating preview…");
const NO_ROWS: Label = Label::new("没有候选词，试试其他输入", "沒有候選詞，試試其他輸入", "No candidates. Try different letters.");
const TOO_LARGE: Label = Label::new("当前输入的规则过多，请先在管理规则中精简", "目前輸入的規則過多，請先在管理規則中精簡", "Too many rules for this input. Remove some saved rules first.");

struct Score {
    saved: f32,
    draft: String,
}

fn signed(score: f32) -> String {
    if score == 0.0 { "0".into() } else { format!("{score:+}") }
}

impl Score {
    fn new(saved: f32) -> Self {
        Self { saved, draft: signed(saved) }
    }

    fn changed(&self) -> bool {
        parse_score(&self.draft) != Some(self.saved)
    }
}

/// Keep edits even if a new engine response no longer contains that row.
/// A change in Manage rules supersedes an older unsaved edit of the same value.
#[derive(Default)]
struct Edits {
    scores: std::collections::BTreeMap<String, Score>,
    original: Placement,
    placement: Placement,
}

impl Edits {
    fn open(&mut self, code: &str, rules: &Rules) {
        self.merge_placements(rules.placements.get(code).cloned().unwrap_or_default());
        let mut saved = std::collections::BTreeMap::new();
        for (c, word, score) in &rules.scores {
            if c == code {
                saved.insert(word.clone(), Score::new(*score));
            }
        }
        for (word, edit) in std::mem::take(&mut self.scores) {
            if edit.changed() && saved.get(&word).map_or(0.0, |s| s.saved) == edit.saved {
                saved.insert(word, edit);
            }
        }
        self.scores = saved;
    }

    /// Manage rules may remove a saved pin (or undo that removal) while the
    /// preview has unsaved changes. Only replace the words changed in Manage.
    fn merge_placements(&mut self, saved: Placement) {
        if self.original == saved {
            return;
        }
        if self.original == self.placement {
            self.placement.clone_from(&saved);
        } else {
            let changed = |word: &String| self.original.pinned.contains(word) != saved.pinned.contains(word)
                || self.original.hidden.contains(word) != saved.hidden.contains(word);
            for (draft, words) in [
                (&mut self.placement.pinned, &saved.pinned),
                (&mut self.placement.hidden, &saved.hidden),
            ] {
                draft.retain(|w| !changed(w));
                // Undo returns a word ahead of the next surviving saved pin.
                let mut at = draft.len();
                for word in words.iter().rev() {
                    if changed(word) {
                        draft.insert(at, word.clone());
                    } else if let Some(i) = draft.iter().position(|w| w == word) {
                        at = i;
                    }
                }
            }
        }
        self.original = saved;
    }

    fn query(&self, code: &str) -> Result<String, Label> {
        let mut scores = Vec::new();
        for (word, score) in &self.scores {
            let value = parse_score(&score.draft).ok_or(INVALID)?;
            if value != 0.0 {
                scores.push((word.clone(), value));
            }
        }
        rime_config::candidate_weights::rank_query(code, &scores, &self.placement).ok_or(TOO_LARGE)
    }

    fn toggle(&mut self, word: &str, pin: bool) {
        let p = &mut self.placement;
        let active = if pin { &p.pinned } else { &p.hidden }.iter().any(|w| w == word);
        p.pinned.retain(|w| w != word);
        p.hidden.retain(|w| w != word);
        if !active {
            if pin {
                p.pinned.insert(0, word.into());
            } else {
                p.hidden.push(word.into());
            }
        }
    }

    fn changed(&self) -> bool {
        self.original != self.placement || self.scores.values().any(Score::changed)
    }

    fn changes(&self) -> Result<Vec<(&str, f32)>, Label> {
        self.scores.iter().filter(|(_, s)| s.changed())
            .map(|(word, s)| Ok((word.as_str(), parse_score(&s.draft).ok_or(INVALID)?))).collect()
    }

    fn reset(&mut self) {
        for score in self.scores.values_mut() {
            score.draft = signed(score.saved);
        }
        self.placement.clone_from(&self.original);
    }
}

struct Row {
    word: String,
    raw: Option<f32>,
    rank: usize,
    initial: usize,
}

#[derive(Default)]
struct Results {
    truncated: bool,
    rows: Vec<Row>,
    order: Vec<usize>,
    page: usize,
    strip: usize,
}

impl Results {
    /// The server's rank is authoritative, including unscored custom phrases.
    /// A rank of zero is still editable but never appears in the candidate strip.
    fn update(&mut self, reply: &str) -> Result<(), Label> {
        let mut lines = reply.lines();
        let header = lines.next().ok_or(OFFLINE)?;
        if header == "disabled" {
            return Err(Label::new("请先启用 AI 拼音和 AI 选词，再刷新预览", "請先啟用 AI 拼音和 AI 選詞，再重新整理預覽", "Enable AI Pinyin and AI ranking, then refresh."));
        }
        let total = header.strip_prefix("rank\t").and_then(|n| n.parse::<usize>().ok()).ok_or(OFFLINE)?;
        let mut incoming = Vec::new();
        let mut indices = HashMap::new();
        let mut ranks = std::collections::HashSet::new();
        for line in lines {
            let (word, rest) = line.split_once('\t').ok_or(OFFLINE)?;
            let (score, rank) = rest.split_once('\t').ok_or(OFFLINE)?;
            let raw = if score.is_empty() { None } else { Some(parse_score(score).ok_or(OFFLINE)?) };
            let rank = rank.parse::<usize>().map_err(|_| OFFLINE)?;
            if !valid_text(word) || incoming.len() >= total || indices.insert(word, incoming.len()).is_some()
                || (rank != 0 && !ranks.insert(rank)) {
                return Err(OFFLINE);
            }
            incoming.push(Some(Row { word: word.into(), raw, rank, initial: rank }));
        }
        if incoming.is_empty() && self.rows.is_empty() {
            return Err(NO_ROWS);
        }
        // Never move the field under the caret or reassign a held button.
        self.truncated = incoming.len() < total;
        for row in &mut self.rows {
            if let Some(&i) = indices.get(row.word.as_str()) {
                let fresh = incoming[i].take().unwrap();
                row.rank = fresh.rank;
                if fresh.raw.is_some() || fresh.rank != 0 {
                    row.raw = fresh.raw;
                }
            } else {
                row.rank = 0;
            }
        }
        self.rows.extend(incoming.into_iter().flatten());
        self.order = (0..self.rows.len()).filter(|&i| self.rows[i].rank != 0).collect();
        self.order.sort_unstable_by_key(|&i| self.rows[i].rank);
        self.strip = self.strip.min(self.order.len().saturating_sub(1) / STRIP);
        Ok(())
    }
}

#[derive(Default)]
enum Query {
    #[default]
    Idle,
    Delay(f64),
    Waiting(Receiver<Option<String>>),
    Ready,
    Failed(Label),
}

#[derive(Default)]
pub(super) struct Preview {
    started: bool,
    code: String,
    query: Query,
    results: Results,
    drafts: HashMap<String, Edits>,
    saved: bool,
}

impl Preview {
    pub(super) fn edits_placement(&self, code: &str) -> bool {
        self.drafts.get(code).is_some_and(|d| d.original != d.placement)
    }

    pub(super) fn refresh(&mut self) {
        self.query = Query::Idle;
        self.results = Results::default();
        self.saved = false;
        self.drafts.retain(|_, edits| edits.changed());
    }

    pub(super) fn cancel(&mut self) -> bool {
        if let Some(edits) = self.drafts.get_mut(self.code.trim()) && edits.changed() {
            edits.reset();
            self.results.strip = 0;
            self.query = Query::Delay(0.0);
        } else if !self.code.is_empty() {
            self.refresh();
            self.code.clear();
        } else {
            return false;
        }
        true
    }

    pub(super) fn save(&mut self, control: &mut Control) -> Result<(), Label> {
        let code = self.code.trim();
        if let Some(edits) = self.drafts.get_mut(code) {
            // Saving can win the race with a debounced request. Check the same
            // per-input transport limit before writing any changes.
            edits.query(code)?;
            control.set_ranking(code, &edits.changes()?, &edits.placement).map_err(failure)?;
            edits.original.clone_from(&edits.placement);
            for score in edits.scores.values_mut() {
                score.saved = parse_score(&score.draft).unwrap_or(score.saved);
            }
            edits.reset();
            self.saved = true;
        }
        Ok(())
    }

    fn poll(&mut self, ui: &mut Ui, work: &Work, rules: &Rules) {
        let code = self.code.trim();
        if code.is_empty() {
            return;
        }
        if !valid_code(code) || code.len() > 40 {
            self.query = Query::Failed(QUERY);
            return;
        }
        if matches!(self.query, Query::Idle) {
            self.drafts.entry(code.into()).or_default().open(code, rules);
            self.query = Query::Delay(ui.now + 0.15);
        }
        if let Query::Delay(due) = self.query {
            if ui.now < due {
                ui.after((due - ui.now) as f32);
                return;
            }
            let query = match self.drafts[code].query(code) {
                Ok(query) => query,
                Err(_) if self.results.rows.is_empty() && self.drafts[code].scores.values().any(|s| parse_score(&s.draft).is_none()) => {
                    // A partial number is still a draft. Fetch the rows so it
                    // can be fixed when switching back from another input.
                    let mut initial = Edits::default();
                    initial.open(code, rules);
                    let Ok(q) = initial.query(code) else {
                        self.query = Query::Failed(TOO_LARGE);
                        return;
                    };
                    q
                }
                Err(error) => {
                    self.query = Query::Failed(error);
                    return;
                }
            };
            let (send, receive) = mpsc::channel();
            work.add(Job::Candidates(query, send));
            self.query = Query::Waiting(receive);
        }
        if let Query::Waiting(reply) = &self.query {
            self.query = match reply.try_recv() {
                Err(TryRecvError::Empty) => return ui.after(0.025),
                Ok(Some(text)) => match self.results.update(&text) {
                    Ok(()) => Query::Ready,
                    Err(message) => Query::Failed(message),
                },
                _ => Query::Failed(OFFLINE),
            };
        }
    }

    pub(super) fn draw(&mut self, ui: &mut Ui, lang: UiLang, work: &Work, rules: &Rules, error: Option<Label>) -> Option<Action> {
        let t = ui.theme;
        card(ui, Area { h: 130.0, ..PAGE });
        let body = Area::new(PAGE.x, 246.0, PAGE.w, 454.0);
        card(ui, body);
        if !self.started {
            self.started = true;
            if let Some(code) = rules.scores.first().map(|r| &r.0).or_else(|| rules.placements.keys().min()) {
                self.code.clone_from(code);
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
            (172.0, 106.0, WORD, Align::Left), (280.0, 92.0, RAW, Align::Center),
            (376.0, 180.0, SCORE, Align::Center), (559.0, 92.0, FINAL, Align::Center),
            (654.0, 88.0, ORDER, Align::Center),
            (748.0, 147.0, Label::new("操作", "操作", "Actions"), Align::Center),
        ];
        ui.p.fill(Area::new(128.0, 260.0, 772.0, 38.0), 8.0, t.back);
        for (x, w, title, align) in heads {
            ui.say(Area::new(x, 260.0, w, 38.0), title.get(lang), Type::new(13.0), align, t.dim);
        }
        ui.p.fill(Area::new(136.0, 619.0, 756.0, 1.0), 0.0, t.line);

        if !self.results.rows.is_empty() {
            let code = self.code.trim();
            let edits = self.drafts.get_mut(code).unwrap();
            let results = &mut self.results;
            if results.table(ui, lang, code, edits) {
                // Drop the previous receiver as soon as any field changes, not
                // just when the new request goes out. Late replies cannot win.
                self.query = Query::Delay(ui.now + 0.075);
                self.saved = false;
                results.strip = 0;
                ui.more();
            }
            let valid = edits.scores.values().all(|s| parse_score(&s.draft).is_some());
            let dirty = edits.changed();
            if valid && matches!(self.query, Query::Ready) {
                results.rank(ui, lang, &edits.placement);
            } else {
                let waiting = if valid && !matches!(self.query, Query::Failed(_)) { PENDING.get(lang) } else { "—" };
                ui.p.text(Area::new(220.0, 174.0, 650.0, 40.0), waiting, Type::new(14.0), Align::Left, t.dim);
            }
            let (tip, color) = if !valid {
                (INVALID, t.bad)
            } else if let Some(error) = error {
                (error, t.bad)
            } else if let Query::Failed(message) = self.query {
                (message, t.bad)
            } else if dirty {
                (Label::new("保存后生效。填 0 可取消加减分", "儲存後生效。填 0 可取消加減分", "Save to apply. Use 0 to clear a score."), t.dim)
            } else if self.saved {
                (Label::new("调整已保存", "調整已儲存", "Changes saved"), t.good)
            } else {
                (Label::new("点上方候选词定位，可在「管理规则」中恢复隐藏词", "點上方候選詞定位，可在「管理規則」中恢復隱藏詞", "Click a candidate above. Restore hidden words in Manage rules."), t.dim)
            };
            ui.say(Area::new(304.0, 643.0, if dirty { 340.0 } else { 432.0 }, 40.0), tip.get(lang), Type::new(12.5), Align::Left, color);
            if dirty && link(ui, Area::new(648.0, 643.0, 86.0, 40.0), "preview_reset", Label::new("撤销调整", "復原調整", "Revert").get(lang)) {
                edits.reset();
                results.strip = 0;
                self.query = Query::Delay(0.0);
                ui.more();
            } else if save_button(ui, lang, dirty && valid && !matches!(self.query, Query::Failed(_))) {
                return Some(Action::Apply);
            }
        } else {
            let message = match self.query {
                Query::Idle => Label::new("输入字母，查看最终候选顺序", "輸入字母，查看最終候選順序", "Type letters to preview candidates in order."),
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
    fn table(&mut self, ui: &mut Ui, lang: UiLang, code: &str, edits: &mut Edits) -> bool {
        let t = ui.theme;
        let pages = self.rows.len().div_ceil(PER_PAGE).max(1);
        if ui.input.inside && Area::new(128.0, 300.0, 772.0, 315.0).has(ui.input.x, ui.input.y) && ui.input.wheel != 0.0 {
            self.page = self.page.saturating_add_signed(ui.input.wheel.signum() as isize).min(pages - 1);
        }
        let a = Area::new(136.0, 646.0, 150.0, 34.0);
        pager(ui, lang, "raw_pager", &mut self.page, pages, a);
        ui.p.text(a, &format!("{} / {pages}", self.page + 1), Type::new(13.0), Align::Center, t.dim);
        let start = self.page * PER_PAGE;
        let mut changed = false;
        for (i, row) in self.rows.iter().enumerate().skip(start).take(PER_PAGE) {
            let y = 306.0 + (i - start) as f32 * 50.0;
            if i != start {
                ui.p.fill(Area::new(136.0, y, 756.0, 1.0), 0.0, t.line.fade(0.7));
            }
            let number = Area::new(137.0, y, 30.0, 50.0);
            let word = Area::new(172.0, y, 106.0, 50.0);
            let pinned = edits.placement.pinned.contains(&row.word);
            let hidden = edits.placement.hidden.contains(&row.word);
            let color = if hidden { t.dim } else if pinned { t.accent } else { t.text };
            ui.p.text(number, &(i + 1).to_string(), Type::new(12.5), Align::Left, t.dim);
            ui.p.text(word, &row.word, Type::bold(16.0), Align::Left, color);
            ui.hint(word, &row.word);
            let name = format!("adjust:{code}:{}", row.word);
            let base = Area::new(280.0, y, 92.0, 50.0);
            let final_score = Area::new(559.0, y, 92.0, 50.0);
            if let Some(raw) = row.raw {
                ui.p.text(base, &format!("{raw:.3}"), Type::new(14.0), Align::Center, t.dim);
                ui.hint(base, &raw.to_string());
                let score = edits.scores.entry(row.word.clone()).or_insert_with(|| Score::new(0.0));
                let a = Area::new(422.0, y + 7.0, 88.0, 36.0);
                let before = score.draft.clone();
                ui.edit_ascii(id(&name, 0), a, &mut score.draft, "0");
                ui.hint(a, Label::new("支持正数、负数和小数。填 0 可移除调整", "支援正數、負數和小數。填 0 可移除調整", "Enter a signed number. Use 0 to remove the adjustment.").get(lang));
                for (j, (x, icon, hint, step)) in [
                    (379.0, Icon::Minus, Label::new("减 1 分", "減 1 分", "Subtract 1 point"), -1.0),
                    (517.0, Icon::Plus, Label::new("加 1 分", "加 1 分", "Add 1 point"), 1.0),
                ].into_iter().enumerate() {
                    if icon_button(ui, id(&name, j + 1), Area::new(x, y + 7.0, 36.0, 36.0), icon, hint.get(lang), false) {
                        score.draft = signed(parse_score(&score.draft).unwrap_or(score.saved) + step);
                    }
                }
                changed |= score.draft != before;
                if let Some(delta) = parse_score(&score.draft) {
                    let ink = if delta > 0.0 { t.accent } else if delta < 0.0 { t.bad } else { t.text };
                    ui.p.text(final_score, &format!("{:.3}", raw + delta), Type { size: 14.0, bold: delta != 0.0 }, Align::Center, ink);
                    ui.hint(final_score, &(raw + delta).to_string());
                } else {
                    ui.p.stroke(a, 8.0, 1.5, t.bad);
                    ui.p.text(final_score, "—", Type::new(14.0), Align::Center, t.bad);
                }
            } else {
                let no_score = Label::new("无 AI 评分", "無 AI 評分", "No AI score");
                ui.p.text(base, "—", Type::new(14.0), Align::Center, t.faint);
                ui.p.text(Area::new(376.0, y, 180.0, 50.0), no_score.get(lang), Type::new(12.5), Align::Center, t.dim);
                ui.p.text(final_score, "—", Type::new(14.0), Align::Center, t.faint);
                ui.hint(Area::new(280.0, y, 371.0, 50.0), Label::new("没有 AI 分数的候选也可置顶或隐藏", "沒有 AI 分數的候選也可置頂或隱藏", "Candidates without AI scores can also be pinned or hidden.").get(lang));
            }

            let pin = Label::new("置顶", "置頂", "Pin");
            let hide = Label::new("隐藏", "隱藏", "Hide");
            let pin_hint = Label::new("移到第一位，之前置顶的候选依次后移", "移到第一位，之前置頂的候選依次後移", "Move to first place, ahead of previously pinned words.");
            let hide_hint = Label::new("仅在输入这些字母时隐藏，并取消置顶", "僅在輸入這些字母時隱藏，並取消置頂", "Hide only for these letters and clear any pin.");
            for (j, (x, active, label, hint)) in [
                (748.0, pinned, if pinned { UNPIN } else { pin }, if pinned { UNPIN } else { pin_hint }),
                (829.0, hidden, if hidden { RESTORE } else { hide }, if hidden { RESTORE } else { hide_hint }),
            ].into_iter().enumerate() {
                let a = Area::new(x, y + 9.0, if j == 0 { 74.0 } else { 64.0 }, 32.0);
                let touch = ui.touch(id(&name, j + 3), a);
                let fill = if active { t.soft } else { t.back };
                let ink = if active { t.accent } else { t.dim };
                ui.p.fill(a, 8.0, fill.mix(t.accent, touch.warm * 0.12));
                ui.p.text(a, label.get(lang), Type { size: 13.0, bold: active }, Align::Center, ink.mix(t.accent, touch.warm));
                ui.hint(a, hint.get(lang));
                if touch.clicked {
                    edits.toggle(&row.word, j == 0);
                    changed = true;
                }
            }
        }
        changed
    }

    fn rank(&mut self, ui: &mut Ui, lang: UiLang, placement: &Placement) {
        let t = ui.theme;
        let count = self.order.len();
        let title = Label::new("个候选词 · 无前文", "個候選詞 · 無前文", "candidates · No prior text");
        let count_box = Area::new(492.0, 116.0, 250.0, 40.0);
        let partial = self.truncated || count == rime_config::candidate_weights::RANK_LIMIT;
        let more = if partial { "+" } else { "" };
        ui.p.text(count_box, &format!("{count}{more} {}", title.get(lang)), Type::new(13.0), Align::Left, t.dim);
        ui.hint(count_box, Label::new("预览不带前文，最多显示前 200 项。实际输入时前文可能影响排序", "預覽不帶前文，最多顯示前 200 項。實際輸入時前文可能影響排序", "Up to 200 candidates with no prior text. Preceding text can affect the order.").get(lang));
        for (slot, row) in self.rows.iter().skip(self.page * PER_PAGE).take(PER_PAGE).enumerate() {
            let a = Area::new(666.0, 316.0 + slot as f32 * 50.0, 64.0, 30.0);
            if row.rank == 0 {
                let hidden = Label::new("已隐藏", "已隱藏", "Hidden");
                let status = if placement.hidden.contains(&row.word) { hidden.get(lang) } else { "—" };
                ui.p.text(a, status, Type::new(12.5), Align::Center, t.dim);
            } else {
                let (arrow, color) = if row.initial == 0 || row.rank < row.initial { ("↑ ", t.good) }
                    else if row.rank > row.initial { ("↓ ", t.bad) } else { ("", t.dim) };
                if row.rank != row.initial {
                    ui.p.fill(a, 8.0, t.card.mix(color, if t.dark { 0.2 } else { 0.09 }));
                }
                ui.p.text(a, &format!("{arrow}{}", row.rank), Type::bold(14.0), Align::Center, color);
            }
        }
        if self.order.is_empty() {
            let msg = Label::new("没有可见候选，可在下方恢复", "沒有可見候選，可在下方恢復", "No visible candidates. Restore a word below.");
            ui.p.text(Area::new(220.0, 174.0, 650.0, 40.0), msg.get(lang), Type::new(14.0), Align::Left, t.dim);
        }
        for (slot, &index) in self.order.iter().skip(self.strip * STRIP).take(STRIP).enumerate() {
            let a = Area::new(220.0 + slot as f32 * 118.0, 173.0, 110.0, 42.0);
            let row = &self.rows[index];
            let hit = ui.touch(id("preview_result", index), a);
            let top = row.rank == 1;
            ui.p.fill(a, 9.0, if top { t.accent } else { t.back.mix(t.soft, hit.warm) });
            let digit = Area { x: a.x + 5.0, w: 29.0, ..a };
            let word = Area { x: a.x + 35.0, w: a.w - 42.0, ..a };
            ui.p.text(digit, &row.rank.to_string(), Type::new(12.0), Align::Center, if top { t.on_accent } else { t.dim });
            ui.p.text(word, &row.word, Type::bold(15.0), Align::Left, if top { t.on_accent } else { t.text });
            ui.hint(a, &format!("{}  ·  {}", row.word, Label::new("定位到候选词", "定位到候選詞", "Go to candidate").get(lang)));
            if hit.clicked {
                self.page = index / PER_PAGE;
                ui.more();
            }
        }
        pager(ui, lang, "sorted_pager", &mut self.strip, self.order.len().div_ceil(STRIP).max(1), Area::new(820.0, 177.0, 72.0, 34.0));
    }
}

pub(super) fn pager(ui: &mut Ui, lang: UiLang, name: &str, page: &mut usize, pages: usize, a: Area) {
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

    fn saved() -> Rules {
        Rules {
            scores: vec![("m".into(), "吗".into(), 10.0), ("ma".into(), "吗".into(), 2.5)],
            placements: HashMap::new(),
            undoable: 0,
        }
    }

    #[test]
    fn live_order_keeps_unscored_custom_phrases_and_never_moves_the_editor() {
        let mut r = Results::default();
        r.update("rank\t4\n呒\t\t1\n呣\t\t2\n吗\t-11.733\t3\n没\t-8.22\t4\n").unwrap();
        assert_eq!(r.order, [0, 1, 2, 3]);
        assert!(r.rows[0].raw.is_none());
        assert_eq!(r.rows[2].raw, Some(-11.733));
        r.update("rank\t4\n吗\t-11.733\t1\n呣\t\t2\n没\t-8.22\t3\n呒\t\t0\n").unwrap();
        assert_eq!(r.order, [2, 1, 3]);
        assert_eq!(r.rows[2].word, "吗");
        assert_eq!((r.rows[2].initial, r.rows[2].rank), (3, 1));
        assert_eq!(r.rows[0].rank, 0);
        r.update("rank\t4\n吗\t-11.733\t0\n没\t-8.22\t0\n呒\t\t0\n呣\t\t0\n").unwrap();
        assert!(r.order.is_empty());
        assert_eq!(r.rows.len(), 4);
    }

    #[test]
    fn rules_beyond_the_visible_limit_remain_editable_when_a_word_returns() {
        let mut r = Results::default();
        let body: String = (1..=200).map(|n| format!("词{n}\t\t{n}\n")).collect();
        r.update(&format!("rank\t202\n{body}隐藏\t\t0\n未匹配\t\t0\n")).unwrap();
        assert_eq!(r.order.len(), 200);
        assert_eq!(r.rows.len(), 202);
        assert!(!r.truncated);
        r.page = 33;
        let next: String = (1..200).map(|n| format!("词{n}\t\t{}\n", n + 1)).collect();
        r.update(&format!("rank\t201\n隐藏\t\t1\n{next}未匹配\t\t0\n")).unwrap();
        assert_eq!(r.order.len(), 200);
        assert_eq!(r.order[0], 200);
        assert_eq!(r.rows[199].rank, 0);
        assert_eq!(r.rows[200].word, "隐藏");
        assert_eq!(r.rows[201].word, "未匹配");
        assert_eq!(r.page, 33);
        r.update(&format!("rank\t205\n{body}")).unwrap();
        assert!(r.truncated);
        assert_eq!(r.rows[200].rank, 0);
    }

    #[test]
    fn pin_hide_restore_and_scores_share_an_exact_input_and_one_revert() {
        let mut e = Edits::default();
        e.open("m", &saved());
        e.toggle("呣", true);
        e.toggle("吗", true);
        assert_eq!(e.query("m").unwrap(), "rank\tm\np\t吗\np\t呣\ns\t吗\t10\n");
        e.toggle("呣", false);
        assert_eq!(e.query("m").unwrap(), "rank\tm\np\t吗\nh\t呣\ns\t吗\t10\n");
        e.toggle("呣", false);
        e.toggle("吗", false);
        e.toggle("吗", true);
        assert_eq!(e.query("m").unwrap(), "rank\tm\np\t吗\ns\t吗\t10\n");
        e.scores.get_mut("吗").unwrap().draft = "0".into();
        assert_eq!(e.query("m").unwrap(), "rank\tm\np\t吗\n");
        assert_eq!(e.changes().unwrap(), [("吗", 0.0)]);
        e.scores.get_mut("吗").unwrap().draft = "-".into();
        assert!(e.changes().is_err());
        assert!(e.query("m").is_err());
        e.reset();
        assert!(!e.changed());
        assert_eq!(e.query("m").unwrap(), "rank\tm\ns\t吗\t10\n");
    }

    #[test]
    fn removing_and_undoing_a_saved_pin_preserves_other_unsaved_placements() {
        let mut e = Edits::default();
        let saved = Placement { pinned: vec!["吗".into(), "没".into()], hidden: vec!["呒".into()] };
        e.merge_placements(saved.clone());
        e.toggle("吗", false);
        e.toggle("呣", false);
        e.toggle("梦", true);
        e.merge_placements(Placement { pinned: vec!["没".into()], hidden: vec!["呒".into()] });
        assert_eq!(e.placement.pinned, ["梦", "没"]);
        assert_eq!(e.placement.hidden, ["呒", "呣"]);
        e.merge_placements(saved.clone());
        assert_eq!(e.placement.pinned, ["梦", "吗", "没"]);
        assert_eq!(e.placement.hidden, ["呒", "呣"]);
        e.reset();
        assert_eq!(e.placement, saved);
    }

    #[test]
    fn ice_import_skips_placement_drafts_but_keeps_score_only_inputs_available() {
        use crate::ice::{Group, Rule, Source};
        let mut preview = Preview::default();
        preview.drafts.entry("m".into()).or_default().toggle("吗", true);
        preview.drafts.entry("w".into()).or_default().toggle("我", false);
        let e = preview.drafts.entry("n".into()).or_default();
        e.scores.insert("你".into(), Score { saved: 0.0, draft: "+3".into() });
        let rules = [("m", "嘛"), ("w", "我"), ("n", "你")].into_iter().map(|(code, word)| Rule {
            code: code.into(), words: vec![word.into()], group: Group::Single,
        }).collect();
        let source = Source { path: PathBuf::new(), rules, skipped: 0 };
        let import = ice_import::Import::new(source, &HashMap::new(), &preview);
        let selected = import.selected();
        assert_eq!(selected.len(), 1);
        assert_eq!(selected[0].code, "n");
        assert_eq!(preview.drafts["n"].changes().unwrap(), [("你", 3.0)]);
    }

    #[test]
    fn typing_again_drops_late_replies_and_keeps_edits_separate() {
        let (tx, rx) = mpsc::channel();
        let mut p = Preview { code: "m".into(), query: Query::Waiting(rx), ..Default::default() };
        let mut rules = saved();
        let e = p.drafts.entry("m".into()).or_default();
        e.open("m", &rules);
        e.toggle("呒", false);
        e.scores.get_mut("吗").unwrap().draft = "-2".into();
        p.refresh();
        assert!(tx.send(None).is_err());
        let other = p.drafts.entry("ma".into()).or_default();
        other.open("ma", &rules);
        assert_eq!(other.query("ma").unwrap(), "rank\tma\ns\t吗\t2.5\n");
        let e = p.drafts.get_mut("m").unwrap();
        e.open("m", &rules);
        assert_eq!(e.query("m").unwrap(), "rank\tm\nh\t呒\ns\t吗\t-2\n");
        rules.scores[0].2 = 5.0;
        e.open("m", &rules);
        assert_eq!(e.query("m").unwrap(), "rank\tm\nh\t呒\ns\t吗\t5\n");
        assert!(p.cancel());
        assert!(!p.drafts["m"].changed());
    }

    #[test]
    fn rejected_responses_cannot_replace_a_good_table() {
        let mut r = Results::default();
        for text in ["", "disabled\n", "rank\t0\n", "weights\t1\nkk\t-1\n", "rank\t1\nkk\tNaN\t1\n", "rank\t2\nA\t\t1\nB\t\t1\n", "rank\t2\nA\t\t1\nA\t\t0\n"] {
            assert!(r.update(text).is_err());
            assert!(r.rows.is_empty());
        }
        r.update("rank\t1\nkk\t-1\t1\n").unwrap();
        assert!(r.update("rank\t2\nother\t\t1\nbad\n").is_err());
        assert_eq!(r.rows[0].word, "kk");
        assert_eq!(r.order, [0]);
    }
}
