use serde::{Deserialize, Serialize};
use serde_json::Value as Json;

use crate::engine::value::Value;

/// 本地 IPC 地址：Windows 用命名管道名，Unix 用 socket 文件路径
pub fn endpoint_for(session_id: &str) -> String {
    if cfg!(windows) {
        format!(r"\\.\pipe\kria-terminal-{session_id}")
    } else {
        format!("/tmp/kria-terminal-{session_id}.sock")
    }
}

/// Agent 侧 JSON 请求（JSON Lines）：一行一条
/// {"cmd":"list","query":"rust"}                 列出会话（可按标签/项目过滤）
/// {"cmd":"exec","session":"s-1","input":"..."}  把文本命令发到指定会话执行（复用文本入口的 AST 管线）
/// {"cmd":"attach","session":"s-1"}              确认挂载到会话
#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(tag = "cmd", rename_all = "lowercase")]
pub enum Request {
    List {
        query: Option<String>,
    },
    Exec {
        #[serde(default)]
        session: Option<String>,
        input: String,
    },
    Attach {
        session: String,
    },
    Free {
        session: String,
    },
}

/// 响应：用 JSON 值构造，保持字段灵活
#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct Response {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<Json>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl Response {
    pub fn ok(data: Json) -> Self {
        Response {
            ok: true,
            data: Some(data),
            error: None,
        }
    }

    pub fn err(msg: impl Into<String>) -> Self {
        Response {
            ok: false,
            data: None,
            error: Some(msg.into()),
        }
    }

    pub fn to_line(&self) -> String {
        serde_json::to_string(self).unwrap_or_else(|e| {
            format!(r#"{{"ok":false,"error":"序列化失败: {e}"}}"#)
        })
    }

    pub fn from_line(line: &str) -> Result<Self, String> {
        serde_json::from_str(line).map_err(|e| format!("响应解析失败: {e}"))
    }
}

pub fn values_to_json(items: Vec<Value>) -> Json {
    Json::Array(items.iter().map(|v| v.to_json()).collect())
}
