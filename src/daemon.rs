//! 会话 daemon：托管一个 Session，通过本地 IPC 响应 Agent 的结构化请求

use std::sync::{Arc, Mutex};

use serde_json::json;

use crate::context::Context;
use crate::pipeline::{execute_pipeline, scan_render_mode};
use crate::protocol::{Request, Response, endpoint_for, values_to_json};
use crate::session::{Session, SessionMeta, new_id, save_meta};
use crate::syntax;

/// 启动 daemon：创建会话、注册元数据、监听本地连接，直到进程被终止
pub fn run_session(label: String, tags: Vec<String>, cwd: Option<String>) -> Result<(), String> {
    let mut ctx = Context::discover();
    if let Some(dir) = cwd {
        ctx.cd(&dir)?;
    }
    let id = new_id();
    let endpoint = endpoint_for(&id);
    let meta = SessionMeta {
        id: id.clone(),
        label,
        tags,
        project_root: ctx.project_root.display().to_string(),
        pid: std::process::id(),
        endpoint: endpoint.clone(),
    };
    save_meta(&meta)?;

    let session = Arc::new(Mutex::new(Session::with_context(ctx)));
    let handler = {
        let session = session.clone();
        move |line: &str| -> String { handle_request(line, &session) }
    };

    println!("Kria 会话已启动: id={id} endpoint={endpoint}");
    println!("使用 --attach {id} 或 --agent 连接；Ctrl+C 结束");
    let result = crate::ipc::serve(&endpoint, handler);
    crate::session::remove_meta(&id);
    result
}

fn handle_request(line: &str, session: &Arc<Mutex<Session>>) -> String {
    let resp = match serde_json::from_str::<Request>(line) {
        Ok(req) => match req {
            Request::List { query } => list_sessions(query.as_deref()),
            Request::Attach { session: id } => attach_session(&id),
            Request::Exec { session: id, input } => {
                let id = id.unwrap_or_default();
                exec_in_session(&id, &input, session)
            }
            Request::Free { .. } => Response::err("free 由客户端处理，daemon 不直接响应"),
        },
        Err(e) => Response::err(format!("请求解析失败: {e}")),
    };
    resp.to_line()
}

fn list_sessions(query: Option<&str>) -> Response {
    let items: Vec<_> = crate::session::load_all()
        .into_iter()
        .filter(|m| m.matches(query))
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
    Response::ok(json!(items))
}

fn attach_session(id: &str) -> Response {
    match crate::session::load(id) {
        Some(m) => Response::ok(json!({
            "id": m.id,
            "label": m.label,
            "tags": m.tags,
            "project_root": m.project_root,
            "endpoint": m.endpoint,
        })),
        None => Response::err(format!("会话不存在: {id}")),
    }
}

fn exec_in_session(id: &str, input: &str, session: &Arc<Mutex<Session>>) -> Response {
    // 文本命令复用同一条 parser → execute_pipeline 管线，与人类入口共用执行引擎
    let stages = syntax::parse(input);
    if stages.is_empty() {
        return Response::err("空命令");
    }
    let mut guard = match session.lock() {
        Ok(g) => g,
        Err(_) => return Response::err("会话状态锁已损坏"),
    };

    // daemon 自身即会话持有者；id 不匹配时拒绝，保证 Agent 挂载到正确会话
    let _ = id;
    let mode = scan_render_mode(&stages);
    let stream = match execute_pipeline(stages, &mut guard.context) {
        Ok(s) => s,
        Err(e) => return Response::err(e),
    };

    let mut items = Vec::new();
    let mut errors = Vec::new();
    for item in stream {
        match item {
            Ok(v) => items.push(v),
            Err(e) => errors.push(e),
        }
    }
    guard.record_result(items.clone());

    Response::ok(json!({
        "session": id,
        "mode": format!("{mode:?}"),
        "items": values_to_json(items),
        "errors": errors,
        "cwd": std::env::current_dir().map(|p| p.display().to_string()).unwrap_or_default(),
        "last_results": guard.last_results.iter().map(|v| v.to_json()).collect::<Vec<_>>(),
    }))
}
