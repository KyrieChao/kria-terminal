//! 搜索：`fs.glob` 的路径匹配，以及 `text.grep` 的逐行字面子串查找。

use std::collections::{BTreeMap, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};

use crate::engine::commands::fs_cmd::record_for_path;
use crate::engine::value::{Stream, StreamError, Value};

pub const TEXT_MATCH_TAG: &str = "text.match";

fn slash_string(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

/// 匹配用的规范串：统一 `/`；Windows 下大小写不敏感
fn match_string(path: &Path) -> String {
    let s = slash_string(path);
    if cfg!(windows) {
        s.to_lowercase()
    } else {
        s
    }
}

/// 支持段内 `*`（任意非 / 序列）、`?`（单个字符）与整段 `**`（零或多段目录）
fn wildcard_match(pat: &[char], text: &[char]) -> bool {
    match pat.split_first() {
        None => text.is_empty(),
        Some(('*', rest)) => {
            if wildcard_match(rest, text) {
                return true;
            }
            if text.is_empty() {
                return false;
            }
            wildcard_match(pat, &text[1..])
        }
        Some(('?', rest)) => !text.is_empty() && wildcard_match(rest, &text[1..]),
        Some((c, rest)) => !text.is_empty() && *c == text[0] && wildcard_match(rest, &text[1..]),
    }
}

fn match_segments(pat: &[&str], path: &[&str]) -> bool {
    match pat.split_first() {
        None => path.is_empty(),
        Some((&"**", rest)) => {
            if match_segments(rest, path) {
                return true;
            }
            if path.is_empty() {
                return false;
            }
            match_segments(pat, &path[1..])
        }
        Some((seg, rest)) => {
            !path.is_empty()
                && wildcard_match(
                    &seg.chars().collect::<Vec<char>>(),
                    &path[0].chars().collect::<Vec<char>>(),
                )
                && match_segments(rest, &path[1..])
        }
    }
}

fn glob_match(pattern: &str, path: &str) -> bool {
    let pat: Vec<&str> = pattern.split('/').filter(|s| !s.is_empty()).collect();
    let path: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    match_segments(&pat, &path)
}

fn walk(base: &Path, pattern: &str, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(base) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if glob_match(pattern, &match_string(&path)) {
            out.push(path.clone());
        }
        if file_type.is_dir() {
            walk(&path, pattern, out);
        }
    }
}

/// `fs.glob <pattern>`：从模式中第一个通配符之前的字面目录开始递归遍历。
/// 返回 fs.entry 流（文件与目录都返回）；不跟随符号链接目录；按规范化路径排序。
pub fn fs_glob(pattern: &str, project_root: &Path) -> Stream {
    let abs = match std::path::absolute(Path::new(pattern)) {
        Ok(p) => p,
        Err(e) => {
            return Box::new(std::iter::once(Err(StreamError::item(format!(
                "fs.glob: {pattern}: {e}"
            )))));
        }
    };
    let abs_slash = slash_string(&abs);
    let Some(first_wildcard) = abs_slash.find(['*', '?']) else {
        // 无通配符：文件存在就给出一项，否则空流
        return match fs::symlink_metadata(&abs) {
            Ok(_) => match record_for_path(&abs, project_root) {
                Ok(v) => Box::new(std::iter::once(Ok(v))),
                Err(e) => Box::new(std::iter::once(Err(StreamError::item(e)))),
            },
            Err(_) => Box::new(std::iter::empty()),
        };
    };
    let base_str = match abs_slash[..first_wildcard].rfind('/') {
        Some(0) => "/".to_string(),
        Some(i) => abs_slash[..i].to_string(),
        None => ".".to_string(),
    };
    let mut base = PathBuf::from(&base_str);
    if cfg!(windows) && base_str.ends_with(':') {
        base = PathBuf::from(format!("{base_str}/"));
    }
    let pattern_match = match_string(&abs);
    let mut paths = Vec::new();
    walk(&base, &pattern_match, &mut paths);
    paths.sort_by_key(|p| match_string(p));
    paths.dedup();

    let root = project_root.to_path_buf();
    let results: Vec<Result<Value, StreamError>> = paths
        .into_iter()
        .map(|p| record_for_path(&p, &root).map_err(StreamError::item))
        .collect();
    Box::new(results.into_iter())
}

/// `text.grep`：把每个输入项当文件路径（Str，或带 path 字段的 Record），
/// 逐行做字面子串匹配，产出 `text.match` Record。读文件失败是 item 错误、继续下一项。
pub fn text_grep(input: Stream, pattern: String) -> Stream {
    let mut input = input;
    let mut pending: VecDeque<Result<Value, StreamError>> = VecDeque::new();
    let mut stopped = false;
    Box::new(std::iter::from_fn(move || loop {
        if let Some(item) = pending.pop_front() {
            return Some(item);
        }
        if stopped {
            return None;
        }
        let item = input.next()?;
        let path = match item {
            Err(e) => {
                if e.fatal {
                    stopped = true;
                }
                return Some(Err(e));
            }
            Ok(Value::Str(s)) => s,
            Ok(Value::Record(fields)) => match fields.get("path") {
                Some(Value::Str(s)) => s.clone(),
                _ => {
                    stopped = true;
                    return Some(Err(StreamError::fatal(
                        "text.grep: 输入 Record 缺少 path 字段".to_string(),
                    )));
                }
            },
            Ok(other) => {
                stopped = true;
                return Some(Err(StreamError::fatal(format!(
                    "text.grep: 输入不是路径 Str 或带 path 的 Record: {other:?}"
                ))));
            }
        };
        let text = match fs::read_to_string(&path) {
            Ok(t) => t,
            Err(e) => {
                return Some(Err(StreamError::item(format!(
                    "text.grep: {path}: {e}"
                ))));
            }
        };
        for (i, line) in text.lines().enumerate() {
            if line.contains(&pattern) {
                let mut fields = BTreeMap::new();
                fields.insert(
                    "type_tag".to_string(),
                    Value::Str(TEXT_MATCH_TAG.to_string()),
                );
                fields.insert("path".to_string(), Value::Str(path.clone()));
                fields.insert("line_no".to_string(), Value::Int(i as i64 + 1));
                fields.insert("line".to_string(), Value::Str(line.to_string()));
                pending.push_back(Ok(Value::Record(fields)));
            }
        }
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{TempDir, collect};

    #[test]
    fn glob_match_supports_star_question_and_globstar() {
        assert!(glob_match("a/*.rs", "a/main.rs"));
        assert!(!glob_match("a/*.rs", "a/sub/main.rs"));
        assert!(glob_match("a/**/*.rs", "a/main.rs"));
        assert!(glob_match("a/**/*.rs", "a/sub/deep/main.rs"));
        assert!(glob_match("a/?.txt", "a/1.txt"));
        assert!(!glob_match("a/?.txt", "a/12.txt"));
        assert!(glob_match("a/*", "a/anything"));
        assert!(!glob_match("a/*", "a/b/c"));
    }

    #[cfg(windows)]
    #[test]
    fn fs_glob_is_unicode_case_insensitive_on_windows() {
        let dir = TempDir::new("glob-unicode-case");
        std::fs::write(dir.path().join("Ä.txt"), "x").unwrap();
        let pattern = dir.path().join("ä*.txt");
        let out = collect(fs_glob(&pattern.to_string_lossy(), dir.path()));
        assert_eq!(out.len(), 1, "Windows glob 应做 Unicode 小写折叠: {out:?}");
    }
}
