// SPDX-FileCopyrightText: 2026 jonathannzhao
// SPDX-License-Identifier: GPL-3.0-only
//! Every setting in one table, with one way to read and to change it. The window, the command line and the tests all go
//! through here, so there is nothing that one of them can do and another cannot, and every value is checked in one place.
//!
//! A setting has a name such as `look.size` and a text as its value. Where it is kept (`weasel.custom.yaml`,
//! `default.custom.yaml`, `<schema>.custom.yaml`) and under which key is nobody else's business: these are the files of the
//! official Weasel, in its own format, so whoever edits them by hand can go on doing that.
use crate::context::Context;
use rime_config::{Config, ConfigError, CustomSettings, Item, Map, candidate_weights as weights};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use weasel_ipc::{LayoutType, UIStyle};
use weasel_style::load_ui_style;

/// What has to be done after a setting was changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Effect {
    /// The server reads the look again; nobody notices.
    Look,
    /// Schemas are built again, and the server opens them: a blink.
    Engine,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WeightError {
    Invalid,
    Duplicate,
    Missing,
    Save,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Switch,
    Number(i32, i32),
    One(&'static [&'static str]),
    /// Some of these, with commas in between.
    Some(&'static [&'static str]),
    /// Whatever is there: a font, a color scheme.
    Text,
    /// Names with commas in between, in the order in which they count.
    Names,
}

pub struct Setting {
    pub name: &'static str,
    pub kind: Kind,
    pub effect: Effect,
    /// For the list on the command line.
    pub about: &'static str,
}

pub const COLORS: &[&str] = &["blue", "teal", "green", "amber", "red", "pink", "violet", "ink"];
pub const FUZZY: &[&str] = &["z-zh", "c-ch", "s-sh", "n-l", "r-l", "f-h", "an-ang", "en-eng", "in-ing"];
pub const KEYS: &[&str] = &["shift_l", "shift_r", "caps", "ctrl_l", "ctrl_r"];

pub static SETTINGS: &[Setting] = &[
    Setting { name: "look.layout", kind: Kind::One(&["vertical", "horizontal", "upright"]), effect: Effect::Look, about: "candidates below each other, side by side, or written from top to bottom" },
    Setting { name: "look.ltr", kind: Kind::Switch, effect: Effect::Look, about: "upright candidates run from left to right" },
    Setting { name: "look.expand", kind: Kind::Switch, effect: Effect::Look, about: "expand the candidate window on page down" },
    Setting { name: "look.expanded_horizontal", kind: Kind::Switch, effect: Effect::Look, about: "switch upright text to horizontal rows when expanded" },
    Setting { name: "look.theme", kind: Kind::One(&["auto", "light", "dark"]), effect: Effect::Look, about: "light, dark, or as Windows is" },
    Setting { name: "look.color", kind: Kind::Text, effect: Effect::Look, about: "blue teal green amber red pink violet ink, or the name of a scheme in weasel.yaml" },
    Setting { name: "look.size", kind: Kind::Number(9, 28), effect: Effect::Look, about: "size of the characters in points" },
    Setting { name: "look.font", kind: Kind::Text, effect: Effect::Look, about: "font of the candidates" },
    Setting { name: "look.count", kind: Kind::Number(3, 10), effect: Effect::Engine, about: "candidates on a page" },
    Setting { name: "look.inline", kind: Kind::Switch, effect: Effect::Look, about: "the letters stand in the document instead of the window" },
    Setting { name: "look.tray", kind: Kind::Switch, effect: Effect::Look, about: "an icon beside the clock as well" },
    Setting { name: "type.schemas", kind: Kind::Names, effect: Effect::Engine, about: "schemas in use, the usual one first" },
    Setting { name: "type.script", kind: Kind::One(&["zh_hans", "zh_hant", "zh_hant_hk", "zh_hant_tw"]), effect: Effect::Engine, about: "simplified or traditional characters" },
    Setting { name: "type.fuzzy", kind: Kind::Some(FUZZY), effect: Effect::Engine, about: "sounds that may be mixed up" },
    Setting { name: "type.slips", kind: Kind::Number(0, 3), effect: Effect::Engine, about: "wrong letters that are put right: 0 none, 3 many" },
    Setting { name: "type.english", kind: Kind::Switch, effect: Effect::Engine, about: "English words among Chinese ones" },
    Setting { name: "type.switch", kind: Kind::Some(KEYS), effect: Effect::Engine, about: "keys that switch between Chinese and English" },
    Setting { name: "mind.on", kind: Kind::Switch, effect: Effect::Engine, about: "the neural network reads what stands before the caret" },
    Setting { name: "mind.mark", kind: Kind::Switch, effect: Effect::Look, about: "a mark beside words that the network has brought to the first place" },
];

const SMART: &str = "smart_pinyin";
const SMART_SCHEMA: &str = "smart_pinyin.schema";
const LAST_PIN_IMPORT: &str = "weasel_rs_ice_pins";
const FONT: &str = "Microsoft YaHei UI";
/// Fonts that only fill in what the chosen one does not have.
const FALLBACK: &str = ", Segoe UI Emoji";

pub struct Control {
    ctx: Context,
    /// A user-supplied weasel.yaml can replace the whole palette.
    bundled: Config,
    files: BTreeMap<&'static str, CustomSettings>,
    /// The compiled files with the changes that have not been built yet.
    now: BTreeMap<&'static str, Config>,
    /// What is still to be done.
    pub waiting: Option<Effect>,
}

impl Control {
    pub fn open(ctx: &Context) -> Control {
        let mut files = BTreeMap::new();
        let mut now = BTreeMap::new();
        for id in ["weasel", "default", SMART_SCHEMA] {
            let mut file = CustomSettings::new(&ctx.dirs, &ctx.info, id, "WeaselRs::Settings");
            file.load();
            let mut config = file.config().clone();
            if id == "weasel" && ctx.dirs.user.join("weasel.yaml").is_file() {
                // Resolve the user's own scheme definitions and patches even before
                // the first deployment. Leave the last good build intact on errors.
                let current = rime_config::compile_config(&ctx.dirs, id, true);
                if current.linked {
                    now.insert(id, current.config);
                    files.insert(id, file);
                    continue;
                }
            }
            // what was changed by hand since the last time files were built counts as well
            for (key, value) in file.custom_config().get_map("patch").unwrap_or_default().iter() {
                if !key.ends_with("/+") && !key.ends_with("/=") {
                    config.set_item(key, value.clone());
                }
            }
            files.insert(id, file);
            now.insert(id, config);
        }
        let bundled = if COLORS.iter().any(|color| [false, true].into_iter().any(|dark| {
            !has_preset(&now["weasel"], &format!("preset_color_schemes/{}", ours(color, dark)))
        })) {
            Config::open(&ctx.dirs.shared.join("weasel.yaml"))
        } else {
            Config::new()
        };
        Control { ctx: ctx.clone(), files, now, bundled, waiting: None }
    }
    fn text(&self, file: &str, key: &str) -> Option<String> {
        self.now.get(file)?.get_string(key)
    }
    fn flag(&self, file: &str, key: &str) -> Option<bool> {
        self.now.get(file)?.get_bool(key)
    }
    fn patch(&self, file: &str) -> Map {
        self.files.get(file).and_then(|f| f.custom_config().get_map("patch")).unwrap_or_default()
    }
    fn put(&mut self, file: &'static str, key: &str, value: impl Into<Item>) {
        let value = value.into();
        if let Some(f) = self.files.get_mut(file) {
            f.customize(key, value.clone());
        }
        if let Some(n) = self.now.get_mut(file) {
            n.set_item(key, value);
        }
    }

    pub fn setting(name: &str) -> Option<&'static Setting> {
        SETTINGS.iter().find(|s| s.name == name)
    }
    /// None if there is no such setting.
    pub fn get(&self, name: &str) -> Option<String> {
        const W: &str = "weasel";
        const S: &str = SMART_SCHEMA;
        let yes = |b: bool| (if b { "on" } else { "off" }).to_string();
        Some(match name {
            // Use the same precedence as the server for layout/type and the older switches.
            "look.layout" => match self.style(false, &[]).layout_type {
                LayoutType::Vertical | LayoutType::VerticalFullscreen => "vertical".into(),
                LayoutType::Horizontal | LayoutType::HorizontalFullscreen => "horizontal".into(),
                LayoutType::VerticalText | LayoutType::VerticalTextFullscreen => "upright".into(),
            },
            "look.ltr" => yes(self.flag(W, "style/vertical_text_left_to_right").unwrap_or(false)),
            "look.expand" => yes(self.flag(W, "style/expand_on_page").unwrap_or(false)),
            "look.expanded_horizontal" => yes(self.flag(W, "style/expanded_horizontal").unwrap_or(true)),
            "look.theme" => {
                let (day, night) = self.schemes();
                (if night.is_empty() || day == night { if day.ends_with("_dark") { "dark" } else { "light" } } else { "auto" }).to_string()
            }
            "look.color" => {
                let day = self.schemes().0;
                COLORS.iter().find(|c| day == ours(c, false) || day == ours(c, true))
                    .map_or_else(|| scheme_key(&day), |c| c.to_string())
            }
            "look.size" => self.now[W].get_int("style/font_point").unwrap_or(13).to_string(),
            "look.font" => {
                let face = self.text(W, "style/font_face").unwrap_or_default();
                face.split([',', ':']).next().unwrap_or("").trim().to_string()
            }
            "look.count" => self.now["default"].get_int("menu/page_size").unwrap_or(5).to_string(),
            "look.inline" => yes(self.flag(W, "style/inline_preedit").unwrap_or(false)),
            "look.tray" => yes(self.flag(W, "style/display_tray_icon").unwrap_or(false)),
            "mind.mark" => yes(self.flag(W, "show_network").unwrap_or(true)),
            "type.schemas" => {
                let list = self.now["default"].get_list("schema_list").unwrap_or_default();
                // the list of the original also names one that does not come with it
                let there = |id: &String| self.has_schema(id);
                list.iter().filter_map(|i| i.get("schema").as_str().map(str::to_string)).filter(there).collect::<Vec<_>>().join(",")
            }
            "type.script" => {
                let i = self.now[S].get_int("switches/@2/reset").or(self.now[S].get_list("switches").and_then(|l| l.get(2)?.get("reset").as_int()));
                // the order of the schema: traditional, simplified, Hong Kong, Taiwan
                ["zh_hant", "zh_hans", "zh_hant_hk", "zh_hant_tw"][i.unwrap_or(1).clamp(0, 3) as usize].to_string()
            }
            "type.fuzzy" => {
                let rules = self.patch(S).get("speller/algebra/+").and_then(|i| i.as_list().map(<[Item]>::to_vec)).unwrap_or_default();
                let has = |f: &&&str| rules_of(f).iter().all(|r| rules.iter().any(|x| x.as_str() == Some(r)));
                FUZZY.iter().filter(has).copied().collect::<Vec<_>>().join(",")
            }
            "type.slips" => self.now[S].get_int("translator/choice/slips/most").unwrap_or(3).clamp(0, 3).to_string(),
            "type.english" => yes(self.text(S, "translator/choice/words").is_some_and(|w| w != NONE)),
            "type.switch" => {
                let on = |k: &&&str| self.text("default", &format!("ascii_composer/switch_key/{}", key_name(k))).is_some_and(|a| a != "noop");
                KEYS.iter().filter(on).copied().collect::<Vec<_>>().join(",")
            }
            "mind.on" => yes(self.text(S, "translator/choice/model").is_some_and(|m| m != NONE)),
            _ => return None,
        })
    }
    /// The color schemes for the day and for the night; the second one is empty if there is none.
    fn schemes(&self) -> (String, String) {
        let of = |key: &str| self.text("weasel", key).unwrap_or_default();
        (of("style/color_scheme"), of("style/color_scheme_dark"))
    }
    pub fn is_on(&self, name: &str) -> bool {
        self.get(name).as_deref() == Some("on")
    }
    pub fn number(&self, name: &str) -> i32 {
        self.get(name).and_then(|v| v.parse().ok()).unwrap_or(0)
    }
    pub fn list(&self, name: &str) -> Vec<String> {
        self.get(name).unwrap_or_default().split(',').filter(|s| !s.is_empty()).map(str::to_string).collect()
    }

    /// Changes a setting; `save` and `apply` have to follow. Says what is wrong with the value if it is.
    pub fn set(&mut self, name: &str, value: &str) -> Result<(), String> {
        const W: &str = "weasel";
        const S: &str = SMART_SCHEMA;
        let setting = Self::setting(name).ok_or_else(|| format!("there is no setting {name}"))?;
        let value = value.trim();
        let parts: Vec<&str> = value.split(',').map(str::trim).filter(|s| !s.is_empty()).collect();
        let good = match setting.kind {
            Kind::Switch => matches!(value, "on" | "off"),
            Kind::Number(from, to) => value.parse::<i32>().is_ok_and(|n| (from..=to).contains(&n)),
            Kind::One(all) => all.contains(&value),
            Kind::Some(all) => parts.iter().all(|p| all.contains(p)),
            Kind::Text => !value.is_empty() && !value.contains(['\n', '\r']),
            Kind::Names => !parts.is_empty() && parts.iter().all(|p| self.has_schema(p)),
        };
        if !good {
            return Err(format!("{name} cannot be '{value}': {}", describe(setting)));
        }
        let on = value == "on";
        let number: i32 = value.parse().unwrap_or(0);
        match name {
            "look.layout" => {
                let upright = value == "upright";
                // Update explicit overrides only if present. Without one the legacy flags
                // remain editable by hand, including the direction of upright columns.
                if !self.now[W].is_null("style/layout/type") {
                    let fullscreen = matches!(self.style(false, &[]).layout_type,
                        LayoutType::VerticalFullscreen | LayoutType::HorizontalFullscreen | LayoutType::VerticalTextFullscreen);
                    let layout = if upright { "vertical_text" } else { value };
                    self.put(W, "style/layout/type", if fullscreen { format!("{layout}+fullscreen") } else { layout.into() });
                }
                if !self.now[W].is_null("style/text_orientation") {
                    self.put(W, "style/text_orientation", if upright { "vertical" } else { "horizontal" });
                }
                if !upright {
                    self.put(W, "style/horizontal", value == "horizontal");
                }
                self.put(W, "style/vertical_text", upright);
            }
            "look.ltr" => self.put(W, "style/vertical_text_left_to_right", on),
            "look.expand" => self.put(W, "style/expand_on_page", on),
            "look.expanded_horizontal" => self.put(W, "style/expanded_horizontal", on),
            "look.theme" | "look.color" => {
                let theme = if name == "look.theme" { value.to_string() } else { self.get("look.theme").unwrap_or_default() };
                let color = if name == "look.color" { value.to_string() } else { self.get("look.color").unwrap_or_default() };
                let (day, night) = match COLORS.contains(&color.as_str()) {
                    true => (ours(&color, theme == "dark"), ours(&color, theme != "light")),
                    false => {
                        // one of the official schemes: there is only one of each
                        let key = color.strip_prefix("scheme:").unwrap_or(&color);
                        (key.to_string(), key.to_string())
                    }
                };
                // A reference to a missing preset silently renders as black on white.
                // Resolve both variants before touching the patch. Copy only missing
                // definitions on selection; existing personal definitions always win.
                let mut missing = Vec::new();
                for scheme in [&day, &night] {
                    let path = format!("preset_color_schemes/{scheme}");
                    if !has_preset(&self.now[W], &path) {
                        let preset = self.bundled.get_map(&path).ok_or_else(|| format!("there is no color scheme {scheme}"))?;
                        missing.push((path, preset));
                    }
                    if day == night {
                        break;
                    }
                }
                for (path, preset) in missing {
                    self.put(W, &path, preset);
                }
                self.put(W, "style/color_scheme", day);
                self.put(W, "style/color_scheme_dark", night);
            }
            "look.size" => {
                // numbers and hints stay smaller than the words
                self.put(W, "style/font_point", number);
                for key in ["style/label_font_point", "style/comment_font_point"] {
                    self.put(W, key, (number * 10 / 13).max(8));
                }
            }
            "look.font" => {
                let face = if value.contains(',') { value.to_string() } else { [value, FALLBACK].concat() };
                self.put(W, "style/font_face", face);
                self.put(W, "style/comment_font_face", value);
            }
            "look.count" => self.put("default", "menu/page_size", number),
            "look.inline" => self.put(W, "style/inline_preedit", on),
            "look.tray" => self.put(W, "style/display_tray_icon", on),
            "mind.mark" => self.put(W, "show_network", on),
            "type.schemas" => {
                let entry = |id: &&str| -> Item { [("schema", Item::from(*id))].into_iter().collect::<Map>().into() };
                self.put("default", "schema_list", parts.iter().map(entry).collect::<Vec<Item>>());
            }
            "type.script" => {
                let i = ["zh_hant", "zh_hans", "zh_hant_hk", "zh_hant_tw"].iter().position(|s| *s == value).unwrap_or(1);
                self.put(S, "switches/@2/reset", i as i32);
            }
            "type.fuzzy" => {
                let ours: Vec<&str> = FUZZY.iter().flat_map(|f| rules_of(f)).copied().collect();
                // rules that somebody has written himself stay
                let mut rules = self.patch(S).get("speller/algebra/+").and_then(|i| i.as_list().map(<[Item]>::to_vec)).unwrap_or_default();
                rules.retain(|r| !r.as_str().is_some_and(|r| ours.contains(&r)));
                for f in FUZZY.iter().filter(|f| parts.contains(f)) {
                    rules.extend(rules_of(f).iter().map(|r| Item::from(*r)));
                }
                if let Some(f) = self.files.get_mut(S) {
                    f.customize("speller/algebra/+", rules.into());
                }
            }
            "type.slips" => self.put(S, "translator/choice/slips/most", number),
            "type.english" => self.put(S, "translator/choice/words", if on { "smart_pinyin.english.txt" } else { NONE }),
            "type.switch" => {
                for k in KEYS {
                    let action = match (parts.contains(k), *k) {
                        (false, _) => "noop",
                        (_, "caps") => "clear",
                        (_, "shift_l") => "inline_ascii",
                        _ => "commit_text",
                    };
                    self.put("default", &format!("ascii_composer/switch_key/{}", key_name(k)), action);
                }
            }
            "mind.on" => self.put(S, "translator/choice/model", if on { "smart_pinyin.model" } else { NONE }),
            _ => return Err(format!("nothing is known about {name}")),
        }
        self.waiting = self.waiting.max(Some(setting.effect));
        Ok(())
    }
    /// Writes what was changed to the files of the user.
    pub fn save(&mut self) {
        self.files.values_mut().for_each(|f| _ = f.save());
    }

    // The compiled schema may still contain rules the user has removed by hand.
    fn weight_rules(&self) -> Item {
        self.files[SMART_SCHEMA].custom_config().get_item("patch").get(weights::PATH)
    }

    /// The editable rules in smart_pinyin.custom.yaml, sorted by input and candidate.
    pub fn candidate_weights(&self) -> Vec<(String, String, f32)> {
        let rules = self.weight_rules();
        let Some(map) = rules.as_map() else { return Vec::new() };
        weights::entries(map).map(|(code, text, score)| (code.into(), text.into(), score)).collect()
    }

    pub fn placements(&self) -> HashMap<String, weights::Placement> {
        let patch = self.files[SMART_SCHEMA].custom_config().get_item("patch");
        weights::read_placements(&patch.get(weights::PINS), &patch.get(weights::HIDDEN))
    }

    /// Unlike the interactive editor's fallback on startup, a machine reader
    /// must distinguish an empty profile from an unreadable settings file.
    pub(crate) fn check_rule_source(&self) -> Result<(), WeightError> {
        let custom = self.files[SMART_SCHEMA].custom_config();
        let path = self.ctx.dirs.user.join("smart_pinyin.custom.yaml");
        match Config::load(&path) {
            Ok(file) if file.root() == custom.root() => {}
            Err(ConfigError::NotFound(_)) if custom.root().is_null() => return Ok(()),
            _ => return Err(WeightError::Save),
        }
        if !custom.is_map("") || !custom.is_map("patch") {
            return Err(WeightError::Invalid);
        }
        let patch = custom.get_item("patch");
        let mut placed = BTreeSet::new();
        for key in [weights::PATH, weights::PINS, weights::HIDDEN] {
            let Some(rules) = patch.as_map().and_then(|m| m.get(key)) else { continue };
            if rules.is_null() {
                continue;
            }
            for (code, item) in rules.as_map().ok_or(WeightError::Invalid)? {
                let valid = if key == weights::PATH {
                    item.as_map().is_some_and(|map| map.iter().all(|(word, s)| {
                        weights::valid_text(word) && s.as_str().and_then(weights::parse_score).is_some()
                    }))
                } else {
                    item.as_list().is_some_and(|list| list.iter().all(|i| {
                        i.as_str().is_some_and(|word| weights::valid_text(word) && placed.insert((code, word)))
                    }))
                };
                if !weights::valid_code(code) || !valid {
                    return Err(WeightError::Invalid);
                }
            }
        }
        Ok(())
    }

    /// Keep the exact imported lists in the customization metadata, outside
    /// the schema. Never undo a code the user subsequently edited by hand.
    pub(crate) fn last_pin_import(&self) -> Map {
        let custom = self.files[SMART_SCHEMA].custom_config();
        let last = custom.get_item("customization").get(LAST_PIN_IMPORT);
        let patch = custom.get_item("patch");
        let pins = patch.get(weights::PINS);
        let hidden = patch.get(weights::HIDDEN);
        let mut unchanged = Map::new();
        for (code, list) in last.as_map().into_iter().flatten() {
            if weights::valid_code(code) && list.as_list().is_some_and(|l| !l.is_empty())
                && pins.get(code) == *list && hidden.get(code).is_null()
            {
                unchanged.set(code, list.clone());
            }
        }
        unchanged
    }

    pub fn pin_import_count(&self) -> usize {
        self.last_pin_import().len()
    }

    /// Preview and save use the same conflict checks, including empty
    /// hand-written lists that don't appear in the editor.
    pub(crate) fn plan_pin_import(&self, selected: &[crate::ice::Rule]) -> Result<Map, WeightError> {
        use WeightError::Invalid;
        let patch = self.files[SMART_SCHEMA].custom_config().get_item("patch");
        let pins = patch.get(weights::PINS);
        let hidden = patch.get(weights::HIDDEN);
        if (!hidden.is_null() && !hidden.is_map()) || (!pins.is_null() && !pins.is_map()) {
            return Err(Invalid);
        }
        let mut imported = Map::new();
        for rule in selected {
            let code = &rule.code;
            if imported.has_key(code) || [&pins, &hidden].iter().any(|v| v.as_map().is_some_and(|m| m.get(code).is_some())) {
                continue;
            }
            let placement = weights::Placement { pinned: rule.words.clone(), hidden: Vec::new() };
            if rule.words.is_empty() || weights::rank_query(code, &[], &placement).is_none() {
                return Err(Invalid);
            }
            let words = Item::from(rule.words.iter().map(Item::from).collect::<Vec<_>>());
            imported.set(code, words);
        }
        Ok(imported)
    }

    /// Import only unclaimed codes. One file replacement and one deployment
    /// for the whole selection, including its undo information.
    pub fn import_pins(&mut self, selected: &[crate::ice::Rule]) -> Result<usize, WeightError> {
        let imported = self.plan_pin_import(selected)?;
        let count = imported.len();
        if count != 0 {
            let patch = self.files[SMART_SCHEMA].custom_config().get_item("patch");
            let mut pins = patch.get(weights::PINS).as_map().cloned().unwrap_or_default();
            for (code, words) in &imported {
                pins.set(code, words.clone());
            }
            self.save_ranking(&[(weights::PINS, pins.into())], Some(imported))?;
        }
        Ok(count)
    }

    pub fn undo_pin_import(&mut self) -> Result<usize, WeightError> {
        let last = self.last_pin_import();
        if last.is_empty() {
            return Ok(0);
        }
        let patch = self.files[SMART_SCHEMA].custom_config().get_item("patch");
        let mut pins = patch.get(weights::PINS).as_map().ok_or(WeightError::Invalid)?.clone();
        for code in last.keys() {
            pins.remove(code);
        }
        self.save_ranking(&[(weights::PINS, pins.into())], Some(Map::new()))?;
        Ok(last.len())
    }

    fn editable_weights(&self) -> Result<Map, WeightError> {
        let rules = self.weight_rules();
        if rules.is_null() { Ok(Map::new()) } else { rules.as_map().cloned().ok_or(WeightError::Invalid) }
    }

    /// Apply the preview's edits as a single transaction. A zero resets just that candidate.
    pub fn set_weights(&mut self, code: &str, changes: &[(&str, f32)]) -> Result<(), WeightError> {
        self.update_ranking(code, changes, None)
    }

    pub fn set_ranking(
        &mut self,
        code: &str,
        changes: &[(&str, f32)],
        placement: &weights::Placement,
    ) -> Result<(), WeightError> {
        self.update_ranking(code, changes, Some(placement))
    }

    fn update_ranking(
        &mut self,
        code: &str,
        changes: &[(&str, f32)],
        placement: Option<&weights::Placement>,
    ) -> Result<(), WeightError> {
        use WeightError::*;
        if !weights::valid_code(code) {
            return Err(Invalid);
        }
        let mut updates = Vec::new();
        if let Some(placement) = placement {
            if !placement.valid() {
                return Err(Invalid);
            }
            let patch = self.files[SMART_SCHEMA].custom_config().get_item("patch");
            for (key, values) in [(weights::PINS, &placement.pinned), (weights::HIDDEN, &placement.hidden)] {
                let source = patch.get(key);
                let mut map = if source.is_null() { Map::new() } else { source.as_map().ok_or(Invalid)?.clone() };
                if let Some(old) = map.get(code) {
                    let list = old.as_list().ok_or(Invalid)?;
                    if !list.iter().all(|v| v.as_str().is_some_and(weights::valid_text)) {
                        return Err(Invalid);
                    }
                }
                if values.is_empty() {
                    if map.remove(code).is_none() {
                        continue;
                    }
                } else {
                    let value = Item::from(values.iter().map(Item::from).collect::<Vec<_>>());
                    if map.get(code) == Some(&value) {
                        continue;
                    }
                    map.set(code, value);
                }
                updates.push((key, Item::from(map)));
            }
        }
        // A manual pin/hide edit takes ownership even if the user later
        // reconstructs exactly the same list as the one imported.
        let mut last = None;
        if !updates.is_empty() {
            let mut remaining = self.last_pin_import();
            if remaining.remove(code).is_some() {
                last = Some(remaining);
            }
        }
        let mut rules = self.editable_weights()?;
        let mut words = match rules.get(code) {
            Some(item) => item.as_map().ok_or(Invalid)?.clone(),
            None => Map::new(),
        };
        let mut seen = BTreeSet::new();
        let mut changed = false;
        for &(text, score) in changes {
            if !weights::valid_text(text) || !score.is_finite() {
                return Err(Invalid);
            }
            if !seen.insert(text) {
                return Err(Duplicate);
            }
            if score == 0.0 {
                changed |= words.remove(text).is_some();
            } else if words.get(text).and_then(Item::as_str).and_then(weights::parse_score) != Some(score) {
                words.set(text, score.to_string().into());
                changed = true;
            }
        }
        if changed {
            if words.is_empty() {
                rules.remove(code);
            } else {
                rules.set(code, words.into());
            }
            updates.push((weights::PATH, Item::from(rules)));
        }
        self.save_ranking(&updates, last)
    }

    /// Add, edit or delete one rule. Commit both halves of a rename together.
    pub fn change_weight(&mut self, old: Option<(&str, &str)>, new: Option<(&str, &str, f32)>) -> Result<(), WeightError> {
        use WeightError::*;
        if old.is_none() && new.is_none() {
            return Err(Invalid);
        }
        let mut rules = self.editable_weights()?;
        if let Some((code, text)) = old {
            let mut words = rules.get(code).and_then(Item::as_map).ok_or(Missing)?.clone();
            words.remove(text).ok_or(Missing)?;
            if words.is_empty() {
                rules.remove(code);
            } else {
                rules.set(code, words.into());
            }
        }
        if let Some((code, text, score)) = new {
            if !weights::valid_code(code) || !weights::valid_text(text) || !score.is_finite() {
                return Err(Invalid);
            }
            let mut words = match rules.get(code) {
                Some(item) => item.as_map().ok_or(Invalid)?.clone(),
                None => Map::new(),
            };
            if words.get(text).is_some() {
                return Err(Duplicate);
            }
            words.set(text, score.to_string().into());
            rules.set(code, words.into());
        }
        self.save_ranking(&[(weights::PATH, Item::from(rules))], None)
    }

    fn save_ranking(&mut self, updates: &[(&str, Item)], import: Option<Map>) -> Result<(), WeightError> {
        use WeightError::Save;
        if updates.is_empty() {
            return Ok(());
        }
        let mut file = self.files[SMART_SCHEMA].clone();
        let custom = file.custom_config();
        if !custom.is_map("") || !custom.is_map("patch") {
            return Err(Save);
        }
        // Refuse to overwrite an unreadable file or changes made while the window was open.
        let path = self.ctx.dirs.user.join("smart_pinyin.custom.yaml");
        match Config::load(&path) {
            Ok(current) if file.modified() || current.to_yaml() == custom.to_yaml() => {}
            Err(ConfigError::NotFound(_)) if file.modified() || custom.root().is_null() => {}
            _ => return Err(Save),
        }
        for (key, value) in updates {
            file.customize(key, value.clone());
        }
        if let Some(last) = import {
            let record = if last.is_empty() { Item::NULL } else { last.into() };
            if !file.set_customization(LAST_PIN_IMPORT, record) {
                return Err(Save);
            }
        }
        if !file.save_checked() {
            return Err(Save);
        }
        self.files.insert(SMART_SCHEMA, file);
        let current = self.now.get_mut(SMART_SCHEMA).unwrap();
        for (key, value) in updates {
            current.set_item(key, value.clone());
        }
        self.waiting = Some(Effect::Engine);
        Ok(())
    }

    /// Schemas that are there: number and name.
    pub fn schemas(&self) -> Vec<(String, String)> {
        let mut out: Vec<(String, String)> = Vec::new();
        for dir in [&self.ctx.dirs.shared, &self.ctx.dirs.user] {
            for f in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                let name = f.file_name().to_string_lossy().into_owned();
                let Some(id) = name.strip_suffix(".schema.yaml") else { continue };
                if out.iter().any(|o| o.0 == id) {
                    continue;
                }
                let title = Config::load(&f.path()).ok().and_then(|c| c.get_string("schema/name"));
                out.extend(title.map(|t| (id.to_string(), t)));
            }
        }
        out.sort();
        out
    }
    fn has_schema(&self, id: &str) -> bool {
        let file = format!("{id}.schema.yaml");
        [&self.ctx.dirs.shared, &self.ctx.dirs.user].iter().any(|d| d.join(&file).is_file())
    }
    pub fn has_smart(&self) -> bool {
        self.has_schema(SMART)
    }
    /// The color schemes of the official Weasel, and those of the user: id and name.
    pub fn other_schemes(&self) -> Vec<(String, String)> {
        let all = self.now["weasel"].get_map("preset_color_schemes").unwrap_or_default();
        all.iter()
            .filter(|(id, s)| s.as_map().is_some() && !COLORS.iter().any(|c| *id == ours(c, false) || *id == ours(c, true)))
            .map(|(id, s)| {
                let title = s.get("name");
                let name = title.as_str().filter(|n| !n.is_empty() && *n != "default").unwrap_or(id);
                (scheme_key(id), name.to_string())
            })
            .collect()
    }
    /// The exact scheme id, including user names which coincide with quick colors.
    pub fn active_scheme(&self, dark: bool) -> String {
        let (day, night) = self.schemes();
        if dark && !night.is_empty() { night } else { day }
    }

    pub fn has_quick_color(&self, color: &str, dark: bool) -> bool {
        let path = format!("preset_color_schemes/{}", ours(color, dark));
        has_preset(&self.now["weasel"], &path) || has_preset(&self.bundled, &path)
    }
    /// How the candidate window looks with the present settings. `other`: with these instead.
    pub fn style(&self, dark: bool, other: &[(&str, &str)]) -> UIStyle {
        let config = match other {
            [] => &self.now["weasel"],
            _ => {
                let mut c = Control { ctx: self.ctx.clone(), files: BTreeMap::new(), now: self.now.clone(), bundled: self.bundled.clone(), waiting: None };
                other.iter().for_each(|(name, value)| _ = c.set(name, value));
                return c.style(dark, &[]);
            }
        };
        let mut style = UIStyle::default();
        load_ui_style(config, &mut style, true, None);
        let night = self.schemes().1;
        if dark && !night.is_empty() {
            weasel_style::update_ui_style_color(config, &mut style, Some(&night));
        }
        style
    }
}

/// Stands for a file that is not there.
const NONE: &str = "none";

fn ours(color: &str, dark: bool) -> String {
    format!("ours_{color}_{}", if dark { "dark" } else { "light" })
}
fn has_preset(config: &Config, path: &str) -> bool {
    // Config::is_map also accepts a missing node.
    config.find(path).is_some_and(Item::is_map)
}
// The official Weasel also ships a scheme called "ink".
fn scheme_key(id: &str) -> String {
    if COLORS.contains(&id) || id.starts_with("scheme:") { format!("scheme:{id}") } else { id.to_string() }
}
fn key_name(key: &str) -> &'static str {
    match key {
        "shift_l" => "Shift_L",
        "shift_r" => "Shift_R",
        "ctrl_l" => "Control_L",
        "ctrl_r" => "Control_R",
        _ => "Caps_Lock",
    }
}
/// The rules of librime's pinyin.yaml for sounds that people mix up.
fn rules_of(fuzzy: &str) -> &'static [&'static str] {
    match fuzzy {
        "z-zh" => &["derive/^zh/z/", "derive/^z([^h])/zh$1/"],
        "c-ch" => &["derive/^ch/c/", "derive/^c([^h])/ch$1/"],
        "s-sh" => &["derive/^sh/s/", "derive/^s([^h])/sh$1/"],
        "n-l" => &["derive/^n/l/", "derive/^l/n/"],
        "r-l" => &["derive/^r/l/", "derive/^l/r/"],
        "f-h" => &["derive/^hu([aino])/f$1/", "derive/^hu$/fu/", "derive/^f([ao])/hu$1/", "derive/^fu$/hu/", "derive/^fe([in])$/hu$1/", "derive/^hu([in])$/fe$1/"],
        "an-ang" => &["derive/an$/ang/", "derive/ang$/an/"],
        "en-eng" => &["derive/en$/eng/", "derive/eng$/en/"],
        "in-ing" => &["derive/in$/ing/", "derive/ing$/in/"],
        _ => &[],
    }
}
/// What a setting may be.
pub fn describe(s: &Setting) -> String {
    match s.kind {
        Kind::Switch => "on or off".into(),
        Kind::Number(from, to) => format!("{from} to {to}"),
        Kind::One(all) => all.join(", "),
        Kind::Some(all) => format!("some of {}", all.join(",")),
        Kind::Text => "a name".into(),
        Kind::Names => "names of schemas with commas in between".into(),
    }
}
/// The usual font, for a tile of its own.
pub const USUAL_FONT: &str = FONT;
