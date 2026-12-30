// SPDX-License-Identifier: GPL-3.0-only
//! Exercise the public /rules protocol against real patch files and a fake deployer.
mod common;
use common::{FakeLevers, clean_up, our_context};
use serde_json::{Value, json};
use std::fs;
use std::os::windows::fs::OpenOptionsExt;
use weasel_deployer::context::Context;
use weasel_deployer::program::{self, NamedMutex, Way};

const PATCH: &str = "smart_pinyin.custom.yaml";

#[test]
fn finished_program_is_headless_and_only_deploys_in_its_sandbox() {
    let root = std::env::temp_dir().join(format!("weasel-rules-process-{}", std::process::id()));
    let ctx = Context::sandbox(&root);
    let invoke = |args: &[&str], status: i32| {
        let out = std::process::Command::new(common::built(env!("CARGO_BIN_EXE_WeaselRsDeployer")))
            .arg("/sandbox").arg(&root).arg("/rules").args(args).output().unwrap();
        let stdout = String::from_utf8(out.stdout).unwrap();
        assert_eq!(out.status.code(), Some(status), "{args:?}: {stdout} {}", String::from_utf8_lossy(&out.stderr));
        assert_eq!(stdout.lines().count(), 1, "{stdout}");
        serde_json::from_str::<Value>(&stdout).unwrap()
    };
    assert!(invoke(&["help"], 0)["usage"].is_array());
    assert_eq!(invoke(&["get", "m"], 0)["rules"][0]["pinned"], json!([]));
    assert_eq!(invoke(&["add", "pin", "m", "吗", "--dry-run"], 0)["saved"], false);
    assert_eq!(invoke(&["add", "pin", "m", "吗"], 1)["error"]["code"], "data_missing");
    assert!(!ctx.dirs.user.exists());

    common::small_shared_data(&ctx.dirs.shared);
    fs::write(ctx.dirs.shared.join("default.yaml"), "config_version: '1'\nschema_list: [{schema: smart_pinyin}]\n").unwrap();
    fs::write(ctx.dirs.shared.join("smart_pinyin.schema.yaml"),
        "schema: {schema_id: smart_pinyin, name: 试, version: '1'}\ntranslator: {dictionary: mini}\n__patch:\n  - smart_pinyin.custom:/patch?\n").unwrap();
    let added = invoke(&["add", "pin", "m", "吗"], 0);
    assert_eq!(added["deployed"], true);
    assert_eq!(invoke(&["get", "m"], 0)["rules"], added["rules"]);
    invoke(&["update", "pin", "m", "吗", "0"], 2);
    invoke(&["update", "pin", "m", "吗", "--word", "嘛"], 0);
    let schema = rime_config::load_deployed(&ctx.dirs, "smart_pinyin.schema").unwrap();
    assert_eq!(rime_config::candidate_weights::placements(&schema)["m"].pinned, ["嘛"]);
    fs::remove_dir_all(&root).unwrap();
}

struct Cli {
    ctx: Context,
    levers: FakeLevers,
}

impl Cli {
    fn new(name: &str) -> Self {
        let ctx = our_context(&format!("rules-{name}"));
        Self { levers: FakeLevers::new(ctx.dirs.user.clone()), ctx }
    }

    // Ice discovery checks a sibling named Rime. Keep both directories inside
    // this test's own temporary root, even for missing-source cases.
    fn nested(&self) -> Self {
        let mut ctx = self.ctx.clone();
        ctx.dirs.user = self.ctx.dirs.user.join("user");
        ctx.dirs.staging = ctx.dirs.user.join("build");
        fs::create_dir(&ctx.dirs.user).unwrap();
        Self { levers: FakeLevers::new(ctx.dirs.user.clone()), ctx }
    }

    fn run(&mut self, args: &[&str], exit: i32) -> Value {
        let argv: Vec<_> = std::iter::once("/rules").chain(args.iter().copied()).map(str::to_owned).collect();
        assert_eq!(program::way(&argv), Way::Work { console: true });
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let status = program::run(&self.ctx, &mut self.levers, &argv, &mut out, &mut err);
        let out = String::from_utf8(out).unwrap();
        assert_eq!(status, exit, "{args:?}: {out} {}", String::from_utf8_lossy(&err));
        assert_eq!(out.lines().count(), 1, "{args:?}: {out}");
        let reply: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(reply["ok"], exit == 0, "{out}");
        if exit != 0 {
            for field in ["code", "message"] {
                assert!(reply["error"][field].as_str().is_some_and(|s| !s.is_empty()), "{out}");
            }
        }
        let saved = reply["saved"].as_bool().unwrap();
        assert_eq!(reply["deployed"], saved && exit == 0, "{out}");
        let calls = std::mem::take(&mut self.levers.log);
        if saved {
            assert_eq!(calls.iter().filter(|s| *s == "deploy").count(), 1, "{args:?}: {calls:?}");
        } else {
            assert!(calls.is_empty(), "{args:?}: {calls:?}");
        }
        reply
    }

    fn success(&mut self, args: &[&str], changed: bool) -> Value {
        let reply = self.run(args, 0);
        let dry = args.contains(&"--dry-run");
        assert_eq!(reply["dry_run"], dry, "{reply}");
        assert_eq!(reply["changed"], changed, "{reply}");
        assert_eq!(reply["saved"], changed && !dry, "{reply}");
        assert!(reply["rules"].is_array(), "{reply}");
        reply
    }

    fn ok(&mut self, args: &[&str], changed: bool) -> Value {
        self.success(args, changed)["rules"].take()
    }

    fn batch(&mut self, args: &[&str], codes: &[&str]) -> Value {
        let mut reply = self.success(args, !codes.is_empty());
        assert_eq!(reply["count"], codes.len(), "{reply}");
        let rows = reply["rules"].as_array_mut().unwrap();
        rows.sort_by(|a, b| a["code"].as_str().cmp(&b["code"].as_str()));
        assert_eq!(rows.iter().map(|r| r["code"].as_str().unwrap()).collect::<Vec<_>>(), codes, "{args:?}");
        reply["rules"].take()
    }
}

impl Drop for Cli {
    fn drop(&mut self) {
        clean_up(&self.ctx);
    }
}

#[test]
fn queries_and_dry_runs_do_not_create_any_files() {
    let mut cli = Cli::new("read");
    let empty = json!([{"code":"m", "scores":[], "pinned":[], "hidden":[]}]);
    assert_eq!(cli.ok(&["list"], false), json!([]));
    assert_eq!(cli.ok(&["get", "m"], false), empty);
    let trial = cli.ok(&["add", "pin", "m", "吗", "--dry-run"], true);
    assert_eq!(trial, json!([{"code":"m", "scores":[], "pinned":["吗"], "hidden":[]}]));
    assert_eq!(cli.ok(&["get", "m"], false), empty);
    assert_eq!(fs::read_dir(&cli.ctx.dirs.user).unwrap().count(), 0);
}

#[test]
fn busy_settings_or_deployment_only_block_writes() {
    let mut cli = Cli::new("busy");
    for (name, reason) in [
        (cli.ctx.deployer_mutex.clone(), "busy"),
        (cli.ctx.exclusive_mutex.clone(), "busy"),
        (format!("{}Mutex", cli.ctx.window), "settings_open"),
    ] {
        let _lock = NamedMutex::create(&name).unwrap();
        assert_eq!(cli.ok(&["list"], false), json!([]));
        cli.ok(&["add", "pin", "m", "吗", "--dry-run"], true);
        let error = cli.run(&["add", "pin", "m", "吗"], 1);
        assert_eq!(error["error"]["code"], reason);
        assert_eq!(error["saved"], false);
        assert_eq!(fs::read_dir(&cli.ctx.dirs.user).unwrap().count(), 0);
    }
    cli.ok(&["add", "pin", "m", "吗"], true);
}

#[test]
fn weight_edits_round_trip_literal_words_and_skip_unchanged_values() {
    let mut cli = Cli::new("weights");
    let word = r#"问/答: "A B" # 😊\n"#;
    let added = cli.ok(&["add", "weight", "ma", word, "-1.25"], true);
    assert_eq!(added[0]["scores"], json!([{"word":word, "score":-1.25}]));
    assert_eq!(cli.ok(&["get", "ma"], false), added);
    let path = cli.ctx.dirs.user.join(PATCH);
    let before = fs::read(&path).unwrap();
    assert_eq!(cli.ok(&["update", "weight", "ma", word, "-1.250"], false), added);
    let trial = cli.ok(&["update", "weight", "ma", word, "2.5", "--dry-run"], true);
    assert_eq!(trial[0]["scores"][0]["score"], 2.5);
    assert_eq!(fs::read(&path).unwrap(), before);
    assert_eq!(cli.ok(&["update", "weight", "ma", word, "2.5"], true), trial);
    let renamed = cli.ok(&["update", "weight", "ma", word, "--word", "吗"], true);
    assert_eq!(renamed[0]["scores"], json!([{"word":"吗", "score":2.5}]));
    assert_eq!(cli.ok(&["list"], false), renamed);
    let edited = cli.ok(&["update", "weight", "ma", "吗", "-0.5", "--word", "嘛"], true);
    assert_eq!(edited[0]["scores"], json!([{"word":"嘛", "score":-0.5}]));
    cli.ok(&["remove", "weight", "ma", "嘛"], true);
    assert_eq!(cli.ok(&["list"], false), json!([]));
}

#[test]
fn pin_positions_are_one_based_and_renames_keep_their_place() {
    let mut cli = Cli::new("order");
    cli.ok(&["add", "pin", "m", "嘛"], true);
    cli.ok(&["add", "pin", "m", "吗"], true);
    let inserted = cli.ok(&["add", "pin", "m", "呣", "2"], true);
    assert_eq!(inserted[0]["pinned"], json!(["吗", "呣", "嘛"]));
    assert_eq!(cli.ok(&["update", "pin", "m", "呣", "2"], false), inserted);
    let moved = cli.ok(&["update", "pin", "m", "嘛", "1"], true);
    assert_eq!(moved[0]["pinned"], json!(["嘛", "吗", "呣"]));
    cli.ok(&["update", "pin", "m", "吗", "--word", "媽"], true);
    cli.ok(&["add", "hide", "m", "呒"], true);
    cli.ok(&["update", "hide", "m", "呒", "--word", "没"], true);
    let current = cli.ok(&["get", "m"], false);
    assert_eq!(current, json!([{"code":"m", "scores":[], "pinned":["嘛", "媽", "呣"], "hidden":["没"]}]));
    let trial = cli.ok(&["remove", "hide", "m", "没", "--dry-run"], true);
    assert_eq!(trial[0]["hidden"], json!([]));
    assert_eq!(cli.ok(&["get", "m"], false), current);
    assert_eq!(cli.ok(&["remove", "hide", "m", "没"], true), trial);
    cli.ok(&["remove", "pin", "m", "媽"], true);
    assert_eq!(cli.ok(&["get", "m"], false)[0]["pinned"], json!(["嘛", "呣"]));
}

#[test]
fn conflicts_and_missing_rules_leave_manual_settings_intact() {
    let mut cli = Cli::new("conflict");
    let path = cli.ctx.dirs.user.join(PATCH);
    let original = "\
patch:
  own/key: 7
  translator/choice/candidate_weights: {m: {吗: 10, 马: -1}, ma: {妈: 2}}
  translator/choice/candidate_pins: {m: [吗, 嘛], w: [我, 万]}
  translator/choice/candidate_hidden: {m: [呒], w: [往]}
";
    fs::write(&path, original).unwrap();
    for args in [
        &["add", "weight", "m", "吗", "4"][..],
        &["add", "pin", "m", "吗"],
        &["add", "hide", "m", "呒"],
        &["add", "hide", "m", "吗", "--dry-run"],
        &["add", "pin", "m", "呒"],
        &["update", "hide", "m", "呒", "--word", "吗"],
        &["update", "pin", "m", "吗", "--word", "呒"],
        &["update", "pin", "m", "嘛", "--word", "吗"],
        &["update", "weight", "m", "马", "--word", "吗"],
        &["update", "weight", "m", "买", "1"],
        &["update", "pin", "m", "买", "1"],
        &["update", "hide", "m", "买", "--word", "美"],
        &["remove", "weight", "m", "买"],
        &["remove", "pin", "m", "买"],
        &["remove", "hide", "m", "买"],
        &["add", "pin", "m", "买", "4"],
        &["update", "pin", "m", "吗", "3"],
    ] {
        assert_eq!(cli.run(args, 1)["saved"], false, "{args:?}");
        assert_eq!(fs::read_to_string(&path).unwrap(), original);
    }
    let changed = cli.ok(&["remove", "pin", "m", "吗"], true);
    assert_eq!(changed[0]["pinned"], json!(["嘛"]));
    assert_eq!(changed[0]["hidden"], json!(["呒"]));
    assert_eq!(changed[0]["scores"].as_array().unwrap().len(), 2);
    let all = cli.ok(&["list"], false);
    let all = all.as_array().unwrap();
    assert_eq!(all.len(), 3);
    assert!(all.contains(&changed[0]));
    assert!(all.contains(&json!({"code":"w", "scores":[], "pinned":["我","万"], "hidden":["往"]})));
    let ma = all.iter().find(|rule| rule["code"] == "ma").unwrap();
    assert_eq!(ma["scores"][0]["word"], "妈");
    assert_eq!(ma["scores"][0]["score"].as_f64(), Some(2.0));
    let patch = rime_config::Config::load(&path).unwrap().get_item("patch");
    assert_eq!(patch.get("own/key").as_str(), Some("7"));
}

#[test]
fn usage_errors_are_machine_readable_and_side_effect_free() {
    let mut cli = Cli::new("usage");
    for args in [
        &["list", "m"][..],
        &["get"],
        &["get", "M"],
        &["add", "score", "m", "吗", "1"],
        &["add", "weight", "m", "吗"],
        &["add", "weight", "m", "吗", "0"],
        &["add", "weight", "m", "吗", "NaN"],
        &["add", "weight", "m", "吗", "inf"],
        &["add", "pin", "m", "吗", "0"],
        &["add", "pin", "m", "吗", "1.5"],
        &["add", "hide", "m", "吗", "1"],
        &["add", "pin", "m", "吗", "--word", "嘛"],
        &["update", "weight", "m", "吗"],
        &["update", "pin", "m", "吗"],
        &["update", "hide", "m", "吗", "--word"],
        &["remove", "hide", "m", "吗", "--word", "嘛"],
        &["remove", "weight", "m", "吗", "1"],
    ] {
        assert_eq!(cli.run(args, 2)["saved"], false, "{args:?}");
    }
    assert_eq!(fs::read_dir(&cli.ctx.dirs.user).unwrap().count(), 0);
}

#[test]
fn a_broken_patch_is_not_treated_as_an_empty_profile() {
    let mut cli = Cli::new("bad-patch");
    let path = cli.ctx.dirs.user.join(PATCH);
    for original in [
        "patch: [",
        "patch:\n  translator/choice/candidate_weights: {m: {吗: unknown}}\n",
        "patch:\n  translator/choice/candidate_pins: {m: 吗}\n",
        "patch:\n  translator/choice/candidate_pins: {m: [吗, 吗]}\n",
        "patch:\n  translator/choice/candidate_pins: {m: [吗]}\n  translator/choice/candidate_hidden: {m: [吗]}\n",
    ] {
        fs::write(&path, original).unwrap();
        assert_eq!(cli.run(&["list"], 1)["saved"], false);
        assert_eq!(cli.run(&["add", "pin", "w", "我"], 1)["saved"], false);
        assert_eq!(fs::read_to_string(&path).unwrap(), original);
    }
}

#[test]
fn failed_save_and_failed_deployment_are_distinct() {
    let mut cli = Cli::new("failure");
    let path = cli.ctx.dirs.user.join(PATCH);
    let original = "patch: {own/key: 7}\n";
    fs::write(&path, original).unwrap();
    // FILE_SHARE_READ permits loading the patch but prevents replacing it.
    let lock = fs::OpenOptions::new().read(true).share_mode(1).open(&path).unwrap();
    let args = ["add", "pin", "m", "吗"];
    let save_error = cli.run(&args, 1);
    assert_eq!(save_error["saved"], false);
    assert_eq!(save_error["error"]["code"], "save_failed");
    assert_eq!(fs::read_to_string(&path).unwrap(), original);
    drop(lock);
    cli.levers.fail = true;
    let deploy_error = cli.run(&args, 1);
    assert_eq!(deploy_error["saved"], true);
    assert_eq!(deploy_error["error"]["code"], "deploy_failed");
    assert_eq!(cli.ok(&["get", "m"], false)[0]["pinned"], json!(["吗"]));
}

#[test]
fn automatic_import_skips_claimed_codes_and_undo_respects_subsequent_edits() {
    let root = Cli::new("auto-import");
    let mut cli = root.nested();
    assert_eq!(cli.run(&["import"], 1)["saved"], false);
    let ice = root.ctx.dirs.user.join("Rime");
    fs::create_dir_all(ice.join("build")).unwrap();
    fs::write(ice.join("rime_ice.schema.yaml"), "pin_cand_filter: ['x\t想']").unwrap();
    let source = ice.join("build/rime_ice.schema.yaml");
    let yaml = "pin_cand_filter: ['m\t吗 嘛', 'w\t万', 'n\t哪', 'z\t在 再', 'ma\t妈', 'wsm\t为什么']";
    fs::write(&source, yaml).unwrap();
    let patch = cli.ctx.dirs.user.join(PATCH);
    let before = "\
patch:
  translator/choice/candidate_weights: {m: {吗: 2.5}}
  translator/choice/candidate_pins: {w: [我]}
  translator/choice/candidate_hidden: {n: [那]}
";
    fs::write(&patch, before).unwrap();
    let trial = cli.batch(&["import", "--dry-run"], &["m", "z"]);
    assert_eq!(trial[0], json!({"code":"m", "scores":[{"word":"吗","score":2.5}], "pinned":["吗","嘛"], "hidden":[]}));
    assert_eq!(trial[1]["pinned"], json!(["在", "再"]));
    assert_eq!(fs::read_to_string(&patch).unwrap(), before);
    assert_eq!(cli.batch(&["import"], &["m", "z"]), trial);
    assert_eq!(cli.ok(&["get", "m"], false)[0], trial[0]);
    assert_eq!(cli.ok(&["get", "w"], false)[0]["pinned"], json!(["我"]));
    assert_eq!(cli.ok(&["get", "n"], false), json!([{"code":"n","scores":[],"pinned":[],"hidden":["那"]}]));
    let saved = fs::read(&patch).unwrap();
    cli.batch(&["import"], &[]);
    assert_eq!(fs::read(&patch).unwrap(), saved);

    // Restoring the imported order by hand still makes z a manual rule.
    cli.ok(&["update", "pin", "z", "再", "1"], true);
    cli.ok(&["update", "pin", "z", "再", "2"], true);
    let edited = fs::read(&patch).unwrap();
    let undo = cli.batch(&["undo-import", "--dry-run"], &["m"]);
    assert_eq!(undo[0], json!({"code":"m","scores":[{"word":"吗","score":2.5}],"pinned":[],"hidden":[]}));
    assert_eq!(fs::read(&patch).unwrap(), edited);
    assert_eq!(cli.batch(&["undo-import"], &["m"]), undo);
    assert_eq!(cli.ok(&["get", "m"], false), undo);
    assert_eq!(cli.ok(&["get", "z"], false)[0], trial[1]);
    cli.batch(&["undo-import"], &[]);
    assert_eq!(fs::read_to_string(source).unwrap(), yaml);
}

#[test]
fn import_groups_include_derived_codes_and_only_the_last_batch_can_be_undone() {
    let root = Cli::new("import-groups");
    let mut cli = root.nested();
    let path = root.ctx.dirs.user.join("雾凇 置顶.schema.yaml");
    let file = path.to_str().unwrap();
    fs::write(file, "pin_cand_filter: ['m\t吗 嘛', 'ma\t妈', 'bu hao chi\t不好吃', 'wsm\t为什么']").unwrap();
    for (group, codes) in [
        ("single", &["m"][..]),
        ("full", &["buhaochi", "ma"]),
        ("short", &["buhaoc", "buhaoch", "wsm"]),
        ("all", &["buhaoc", "buhaoch", "buhaochi", "m", "ma", "wsm"]),
    ] {
        cli.batch(&["import", file, "--group", group, "--dry-run"], codes);
    }
    assert_eq!(fs::read_dir(&cli.ctx.dirs.user).unwrap().count(), 0);
    let first = cli.batch(&["import", file], &["m"]);
    let codes = ["buhaoc", "buhaoch", "buhaochi", "ma", "wsm"];
    let imported = cli.batch(&["import", file, "--group", "all"], &codes);
    assert_eq!(imported[1]["pinned"], json!(["不好吃"]));
    cli.batch(&["import", file, "--group", "all"], &[]);
    fs::remove_file(file).unwrap();
    let undone = cli.batch(&["undo-import"], &codes);
    assert!(undone.as_array().unwrap().iter().all(|r| r["pinned"] == json!([])));
    cli.batch(&["undo-import"], &[]);
    assert_eq!(cli.ok(&["list"], false), first);
}

#[test]
fn bad_import_arguments_and_bad_sources_have_distinct_exit_codes() {
    let root = Cli::new("import-errors");
    let mut cli = root.nested();
    let path = root.ctx.dirs.user.join("missing.schema.yaml");
    let file = path.to_str().unwrap();
    for args in [
        &["import", "--group"][..],
        &["import", file, "--group", "unknown"],
        &["import", file, file],
        &["undo-import", file],
        &["undo-import", "--group", "single"],
    ] {
        assert_eq!(cli.run(args, 2)["saved"], false);
    }
    assert_eq!(cli.run(&["import", file], 1)["saved"], false);
    for invalid in ["pin_cand_filter: [", "pin_cand_filter: []", "schema: {name: other}"] {
        fs::write(file, invalid).unwrap();
        assert_eq!(cli.run(&["import", file, "--dry-run"], 1)["saved"], false);
        assert_eq!(cli.run(&["import", file], 1)["saved"], false);
        assert_eq!(fs::read_to_string(file).unwrap(), invalid);
    }
    assert_eq!(fs::read_dir(&cli.ctx.dirs.user).unwrap().count(), 0);
}
