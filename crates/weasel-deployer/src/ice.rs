// SPDX-License-Identifier: GPL-3.0-only
//! Read Rime Ice's pin_cand_filter data. Do not deploy the other installation's
//! schema, follow its includes, or run any of its scripts.
use crate::context::{Context, DEPLOYER_MUTEX, read_string};
use rime_config::Config;
use rime_config::candidate_weights::{valid_code, valid_text};
use std::collections::HashMap;
use std::fs::File;
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};
use windows::Win32::System::Registry::HKEY_CURRENT_USER;

const SCHEMA: &str = "rime_ice.schema.yaml";
const MAX_BYTES: u64 = 2 * 1024 * 1024;
const MAX_ROWS: usize = 2048;
const MAX_WORDS: usize = 64;
const MAX_ROW_BYTES: usize = 2048;

#[derive(Debug)]
pub struct Source {
    pub path: PathBuf,
    pub rules: Vec<Rule>,
    /// Malformed or unsupported entries and superseded explicit definitions.
    pub skipped: usize,
}

#[derive(Clone, Debug)]
pub struct Rule {
    pub code: String,
    pub words: Vec<String>,
    pub group: Group,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Group {
    Single,
    Full,
    Short,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadError {
    Missing,
    Invalid,
    Empty,
}

pub fn load(ctx: &Context) -> Result<Source, ReadError> {
    if ctx.deployer_mutex != DEPLOYER_MUTEX {
        let root = ctx.dirs.user.parent().ok_or(ReadError::Missing)?;
        return read_dir(&root.join("Rime"), Some(root));
    }
    let dir = read_string(HKEY_CURRENT_USER, r"SOFTWARE\Rime\Weasel", "RimeUserDir")
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("APPDATA").map(|s| PathBuf::from(s).join("Rime")))
        .filter(|p| p.is_absolute())
        .ok_or(ReadError::Missing)?;
    read_dir(&dir, None)
}

fn read_dir(dir: &Path, sandbox: Option<&Path>) -> Result<Source, ReadError> {
    // The built schema reflects the user's patches. Never silently replace a
    // present but invalid or empty one with the original distribution's list.
    for path in [dir.join("build").join(SCHEMA), dir.join(SCHEMA)] {
        let resolved = match path.canonicalize() {
            Ok(p) => p,
            Err(e) if e.kind() == ErrorKind::NotFound => continue,
            Err(_) => return Err(ReadError::Invalid),
        };
        if let Some(root) = sandbox
            && !resolved.starts_with(root.canonicalize().map_err(|_| ReadError::Invalid)?.join("Rime"))
        {
            return Err(ReadError::Invalid);
        }
        return read_file(path, &resolved);
    }
    Err(ReadError::Missing)
}

/// Explicit CLI input. Never fall back to another schema on a bad path.
pub(crate) fn load_file(path: &Path) -> Result<Source, ReadError> {
    read_file(path.to_path_buf(), path)
}

fn read_file(path: PathBuf, resolved: &Path) -> Result<Source, ReadError> {
    let file = File::open(resolved).map_err(|e| match e.kind() {
        ErrorKind::NotFound => ReadError::Missing,
        _ => ReadError::Invalid,
    })?;
    let info = file.metadata().map_err(|_| ReadError::Invalid)?;
    if !info.is_file() || info.len() > MAX_BYTES {
        return Err(ReadError::Invalid);
    }
    let mut text = String::new();
    file.take(MAX_BYTES + 1).read_to_string(&mut text).map_err(|_| ReadError::Invalid)?;
    if text.len() > MAX_BYTES as usize {
        return Err(ReadError::Invalid);
    }
    parse(path, &text)
}

fn parse(path: PathBuf, text: &str) -> Result<Source, ReadError> {
    let schema = Config::from_yaml(text).map_err(|_| ReadError::Invalid)?;
    let items = schema.find("pin_cand_filter").ok_or(ReadError::Empty)?.as_list().ok_or(ReadError::Invalid)?;
    if items.len() > MAX_ROWS {
        return Err(ReadError::Invalid);
    }
    let mut source = Source { path, rules: Vec::new(), skipped: 0 };
    let mut slots = HashMap::new();
    let mut endings = Vec::new();
    for item in items {
        let Some((rule, ending)) = item.as_str().and_then(entry) else {
            source.skipped += 1;
            continue;
        };
        // Lua assigns the explicit list afresh on each occurrence of a code.
        let i = *slots.entry(rule.code.clone()).or_insert(source.rules.len());
        if i == source.rules.len() {
            source.rules.push(rule);
            endings.push(ending);
        } else {
            source.rules[i] = rule;
            endings[i] = ending;
            source.skipped += 1;
        }
    }
    let explicit = source.rules.len();
    if explicit == 0 {
        return Err(ReadError::Empty);
    }
    // Generate only after collecting every explicit code, regardless of order.
    // Shared abbreviations accumulate words in source order, independently of
    // the full spellings and of each other.
    for (i, ending) in endings.into_iter().enumerate() {
        let Some(start) = ending else { continue };
        let rule = source.rules[i].clone();
        let last = &rule.code[start..];
        let initials = if retroflex(last) { 2 } else { 1 };
        for len in 1..=initials {
            let code = &rule.code[..start + len];
            let target = *slots.entry(code.to_owned()).or_insert_with(|| {
                source.rules.push(Rule { code: code.to_owned(), words: Vec::new(), group: Group::Short });
                source.rules.len() - 1
            });
            if target < explicit {
                continue;
            }
            let words = &mut source.rules[target].words;
            for word in &rule.words {
                if !words.contains(word) {
                    words.push(word.clone());
                }
            }
            if words.len() > MAX_WORDS || words.iter().map(String::len).sum::<usize>() > MAX_ROW_BYTES {
                return Err(ReadError::Invalid);
            }
        }
    }
    Ok(source)
}

/// The optional offset marks the final *explicitly separated* syllable.
fn entry(line: &str) -> Option<(Rule, Option<usize>)> {
    if line.len() > MAX_ROW_BYTES {
        return None;
    }
    let (spelling, candidates) = line.split_once('\t')?;
    let spelling = spelling.trim_matches(' ');
    let code = spelling.replace(' ', "");
    if code.len() > 40 || !valid_code(&code) {
        return None;
    }
    let ending = spelling.rsplit_once(' ').map(|(_, last)| code.len() - last.len());
    let group = if code.len() == 1 {
        Group::Single
    } else if spelling.split_ascii_whitespace().all(looks_full) {
        Group::Full
    } else {
        Group::Short
    };
    let separator = if candidates.contains(" > ") { " > " } else { " " };
    let mut words = Vec::new();
    for word in candidates.split(separator).map(|s| s.trim_matches(' ')).filter(|s| !s.is_empty()) {
        if !valid_text(word) {
            return None;
        }
        if !words.iter().any(|w| w == word) {
            if words.len() == MAX_WORDS {
                return None;
            }
            words.push(word.to_owned());
        }
    }
    (!words.is_empty()).then_some((Rule { code, words, group }, ending))
}

fn retroflex(s: &str) -> bool {
    matches!(s.as_bytes(), [b'z' | b'c' | b's', b'h', ..])
}

// For grouping only. Unspaced input can contain several syllables (nihao).
// Check the initial and the ending without requiring an installed dictionary.
fn looks_full(s: &str) -> bool {
    let vowel = |c: char| "aeiouv".contains(c);
    let initial = if s.starts_with(vowel) { 0 } else if retroflex(s) { 2 } else { 1 };
    s[initial..].starts_with(vowel) && (s.ends_with(vowel) || s.ends_with('n') || s.ends_with("ng") || s.ends_with("er"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn find<'a>(source: &'a Source, code: &str) -> &'a Rule {
        source.rules.iter().find(|r| r.code == code).unwrap()
    }

    #[test]
    fn compiled_and_original_yaml_support_tabs_and_phrases() {
        let text = "pin_cand_filter:\n  - \"m\\t吗 嘛 呣 呒 吗\"\n  - ma\t吗 嘛 妈 # comment\n  - 'ni hao\t你 好 > 你好'\n";
        let s = parse(PathBuf::new(), text).unwrap();
        assert_eq!(s.rules.len(), 4);
        assert_eq!(s.skipped, 0);
        assert_eq!(find(&s, "m").group, Group::Single);
        assert_eq!(find(&s, "m").words, ["吗", "嘛", "呣", "呒"]);
        assert_eq!(find(&s, "ma").words, ["吗", "嘛", "妈"]);
        assert_eq!(find(&s, "nihao").group, Group::Full);
        assert_eq!(find(&s, "nih").group, Group::Short);
        assert_eq!(find(&s, "nih").words, ["你 好", "你好"]);
    }

    #[test]
    fn abbreviations_merge_in_order_except_for_explicit_ones() {
        let text = "pin_cand_filter: ['da zhuan\t大专', 'da zhong\t大众 大专', 'da z\t打字', \
                    'bu hao chi\t不好吃', 'ni shuo\t你说', 'nih\t你还', 'ni hao\t你好']";
        let s = parse(PathBuf::new(), text).unwrap();
        assert_eq!(find(&s, "dazhuan").words, ["大专"]);
        assert_eq!(find(&s, "daz").words, ["打字"]);
        assert_eq!(find(&s, "daz").group, Group::Short);
        assert_eq!(find(&s, "dazh").words, ["大专", "大众"]);
        assert_eq!(find(&s, "nih").words, ["你还"]);
        for code in ["buhaoc", "buhaoch", "nis", "nish"] {
            assert_eq!(find(&s, code).group, Group::Short);
        }
    }

    #[test]
    fn duplicates_and_unsupported_codes_do_not_add_rows() {
        let text = "pin_cand_filter: [\"bing\\t病\", \"bing\\t并\", 'nü\t女', '你\t你', 'Ma\t吗', 'no tab', {}, 'm\t__patch', 'w\t我']";
        let s = parse(PathBuf::new(), text).unwrap();
        assert_eq!(s.skipped, 7);
        assert_eq!(s.rules.len(), 2);
        assert_eq!(s.rules[0].code, "bing");
        assert_eq!(s.rules[0].words, ["并"]);
        assert_eq!(s.rules[1].code, "w");
        for code in ["zh", "kk", "ng", "wsm", "sma", "s m", "buhaoch"] {
            assert_eq!(entry(&format!("{code}\t词")).unwrap().0.group, Group::Short, "{code}");
        }
        for code in ["zhi", "qu", "en", "lai", "er", "ta men de", "nihao"] {
            assert_eq!(entry(&format!("{code}\t词")).unwrap().0.group, Group::Full, "{code}");
        }
    }

    #[test]
    fn empty_invalid_and_excessive_inputs() {
        for text in ["{}", "pin_cand_filter: []", "pin_cand_filter: [wrong]"] {
            assert_eq!(parse(PathBuf::new(), text).unwrap_err(), ReadError::Empty);
        }
        for text in ["pin_cand_filter: [", "pin_cand_filter: bad"] {
            assert_eq!(parse(PathBuf::new(), text).unwrap_err(), ReadError::Invalid);
        }
        let text = format!("pin_cand_filter:\n{}", "  - x\t想\n".repeat(MAX_ROWS + 1));
        assert_eq!(parse(PathBuf::new(), &text).unwrap_err(), ReadError::Invalid);
        assert!(entry(&format!("m\t{}", "吗".repeat(MAX_ROW_BYTES))).is_none());
        assert!(entry(&format!("{}\t吗", "m".repeat(41))).is_none());
    }

    #[test]
    fn sandbox_uses_only_its_own_files_and_prefers_built_schema() {
        use std::fs;
        let root = std::env::temp_dir().join(format!("weasel-ice-{}", std::process::id()));
        let ctx = Context::sandbox(&root);
        let dir = root.join("Rime");
        let build = dir.join("build");
        let original = dir.join(SCHEMA);
        let compiled = build.join(SCHEMA);
        fs::create_dir(&root).unwrap();
        assert_eq!(load(&ctx).unwrap_err(), ReadError::Missing);
        fs::create_dir_all(&build).unwrap();
        fs::write(&original, "pin_cand_filter: ['m\t吗']").unwrap();
        assert_eq!(load(&ctx).unwrap().path, original);
        fs::write(&compiled, "pin_cand_filter: ['ma\t吗']").unwrap();
        let s = load(&ctx).unwrap();
        assert_eq!(s.path, compiled);
        assert_eq!(s.rules[0].code, "ma");
        fs::write(&compiled, "pin_cand_filter: []").unwrap();
        assert_eq!(load(&ctx).unwrap_err(), ReadError::Empty);
        fs::write(&compiled, " ".repeat(MAX_BYTES as usize + 1)).unwrap();
        assert_eq!(load(&ctx).unwrap_err(), ReadError::Invalid);
        fs::write(&compiled, [0xff, 0xff]).unwrap();
        assert_eq!(load(&ctx).unwrap_err(), ReadError::Invalid);
        fs::remove_file(&compiled).unwrap();
        fs::remove_file(&original).unwrap();
        fs::remove_dir(build).unwrap();
        fs::remove_dir(dir).unwrap();
        fs::remove_dir(root).unwrap();
    }
}
