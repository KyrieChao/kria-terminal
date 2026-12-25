use crate::context::{Context, home_dir};
use crate::expr::parse_expr;
use crate::fs_cmd::{fs_list, fs_stat};
use crate::ops::{
    count_stream, filter_stream, get_stream, pick_stream, sort_by_stream, take_stream,
};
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::syntax::parse;
    use crate::test_support::{TempDir, collect};

    fn context_at(root: &std::path::Path) -> Context {
        Context {
            project_root: root.to_path_buf(),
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
}
