use std::collections::BTreeMap;

use crate::fs_cmd::format_time;
use crate::value::{Stream, Value};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum RenderMode {
    Name,
    Detail,
    Fields,
}

/// 原型渲染：Name 模式横向排列，其余逐行输出（之后会有独立的渲染/sink 层）
pub fn render_stream(stream: Stream, mode: RenderMode) {
    let mut names: Vec<String> = Vec::new();
    for item in stream {
        match item {
            Ok(Value::Record(f)) => match mode {
                RenderMode::Name => {
                    let name = display_field(&f, "name");
                    // 目录加 / 后缀，区分文件与目录（ls -F 风格）
                    if matches!(f.get("type"), Some(Value::Str(t)) if t == "Dir") {
                        names.push(format!("{name}/"));
                    } else {
                        names.push(name);
                    }
                }
                RenderMode::Detail => println!("{}", detail_line(&f)),
                RenderMode::Fields => println!("{}", fields_block(&f)),
            },
            Ok(Value::Str(s)) => println!("{s}"),
            Ok(other) => println!("{other:?}"),
            Err(e) => eprintln!("错误: {e}"),
        }
    }
    if mode == RenderMode::Name && !names.is_empty() {
        println!("{}", names.join("  "));
    }
}

/// ls -l 风格详情行：权限 大小 修改时间 名字
fn detail_line(fields: &BTreeMap<String, Value>) -> String {
    let mode = display_field(fields, "mode");
    let size = display_field(fields, "size");
    let secs = match fields.get("modified") {
        Some(Value::Int(s)) => *s,
        _ => 0,
    };
    format!(
        "{mode} {size:>10} {} {}",
        format_time(secs),
        display_field(fields, "name")
    )
}

/// fs.stat 的字段块输出（按固定顺序展示全部字段）
fn fields_block(fields: &BTreeMap<String, Value>) -> String {
    const ORDER: [&str; 11] = [
        "path",
        "relative_path",
        "name",
        "type",
        "size",
        "mode",
        "modified",
        "accessed",
        "created",
        "readonly",
        "symlink_target",
    ];
    let mut lines = Vec::new();
    for key in ORDER {
        let Some(v) = fields.get(key) else { continue };
        let shown = match v {
            Value::Int(n) if matches!(key, "modified" | "accessed" | "created") => {
                format_time(*n)
            }
            Value::Null => "-".to_string(),
            _ => display_field(fields, key),
        };
        lines.push(format!("{key:<14} {shown}"));
    }
    lines.join("\n")
}

fn display_field(fields: &BTreeMap<String, Value>, key: &str) -> String {
    match fields.get(key) {
        Some(Value::Str(s)) => s.clone(),
        Some(Value::Int(n)) => n.to_string(),
        Some(Value::Bool(b)) => b.to_string(),
        _ => "-".to_string(),
    }
}
