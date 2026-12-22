//! 客户端入口：人侧（列出/挂载会话）与 Agent 侧（JSON Lines 结构化请求）

use std::io::{self, BufRead, Write};

use serde_json::json;

use crate::ipc::Client;
use crate::protocol::Response;

/// 探查会话是否仍存活：能连上 endpoint 才算活；连不上则清理残留注册文件
pub fn probe_alive(meta: &crate::session::SessionMeta) -> bool {
    match Client::connect(&meta.endpoint) {
        Ok(mut c) => {
            let probe = serde_json::to_string(&crate::protocol::Request::Attach {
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
    let req = serde_json::to_string(&crate::protocol::Request::Attach {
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
                let req = serde_json::to_string(&crate::protocol::Request::Exec {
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
            let names: Vec<String> = items
                .iter()
                .map(|v| {
                    // 字符串结果（如 pwd）或 record 的 name
                    if let Some(s) = v.as_str() {
                        s.to_string()
                    } else if let Some(name) = v.get("name").and_then(|n| n.as_str()) {
                        if v.get("type").and_then(|t| t.as_str()) == Some("Dir") {
                            format!("{name}/")
                        } else {
                            name.to_string()
                        }
                    } else {
                        v.to_string()
                    }
                })
                .collect();
            if !names.is_empty() {
                println!("{}", names.join("  "));
            }
        }
        _ => {
            for item in &items {
                println!("{}", format_item(item, mode));
            }
        }
    }
}

fn format_item(item: &serde_json::Value, mode: &str) -> String {
    match mode {
        "Detail" => {
            let mode_s = item.get("mode").and_then(|v| v.as_str()).unwrap_or("-");
            let size = item.get("size").and_then(|v| v.as_i64()).unwrap_or(-1);
            let name = item.get("name").and_then(|v| v.as_str()).unwrap_or("-");
            let modified = item
                .get("modified")
                .and_then(|v| v.as_i64())
                .map(|s| crate::fs_cmd::format_time(s))
                .unwrap_or_else(|| "-".into());
            format!("{mode_s} {size:>10} {modified} {name}")
        }
        "Fields" => {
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
                let Some(v) = item.get(key) else { continue };
                let shown = match (key, v) {
                    (k, serde_json::Value::Number(n))
                        if matches!(k, "modified" | "accessed" | "created") =>
                    {
                        n.as_i64()
                            .map(crate::fs_cmd::format_time)
                            .unwrap_or_else(|| "-".into())
                    }
                    (_, serde_json::Value::Null) => "-".to_string(),
                    (_, serde_json::Value::String(s)) => s.clone(),
                    (_, other) => other.to_string(),
                };
                lines.push(format!("{key:<14} {shown}"));
            }
            lines.join("\n")
        }
        _ => item.to_string(),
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
    let mut req = match serde_json::from_str::<crate::protocol::Request>(line) {
        Ok(r) => r,
        Err(e) => return Response::err(format!("请求解析失败: {e}")).to_line(),
    };
    // exec 未带 session 时回落到 --session 绑定的默认会话
    if let crate::protocol::Request::Exec { session, .. } = &mut req
        && session.is_none()
    {
        *session = default_session.map(str::to_string);
        if session.is_none() {
            return Response::err("exec 需要 session 字段，或启动时使用 --agent --session <id>").to_line();
        }
    }

    match req {
        crate::protocol::Request::Free { session } => match free_session(&session) {
            Ok(()) => Response::ok(json!({ "freed": session })).to_line(),
            Err(e) => Response::err(e).to_line(),
        },
        crate::protocol::Request::List { query } => {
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
        crate::protocol::Request::Attach { session } => match crate::session::load(&session) {
            Some(m) => {
                // 尝试连一下确认 daemon 存活
                match Client::connect(&m.endpoint) {
                    Ok(mut c) => {
                        let probe = serde_json::to_string(&crate::protocol::Request::Attach {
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
        crate::protocol::Request::Exec {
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
            let forward = serde_json::to_string(&crate::protocol::Request::Exec {
                session: Some(session_id),
                input,
            })
            .unwrap_or_else(|_| line.to_string());
            match c.send(&forward) {
                Ok(resp) => resp,
                Err(e) => Response::err(e).to_line(),
            }
        }
        crate::protocol::Request::Exec { session: None, .. } => {
            Response::err("exec 需要 session 字段").to_line()
        }
    }
}
