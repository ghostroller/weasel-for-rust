// SPDX-License-Identifier: GPL-3.0-only
//! Machine interface to the same saved rules as Settings > Weights.
//! Parse and evaluate before taking the service offline. Never open a window.
use super::{Maintenance, NamedMutex, USAGE_ERROR, is};
use crate::context::Context;
use crate::control::{Control, WeightError};
use crate::levers::Levers;
use crate::ice::{self, Group, ReadError};
use crate::{engine, work};
use rime_config::candidate_weights::{Placement, parse_score, rank_query, valid_code, valid_text};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::io::Write;

const USAGE: &[&str] = &[
    "/rules list",
    "/rules get <code>",
    "/rules add <weight|pin|hide> <code> <word> [value] [--dry-run]",
    "/rules update <weight|pin|hide> <code> <word> [value] [--word <new-word>] [--dry-run]",
    "/rules remove <weight|pin|hide> <code> <word> [--dry-run]",
    "/rules import [file] [--group single|full|short|all] [--dry-run]",
    "/rules undo-import [--dry-run]",
];

pub fn arguments(args: &[String]) -> Option<&[String]> {
    let (command, rest) = args.split_first()?;
    is(command, "/rules").then_some(rest)
}

#[derive(Clone, Copy)]
struct Error {
    code: &'static str,
    message: &'static str,
}

type Result<T> = std::result::Result<T, Error>;
const SYNTAX: Error = Error { code: "usage", message: "Run /rules help for syntax." };
const MISSING: Error = Error { code: "not_found", message: "No such rule. Use add to create it." };
const DUPLICATE: Error = Error { code: "already_exists", message: "This rule already exists. Use update to change it." };
const CONFLICT: Error = Error { code: "conflict", message: "A candidate cannot be both pinned and hidden." };
const BUSY: Error = Error { code: "busy", message: "Another deployment is running. Retry later." };
const SETTINGS: Error = Error { code: "settings_open", message: "Close the settings window before modifying saved rules." };
const INVALID: Error = Error { code: "invalid_config", message: "Cannot read valid rules from smart_pinyin.custom.yaml." };
const SAVE: Error = Error { code: "save_failed", message: "The configuration changed or could not be written. Read it again." };
const DEPLOY: Error = Error { code: "deploy_failed", message: "Saved, but deployment failed. Fix the deployment and run /deploy." };
const DATA: Error = Error { code: "data_missing", message: "Deployment needs the Rust Weasel data directory and AI Pinyin schema." };

fn usage(message: &'static str) -> Error {
    Error { code: "usage", message }
}

#[derive(Clone, Default, PartialEq)]
struct Rules {
    scores: BTreeMap<String, f32>,
    placement: Placement,
}

impl Rules {
    fn read(control: &Control) -> Result<BTreeMap<String, Self>> {
        control.check_rule_source().map_err(|_| INVALID)?;
        let mut rules = BTreeMap::<String, Self>::new();
        for (code, word, score) in control.candidate_weights() {
            rules.entry(code).or_default().scores.insert(word, score);
        }
        for (code, placement) in control.placements() {
            rules.entry(code).or_default().placement = placement;
        }
        Ok(rules)
    }

    fn json(&self, code: &str) -> Value {
        // Use an array so case-insensitive JSON consumers also preserve both KK and kk.
        let scores: Vec<_> = self.scores.iter().map(|(word, score)| json!({"word":word,"score":score})).collect();
        json!({"code":code,"scores":scores,"pinned":self.placement.pinned,"hidden":self.placement.hidden})
    }

    fn edit(&mut self, edit: &Edit) -> Result<()> {
        let Edit { action, kind, word, value, rename, .. } = *edit;
        let target = rename.unwrap_or(word);
        let insertion = action == Action::Add;
        let removal = action == Action::Remove;
        if kind == Kind::Weight {
            let score = match value {
                Some(s) => Some(parse_score(s).filter(|v| *v != 0.0).ok_or_else(|| usage("Use a finite nonzero weight, or remove the rule."))?),
                None if insertion => return Err(usage("A new weight requires a score.")),
                None => None,
            };
            let previous = self.scores.get(word).copied();
            check_exists(insertion, previous.is_some())?;
            if target != word && self.scores.contains_key(target) {
                return Err(DUPLICATE);
            }
            self.scores.remove(word);
            if !removal {
                self.scores.insert(target.into(), score.or(previous).ok_or(MISSING)?);
            }
            return Ok(());
        }

        let (list, contrary) = if kind == Kind::Pin {
            (&mut self.placement.pinned, &self.placement.hidden)
        } else {
            (&mut self.placement.hidden, &self.placement.pinned)
        };
        let index = list.iter().position(|s| s == word);
        let position = value.map(|v| {
            v.parse::<usize>().ok().and_then(|p| p.checked_sub(1)).ok_or_else(|| usage("Pin positions start at 1."))
        }).transpose()?;
        check_exists(insertion, index.is_some())?;
        if let Some(i) = index {
            list.remove(i);
        }
        if !removal {
            if contrary.iter().any(|s| s == target) {
                return Err(CONFLICT);
            }
            if list.iter().any(|s| s == target) {
                return Err(DUPLICATE);
            }
            let at = position.or(index).unwrap_or(if kind == Kind::Pin { 0 } else { list.len() });
            if at > list.len() {
                return Err(Error { code: "out_of_range", message: "Pin position would leave a gap." });
            }
            list.insert(at, target.into());
        }
        Ok(())
    }
}

fn check_exists(add: bool, exists: bool) -> Result<()> {
    match (add, exists) {
        (true, true) => Err(DUPLICATE),
        (false, false) => Err(MISSING),
        _ => Ok(()),
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Action { Add, Update, Remove }
#[derive(Clone, Copy, PartialEq)]
enum Kind { Weight, Pin, Hide }

struct Edit<'a> {
    action: Action,
    kind: Kind,
    code: &'a str,
    word: &'a str,
    value: Option<&'a str>,
    rename: Option<&'a str>,
}

fn code_ok(code: &str) -> Result<()> {
    if valid_code(code) && code.len() <= 40 { Ok(()) } else { Err(usage("Use 1 to 40 lowercase ASCII letters.")) }
}

fn parse(args: &[String]) -> Result<Edit<'_>> {
    let [action, kind, code, word, rest @ ..] = args else { return Err(SYNTAX) };
    let action = match action.to_ascii_lowercase().as_str() {
        "add" => Action::Add,
        "update" => Action::Update,
        "remove" => Action::Remove,
        _ => return Err(SYNTAX),
    };
    let kind = match kind.to_ascii_lowercase().as_str() {
        "weight" => Kind::Weight,
        "pin" => Kind::Pin,
        "hide" => Kind::Hide,
        _ => return Err(SYNTAX),
    };
    code_ok(code)?;
    let (values, rename) = match rest {
        [before @ .., flag, replacement] if flag == "--word" && action == Action::Update => (before, Some(replacement.as_str())),
        _ => (rest, None),
    };
    let value = match values {
        [] if action != Action::Update || rename.is_some() => None,
        [v] if kind != Kind::Hide && action != Action::Remove => Some(v.as_str()),
        _ => return Err(SYNTAX),
    };
    if !valid_text(word) || rename.is_some_and(|s| !valid_text(s)) {
        return Err(usage("Invalid candidate text."));
    }
    Ok(Edit { action, kind, code, word, value, rename })
}

fn success(rows: Vec<Value>, changed: bool, dry: bool) -> Value {
    let saved = changed && !dry;
    json!({"ok":true,"rules":rows,"changed":changed,"dry_run":dry,"saved":saved,"deployed":saved})
}

fn check_size(code: &str, rules: &Rules) -> Result<()> {
    let scores: Vec<_> = rules.scores.iter().map(|(w, s)| (w.clone(), *s)).collect();
    if rank_query(code, &scores, &rules.placement).is_none() {
        return Err(Error { code: "too_large", message: "These rules would exceed the settings preview size limit." });
    }
    Ok(())
}

fn import(ctx: &Context, levers: Option<&mut dyn Levers>, args: &[String], dry: bool) -> Result<Value> {
    let (file, group) = match args {
        [file @ .., flag, value] if flag == "--group" => (file, value.as_str()),
        _ => (args, "single"),
    };
    let filter = match group {
        "single" => Some(Group::Single),
        "full" => Some(Group::Full),
        "short" => Some(Group::Short),
        "all" => None,
        _ => return Err(SYNTAX),
    };
    let source = match file {
        [] => ice::load(ctx),
        [path] if !path.is_empty() && !path.starts_with("--") => ice::load_file(path.as_ref()),
        _ => return Err(SYNTAX),
    }.map_err(|err| match err {
        ReadError::Missing => Error { code: "source_missing", message: "Rime Ice schema file not found." },
        ReadError::Invalid => Error { code: "source_invalid", message: "Cannot read a valid Rime Ice schema from this file." },
        ReadError::Empty => Error { code: "source_empty", message: "No supported pin_cand_filter rules found." },
    })?;
    let selected: Vec<_> = source.rules.into_iter().filter(|r| filter.is_none_or(|g| r.group == g)).collect();
    let mut control = Control::open(ctx);
    let mut existing = Rules::read(&control)?;
    let additions = control.plan_pin_import(&selected).map_err(|_| INVALID)?;
    let mut preserved = Vec::new();
    let mut rows = Vec::new();
    for rule in &selected {
        if !additions.has_key(&rule.code) {
            preserved.push(&rule.code);
            continue;
        }
        let mut after = existing.remove(&rule.code).unwrap_or_default();
        after.placement.pinned.clone_from(&rule.words);
        check_size(&rule.code, &after)?;
        rows.push(after.json(&rule.code));
    }
    let count = rows.len();
    if !dry && count > 0 {
        save_and_deploy(ctx, levers, || control.import_pins(&selected).map(|_| ()))?;
    }
    let mut result = success(rows, count > 0, dry);
    result["count"] = json!(count);
    result["group"] = json!(group);
    result["source"] = json!(source.path);
    result["preserved"] = json!(preserved);
    result["skipped"] = json!(source.skipped);
    Ok(result)
}

fn undo_import(ctx: &Context, levers: Option<&mut dyn Levers>, dry: bool) -> Result<Value> {
    let mut control = Control::open(ctx);
    let mut existing = Rules::read(&control)?;
    let mut rows = Vec::new();
    for code in control.last_pin_import().keys() {
        let mut after = existing.remove(code).ok_or(INVALID)?;
        after.placement.pinned.clear();
        rows.push(after.json(code));
    }
    let count = rows.len();
    if !dry && count > 0 {
        save_and_deploy(ctx, levers, || control.undo_pin_import().map(|_| ()))?;
    }
    let mut result = success(rows, count > 0, dry);
    result["count"] = json!(count);
    Ok(result)
}

fn execute(ctx: &Context, levers: Option<&mut dyn Levers>, args: &[String], dry: bool) -> Result<Value> {
    match args {
        [] if !dry => return Ok(json!({"ok":true,"usage":USAGE,
            "value":"weight: finite nonzero score; pin: 1-based position (default first); hide: no value",
            "update":"Provide a new value or --word to rename. Other rules are preserved.",
            "import":"Read pin_cand_filter from a Rime Ice schema YAML or detect it locally. Defaults to single letters. Existing pins and hidden words take precedence. Undo only affects the last batch's unedited codes.",
            "exit_codes":{"0":"success","1":"operation failed","2":"invalid arguments"}})),
        [a] if !dry && is(a, "list") => {
            let all = Rules::read(&Control::open(ctx))?;
            return Ok(success(all.iter().map(|(k, r)| r.json(k)).collect(), false, dry));
        }
        [a, code] if !dry && is(a, "get") => {
            code_ok(code)?;
            let rule = Rules::read(&Control::open(ctx))?.remove(code).unwrap_or_default();
            return Ok(success(vec![rule.json(code)], false, dry));
        }
        [a, tail @ ..] if is(a, "import") => return import(ctx, levers, tail, dry),
        [a] if is(a, "undo-import") => return undo_import(ctx, levers, dry),
        _ => {}
    }
    let edit = parse(args)?;
    let mut control = Control::open(ctx);
    let old = Rules::read(&control)?.remove(edit.code).unwrap_or_default();
    let mut new = old.clone();
    new.edit(&edit)?;
    let changed = new != old;
    // Keep the result editable in the settings preview. Removals remain
    // possible even for an already oversized hand-written configuration.
    if changed && edit.action != Action::Remove {
        check_size(edit.code, &new)?;
    }
    let result = success(vec![new.json(edit.code)], changed, dry);
    if dry || !changed {
        return Ok(result);
    }

    save_and_deploy(ctx, levers, || {
        if edit.kind != Kind::Weight {
            return control.set_ranking(edit.code, &[], &new.placement);
        }
        let mut scores = Vec::new();
        for word in old.scores.keys().filter(|w| !new.scores.contains_key(*w)) {
            scores.push((word.as_str(), 0.0));
        }
        for (word, score) in &new.scores {
            if old.scores.get(word) != Some(score) {
                scores.push((word.as_str(), *score));
            }
        }
        control.set_weights(edit.code, &scores)
    })?;
    Ok(result)
}

fn save_and_deploy(
    ctx: &Context,
    levers: Option<&mut dyn Levers>,
    save: impl FnOnce() -> std::result::Result<(), WeightError>,
) -> Result<()> {
    // The editor may have unsaved changes. Reserve its own mutex through
    // the file replacement; no WM_COPYDATA reload can discard a draft.
    let _exclusive = NamedMutex::create(&ctx.exclusive_mutex).ok_or(BUSY)?;
    let window = NamedMutex::create(&format!("{}Mutex", ctx.window)).ok_or(SETTINGS)?;
    if levers.is_none() {
        for file in ["default.yaml", "weasel.yaml", "smart_pinyin.schema.yaml"] {
            if !ctx.dirs.shared.join(file).is_file() && !ctx.dirs.user.join(file).is_file() {
                return Err(DATA);
            }
        }
    }
    std::fs::create_dir_all(&ctx.dirs.user).map_err(|_| SAVE)?;
    let maintenance = Maintenance::begin(ctx).ok_or(BUSY)?;
    save().map_err(|e| if e == WeightError::Save { SAVE } else { INVALID })?;
    drop(window);
    let mut real;
    let levers = match levers {
        Some(l) => l,
        None => {
            real = engine::open(ctx, &engine::default_log_dir());
            &mut real
        }
    };
    if !work::deploy_engine(ctx, levers, maintenance) {
        return Err(DEPLOY);
    }
    Ok(())
}

/// One UTF-8 JSON object on stdout, including on failure.
pub fn run(ctx: &Context, levers: Option<&mut dyn Levers>, args: &[String], out: &mut dyn Write) -> i32 {
    let (args, dry) = match args.split_last() {
        Some((flag, args)) if flag == "--dry-run" => (args, true),
        _ => (args, false),
    };
    let args = if matches!(args, [a] if is(a, "help") || a == "--help" || a == "/?") { &[] } else { args };
    let (status, json) = match execute(&ctx.rule_context(), levers, args, dry) {
        Ok(value) => (0, value),
        Err(Error { code, message }) => {
            let usage = code == "usage";
            let saved = code == DEPLOY.code;
            let mut value = json!({"ok":false,"error":{"code":code,"message":message},
                "changed":saved,"saved":saved,"deployed":false,"dry_run":dry});
            if usage {
                value["usage"] = json!(USAGE);
            }
            (if usage { USAGE_ERROR } else { 1 }, value)
        }
    };
    if writeln!(out, "{json}").is_err() { 1 } else { status }
}
