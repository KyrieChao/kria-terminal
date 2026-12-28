//! 会话与进程间通信层：会话注册表 / Session 状态，以及 protocol / ipc / daemon / client。

pub mod client;
pub mod daemon;
pub mod ipc;
pub mod protocol;

use std::fs;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::engine::context::Context;

/// 会话元数据：写进磁盘注册表，供 Agent / 客户端发现与匹配
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionMeta {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub tags: Vec<String>,
    pub project_root: String,
    pub pid: u32,
    pub endpoint: String,
}

impl SessionMeta {
    /// 按标签或项目根/路径匹配；没有过滤条件时恒为 true
    pub fn matches(&self, query: Option<&str>) -> bool {
        let Some(q) = query else { return true };
        let q = q.to_lowercase();
        self.id.to_lowercase().contains(&q)
            || self.label.to_lowercase().contains(&q)
            || self.tags.iter().any(|t| t.to_lowercase().contains(&q))
            || self.project_root.to_lowercase().contains(&q)
    }
}

/// 注册表目录：<配置目录>/sessions/
pub fn registry_dir() -> PathBuf {
    let base = std::env::var("KRIA_SESSION_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| {
            let home = std::env::var("HOME")
                .or_else(|_| std::env::var("USERPROFILE"))
                .unwrap_or_else(|_| ".".to_string());
            PathBuf::from(home).join(".kria").join("sessions")
        });
    let _ = fs::create_dir_all(&base);
    base
}

pub fn meta_path(id: &str) -> PathBuf {
    registry_dir().join(format!("{id}.json"))
}

pub fn save_meta(meta: &SessionMeta) -> Result<(), String> {
    let json = serde_json::to_string_pretty(meta).map_err(|e| e.to_string())?;
    fs::write(meta_path(&meta.id), json).map_err(|e| format!("写入会话元数据失败: {e}"))
}

pub fn remove_meta(id: &str) {
    let _ = fs::remove_file(meta_path(id));
}

pub fn load_all() -> Vec<SessionMeta> {
    let mut out = Vec::new();
    let Ok(entries) = fs::read_dir(registry_dir()) else {
        return out;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        if let Ok(text) = fs::read_to_string(&path)
            && let Ok(meta) = serde_json::from_str::<SessionMeta>(&text)
        {
            out.push(meta);
        }
    }
    out.sort_by(|a, b| a.id.cmp(&b.id));
    out
}

pub fn load(id: &str) -> Option<SessionMeta> {
    let text = fs::read_to_string(meta_path(id)).ok()?;
    serde_json::from_str(&text).ok()
}

/// 生成会话 id：s-<pid>-<时间戳低位>，避免同进程重复
pub fn new_id() -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("s-{}-{:x}", std::process::id(), nanos & 0xffff)
}

/// 会话运行态：Context（第一版只持有上下文）
pub struct Session {
    pub context: Context,
}

impl Session {
    pub fn new() -> Self {
        Session {
            context: Context::discover(),
        }
    }

    pub fn with_context(context: Context) -> Self {
        Session { context }
    }
}

impl Default for Session {
    fn default() -> Self {
        Self::new()
    }
}
