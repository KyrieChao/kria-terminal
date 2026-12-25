use std::collections::BTreeMap;

use crate::context::{Context, home_dir};
use crate::expr::{eval_with_vars, parse_expr};
use crate::fs_cmd::{fs_list, fs_read, fs_stat};
use crate::ops::{
    count_stream, filter_stream, get_stream, lines_stream, pick_stream, sort_by_stream, take_stream,
};
use crate::render::{RenderMode, render_stream};
use crate::syntax::{self, Arg, Stage};
use crate::value::{Stream, StreamError, Value};

/// 语句级执行结果：流 + 人侧渲染模式
pub struct Execution {
    pub stream: Stream,
    pub mode: RenderMode,
}

/// 一行输入的入口：行首 `let name = rhs` 是语句，其余走普通管道。
/// 人侧 REPL 与 daemon 的 exec 都调用这里，所以变量天然是同一套引擎语义。
pub fn execute_input(input: &str, ctx: &mut Context) -> Result<Execution, String> {
    let text = input.trim();
    if text.is_empty() {
        return Err("空命令".into());
    }
    if let Some(rest) = let_statement_body(text) {
        return execute_let(rest, ctx);
    }
    let stages = syntax::parse(text);
    let mode = scan_render_mode(&stages);
    let stream = execute_pipeline(stages, ctx)?;
    Ok(Execution { stream, mode })
}

/// 只识别行首独立的 `let` 关键字（`letx` / `letter` 不算）
fn let_statement_body(input: &str) -> Option<&str> {
    let rest = input.strip_prefix("let")?;
    match rest.chars().next() {
        None => Some(rest),
        Some(c) if c.is_whitespace() => Some(rest.trim_start()),
        _ => None,
    }
}

fn is_valid_variable_name(name: &str) -> bool {
    let mut chars = name.chars();
    matches!(chars.next(), Some(c) if c.is_alphabetic() || c == '_')
        && chars.all(|c| c.is_alphanumeric() || c == '_')
}

fn fatal_execution(message: String) -> Execution {
    Execution {
        stream: Box::new(std::iter::once(Err(StreamError::fatal(message)))),
        mode: RenderMode::Name,
    }
}

/// 执行 `let name = rhs`：先试值表达式（`$x` / 字面量 / 比较），否则按管道 eager 收齐。
fn execute_let(rest: &str, ctx: &mut Context) -> Result<Execution, String> {
    let Some((lhs, rhs)) = rest.split_once('=') else {
        return Err("let 语法: let 名字 = 值或管道".into());
    };
    let name = lhs.trim();
    if !is_valid_variable_name(name) {
        return Err(format!("let: 非法变量名: {name}"));
    }
    let rhs = rhs.trim();
    if rhs.is_empty() {
        return Err("let 语法: 等号右侧不能为空".into());
    }

    if let Ok(expr) = parse_expr(rhs) {
        let empty = BTreeMap::new();
        return match eval_with_vars(&expr, &empty, &ctx.vars) {
            Ok(value) => {
                ctx.vars.insert(name.to_string(), value);
                Ok(Execution {
                    stream: Box::new(std::iter::empty()),
                    mode: RenderMode::Name,
                })
            }
            Err(e) => Ok(fatal_execution(e)),
        };
    }

    let stages = syntax::parse(rhs);
    let stream = execute_pipeline(stages, ctx)?;
    let mut items = Vec::new();
    let mut errors = Vec::new();
    for item in stream {
        match item {
            Ok(v) => items.push(v),
            Err(e) => errors.push(e),
        }
    }
    if !errors.is_empty() {
        // eager 边界：任何一个 Err 都不绑定，旧值保持原样
        return Ok(Execution {
            stream: Box::new(errors.into_iter().map(Err)),
            mode: RenderMode::Name,
        });
    }
    let value = match items.len() {
        0 => Value::List(Vec::new()),
        1 => items.pop().unwrap(),
        _ => Value::List(items),
    };
    ctx.vars.insert(name.to_string(), value);
    Ok(Execution {
        stream: Box::new(std::iter::empty()),
        mode: RenderMode::Name,
    })
}

/// `$var` 作为管道最开头的来源：List 逐项展开，其他值作为单个项
fn variable_source_stream(value: Value) -> Stream {
    match value {
        Value::List(items) => Box::new(items.into_iter().map(Ok)),
        other => Box::new(std::iter::once(Ok(other))),
    }
}

/// 执行层：只分派与串流，返回惰性流，不碰渲染也不碰 stdout
pub fn execute_pipeline(stages: Vec<Stage>, ctx: &mut Context) -> Result<Stream, String> {
    let mut stream: Stream = Box::new(std::iter::empty());
    let mut has_input = false;

    for (index, stage) in stages.into_iter().enumerate() {
        if stage.cmd.starts_with('$') {
            // 用阶段下标而不是 has_input：cd / vars clear 会清掉 has_input，但它们仍在管道中间
            if index != 0 {
                return Err(format!("{} 只能作为管道开头的来源", stage.cmd));
            }
            if !stage.args.is_empty() {
                return Err(format!("{} 不接受参数", stage.cmd));
            }
            let path = crate::expr::parse_var_path(&stage.cmd)?;
            has_input = true;
            stream = match crate::expr::get_var(&ctx.vars, &path) {
                Ok(value) => variable_source_stream(value.clone()),
                // 变量引用是求值期错误：与表达式里 $missing 一样走 fatal 流错误
                Err(e) => Box::new(std::iter::once(Err(StreamError::fatal(e)))),
            };
            continue;
        }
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
            "fs.read" => {
                if stage.args.len() != 1 {
                    return Err("fs.read 需要且只需要一个路径".into());
                }
                let Some(path) = stage.args[0].as_str() else {
                    return Err("fs.read 不接受 { } 块".into());
                };
                has_input = true;
                fs_read(path)
            }
            "text.lines" => match stage.args.as_slice() {
                [] => {
                    if !has_input {
                        return Err("text.lines 需要管道输入或一个字符串参数".into());
                    }
                    lines_stream(stream)
                }
                [arg] => {
                    let Some(text) = arg.as_str() else {
                        return Err("text.lines 不接受 { } 块".into());
                    };
                    has_input = true;
                    let seed: Stream =
                        Box::new(std::iter::once(Ok(Value::Str(text.to_string()))));
                    lines_stream(seed)
                }
                _ => return Err("text.lines 最多接受一个字符串参数".into()),
            },
            "run" => {
                let mut texts = Vec::new();
                for arg in &stage.args {
                    let Some(text) = arg.as_str() else {
                        return Err("run 不接受 { } 块".into());
                    };
                    texts.push(text.to_string());
                }
                let Some((program, rest)) = texts.split_first() else {
                    return Err("run 需要程序名".into());
                };
                has_input = true;
                crate::run_cmd::run_command(program, rest)
            }
            "filter" => {
                if !has_input {
                    return Err(format!("{} 需要管道输入", stage.cmd));
                }
                let cond = match stage.args.first() {
                    Some(Arg::Block(s)) => s.as_str(),
                    _ => return Err(format!("{} 需要 {{ 条件 }} 块", stage.cmd)),
                };
                filter_stream(stream, parse_expr(cond)?, "filter", &ctx.vars)
            }
            "stat" => {
                if !has_input {
                    return Err("stat 需要管道输入".into());
                }
                match stage.args.first() {
                    Some(Arg::Block(s)) => filter_stream(stream, parse_expr(s)?, "stat", &ctx.vars),
                    Some(_) => return Err("stat 只接受 { 条件 } 块".into()),
                    None => stream,
                }
            }
            "take" => {
                if !has_input {
                    return Err("take 需要管道输入".into());
                }
                let n = parse_unsigned_arg("take", &stage.args)?;
                take_stream(stream, n)
            }
            "count" => {
                if !has_input {
                    return Err("count 需要管道输入".into());
                }
                if !stage.args.is_empty() {
                    return Err("count 不接受参数".into());
                }
                count_stream(stream)
            }
            "pick" => {
                if !has_input {
                    return Err("pick 需要管道输入".into());
                }
                if stage.args.is_empty() {
                    return Err("pick 需要至少一个字段（如 .name）".into());
                }
                let fields = parse_field_args("pick", &stage.args)?;
                pick_stream(stream, fields)
            }
            "sort-by" => {
                if !has_input {
                    return Err("sort-by 需要管道输入".into());
                }
                let (field, desc) = parse_sort_by_args(&stage.args)?;
                sort_by_stream(stream, field, desc)
            }
            "get" => {
                if !has_input {
                    return Err("get 需要管道输入".into());
                }
                let mut fields = parse_field_args("get", &stage.args)?;
                if fields.len() != 1 {
                    return Err("get 需要一个字段（如 .name）".into());
                }
                get_stream(stream, fields.remove(0))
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
                // pwd 产出的是一个真正的 Str 项，可以被下游算子消费
                has_input = true;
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
            "vars" => match stage.args.first().and_then(|a| a.as_str()) {
                Some("list") => {
                    if stage.args.len() != 1 {
                        return Err("vars list 不接受参数".into());
                    }
                    let entries: Vec<Result<Value, StreamError>> = ctx
                        .vars
                        .iter()
                        .map(|(name, value)| {
                            let mut fields = BTreeMap::new();
                            fields.insert("name".to_string(), Value::Str(name.clone()));
                            fields.insert("value".to_string(), value.clone());
                            Ok(Value::Record(fields))
                        })
                        .collect();
                    has_input = true;
                    Box::new(entries.into_iter())
                }
                Some("get") => {
                    if stage.args.len() != 2 {
                        return Err("vars get 需要一个变量名".into());
                    }
                    let Some(raw) = stage.args[1].as_str() else {
                        return Err("vars get 不接受 { } 块".into());
                    };
                    let with_dollar = if raw.starts_with('$') {
                        raw.to_string()
                    } else {
                        format!("${raw}")
                    };
                    let path = crate::expr::parse_var_path(&with_dollar)
                        .map_err(|e| format!("vars get: {e}"))?;
                    has_input = true;
                    match crate::expr::get_var(&ctx.vars, &path) {
                        Ok(v) => Box::new(std::iter::once(Ok(v.clone()))),
                        Err(e) => Box::new(std::iter::once(Err(StreamError::fatal(e)))),
                    }
                }
                Some("clear") => {
                    if stage.args.len() != 1 {
                        return Err("vars clear 不接受参数".into());
                    }
                    ctx.vars.clear();
                    has_input = false;
                    Box::new(std::iter::empty())
                }
                Some(other) => {
                    return Err(format!(
                        "未知 vars 子命令: {other}（可用: list / get / clear）"
                    ));
                }
                None => return Err("vars 需要子命令: list / get / clear".into()),
            },
            other => return Err(format!("未知命令: {other}")),
        };
    }

    Ok(stream)
}

fn parse_unsigned_arg(cmd: &str, args: &[Arg]) -> Result<usize, String> {
    if args.len() != 1 {
        return Err(format!("{cmd} 需要一个非负整数参数"));
    }
    let Some(text) = args[0].as_str() else {
        return Err(format!("{cmd} 不接受 {{ }} 块"));
    };
    text.parse::<usize>()
        .map_err(|_| format!("{cmd} 需要非负整数: {text}"))
}

/// 解析算子参数里的一个或多个字段引用（如 `.name .size`）
fn parse_field_args(cmd: &str, args: &[Arg]) -> Result<Vec<Vec<String>>, String> {
    args.iter()
        .map(|arg| match arg.as_str() {
            Some(text) => crate::expr::parse_field_path(text).map_err(|e| format!("{cmd}: {e}")),
            None => Err(format!("{cmd} 不接受 {{ }} 块")),
        })
        .collect()
}

/// `sort-by .field [--desc]`：必须恰好一个字段，`--desc` 最多一次、可放在字段前后
fn parse_sort_by_args(args: &[Arg]) -> Result<(Vec<String>, bool), String> {
    let mut field: Option<Vec<String>> = None;
    let mut desc = false;
    for arg in args {
        let Some(text) = arg.as_str() else {
            return Err("sort-by 不接受 { } 块".into());
        };
        if text == "--desc" {
            if desc {
                return Err("sort-by 的 --desc 只能写一次".into());
            }
            desc = true;
            continue;
        }
        if text.starts_with("--") {
            return Err(format!("sort-by 未知参数: {text}"));
        }
        if field.is_some() {
            return Err("sort-by 只能按一个字段排序".into());
        }
        field = Some(
            crate::expr::parse_field_path(text).map_err(|e| format!("sort-by: {e}"))?,
        );
    }
    let Some(field) = field else {
        return Err("sort-by 需要一个字段（如 .size）".into());
    };
    Ok((field, desc))
}

/// 渲染模式扫描：以最后产出数据的阶段为准（stat 之后又接 fs.list，模式应回到 Name）
pub fn scan_render_mode(stages: &[Stage]) -> RenderMode {
    let mut mode = RenderMode::Name;
    for stage in stages {
        match stage.cmd.as_str() {
            "stat" => mode = RenderMode::Detail,
            "fs.stat" => mode = RenderMode::Fields,
            // 计数产出的是标量，回到 Name 的标量输出
            "count" => mode = RenderMode::Name,
            // 投影改变 Record 的形状：按字段块展示所选的列
            "pick" => mode = RenderMode::Fields,
            // 取字段产出的是字段值（多为标量），回到 Name 的标量/名字输出
            "get" => mode = RenderMode::Name,
            "vars" => {
                mode = match stage.args.first().and_then(|a| a.as_str()) {
                    Some("list") => RenderMode::Fields,
                    _ => RenderMode::Name,
                };
            }
            // 这些阶段会重新产出数据，覆盖之前设置的详情/字段模式
            "fs.list" | "pwd" | "cd" | "fs.read" | "text.lines" => mode = RenderMode::Name,
            "run" => mode = RenderMode::Fields,
            cmd if cmd.starts_with('$') => mode = RenderMode::Name,
            _ => {}
        }
    }
    mode
}

/// 人类 REPL 的一行：执行语句 / 管道并渲染
pub fn run_input(input: &str, ctx: &mut Context) -> Result<(), String> {
    let execution = execute_input(input, ctx)?;
    render_stream(execution.stream, execution.mode);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::syntax::parse;
    use crate::test_support::{TempDir, collect};

    fn context_at(root: &std::path::Path) -> Context {
        Context {
            project_root: root.to_path_buf(),
            vars: std::collections::BTreeMap::new(),
        }
    }

    #[test]
    fn fs_list_entries_carry_type_tag() {
        let dir = TempDir::new("type-tag");
        dir.file("a.txt", 3);
        let stages = parse(&format!("fs.list \"{}\"", dir.path().display()));
        let mut ctx = context_at(dir.path());
        let items = collect(execute_pipeline(stages, &mut ctx).unwrap());
        assert_eq!(items.len(), 1);
        match items.into_iter().next().unwrap() {
            Ok(Value::Record(fields)) => assert_eq!(
                fields.get("type_tag"),
                Some(&Value::Str("fs.entry".to_string()))
            ),
            other => panic!("期望 fs.entry Record，得到: {other:?}"),
        }
    }

    #[test]
    fn fs_stat_item_error_does_not_stop_other_paths() {
        let dir = TempDir::new("stat-item-error");
        let good = dir.file("good.txt", 1);
        let missing = dir.path().join("missing.txt");
        let stages = parse(&format!(
            "fs.stat \"{}\" \"{}\"",
            missing.display(),
            good.display()
        ));
        let mut ctx = context_at(dir.path());
        let items = collect(execute_pipeline(stages, &mut ctx).unwrap());
        assert_eq!(items.len(), 2, "一个路径失败不应吞掉后面的路径");
        assert!(items[0].is_err());
        match &items[1] {
            Ok(Value::Record(fields)) => assert_eq!(
                fields.get("name"),
                Some(&Value::Str("good.txt".to_string()))
            ),
            other => panic!("期望第二个路径为 fs.entry，得到: {other:?}"),
        }
    }

    #[test]
    fn take_limits_items_end_to_end() {
        let dir = TempDir::new("take-pipeline");
        dir.file("a.txt", 1);
        dir.file("b.txt", 1);
        dir.file("c.txt", 1);
        let stages = parse(&format!("fs.list \"{}\" | take 2", dir.path().display()));
        let mut ctx = context_at(dir.path());
        let items = collect(execute_pipeline(stages, &mut ctx).unwrap());
        assert_eq!(items.len(), 2);
    }

    #[test]
    fn take_rejects_bad_usage() {
        let mut ctx = context_at(std::path::Path::new("."));
        assert!(execute_pipeline(parse("fs.list | take"), &mut ctx).is_err());
        assert!(execute_pipeline(parse("fs.list | take abc"), &mut ctx).is_err());
        assert!(execute_pipeline(parse("take 3"), &mut ctx).is_err());
    }

    #[test]
    fn count_counts_all_entries_end_to_end() {
        let dir = TempDir::new("count-pipeline");
        dir.file("a.txt", 1);
        dir.file("b.txt", 2);
        let stages = parse(&format!("fs.list \"{}\" | count", dir.path().display()));
        let mut ctx = context_at(dir.path());
        let items = collect(execute_pipeline(stages, &mut ctx).unwrap());
        assert_eq!(items, vec![Ok(Value::Int(2))]);
    }

    #[test]
    fn count_rejects_args_and_missing_input() {
        let mut ctx = context_at(std::path::Path::new("."));
        assert!(execute_pipeline(parse("fs.list | count 1"), &mut ctx).is_err());
        assert!(execute_pipeline(parse("count"), &mut ctx).is_err());
    }

    #[test]
    fn count_switches_render_mode_back_to_scalar_name() {
        assert_eq!(
            scan_render_mode(&parse("fs.list | stat | count")),
            RenderMode::Name
        );
        assert_eq!(
            scan_render_mode(&parse("fs.list | stat | take 2")),
            RenderMode::Detail
        );
    }

    #[test]
    fn pick_projects_rows_end_to_end() {
        let dir = TempDir::new("pick-pipeline");
        dir.file("a.txt", 1);
        let stages = parse(&format!(
            "fs.list \"{}\" | pick .name .size",
            dir.path().display()
        ));
        let mut ctx = context_at(dir.path());
        let items = collect(execute_pipeline(stages, &mut ctx).unwrap());
        assert_eq!(items.len(), 1);
        match &items[0] {
            Ok(Value::Record(fields)) => {
                assert_eq!(fields.len(), 2);
                assert_eq!(fields.get("name"), Some(&Value::Str("a.txt".into())));
                assert_eq!(fields.get("size"), Some(&Value::Int(1)));
            }
            other => panic!("期望普通 Record，得到: {other:?}"),
        }
    }

    #[test]
    fn pick_rejects_bad_usage_and_updates_render_mode() {
        let mut ctx = context_at(std::path::Path::new("."));
        assert!(execute_pipeline(parse("fs.list | pick"), &mut ctx).is_err());
        assert!(execute_pipeline(parse("fs.list | pick name"), &mut ctx).is_err());
        assert_eq!(
            scan_render_mode(&parse("fs.list | pick .name")),
            RenderMode::Fields
        );
        // take 是透明的，不改变 pick 设定的模式
        assert_eq!(
            scan_render_mode(&parse("fs.list | pick .name | take 2")),
            RenderMode::Fields
        );
    }

    #[test]
    fn sort_by_runs_in_a_pipeline_with_filter() {
        let dir = TempDir::new("sort-pipeline");
        dir.file("small.bin", 10);
        dir.file("big.bin", 30);
        dir.file("mid.bin", 20);
        dir.dir("subdir");
        let stages = parse(&format!(
            "fs.list \"{}\" | filter {{ .type == File }} | sort-by .size --desc",
            dir.path().display()
        ));
        let mut ctx = context_at(dir.path());
        let items = collect(execute_pipeline(stages, &mut ctx).unwrap());
        let names: Vec<String> = items
            .into_iter()
            .map(|item| match item {
                Ok(Value::Record(fields)) => match fields.get("name") {
                    Some(Value::Str(s)) => s.clone(),
                    other => panic!("缺少 name: {other:?}"),
                },
                other => panic!("期望 fs.entry，得到: {other:?}"),
            })
            .collect();
        assert_eq!(names, vec!["big.bin", "mid.bin", "small.bin"]);
    }

    #[test]
    fn sort_by_accepts_flag_before_field() {
        let dir = TempDir::new("sort-flag-first");
        dir.file("a.bin", 1);
        dir.file("b.bin", 2);
        let stages = parse(&format!(
            "fs.list \"{}\" | sort-by --desc .size",
            dir.path().display()
        ));
        let mut ctx = context_at(dir.path());
        let items = collect(execute_pipeline(stages, &mut ctx).unwrap());
        let first = match &items[0] {
            Ok(Value::Record(fields)) => fields
                .get("name")
                .and_then(|v| match v {
                    Value::Str(s) => Some(s.clone()),
                    _ => None,
                })
                .unwrap(),
            other => panic!("期望 fs.entry，得到: {other:?}"),
        };
        assert_eq!(first, "b.bin");
    }

    #[test]
    fn sort_by_rejects_bad_usage() {
        let mut ctx = context_at(std::path::Path::new("."));
        assert!(execute_pipeline(parse("fs.list | sort-by"), &mut ctx).is_err());
        assert!(execute_pipeline(parse("fs.list | sort-by size"), &mut ctx).is_err());
        assert!(execute_pipeline(parse("fs.list | sort-by .size .name"), &mut ctx).is_err());
        assert!(execute_pipeline(parse("fs.list | sort-by .size --desc --desc"), &mut ctx).is_err());
        assert!(execute_pipeline(parse("sort-by .size"), &mut ctx).is_err());
    }

    #[test]
    fn sort_by_does_not_change_render_mode() {
        assert_eq!(
            scan_render_mode(&parse("fs.list | stat | sort-by .size --desc")),
            RenderMode::Detail
        );
        assert_eq!(
            scan_render_mode(&parse("fs.list | sort-by .size")),
            RenderMode::Name
        );
    }

    #[test]
    fn get_extracts_names_end_to_end() {
        let dir = TempDir::new("get-pipeline");
        dir.file("a.txt", 1);
        dir.file("b.txt", 2);
        let stages = parse(&format!(
            "fs.list \"{}\" | sort-by .name | get .name",
            dir.path().display()
        ));
        let mut ctx = context_at(dir.path());
        let items = collect(execute_pipeline(stages, &mut ctx).unwrap());
        assert_eq!(
            items,
            vec![
                Ok(Value::Str("a.txt".into())),
                Ok(Value::Str("b.txt".into())),
            ]
        );
    }

    #[test]
    fn get_rejects_bad_usage_and_resets_render_mode() {
        let mut ctx = context_at(std::path::Path::new("."));
        assert!(execute_pipeline(parse("fs.list | get"), &mut ctx).is_err());
        assert!(execute_pipeline(parse("fs.list | get name"), &mut ctx).is_err());
        assert!(execute_pipeline(parse("fs.list | get .name .size"), &mut ctx).is_err());
        assert!(execute_pipeline(parse("get .name"), &mut ctx).is_err());
        assert_eq!(
            scan_render_mode(&parse("fs.list | stat | get .name")),
            RenderMode::Name
        );
        assert_eq!(
            scan_render_mode(&parse("fs.list | pick .size | get .size")),
            RenderMode::Name
        );
    }

    /// 目标里的那条真实管道：过滤 → 降序排序 → 投影 → 取前 2 → 取名
    #[test]
    fn useful_pipeline_runs_from_list_to_names() {
        let dir = TempDir::new("useful-pipeline");
        dir.file("small.bin", 10);
        dir.file("big.bin", 30);
        dir.file("mid.bin", 20);
        dir.dir("subdir");
        let stages = parse(&format!(
            "fs.list \"{}\" | filter {{ .type == File }} | sort-by .size --desc | pick .name .size | take 2 | get .name",
            dir.path().display()
        ));
        let mut ctx = context_at(dir.path());
        let items = collect(execute_pipeline(stages, &mut ctx).unwrap());
        assert_eq!(
            items,
            vec![
                Ok(Value::Str("big.bin".into())),
                Ok(Value::Str("mid.bin".into())),
            ]
        );
    }

    #[test]
    fn fs_list_root_error_is_an_item_error_not_fatal() {
        let dir = TempDir::new("fs-list-root-error");
        let missing = dir.path().join("no-such-dir");
        let stages = parse(&format!("fs.list \"{}\"", missing.display()));
        let mut ctx = context_at(dir.path());
        let items = collect(execute_pipeline(stages, &mut ctx).unwrap());
        assert_eq!(items.len(), 1);
        let err = items[0].as_ref().unwrap_err();
        assert!(!err.fatal, "fs.list 打不开目录是源项 I/O 错误，可继续");
        assert!(err.message.contains("fs.list"));
    }

    #[test]
    fn fs_stat_item_error_followed_by_count_still_counts_ok_items() {
        let dir = TempDir::new("fs-stat-count");
        let good = dir.file("good.txt", 1);
        let missing = dir.path().join("missing.txt");
        let stages = parse(&format!(
            "fs.stat \"{}\" \"{}\" | count",
            missing.display(),
            good.display()
        ));
        let mut ctx = context_at(dir.path());
        let items = collect(execute_pipeline(stages, &mut ctx).unwrap());
        assert_eq!(items.len(), 2);
        assert!(items[0].is_err());
        assert_eq!(items[1], Ok(Value::Int(1)));
    }

    // ---- A: let / 变量 / vars ----

    fn run_input_items(input: &str, ctx: &mut Context) -> Vec<Result<Value, StreamError>> {
        collect(execute_input(input, ctx).unwrap().stream)
    }

    fn input_error(input: &str, ctx: &mut Context) -> String {
        match execute_input(input, ctx) {
            Err(e) => e,
            Ok(_) => panic!("期望命令级错误: {input}"),
        }
    }

    #[test]
    fn let_scalar_variable_feeds_filter_expression() {
        let dir = TempDir::new("let-scalar");
        dir.file("small.txt", 5);
        dir.file("big.txt", 50);
        let mut ctx = context_at(dir.path());

        let execution = execute_input("let minSize = 10", &mut ctx).unwrap();
        assert_eq!(execution.mode, RenderMode::Name);
        assert!(collect(execution.stream).is_empty(), "let 成功不产出 items");
        assert_eq!(ctx.vars.get("minSize"), Some(&Value::Int(10)));

        let stages = parse(&format!(
            "fs.list \"{}\" | filter {{ .size > $minSize }} | get .name",
            dir.path().display()
        ));
        let items = collect(execute_pipeline(stages, &mut ctx).unwrap());
        assert_eq!(items, vec![Ok(Value::Str("big.txt".into()))]);
    }

    #[test]
    fn let_pipeline_collects_zero_one_and_many_items() {
        let dir = TempDir::new("let-shapes");
        dir.file("small.txt", 5);
        dir.file("big.txt", 50);
        let mut ctx = context_at(dir.path());
        let root = dir.path().display();

        let out = run_input_items(
            &format!("let none = fs.list \"{root}\" | filter {{ .size > 99999 }}"),
            &mut ctx,
        );
        assert!(out.is_empty());
        assert_eq!(ctx.vars.get("none"), Some(&Value::List(vec![])));

        run_input_items(
            &format!("let one = fs.list \"{root}\" | filter {{ .size == 5 }}"),
            &mut ctx,
        );
        match ctx.vars.get("one") {
            Some(Value::Record(fields)) => assert_eq!(
                fields.get("name"),
                Some(&Value::Str("small.txt".into()))
            ),
            other => panic!("单个结果应直接存该值，得到: {other:?}"),
        }

        run_input_items(
            &format!("let names = fs.list \"{root}\" | get .name"),
            &mut ctx,
        );
        match ctx.vars.get("names") {
            Some(Value::List(items)) => {
                assert_eq!(items.len(), 2);
                assert!(items.iter().all(|it| matches!(it, Value::Str(_))));
            }
            other => panic!("多个结果应存 List，得到: {other:?}"),
        }

        run_input_items(&format!("let n = fs.list \"{root}\" | count"), &mut ctx);
        assert_eq!(ctx.vars.get("n"), Some(&Value::Int(2)));
        assert_eq!(
            run_input_items("$none | count", &mut ctx),
            vec![Ok(Value::Int(0))]
        );
    }

    #[test]
    fn let_errors_keep_old_binding() {
        let dir = TempDir::new("let-error");
        dir.file("a.txt", 1);
        let mut ctx = context_at(dir.path());
        run_input_items("let x = 1", &mut ctx);

        let out = run_input_items("let x = $missing", &mut ctx);
        assert_eq!(out.len(), 1);
        let err = out[0].as_ref().unwrap_err();
        assert!(err.fatal && err.message.contains("变量不存在"), "{err:?}");
        assert_eq!(ctx.vars.get("x"), Some(&Value::Int(1)), "失败的 let 不能覆盖旧值");

        let out = run_input_items(
            &format!(
                "let bad = fs.list \"{}\" | filter {{ .size == \"abc\" }}",
                dir.path().display()
            ),
            &mut ctx,
        );
        assert!(!out.is_empty());
        assert!(
            out.iter().all(|r| r.is_err()),
            "出错时只回传错误，不给出部分结果: {out:?}"
        );
        assert!(out[0].as_ref().unwrap_err().fatal);
        assert!(!ctx.vars.contains_key("bad"), "管道失败的 let 不应绑定");

        let missing = dir.path().join("missing.txt");
        let good = dir.path().join("a.txt");
        let out = run_input_items(
            &format!(
                "let badstat = fs.stat \"{}\" \"{}\"",
                missing.display(),
                good.display()
            ),
            &mut ctx,
        );
        assert_eq!(out.len(), 1);
        assert!(!out[0].as_ref().unwrap_err().fatal, "这是源项 I/O 错误");
        assert!(!ctx.vars.contains_key("badstat"), "任何 Err 都不绑定");

        let out = run_input_items("let x = 2", &mut ctx);
        assert!(out.is_empty());
        assert_eq!(ctx.vars.get("x"), Some(&Value::Int(2)));
    }

    #[test]
    fn let_expression_aliases_and_compares_variables() {
        let dir = TempDir::new("let-expr");
        let file = dir.file("one.txt", 1);
        let mut ctx = context_at(dir.path());
        run_input_items("let min = 10", &mut ctx);
        run_input_items("let copy = $min", &mut ctx);
        run_input_items("let big = $min > 5", &mut ctx);
        assert_eq!(ctx.vars.get("copy"), Some(&Value::Int(10)));
        assert_eq!(ctx.vars.get("big"), Some(&Value::Bool(true)));

        // 变量里的 Record 可继续用点号下钻
        run_input_items(&format!("let first = fs.stat \"{}\"", file.display()), &mut ctx);
        run_input_items("let fname = $first.name", &mut ctx);
        assert_eq!(ctx.vars.get("fname"), Some(&Value::Str("one.txt".into())));
        let e = execute_input("vars get first.name", &mut ctx).unwrap();
        assert_eq!(collect(e.stream), vec![Ok(Value::Str("one.txt".into()))]);

        let stages = parse(&format!(
            "fs.list \"{}\" | filter {{ .name == $first.name }} | count",
            dir.path().display()
        ));
        let items = collect(execute_pipeline(stages, &mut ctx).unwrap());
        assert_eq!(items, vec![Ok(Value::Int(1))]);
    }

    #[test]
    fn let_syntax_errors_are_command_level() {
        let dir = TempDir::new("let-syntax");
        let mut ctx = context_at(dir.path());
        for bad in ["let", "let x", "let 1x = 1", "let x =", "let x =   "] {
            assert!(execute_input(bad, &mut ctx).is_err(), "{bad:?} 应是命令级错误");
        }
        assert!(ctx.vars.is_empty());

        // 只有行首独立的 let 关键字才是语句
        let err = input_error("letter", &mut ctx);
        assert!(err.contains("未知命令: letter"), "错误信息: {err}");
        assert!(execute_input("   ", &mut ctx).is_err());
    }

    #[test]
    fn vars_list_get_clear_work_and_scan_modes() {
        let dir = TempDir::new("vars-cmd");
        let mut ctx = context_at(dir.path());

        let e = execute_input("vars list", &mut ctx).unwrap();
        assert_eq!(e.mode, RenderMode::Fields);
        assert!(collect(e.stream).is_empty(), "无变量时 vars list 无输出");

        run_input_items("let min = 10", &mut ctx);
        run_input_items("let label = \"kria\"", &mut ctx);

        let e = execute_input("vars list", &mut ctx).unwrap();
        assert_eq!(e.mode, RenderMode::Fields);
        let entries = collect(e.stream);
        assert_eq!(entries.len(), 2);
        // BTreeMap 迭代按变量名排序：label → min
        match &entries[0] {
            Ok(Value::Record(fields)) => {
                assert_eq!(fields.get("name"), Some(&Value::Str("label".into())));
                assert_eq!(fields.get("value"), Some(&Value::Str("kria".into())));
            }
            other => panic!("期望变量条目 Record，得到: {other:?}"),
        }
        match &entries[1] {
            Ok(Value::Record(fields)) => {
                assert_eq!(fields.get("name"), Some(&Value::Str("min".into())));
                assert_eq!(fields.get("value"), Some(&Value::Int(10)));
            }
            other => panic!("期望变量条目 Record，得到: {other:?}"),
        }

        let e = execute_input("vars get min", &mut ctx).unwrap();
        assert_eq!(e.mode, RenderMode::Name);
        assert_eq!(collect(e.stream), vec![Ok(Value::Int(10))]);

        let e = execute_input("vars get $label", &mut ctx).unwrap();
        assert_eq!(collect(e.stream), vec![Ok(Value::Str("kria".into()))]);

        let out = run_input_items("vars get missing", &mut ctx);
        assert_eq!(out.len(), 1);
        assert!(
            out[0]
                .as_ref()
                .unwrap_err()
                .message
                .contains("变量不存在: missing")
        );

        let e = execute_input("vars clear", &mut ctx).unwrap();
        assert!(collect(e.stream).is_empty());
        assert!(ctx.vars.is_empty());

        let mut fresh = context_at(dir.path());
        for bad in ["vars", "vars nope", "vars list extra", "vars get", "vars clear extra"] {
            assert!(execute_input(bad, &mut fresh).is_err(), "{bad:?} 应报错");
        }
        assert_eq!(
            scan_render_mode(&parse("vars list")),
            RenderMode::Fields
        );
        assert_eq!(
            scan_render_mode(&parse("vars get min")),
            RenderMode::Name
        );
    }

    #[test]
    fn variable_source_expands_list_and_scalar_items() {
        let dir = TempDir::new("var-source");
        dir.file("a.txt", 1);
        dir.file("b.txt", 2);
        let mut ctx = context_at(dir.path());
        run_input_items("let min = 10", &mut ctx);
        run_input_items(
            &format!(
                "let entries = fs.list \"{}\" | filter {{ .type == File }}",
                dir.path().display()
            ),
            &mut ctx,
        );

        assert_eq!(run_input_items("$min", &mut ctx), vec![Ok(Value::Int(10))]);
        assert_eq!(
            run_input_items("$min | count", &mut ctx),
            vec![Ok(Value::Int(1))]
        );

        let e = execute_input("$entries | pick .name | take 1", &mut ctx).unwrap();
        assert_eq!(e.mode, RenderMode::Fields);
        let out = collect(e.stream);
        assert_eq!(out.len(), 1);
        match &out[0] {
            Ok(Value::Record(fields)) => {
                assert!(matches!(fields.get("name"), Some(Value::Str(_))));
                assert_eq!(fields.len(), 1);
            }
            other => panic!("期望投影后的 Record，得到: {other:?}"),
        }

        // 变量只能作为管道开头的来源
        let err = input_error("$entries | $min", &mut ctx);
        assert!(err.contains("只能作为管道开头"), "错误信息: {err}");
        let err = input_error("pwd | $min", &mut ctx);
        assert!(err.contains("只能作为管道开头"), "错误信息: {err}");
        // cd / vars clear 没有输出，会把 has_input 置回 false，但它们之后仍是管道中间
        let err = input_error("cd . | $min", &mut ctx);
        assert!(err.contains("只能作为管道开头"), "错误信息: {err}");
        let mut cleared = context_at(dir.path());
        run_input_items("let min = 10", &mut cleared);
        let err = input_error("vars clear | $min", &mut cleared);
        assert!(err.contains("只能作为管道开头"), "错误信息: {err}");
        let e = execute_input("$missing", &mut ctx).unwrap();
        let out = collect(e.stream);
        assert_eq!(out.len(), 1);
        let err = out[0].as_ref().unwrap_err();
        assert!(err.fatal && err.message.contains("变量不存在: missing"));
        let e = execute_input("$missing | count", &mut ctx).unwrap();
        let out = collect(e.stream);
        assert_eq!(out.len(), 1, "未定义来源是 fatal，不应产出计数: {out:?}");
        assert!(out[0].as_ref().unwrap_err().fatal);

        let err = input_error("$min extra", &mut ctx);
        assert!(err.contains("不接受参数"), "错误信息: {err}");

        assert_eq!(scan_render_mode(&parse("$entries")), RenderMode::Name);
    }

    #[test]
    fn pwd_output_can_be_consumed_by_downstream_operators() {
        let mut ctx = context_at(std::path::Path::new("."));
        let items = run_input_items("pwd | count", &mut ctx);
        assert_eq!(items, vec![Ok(Value::Int(1))]);
        let items = run_input_items("pwd | get .missing", &mut ctx);
        assert_eq!(items.len(), 1);
        assert!(items[0].is_err());
    }

    // ---- B: fs.read / text.lines ----

    #[test]
    fn fs_read_reads_text_and_missing_is_item_error() {
        let dir = TempDir::new("fs-read");
        let path = dir.path().join("hello.txt");
        std::fs::write(&path, "hello\nworld\n").unwrap();
        let mut ctx = context_at(dir.path());
        let items = run_input_items(&format!("fs.read \"{}\"", path.display()), &mut ctx);
        assert_eq!(items, vec![Ok(Value::Str("hello\nworld\n".into()))]);
        let e = execute_input(&format!("fs.read \"{}\"", path.display()), &mut ctx).unwrap();
        assert_eq!(e.mode, RenderMode::Name);

        let missing = dir.path().join("missing.txt");
        let out = run_input_items(&format!("fs.read \"{}\"", missing.display()), &mut ctx);
        assert_eq!(out.len(), 1);
        let err = out[0].as_ref().unwrap_err();
        assert!(!err.fatal, "文件打不开是源项 I/O 错误，可继续");
        assert!(err.message.contains("fs.read:"));
    }

    #[test]
    fn fs_read_rejects_invalid_utf8_as_item_error() {
        let dir = TempDir::new("fs-read-invalid");
        let path = dir.path().join("bad.bin");
        std::fs::write(&path, [0xff, 0xfe, 0x00]).unwrap();
        let mut ctx = context_at(dir.path());
        let out = run_input_items(&format!("fs.read \"{}\"", path.display()), &mut ctx);
        assert_eq!(out.len(), 1);
        let err = out[0].as_ref().unwrap_err();
        assert!(!err.fatal);
        assert!(err.message.contains("fs.read:"));
    }

    #[test]
    fn fs_read_argument_validation() {
        let mut ctx = context_at(std::path::Path::new("."));
        assert!(execute_input("fs.read", &mut ctx).is_err());
        assert!(execute_input("fs.read a b", &mut ctx).is_err());
        assert!(execute_input("fs.read {}", &mut ctx).is_err());
    }

    #[test]
    fn fs_read_pipe_text_lines_take() {
        let dir = TempDir::new("fs-read-lines");
        let path = dir.path().join("hello.txt");
        std::fs::write(&path, "hello\nworld\n").unwrap();
        let mut ctx = context_at(dir.path());
        let e = execute_input(
            &format!("fs.read \"{}\" | text.lines", path.display()),
            &mut ctx,
        )
        .unwrap();
        assert_eq!(e.mode, RenderMode::Name);
        let items = collect(e.stream);
        assert_eq!(
            items,
            vec![Ok(Value::Str("hello".into())), Ok(Value::Str("world".into()))]
        );

        // 字面量参数形式（字符串里带真实换行）
        let items = run_input_items("text.lines \"a\nb\n\"", &mut ctx);
        assert_eq!(
            items,
            vec![Ok(Value::Str("a".into())), Ok(Value::Str("b".into()))]
        );
        // 空串不产出
        let items = run_input_items("text.lines \"\"", &mut ctx);
        assert!(items.is_empty());
        // 无参数无输入 / 多个参数报错
        assert!(execute_input("text.lines", &mut ctx).is_err());
        assert!(execute_input("text.lines \"a\" \"b\"", &mut ctx).is_err());
    }

    #[test]
    fn text_lines_rejects_non_str_input() {
        let dir = TempDir::new("text-lines-non-str");
        dir.file("a.txt", 1);
        let mut ctx = context_at(dir.path());
        let e = execute_input(
            &format!("fs.list \"{}\" | text.lines", dir.path().display()),
            &mut ctx,
        )
        .unwrap();
        let out = collect(e.stream);
        assert_eq!(out.len(), 1);
        assert!(out[0].as_ref().unwrap_err().fatal);
    }

    // ---- C: run ----

    #[test]
    fn run_dispatches_and_composes_with_get_and_text_lines() {
        #[cfg(windows)]
        let input =
            "run powershell.exe -NoProfile -NonInteractive -Command \"Write-Output hello\"";
        #[cfg(unix)]
        let input = "run sh -c \"printf hello\"";
        let mut ctx = context_at(std::path::Path::new("."));

        let e = execute_input(input, &mut ctx).unwrap();
        assert_eq!(e.mode, RenderMode::Fields);
        let out = collect(e.stream);
        assert_eq!(out.len(), 1);
        let fields = match &out[0] {
            Ok(Value::Record(fields)) => fields,
            other => panic!("期望 command.result Record，得到: {other:?}"),
        };
        assert_eq!(
            fields.get("type_tag"),
            Some(&Value::Str("command.result".into()))
        );
        assert_eq!(fields.get("success"), Some(&Value::Bool(true)));

        let out = run_input_items(
            &format!("{input} | get .stdout | text.lines | take 1"),
            &mut ctx,
        );
        assert_eq!(out, vec![Ok(Value::Str("hello".into()))]);
    }

    #[test]
    fn run_rejects_missing_program_and_blocks() {
        let mut ctx = context_at(std::path::Path::new("."));
        assert!(execute_input("run", &mut ctx).is_err());
        assert!(execute_input("run a {}", &mut ctx).is_err());
        assert_eq!(scan_render_mode(&parse("run echo hi")), RenderMode::Fields);
    }
}
