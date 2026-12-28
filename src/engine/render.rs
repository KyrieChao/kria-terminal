use std::collections::BTreeMap;

use crate::engine::commands::fs_cmd::{FS_ENTRY_TAG, format_time};
use crate::engine::value::{Stream, Value};

/// `clear` 在 REPL 里输出的 ANSI 序列：清屏 + 光标回到左上角
pub const CLEAR_SCREEN_SEQUENCE: &str = "\x1b[2J\x1b[H";

/// 人类交互式 REPL 的 `clear`。只由本地 REPL 与 `--attach` 的输入循环调用；
/// 它不是执行引擎命令，daemon / `--agent` 的 exec 都不认识它。
pub fn clear_screen() {
    use std::io::Write;
    print!("{CLEAR_SCREEN_SEQUENCE}");
    let _ = std::io::stdout().flush();
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum RenderMode {
    Name,
    Detail,
    Fields,
}

/// 字段块中 fs.entry 的已知字段顺序；其余字段（如 pick 的结果）按字典序排在后面
const FIELD_ORDER: [&str; 11] = [
    "type_tag",
    "path",
    "relative_path",
    "name",
    "type",
    "size",
    "mode",
    "modified",
    "accessed",
    "created",
    "symlink_target",
];

/// 原型渲染：Name 模式横向排列，其余逐行输出（之后会有独立的渲染/sink 层）
pub fn render_stream(stream: Stream, mode: RenderMode) {
    let mut names: Vec<String> = Vec::new();
    for item in stream {
        match item {
            Ok(Value::Record(fields)) => match mode {
                RenderMode::Name => {
                    if is_fs_entry(&fields) {
                        names.push(entry_label(&fields));
                    } else {
                        // 普通 Record（如 pick 的结果）没有 name 可排：先输出已攒的名字，保持流顺序
                        flush_names(&mut names);
                        println!("{}", fields_block(&fields));
                    }
                }
                RenderMode::Detail => println!("{}", detail_line(&fields)),
                RenderMode::Fields => println!("{}", fields_block(&fields)),
            },
            Ok(other) => {
                if mode == RenderMode::Name {
                    flush_names(&mut names);
                }
                println!("{}", scalar_text(&other));
            }
            Err(e) => eprintln!("错误: {e}"),
        }
    }
    if mode == RenderMode::Name {
        flush_names(&mut names);
    }
}

fn flush_names(names: &mut Vec<String>) {
    if !names.is_empty() {
        println!("{}", names.join("  "));
        names.clear();
    }
}

fn is_fs_entry(fields: &BTreeMap<String, Value>) -> bool {
    matches!(fields.get("type_tag"), Some(Value::Str(tag)) if tag == FS_ENTRY_TAG)
}

/// fs.entry 在 Name 模式的显示文本：目录加 / 后缀（ls -F 风格）
fn entry_label(fields: &BTreeMap<String, Value>) -> String {
    let name = display_field(fields, "name");
    if matches!(fields.get("type"), Some(Value::Str(t)) if t == "Dir") {
        format!("{name}/")
    } else {
        name
    }
}

/// ls -l 风格详情行：权限 大小 修改时间 名字
fn detail_line(fields: &BTreeMap<String, Value>) -> String {
    let mode = display_mode(fields);
    let size = display_field(fields, "size");
    let modified = match fields.get("modified") {
        Some(Value::Int(secs)) => format_time(*secs),
        // 缺失或 Null 时不能拿 0 去格式化，否则会显示成 1970 纪元时间
        _ => "-".to_string(),
    };
    format!("{mode} {size:>10} {modified} {}", display_field(fields, "name"))
}

/// 字段块：fs.entry 的已知字段按固定顺序，其余字段按字典序全部展示
fn fields_block(fields: &BTreeMap<String, Value>) -> String {
    let mut lines = Vec::new();
    for key in FIELD_ORDER {
        if let Some(v) = fields.get(key) {
            lines.push(field_line(key, v, fields));
        }
    }
    for (key, v) in fields {
        if FIELD_ORDER.contains(&key.as_str()) {
            continue;
        }
        lines.push(field_line(key, v, fields));
    }
    lines.join("\n")
}

fn field_line(key: &str, value: &Value, fields: &BTreeMap<String, Value>) -> String {
    let shown = match (key, value) {
        ("mode", _) => display_mode(fields),
        ("modified" | "accessed" | "created", Value::Int(secs)) => format_time(*secs),
        (_, Value::Null) => "-".to_string(),
        (_, other) => scalar_text(other),
    };
    format!("{key:<14} {shown}")
}

/// 人侧把八进制权限位渲染回 rwx 串；缺失时显示 -
fn display_mode(fields: &BTreeMap<String, Value>) -> String {
    match fields.get("mode") {
        Some(Value::Int(bits)) => {
            let tp = display_field(fields, "type");
            crate::engine::commands::fs_cmd::mode_string(*bits, &tp)
        }
        Some(Value::Str(s)) => s.clone(),
        _ => "-".to_string(),
    }
}

/// 标量/普通对象的人类可读文本：字符串不加引号，Null 显示 null，嵌套对象退化为 JSON
fn scalar_text(v: &Value) -> String {
    match v {
        Value::Str(s) => s.clone(),
        Value::Int(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        // 与 JSON 数字的文本表示保持一致（0.0 而不是 0），本地与 --attach 输出才一样
        Value::Float(f) => serde_json::Number::from_f64(*f)
            .map(|n| n.to_string())
            .unwrap_or_else(|| f.to_string()),
        Value::Null => "null".to_string(),
        // 列表与嵌套对象在 Fields 里退化为紧凑 JSON，保证内容不丢
        Value::List(_) | Value::Record(_) => serde_json::to_string(&v.to_json())
            .unwrap_or_else(|_| "-".to_string()),
    }
}

fn display_field(fields: &BTreeMap<String, Value>, key: &str) -> String {
    match fields.get(key) {
        Some(Value::Null) => "-".to_string(),
        Some(v) => scalar_text(v),
        None => "-".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(pairs: &[(&str, Value)]) -> BTreeMap<String, Value> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.clone()))
            .collect()
    }

    #[test]
    fn fields_block_shows_picked_and_other_fields() {
        // pick 产生的普通 Record 可能带来 ORDER 之外的键，不能悄悄丢掉
        let fields = record(&[
            ("size", Value::Int(3)),
            ("name", Value::Str("a.txt".into())),
            ("owner", Value::Record(record(&[("name", Value::Str("dell".into()))]))),
        ]);
        let text = fields_block(&fields);
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 3);
        assert!(lines.iter().any(|l| l.starts_with("name") && l.ends_with("a.txt")));
        assert!(lines.iter().any(|l| l.starts_with("size") && l.ends_with("3")));
        assert!(lines.iter().any(|l| l.starts_with("owner") && l.contains("dell")));
    }

    #[test]
    fn fields_block_shows_type_tag() {
        let fields = record(&[
            ("type_tag", Value::Str(FS_ENTRY_TAG.into())),
            ("name", Value::Str("a.txt".into())),
        ]);
        let text = fields_block(&fields);
        assert!(text.lines().any(|l| l.starts_with("type_tag") && l.ends_with(FS_ENTRY_TAG)));
    }

    #[test]
    fn name_mode_label_needs_fs_entry_tag() {
        let fields = record(&[
            ("type_tag", Value::Str(FS_ENTRY_TAG.into())),
            ("name", Value::Str("src".into())),
            ("type", Value::Str("Dir".into())),
        ]);
        assert!(is_fs_entry(&fields));
        assert_eq!(entry_label(&fields), "src/");

        // 没有 type_tag 的同形 Record 不算 fs.entry，避免靠字段形状猜类型
        let plain = record(&[
            ("name", Value::Str("src".into())),
            ("type", Value::Str("Dir".into())),
        ]);
        assert!(!is_fs_entry(&plain));
    }

    #[test]
    fn scalar_text_is_human_readable() {
        assert_eq!(scalar_text(&Value::Int(24)), "24");
        assert_eq!(scalar_text(&Value::Str("kria".into())), "kria");
        assert_eq!(scalar_text(&Value::Bool(true)), "true");
        assert_eq!(scalar_text(&Value::Float(0.0)), "0.0");
        assert_eq!(scalar_text(&Value::Float(2.5)), "2.5");
        assert_eq!(scalar_text(&Value::Null), "null");
        assert_eq!(CLEAR_SCREEN_SEQUENCE, "\x1b[2J\x1b[H");
    }

    #[test]
    fn detail_line_shows_dash_for_missing_size_and_modified() {
        // pick 之后再接 stat 会进入 Detail 模式：投影行可能没有 size / modified
        let picked = record(&[
            ("name", Value::Str("a".into())),
            ("type", Value::Str("File".into())),
        ]);
        let line = detail_line(&picked);
        assert_eq!(line, format!("- {:>10} - a", "-"), "缺失值应显示 -: {line}");
        assert!(!line.contains("1970"), "缺失的 modified 不能变成 1970 纪元时间: {line}");

        // modified 为 Null（文件系统不支持）时也应显示 -
        let null_time = record(&[
            ("name", Value::Str("a".into())),
            ("type", Value::Str("File".into())),
            ("size", Value::Int(3)),
            ("modified", Value::Null),
        ]);
        let line = detail_line(&null_time);
        assert_eq!(line, format!("- {:>10} - a", 3));
    }
}
