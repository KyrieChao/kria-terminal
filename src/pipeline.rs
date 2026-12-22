use crate::context::{Context, home_dir};
use crate::expr::parse_expr;
use crate::fs_cmd::{fs_list, fs_stat};
use crate::ops::filter_stream;
use crate::render::{RenderMode, render_stream};
use crate::syntax::{Arg, Stage};
use crate::value::{Stream, Value};

/// 执行层：只分派与串流，返回惰性流，不碰渲染也不碰 stdout
pub fn execute_pipeline(stages: Vec<Stage>, ctx: &mut Context) -> Result<Stream, String> {
    let mut stream: Stream = Box::new(std::iter::empty());
    let mut has_input = false;

    for stage in stages {
        stream = match stage.cmd.as_str() {
            "fs.list" => {
                let path = match stage.args.first() {
                    Some(arg) => match arg.as_str() {
                        Some(s) => s.to_string(),
                        None => return Err("fs.list 不接受 { } 块".into()),
                    },
                    None => ".".to_string(),
                };
                has_input = true;
                fs_list(&path, &ctx.project_root)
            }
            "filter" => {
                if !has_input {
                    return Err(format!("{} 需要管道输入", stage.cmd));
                }
                let cond = match stage.args.first() {
                    Some(Arg::Block(s)) => s.as_str(),
                    _ => return Err(format!("{} 需要 {{ 条件 }} 块", stage.cmd)),
                };
                filter_stream(stream, parse_expr(cond)?, "filter")
            }
            "stat" => {
                if !has_input {
                    return Err("stat 需要管道输入".into());
                }
                match stage.args.first() {
                    Some(Arg::Block(s)) => filter_stream(stream, parse_expr(s)?, "stat"),
                    Some(_) => return Err("stat 只接受 { 条件 } 块".into()),
                    None => stream,
                }
            }
            "fs.stat" => {
                let paths: Vec<String> = stage
                    .args
                    .iter()
                    .map(|a| {
                        a.as_str()
                            .map(str::to_string)
                            .ok_or_else(|| "fs.stat 不接受 { } 块".to_string())
                    })
                    .collect::<Result<_, _>>()?;
                if paths.is_empty() {
                    return Err("fs.stat 需要路径".into());
                }
                has_input = true;
                fs_stat(paths, &ctx.project_root)
            }
            "pwd" => {
                if !stage.args.is_empty() {
                    return Err("pwd 不接受参数".into());
                }
                let cwd = std::env::current_dir().map_err(|e| format!("pwd: {e}"))?;
                has_input = false;
                Box::new(std::iter::once(Ok(Value::Str(
                    cwd.display().to_string(),
                ))))
            }
            "cd" => {
                let target = match stage.args.first() {
                    Some(arg) => match arg.as_str() {
                        Some(s) => s.to_string(),
                        None => return Err("cd 不接受 { } 块".into()),
                    },
                    None => home_dir()?,
                };
                ctx.cd(&target)?;
                has_input = false;
                Box::new(std::iter::empty())
            }
            other => return Err(format!("未知命令: {other}")),
        };
    }

    Ok(stream)
}

/// 渲染模式扫描：以最后产出数据的阶段为准（stat 之后又接 fs.list，模式应回到 Name）
pub fn scan_render_mode(stages: &[Stage]) -> RenderMode {
    let mut mode = RenderMode::Name;
    for stage in stages {
        match stage.cmd.as_str() {
            "stat" => mode = RenderMode::Detail,
            "fs.stat" => mode = RenderMode::Fields,
            // 这些阶段会重新产出数据，覆盖之前设置的详情/字段模式
            "fs.list" | "pwd" | "cd" => mode = RenderMode::Name,
            _ => {}
        }
    }
    mode
}

pub fn run_pipeline(stages: Vec<Stage>, ctx: &mut Context) -> Result<(), String> {
    if stages.is_empty() {
        return Ok(());
    }
    let mode = scan_render_mode(&stages);
    let stream = execute_pipeline(stages, ctx)?;
    render_stream(stream, mode);
    Ok(())
}
