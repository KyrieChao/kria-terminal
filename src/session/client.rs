//! 客户端入口：人侧（列出/挂载会话）与 Agent 侧（JSON Lines 结构化请求）

use std::io::{self, BufRead, Write};

use serde_json::json;

use crate::session::ipc::Client;
use crate::session::protocol::Response;

/// 探查会话是否仍存活：能连上 endpoint 才算活；连不上则清理残留注册文件
pub fn probe_alive(meta: &crate::session::SessionMeta) -> bool {
    match Client::connect(&meta.endpoint) {
        Ok(mut c) => {
            let probe = serde_json::to_string(&crate::session::protocol::Request::Attach {
                session: meta.id.clone(),
            })
            .unwrap_or_default();
            match c.send(&probe) {
                Ok(resp) => Response::from_line(&resp).map(|r| r.ok).unwrap_or(false),
                Err(_) => false,
            }
        }
        Err(_) => false,
    }
}

/// 释放会话：存活则终止 daemon 进程并删注册文件；已死则只删残留注册文件
pub fn free_session(id: &str) -> Result<(), String> {
    let Some(meta) = crate::session::load(id) else {
        return Err(format!("会话不存在: {id}"));
    };
    if probe_alive(&meta) {
        terminate_pid(meta.pid);
        // 给 daemon 一点时间自行退出并删元数据
        let mut waited = 0;
        while waited < 2000 && probe_alive(&meta) {
            std::thread::sleep(std::time::Duration::from_millis(100));
            waited += 100;
        }
    }
    crate::session::remove_meta(id);
    println!("已释放会话 {id}");
    Ok(())
}

#[cfg(windows)]
fn terminate_pid(pid: u32) {
    let _ = std::process::Command::new("taskkill")
        .args(["/F", "/PID", &pid.to_string()])
        .output();
}

#[cfg(unix)]
fn terminate_pid(pid: u32) {
    let _ = std::process::Command::new("kill").arg(pid.to_string()).output();
}

/// 列出所有存活会话：读注册表并对每个会话做存活探测，死会话清理掉
pub fn list_sessions(query: Option<&str>) -> Result<(), String> {
    let metas: Vec<_> = crate::session::load_all()
        .into_iter()
        .filter(|m| m.matches(query))
        .filter(|m| {
            let alive = probe_alive(m);
            if !alive {
                crate::session::remove_meta(&m.id);
            }
            alive
        })
        .collect();
    if metas.is_empty() {
        println!("没有匹配的会话");
        return Ok(());
    }
    for m in metas {
        let tags = if m.tags.is_empty() {
            "-".to_string()
        } else {
            m.tags.join(",")
        };
        println!(
            "{}{}\t{}\t[{}]\t{}\tpid={}",
            m.id,
            " ".repeat(0),
            m.label,
            tags,
            m.project_root,
            m.pid
        );
    }
    Ok(())
}

/// 挂载到已有会话，进入交互式 REPL（每个输入转发给 daemon 执行）
pub fn attach(session_id: &str) -> Result<(), String> {
    let meta = crate::session::load(session_id).ok_or_else(|| format!("会话不存在: {session_id}"))?;
    let endpoint = meta.endpoint.clone();
    let mut client = Client::connect(&endpoint)?;
    // 先用 Attach 确认会话存活
    let req = serde_json::to_string(&crate::session::protocol::Request::Attach {
        session: session_id.to_string(),
    })
    .map_err(|e| e.to_string())?;
    let resp = client.send(&req)?;
    let resp = Response::from_line(&resp)?;
    if !resp.ok {
        return Err(resp.error.unwrap_or_else(|| "挂载失败".into()));
    }
    println!(
        "已挂载会话 {} [{}]  项目根 {}  (输入 exit 退出)",
        meta.id, meta.label, meta.project_root
    );

    loop {
        print!("[{}]> ", session_id);
        io::stdout().flush().ok();
        let mut input = String::new();
        match io::stdin().read_line(&mut input) {
            Ok(0) => break,
            Ok(_) => {
                let input = input.trim();
                if input.is_empty() {
                    continue;
                }
                if input == "exit" {
                    break;
                }
                if input == "clear" {
                    crate::engine::render::clear_screen();
                    continue;
                }
                let req = serde_json::to_string(&crate::session::protocol::Request::Exec {
                    session: Some(session_id.to_string()),
                    input: input.to_string(),
                })
                .map_err(|e| e.to_string())?;
                let resp = client.send(&req)?;
                let parsed = Response::from_line(&resp)?;
                if parsed.ok {
                    print_exec_result(&parsed);
                } else {
                    eprintln!("错误: {}", parsed.error.unwrap_or_default());
                }
            }
            Err(e) => {
                eprintln!("读输入失败: {e}");
                break;
            }
        }
    }
    Ok(())
}

/// 把 daemon 返回的执行结果按人侧视角打印（Name 横向 / Detail / Fields）
fn print_exec_result(resp: &Response) {
    let Some(data) = &resp.data else { return };
    let mode = data.get("mode").and_then(|m| m.as_str()).unwrap_or("Name");
    let items = data
        .get("items")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    if let Some(errors) = data.get("errors").and_then(|v| v.as_array()) {
        for e in errors {
            if let Some(s) = e.as_str() {
                eprintln!("错误: {s}");
            }
        }
    }
    match mode {
        "Name" => {
            for line in name_mode_lines(&items) {
                println!("{line}");
            }
        }
        _ => {
            for item in &items {
                println!("{}", format_item(item, mode));
            }
        }
    }
}

/// Name 模式的输出行，与本地 `render::render_stream` 保持一致：
/// fs.entry 名字横向攒成一行；普通 Record（如 pick 结果）是字段块；
/// 标量（如 `get .name` 的结果）每项一行，不能和名字混在一行。
fn name_mode_lines(items: &[serde_json::Value]) -> Vec<String> {
    let mut lines = Vec::new();
    let mut names: Vec<String> = Vec::new();
    for v in items {
        if v.is_object() && is_fs_entry_json(v) {
            names.push(fs_entry_label_json(v));
        } else if v.is_object() {
            flush_names_json(&mut names, &mut lines);
            lines.push(format_item(v, "Fields"));
        } else {
            flush_names_json(&mut names, &mut lines);
            lines.push(scalar_text_json(v));
        }
    }
    flush_names_json(&mut names, &mut lines);
    lines
}

fn format_item(item: &serde_json::Value, mode: &str) -> String {
    // 标量（Int/Bool/Null/Str 等）在任意模式下都按人类可读文本单独输出
    if !item.is_object() {
        return scalar_text_json(item);
    }
    match mode {
        "Detail" => {
            let mode_s = item_mode_string(item);
            // 与本地 render::detail_line 对齐：缺失的 size 显示 - 而不是 -1
            let size = item
                .get("size")
                .and_then(|v| v.as_i64())
                .map(|n| n.to_string())
                .unwrap_or_else(|| "-".to_string());
            let name = item.get("name").and_then(|v| v.as_str()).unwrap_or("-");
            let modified = item
                .get("modified")
                .and_then(|v| v.as_i64())
                .map(crate::engine::commands::fs_cmd::format_time)
                .unwrap_or_else(|| "-".into());
            format!("{mode_s} {size:>10} {modified} {name}")
        }
        "Fields" => fields_block_json(item),
        _ => item.to_string(),
    }
}

/// 与本地 render::fields_block 同样的字段顺序；不认识的字段按原有（字典）序追加
const CLIENT_FIELD_ORDER: [&str; 11] = [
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

fn fields_block_json(item: &serde_json::Value) -> String {
    let Some(obj) = item.as_object() else {
        return scalar_text_json(item);
    };
    let mut keys: Vec<&String> = obj.keys().collect();
    keys.sort_by_key(|k| {
        CLIENT_FIELD_ORDER
            .iter()
            .position(|known| known == &k.as_str())
            .unwrap_or(CLIENT_FIELD_ORDER.len())
    });
    let mut lines = Vec::new();
    for key in keys {
        let Some(v) = obj.get(key) else { continue };
        let shown = match (key.as_str(), v) {
            ("mode", _) => item_mode_string(item),
            ("modified" | "accessed" | "created", serde_json::Value::Number(n)) => n
                .as_i64()
                .map(crate::engine::commands::fs_cmd::format_time)
                .unwrap_or_else(|| "-".into()),
            (_, serde_json::Value::Null) => "-".to_string(),
            (_, serde_json::Value::String(s)) => s.clone(),
            (_, other) => other.to_string(),
        };
        lines.push(format!("{key:<14} {shown}"));
    }
    lines.join("\n")
}

fn is_fs_entry_json(v: &serde_json::Value) -> bool {
    v.get("type_tag").and_then(|t| t.as_str()) == Some(crate::engine::commands::fs_cmd::FS_ENTRY_TAG)
}

/// fs.entry 的 Name 模式文本：目录加 / 后缀
fn fs_entry_label_json(v: &serde_json::Value) -> String {
    let name = v.get("name").and_then(|n| n.as_str()).unwrap_or("-");
    if v.get("type").and_then(|t| t.as_str()) == Some("Dir") {
        format!("{name}/")
    } else {
        name.to_string()
    }
}

fn flush_names_json(names: &mut Vec<String>, lines: &mut Vec<String>) {
    if !names.is_empty() {
        lines.push(names.join("  "));
        names.clear();
    }
}

/// 标量（以及非对象的意外值）的人类可读文本，与本地 render 的标量输出一致
fn scalar_text_json(v: &serde_json::Value) -> String {
    match v {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Null => "null".to_string(),
        other => other.to_string(),
    }
}

/// Agent 响应里的 mode 是八进制权限位整数（如 666），人侧展示时渲染回 rwx 串
fn item_mode_string(item: &serde_json::Value) -> String {
    match item.get("mode") {
        Some(serde_json::Value::Number(n)) => {
            let bits = n.as_i64().unwrap_or(0);
            let tp = item
                .get("type")
                .and_then(|t| t.as_str())
                .unwrap_or("");
            crate::engine::commands::fs_cmd::mode_string(bits, tp)
        }
        Some(serde_json::Value::String(s)) => s.clone(),
        _ => "-".to_string(),
    }
}

/// Agent 入口：从 stdin 逐行读 JSON 请求，逐行写 JSON 响应
/// default_session 由 --agent --session <id> 绑定；exec 未带 session 时用它
pub fn agent_loop(default_session: Option<String>) -> Result<(), String> {
    let stdin = io::stdin();
    let mut stdout = io::stdout();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let resp = handle_agent_request(line, default_session.as_deref());
        writeln!(stdout, "{resp}").map_err(|e| e.to_string())?;
        stdout.flush().map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// 处理一条 Agent 请求：list / attach 直接读注册表或连会话；exec 转发给会话 daemon
fn handle_agent_request(line: &str, default_session: Option<&str>) -> String {
    // 先用通用的 JSON 解析请求类型，若解析失败返回错误响应
    let mut req = match serde_json::from_str::<crate::session::protocol::Request>(line) {
        Ok(r) => r,
        Err(e) => return Response::err(format!("请求解析失败: {e}")).to_line(),
    };
    // exec 未带 session 时回落到 --session 绑定的默认会话
    if let crate::session::protocol::Request::Exec { session, .. } = &mut req
        && session.is_none()
    {
        *session = default_session.map(str::to_string);
        if session.is_none() {
            return Response::err("exec 需要 session 字段，或启动时使用 --agent --session <id>").to_line();
        }
    }

    match req {
        crate::session::protocol::Request::Free { session } => match free_session(&session) {
            Ok(()) => Response::ok(json!({ "freed": session })).to_line(),
            Err(e) => Response::err(e).to_line(),
        },
        crate::session::protocol::Request::List { query } => {
            let metas: Vec<_> = crate::session::load_all()
                .into_iter()
                .filter(|m| m.matches(query.as_deref()))
                .filter(|m| {
                    let alive = probe_alive(m);
                    if !alive {
                        crate::session::remove_meta(&m.id);
                    }
                    alive
                })
                .map(|m| {
                    json!({
                        "id": m.id,
                        "label": m.label,
                        "tags": m.tags,
                        "project_root": m.project_root,
                        "pid": m.pid,
                        "endpoint": m.endpoint,
                    })
                })
                .collect();
            Response::ok(json!(metas)).to_line()
        }
        crate::session::protocol::Request::Attach { session } => match crate::session::load(&session) {
            Some(m) => {
                // 尝试连一下确认 daemon 存活
                match Client::connect(&m.endpoint) {
                    Ok(mut c) => {
                        let probe = serde_json::to_string(&crate::session::protocol::Request::Attach {
                            session: session.clone(),
                        })
                        .unwrap_or_default();
                        match c.send(&probe).map_err(|e| e.to_string()).and_then(|r| Response::from_line(&r)) {
                            Ok(resp) if resp.ok => Response::ok(json!({
                                "id": m.id,
                                "label": m.label,
                                "tags": m.tags,
                                "project_root": m.project_root,
                                "endpoint": m.endpoint,
                            }))
                            .to_line(),
                            Ok(resp) => Response::err(resp.error.unwrap_or_else(|| "挂载失败".into())).to_line(),
                            Err(e) => Response::err(e).to_line(),
                        }
                    }
                    Err(e) => Response::err(e).to_line(),
                }
            }
            None => Response::err(format!("会话不存在: {session}")).to_line(),
        },
        crate::session::protocol::Request::Exec {
            session: Some(session_id),
            input,
        } => {
            let Some(meta) = crate::session::load(&session_id) else {
                return Response::err(format!("会话不存在: {session_id}")).to_line();
            };
            let mut c = match Client::connect(&meta.endpoint) {
                Ok(c) => c,
                Err(e) => return Response::err(e).to_line(),
            };
            // 重新序列化补全后的请求（session 已填好），再转发给 daemon
            let forward = serde_json::to_string(&crate::session::protocol::Request::Exec {
                session: Some(session_id),
                input,
            })
            .unwrap_or_else(|_| line.to_string());
            match c.send(&forward) {
                Ok(resp) => resp,
                Err(e) => Response::err(e).to_line(),
            }
        }
        crate::session::protocol::Request::Exec { session: None, .. } => {
            Response::err("exec 需要 session 字段").to_line()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn fields_block_json_includes_type_tag_and_generic_keys() {
        let entry = json!({
            "type_tag": "fs.entry",
            "name": "a.txt",
            "size": 3,
            "type": "File",
            "mode": 438,
            "modified": 0
        });
        let text = format_item(&entry, "Fields");
        assert!(text.lines().any(|l| l.starts_with("type_tag") && l.ends_with("fs.entry")));

        let picked = json!({"name": "a.txt", "owner": "dell"});
        let text = format_item(&picked, "Fields");
        assert!(text.lines().any(|l| l.starts_with("name") && l.ends_with("a.txt")));
        assert!(text.lines().any(|l| l.starts_with("owner") && l.ends_with("dell")));
    }

    #[test]
    fn format_item_prints_scalars_plainly() {
        assert_eq!(format_item(&json!(24), "Fields"), "24");
        assert_eq!(format_item(&json!("abc"), "Name"), "abc");
        assert_eq!(format_item(&json!(null), "Detail"), "null");
        // 与本地 render::scalar_text 对齐：0.0 不能显示成 0
        assert!(format_item(&json!({"cpu_percent": 0.0}), "Fields").contains("0.0"));
    }

    #[test]
    fn detail_format_uses_dash_for_missing_size_and_modified_like_local() {
        // 与本地 render::detail_line 对齐：pick 后的行可能没有 size / modified，显示 - 而不是 -1 或纪元时间
        let picked = json!({"name": "a", "type": "File"});
        assert_eq!(format_item(&picked, "Detail"), format!("- {:>10} - a", "-"));
    }

    #[test]
    fn name_mode_lines_mirror_local_renderer() {
        let entry = |name: &str| json!({"type_tag": "fs.entry", "name": name, "type": "File"});
        let dir = json!({"type_tag": "fs.entry", "name": "sub", "type": "Dir"});
        assert_eq!(name_mode_lines(&[entry("a.rs"), dir]), vec!["a.rs  sub/"]);

        // get .name 的标量每项一行，与本地 render_stream 一致（不能拼成同一行）
        assert_eq!(
            name_mode_lines(&[json!("a.rs"), json!("b.rs")]),
            vec!["a.rs", "b.rs"]
        );

        // 普通 Record 走字段块；遇到它或标量前先把已攒的名字冲刷出去，保持流顺序
        let lines = name_mode_lines(&[
            entry("a.rs"),
            json!({"name": "picked", "size": 2}),
            json!(24),
        ]);
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[0], "a.rs");
        assert!(lines[1].contains("picked") && lines[1].contains("2"));
        assert_eq!(lines[2], "24");
    }
}
