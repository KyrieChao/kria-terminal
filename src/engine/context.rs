use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::engine::value::Value;

/// 项目根探测：显式项目文件（.kria_terminal.toml）优先，其次启发式标记，最后回退 start
fn find_project_root(start: &Path) -> PathBuf {
    const PROJECT_FILES: [&str; 1] = [".kria_terminal.toml"];
    if let Some(dir) = start
        .ancestors()
        .find(|d| PROJECT_FILES.iter().any(|f| d.join(f).exists()))
    {
        return dir.to_path_buf();
    }
    const MARKERS: [&str; 7] = [
        ".git",
        ".hg",
        "Cargo.toml",
        "package.json",
        "pyproject.toml",
        "go.mod",
        "pom.xml",
    ];
    if let Some(dir) = start
        .ancestors()
        .find(|d| MARKERS.iter().any(|m| d.join(m).exists()))
    {
        return dir.to_path_buf();
    }
    start.to_path_buf()
}

/// 会话执行上下文：项目根只解析一次并缓存，命令只消费结果不自己探测
pub struct Context {
    pub project_root: PathBuf,
    /// 会话变量（`let` 定义）；只在 Kria 内部可见，不传给子进程
    pub vars: BTreeMap<String, Value>,
}

impl Context {
    pub fn discover() -> Self {
        let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        Context {
            project_root: find_project_root(&cwd),
            vars: BTreeMap::new(),
        }
    }

    pub fn cd(&mut self, target: &str) -> Result<(), String> {
        std::env::set_current_dir(target).map_err(|e| format!("cd: {target}: {e}"))?;
        let cwd = std::env::current_dir().map_err(|e| format!("cd: {e}"))?;
        self.project_root = find_project_root(&cwd);
        Ok(())
    }
}

pub fn home_dir() -> Result<String, String> {
    std::env::var("HOME")
        .or_else(|_| std::env::var("USERPROFILE"))
        .map_err(|_| "cd: 找不到 HOME / USERPROFILE".to_string())
}

fn component_eq(a: &std::path::Component, b: &std::path::Component) -> bool {
    if cfg!(windows) {
        // Windows 盘符/路径大小写不敏感，统一按 ASCII 小写比较
        a.as_os_str()
            .to_string_lossy()
            .eq_ignore_ascii_case(&b.as_os_str().to_string_lossy())
    } else {
        a == b
    }
}

/// target 在 root 之下时返回相对 root 的路径；不在项目内返回 None
pub fn relative_under(root: &Path, target: &Path) -> Option<PathBuf> {
    let r: Vec<_> = root.components().collect();
    let t: Vec<_> = target.components().collect();
    if t.len() < r.len() || !r.iter().zip(&t).all(|(a, b)| component_eq(a, b)) {
        return None;
    }
    let mut out = PathBuf::new();
    for c in &t[r.len()..] {
        out.push(c.as_os_str());
    }
    if out.as_os_str().is_empty() {
        out.push(".");
    }
    Some(out)
}
