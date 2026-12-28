//! 流算子。
//!
//! 错误语义（全项目统一）：
//! - 源项的 I/O 错误是“项错误”（`StreamError::item`）：产出 Err 项后流继续（如 fs.stat 的一个路径不存在）；
//! - 算子的求值错误是“程序错误”（`StreamError::fatal`）：产出 Err 项后流立即停止，后续 next() 返回 None；
//! - 上游 Err 原样透传（保留 fatal 类别）；下游见到 fatal 也会停止拉取，所以类别不会在障碍算子处丢失；
//! - 障碍算子只在没有 fatal 时产出计数/排序结果；途中收到的 item 错误照常转发，但不参与计算。

use std::cmp::Ordering;
use std::collections::BTreeMap;

use crate::engine::expr::{Expr, eval_with_vars};
use crate::engine::value::{Stream, StreamError, Value};

/// 过滤算子：对每个 Record 求值条件，true 才放行（惰性，拉一个判一个）
/// 程序性错误（类型不匹配、非 Record）中止流：产出该错误后不再等待后续项
pub fn filter_stream(
    input: Stream,
    expr: Expr,
    cmd: &str,
    vars: &BTreeMap<String, Value>,
) -> Stream {
    let cmd = cmd.to_string();
    let vars = vars.clone();
    let mut input = input;
    let mut stopped = false;
    Box::new(std::iter::from_fn(move || {
        if stopped {
            return None;
        }
        loop {
            let item = input.next()?;
            match item {
                Err(e) => {
                    if e.fatal {
                        stopped = true;
                    }
                    return Some(Err(e));
                }
                Ok(Value::Record(fields)) => match eval_with_vars(&expr, &fields, &vars) {
                    Ok(Value::Bool(true)) => return Some(Ok(Value::Record(fields))),
                    Ok(Value::Bool(false)) => continue,
                    Ok(other) => {
                        stopped = true;
                        return Some(Err(StreamError::fatal(format!(
                            "{cmd}: 条件不是布尔值: {other:?}"
                        ))));
                    }
                    Err(e) => {
                        stopped = true;
                        return Some(Err(StreamError::fatal(e)));
                    }
                },
                Ok(other) => {
                    stopped = true;
                    return Some(Err(StreamError::fatal(format!(
                        "{cmd}: 输入不是 Record: {other:?}"
                    ))));
                }
            }
        }
    }))
}

/// 取前 n 项。凑够 n 项就直接结束，不再向上游拉取（短路）；n = 0 一项也不拉
pub fn take_stream(mut input: Stream, n: usize) -> Stream {
    let mut taken = 0usize;
    Box::new(std::iter::from_fn(move || {
        if taken >= n {
            return None;
        }
        match input.next() {
            Some(Err(e)) if e.fatal => {
                taken = n;
                Some(Err(e))
            }
            Some(item) => {
                taken += 1;
                Some(item)
            }
            None => {
                // 上游已耗尽：记满名额，后续 next() 不再重复拉
                taken = n;
                None
            }
        }
    }))
}

/// 取最后 n 项（障碍算子）：必须收齐上游才知道末尾，只保留最后 n 个 Ok 项。
/// n = 0 立刻结束、不拉取上游（与 take 0 对齐）。项错误先转发并继续、不占尾部名额；
/// 遇到 fatal 只转发错误，不产出尾部结果。
pub fn tail_stream(mut input: Stream, n: usize) -> Stream {
    if n == 0 {
        return Box::new(std::iter::empty());
    }
    let mut pending: std::collections::VecDeque<Result<Value, StreamError>> =
        std::collections::VecDeque::new();
    let mut started = false;
    Box::new(std::iter::from_fn(move || {
        if !started {
            started = true;
            let mut tail: std::collections::VecDeque<Value> = std::collections::VecDeque::new();
            let mut errors = Vec::new();
            let mut fatal = None;
            for item in input.by_ref() {
                match item {
                    Err(e) if e.fatal => {
                        fatal = Some(e);
                        break;
                    }
                    Err(e) => errors.push(e),
                    Ok(v) => {
                        tail.push_back(v);
                        if tail.len() > n {
                            tail.pop_front();
                        }
                    }
                }
            }
            for e in errors {
                pending.push_back(Err(e));
            }
            if let Some(e) = fatal {
                pending.push_back(Err(e));
            } else {
                for v in tail {
                    pending.push_back(Ok(v));
                }
            }
        }
        pending.pop_front()
    }))
}

/// 计数（障碍算子）：收齐上游后产出一个 Int；只剩 Ok 项参与计数。
/// 收齐途中遇到的项错误先原样转发，最后再产出计数。
pub fn count_stream(input: Stream) -> Stream {
    let mut input = Some(input);
    let mut pending: std::collections::VecDeque<Result<Value, StreamError>> =
        std::collections::VecDeque::new();
    Box::new(std::iter::from_fn(move || {
        if let Some(upstream) = input.take() {
            let mut ok_count = 0i64;
            let mut errors = Vec::new();
            let mut fatal = None;
            for item in upstream {
                match item {
                    Ok(_) => ok_count += 1,
                    Err(e) if e.fatal => {
                        fatal = Some(e);
                        break;
                    }
                    Err(e) => errors.push(e),
                }
            }
            for e in errors {
                pending.push_back(Err(e));
            }
            match fatal {
                Some(e) => pending.push_back(Err(e)),
                None => pending.push_back(Ok(Value::Int(ok_count))),
            }
        }
        pending.pop_front()
    }))
}

/// 投影字段（惰性）：每个 Record 变成只含所选字段的新 Record。
/// 嵌套路径按原结构重建（`.owner.name` → `Record{ owner: Record{ name } }`）。
/// 缺字段、非 Record、路径冲突都是程序错误：产出 Err 后停流，不产出半截结果。
pub fn pick_stream(mut input: Stream, fields: Vec<Vec<String>>) -> Stream {
    let mut stopped = false;
    Box::new(std::iter::from_fn(move || {
        if stopped {
            return None;
        }
        let item = input.next()?;
        match item {
            Err(e) => {
                if e.fatal {
                    stopped = true;
                }
                Some(Err(e))
            }
            Ok(Value::Record(source)) => {
                let mut picked = BTreeMap::new();
                for path in &fields {
                    let value = match crate::engine::expr::get_path(&source, path) {
                        Ok(v) => v.clone(),
                        Err(e) => {
                            stopped = true;
                            return Some(Err(StreamError::fatal(e)));
                        }
                    };
                    if let Err(e) = insert_path(&mut picked, path, value) {
                        stopped = true;
                        return Some(Err(StreamError::fatal(e)));
                    }
                }
                Some(Ok(Value::Record(picked)))
            }
            Ok(other) => {
                stopped = true;
                Some(Err(StreamError::fatal(format!(
                    "pick: 输入不是 Record: {other:?}"
                ))))
            }
        }
    }))
}

/// 取字段（惰性）：对每个 Record 取出字段值作为新的流项。
/// 缺字段、字段路径中途不是 Record、输入不是 Record 都是程序错误：产出 Err 后停流。
pub fn get_stream(mut input: Stream, field: Vec<String>) -> Stream {
    let mut stopped = false;
    Box::new(std::iter::from_fn(move || {
        if stopped {
            return None;
        }
        let item = input.next()?;
        match item {
            Err(e) => {
                if e.fatal {
                    stopped = true;
                }
                Some(Err(e))
            }
            Ok(Value::Record(fields)) => match crate::engine::expr::get_path(&fields, &field) {
                Ok(value) => Some(Ok(value.clone())),
                Err(e) => {
                    stopped = true;
                    Some(Err(StreamError::fatal(e)))
                }
            },
            Ok(other) => {
                stopped = true;
                Some(Err(StreamError::fatal(format!(
                    "get: 输入不是 Record: {other:?}"
                ))))
            }
        }
    }))
}

/// 按行拆分（逐项惰性）：每个输入 Str 用 Rust `str::lines()` 拆成多个 Str 项。
/// 空串不产出；末尾换行不产生额外空行；上游 Err 透传；非 Str 输入是 fatal。
pub fn lines_stream(mut input: Stream) -> Stream {
    let mut pending: std::collections::VecDeque<String> = std::collections::VecDeque::new();
    let mut stopped = false;
    Box::new(std::iter::from_fn(move || {
        if stopped {
            return None;
        }
        loop {
            if let Some(line) = pending.pop_front() {
                return Some(Ok(Value::Str(line)));
            }
            match input.next()? {
                Err(e) => {
                    if e.fatal {
                        stopped = true;
                    }
                    return Some(Err(e));
                }
                Ok(Value::Str(text)) => {
                    pending.extend(text.lines().map(str::to_string));
                }
                Ok(other) => {
                    stopped = true;
                    return Some(Err(StreamError::fatal(format!(
                        "text.lines: 输入不是 Str: {other:?}"
                    ))));
                }
            }
        }
    }))
}

/// 把值按路径插进嵌套 Record；路径前缀冲突（`a` 已是标量又要 `a.b`）时报错
fn insert_path(
    map: &mut BTreeMap<String, Value>,
    path: &[String],
    value: Value,
) -> Result<(), String> {
    let Some((first, rest)) = path.split_first() else {
        return Ok(());
    };
    if rest.is_empty() {
        map.insert(first.clone(), value);
        return Ok(());
    }
    let entry = map
        .entry(first.clone())
        .or_insert_with(|| Value::Record(BTreeMap::new()));
    match entry {
        Value::Record(inner) => insert_path(inner, rest, value),
        _ => Err(format!("pick: 字段路径冲突: {}", path.join("."))),
    }
}

/// 排序键允许的标量种类；Null 可和任意种类混排
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SortKind {
    Int,
    Float,
    Str,
    Bool,
}

fn sortable_kind(v: &Value) -> Option<SortKind> {
    match v {
        Value::Int(_) => Some(SortKind::Int),
        // NaN 没有顺序：判为不可排序（fatal），不能拿 Equal 把流静默当成有序
        Value::Float(f) if !f.is_nan() => Some(SortKind::Float),
        Value::Str(_) => Some(SortKind::Str),
        Value::Bool(_) => Some(SortKind::Bool),
        _ => None,
    }
}

/// 排序比较：Null 在升序里最小（desc 由调用方反转）
fn cmp_sort_keys(a: &Value, b: &Value) -> Ordering {
    match (a, b) {
        (Value::Null, Value::Null) => Ordering::Equal,
        (Value::Null, _) => Ordering::Less,
        (_, Value::Null) => Ordering::Greater,
        (Value::Int(x), Value::Int(y)) => x.cmp(y),
        (Value::Float(x), Value::Float(y)) => x.partial_cmp(y).unwrap_or(Ordering::Equal),
        (Value::Str(x), Value::Str(y)) => x.cmp(y),
        (Value::Bool(x), Value::Bool(y)) => x.cmp(y),
        // 调用前已校验非空键同类型，这里只是防御性兜底
        _ => Ordering::Equal,
    }
}

/// 按字段排序（障碍算子）：收齐上游后稳定排序，可 `--desc`；
/// 升序时 Null 排最前、降序时排最后；非空键必须同为 Int / Float / Str / Bool 之一（NaN 不可排序，fatal）。
/// 项错误先转发；求值错误（缺字段、非 Record、混合类型、不可排序）产出后停流且不产出排序结果。
pub fn sort_by_stream(mut input: Stream, field: Vec<String>, desc: bool) -> Stream {
    let mut pending: std::collections::VecDeque<Result<Value, StreamError>> =
        std::collections::VecDeque::new();
    let mut started = false;
    Box::new(std::iter::from_fn(move || {
        if !started {
            started = true;
            let mut records: Vec<(Value, Value)> = Vec::new();
            let mut errors: Vec<StreamError> = Vec::new();
            let mut fatal: Option<StreamError> = None;

            for item in input.by_ref() {
                match item {
                    Err(e) if e.fatal => {
                        fatal = Some(e);
                        break;
                    }
                    Err(e) => errors.push(e),
                    Ok(Value::Record(fields)) => match crate::engine::expr::get_path(&fields, &field) {
                        Ok(key) => records.push((key.clone(), Value::Record(fields))),
                        Err(e) => {
                            fatal = Some(StreamError::fatal(e));
                            break;
                        }
                    },
                    Ok(other) => {
                        fatal = Some(StreamError::fatal(format!(
                            "sort-by: 输入不是 Record: {other:?}"
                        )));
                        break;
                    }
                }
            }

            if fatal.is_none() {
                let mut kinds: Vec<SortKind> = Vec::new();
                for (key, _) in &records {
                    match sortable_kind(key) {
                        Some(kind) => {
                            if !kinds.contains(&kind) {
                                kinds.push(kind);
                            }
                        }
                        None if matches!(key, Value::Null) => {}
                        None => {
                            fatal = Some(StreamError::fatal(format!(
                                "sort-by: 字段 .{} 的类型不可排序: {key:?}",
                                field.join(".")
                            )));
                            break;
                        }
                    }
                }
                if fatal.is_none() && kinds.len() > 1 {
                    fatal = Some(StreamError::fatal(format!(
                        "sort-by: 字段 .{} 的类型不一致，无法排序",
                        field.join(".")
                    )));
                }
            }

            for e in errors {
                pending.push_back(Err(e));
            }
            if let Some(e) = fatal {
                pending.push_back(Err(e));
            } else {
                records.sort_by(|a, b| {
                    let ord = cmp_sort_keys(&a.0, &b.0);
                    if desc { ord.reverse() } else { ord }
                });
                for (_, value) in records {
                    pending.push_back(Ok(value));
                }
            }
        }
        pending.pop_front()
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::expr::{parse_expr, parse_field_path};
    use crate::test_support::collect;

    fn rec(pairs: &[(&str, Value)]) -> Value {
        Value::Record(
            pairs
                .iter()
                .map(|(k, v)| (k.to_string(), v.clone()))
                .collect(),
        )
    }

    fn ok_stream(items: Vec<Value>) -> Stream {
        Box::new(items.into_iter().map(Ok))
    }

    #[test]
    fn filter_eval_error_emits_error_then_stops() {
        let input = ok_stream(vec![
            rec(&[("size", Value::Str("oops".into()))]),
            rec(&[("size", Value::Int(20))]),
        ]);
        let out = collect(filter_stream(
            input,
            parse_expr(".size > 10").unwrap(),
            "filter",
            &BTreeMap::new(),
        ));
        assert_eq!(out.len(), 1, "求值错误后不应再产出后续项");
        let err = out[0].as_ref().unwrap_err();
        assert!(err.message.contains("类型不匹配"));
        assert!(err.fatal, "算子求值错误必须标记为 fatal");
    }

    #[test]
    fn filter_passes_upstream_item_error_and_continues() {
        let input: Stream = Box::new(
            vec![
                Err(StreamError::item("读取失败")),
                Ok(rec(&[("size", Value::Int(20))])),
            ]
            .into_iter(),
        );
        let out = collect(filter_stream(
            input,
            parse_expr(".size > 10").unwrap(),
            "filter",
            &BTreeMap::new(),
        ));
        assert_eq!(out.len(), 2);
        assert_eq!(out[0], Err(StreamError::item("读取失败")));
        assert!(!out[0].as_ref().unwrap_err().fatal, "源项错误必须标记为可继续");
        assert_eq!(out[1], Ok(rec(&[("size", Value::Int(20))])));
    }

    #[test]
    fn filter_stops_after_upstream_fatal_even_if_source_continues() {
        // 正常上游在 fatal 后自己会停；这里直接塞入一个不守规矩的源，验证下游也防守
        let input: Stream = Box::new(
            vec![
                Err(StreamError::fatal("上游求值失败")),
                Ok(rec(&[("size", Value::Int(20))])),
            ]
            .into_iter(),
        );
        let out = collect(filter_stream(
            input,
            parse_expr(".size > 10").unwrap(),
            "filter",
            &BTreeMap::new(),
        ));
        assert_eq!(out.len(), 1, "fatal 之后不能再放行任何项");
        assert!(out[0].as_ref().unwrap_err().fatal);
    }

    #[test]
    fn take_stops_pulling_after_upstream_fatal() {
        use crate::test_support::counted_stream;
        let (input, pulls) = counted_stream(vec![
            Err(StreamError::fatal("boom")),
            Ok(Value::Int(2)),
        ]);
        let out = collect(take_stream(input, 5));
        assert_eq!(out.len(), 1);
        assert!(out[0].as_ref().unwrap_err().fatal);
        assert_eq!(pulls.get(), 1, "fatal 之后 take 不应再向上游拉取");
    }

    #[test]
    fn filter_rejects_non_record_input_and_stops() {
        let input = ok_stream(vec![Value::Int(1), rec(&[("size", Value::Int(20))])]);
        let out = collect(filter_stream(
            input,
            parse_expr(".size > 10").unwrap(),
            "filter",
            &BTreeMap::new(),
        ));
        assert_eq!(out.len(), 1);
        assert!(out[0].as_ref().unwrap_err().message.contains("不是 Record"));
    }

    #[test]
    fn take_short_circuits_without_extra_pull() {
        use crate::test_support::counted_stream;
        let (input, pulls) = counted_stream(vec![
            Ok(Value::Int(1)),
            Ok(Value::Int(2)),
            Ok(Value::Int(3)),
        ]);
        let out = collect(take_stream(input, 2));
        assert_eq!(out, vec![Ok(Value::Int(1)), Ok(Value::Int(2))]);
        assert_eq!(pulls.get(), 2, "take 2 凑够后不应再拉第三项");
    }

    #[test]
    fn take_zero_pulls_nothing() {
        use crate::test_support::counted_stream;
        let (input, pulls) = counted_stream(vec![Ok(Value::Int(1))]);
        let out = collect(take_stream(input, 0));
        assert!(out.is_empty());
        assert_eq!(pulls.get(), 0);
    }

    #[test]
    fn take_beyond_end_is_fine() {
        use crate::test_support::counted_stream;
        let (input, pulls) = counted_stream(vec![Ok(Value::Int(1))]);
        let out = collect(take_stream(input, 5));
        assert_eq!(out, vec![Ok(Value::Int(1))]);
        assert_eq!(pulls.get(), 2, "1 个值 + 1 次 None");
    }

    #[test]
    fn take_counts_error_items_as_stream_items() {
        use crate::test_support::counted_stream;
        let (input, pulls) = counted_stream(vec![
            Err(StreamError::item("读取失败")),
            Ok(Value::Int(2)),
            Ok(Value::Int(3)),
        ]);
        let out = collect(take_stream(input, 2));
        assert_eq!(out.len(), 2);
        assert!(out[0].is_err());
        assert_eq!(pulls.get(), 2);
    }

    #[test]
    fn count_outputs_len_and_zero_for_empty_stream() {
        assert_eq!(
            collect(count_stream(ok_stream(vec![Value::Int(1), Value::Int(2), Value::Int(3)]))),
            vec![Ok(Value::Int(3))]
        );
        assert_eq!(
            collect(count_stream(ok_stream(vec![]))),
            vec![Ok(Value::Int(0))]
        );
    }

    #[test]
    fn count_forwards_item_errors_and_counts_only_ok() {
        let input: Stream = Box::new(
            vec![
                Ok(Value::Int(1)),
                Err(StreamError::item("读取失败")),
                Ok(Value::Int(2)),
            ]
            .into_iter(),
        );
        let out = collect(count_stream(input));
        assert_eq!(
            out,
            vec![Err(StreamError::item("读取失败")), Ok(Value::Int(2))]
        );
    }

    fn field_path(s: &str) -> Vec<String> {
        parse_field_path(s).unwrap()
    }

    fn entry(name: &str, size: i64) -> Value {
        rec(&[
            ("type_tag", Value::Str("fs.entry".into())),
            ("name", Value::Str(name.into())),
            ("size", Value::Int(size)),
            ("type", Value::Str("File".into())),
        ])
    }

    #[test]
    fn pick_projects_only_requested_fields() {
        let input = ok_stream(vec![entry("a.txt", 1)]);
        let out = collect(pick_stream(input, vec![field_path(".name"), field_path(".size")]));
        assert_eq!(out.len(), 1);
        match &out[0] {
            Ok(Value::Record(fields)) => {
                assert_eq!(fields.len(), 2, "只应保留所选字段");
                assert_eq!(fields.get("name"), Some(&Value::Str("a.txt".into())));
                assert_eq!(fields.get("size"), Some(&Value::Int(1)));
                assert!(!fields.contains_key("type_tag"), "投影是普通 Record，不自动带类型标签");
                assert!(!fields.contains_key("type"));
            }
            other => panic!("期望 pick 产出 Record，得到: {other:?}"),
        }
    }

    #[test]
    fn pick_rebuilds_nested_paths() {
        let owner = rec(&[("name", Value::Str("kria".into())), ("age", Value::Int(1))]);
        let input = ok_stream(vec![rec(&[("owner", owner), ("size", Value::Int(9))])]);
        let out = collect(pick_stream(input, vec![field_path(".owner.name")]));
        assert_eq!(
            out,
            vec![Ok(rec(&[(
                "owner",
                rec(&[("name", Value::Str("kria".into()))])
            )]))]
        );
    }

    #[test]
    fn pick_missing_field_is_fatal_and_produces_no_partial_row() {
        let input = ok_stream(vec![
            rec(&[("name", Value::Str("no-size".into()))]),
            entry("b.txt", 2),
        ]);
        let out = collect(pick_stream(input, vec![field_path(".name"), field_path(".size")]));
        assert_eq!(out.len(), 1, "出错后应停流，不产出后续项");
        assert!(out[0].as_ref().unwrap_err().message.contains("字段不存在: size"));
    }

    #[test]
    fn pick_rejects_non_record_and_stops() {
        let input = ok_stream(vec![Value::Int(1), entry("a.txt", 1)]);
        let out = collect(pick_stream(input, vec![field_path(".name")]));
        assert_eq!(out.len(), 1);
        assert!(out[0].as_ref().unwrap_err().message.contains("不是 Record"));
    }

    #[test]
    fn pick_passes_upstream_errors_through() {
        let input: Stream = Box::new(
            vec![
                Err(StreamError::item("读取失败")),
                Ok(entry("a.txt", 1)),
            ]
            .into_iter(),
        );
        let out = collect(pick_stream(input, vec![field_path(".name")]));
        assert_eq!(out.len(), 2);
        assert_eq!(out[0], Err(StreamError::item("读取失败")));
        assert!(out[1].is_ok());
    }

    fn output_names(out: &[Result<Value, StreamError>]) -> Vec<String> {
        out.iter()
            .map(|item| match item {
                Ok(Value::Record(fields)) => match fields.get("name") {
                    Some(Value::Str(s)) => s.clone(),
                    other => panic!("缺少 name 字段: {other:?}"),
                },
                other => panic!("期望含 name 的 Record，得到: {other:?}"),
            })
            .collect()
    }

    #[test]
    fn sort_by_size_ascending_and_descending() {
        let make = || {
            ok_stream(vec![
                entry("b", 2),
                entry("a", 1),
                entry("c", 3),
            ])
        };
        let asc = collect(sort_by_stream(make(), field_path(".size"), false));
        assert_eq!(output_names(&asc), vec!["a", "b", "c"]);
        let desc = collect(sort_by_stream(make(), field_path(".size"), true));
        assert_eq!(output_names(&desc), vec!["c", "b", "a"]);
    }

    #[test]
    fn sort_by_is_stable_for_equal_keys() {
        let make = || {
            ok_stream(vec![
                entry("first", 1),
                entry("second", 0),
                entry("third", 1),
            ])
        };
        let asc = collect(sort_by_stream(make(), field_path(".size"), false));
        assert_eq!(output_names(&asc), vec!["second", "first", "third"]);
        let desc = collect(sort_by_stream(make(), field_path(".size"), true));
        assert_eq!(output_names(&desc), vec!["first", "third", "second"]);
    }

    #[test]
    fn sort_by_puts_null_first_ascending_and_last_descending() {
        let make = || {
            let modified = |name: &str, secs: Option<i64>| {
                rec(&[
                    ("name", Value::Str(name.into())),
                    (
                        "modified",
                        match secs {
                            Some(s) => Value::Int(s),
                            None => Value::Null,
                        },
                    ),
                ])
            };
            ok_stream(vec![
                modified("a", Some(3)),
                modified("n", None),
                modified("b", Some(1)),
            ])
        };
        let asc = collect(sort_by_stream(make(), field_path(".modified"), false));
        assert_eq!(output_names(&asc), vec!["n", "b", "a"]);
        let desc = collect(sort_by_stream(make(), field_path(".modified"), true));
        assert_eq!(output_names(&desc), vec!["a", "b", "n"]);
    }

    #[test]
    fn sort_by_mixed_types_is_fatal() {
        let input = ok_stream(vec![
            rec(&[("size", Value::Int(1))]),
            rec(&[("size", Value::Str("small".into()))]),
        ]);
        let out = collect(sort_by_stream(input, field_path(".size"), false));
        assert_eq!(out.len(), 1, "类型不一致不应产出任何排序结果");
        assert!(out[0].as_ref().unwrap_err().message.contains("类型不一致"));
    }

    #[test]
    fn sort_by_rejects_non_sortable_key() {
        let input = ok_stream(vec![rec(&[(
            "size",
            rec(&[("nested", Value::Int(1))]),
        )])]);
        let out = collect(sort_by_stream(input, field_path(".size"), false));
        assert_eq!(out.len(), 1);
        assert!(out[0].as_ref().unwrap_err().message.contains("不可排序"));
    }

    #[test]
    fn sort_by_missing_field_is_fatal_without_sorted_output() {
        let input = ok_stream(vec![
            entry("a", 1),
            rec(&[("name", Value::Str("no-size".into()))]),
            entry("z", 0),
        ]);
        let out = collect(sort_by_stream(input, field_path(".size"), false));
        assert_eq!(out.len(), 1);
        assert!(out[0].as_ref().unwrap_err().message.contains("字段不存在: size"));
    }

    #[test]
    fn sort_by_rejects_non_record_input() {
        let input = ok_stream(vec![Value::Int(1), entry("a", 1)]);
        let out = collect(sort_by_stream(input, field_path(".size"), false));
        assert_eq!(out.len(), 1);
        assert!(out[0].as_ref().unwrap_err().message.contains("不是 Record"));
    }

    #[test]
    fn sort_by_forwards_item_errors_then_sorts_ok_items() {
        let input: Stream = Box::new(
            vec![
                Err(StreamError::item("读取失败")),
                Ok(entry("a", 2)),
                Ok(entry("b", 1)),
            ]
            .into_iter(),
        );
        let out = collect(sort_by_stream(input, field_path(".size"), false));
        assert_eq!(out.len(), 3);
        assert_eq!(out[0], Err(StreamError::item("读取失败")));
        assert_eq!(output_names(&out[1..]), vec!["b", "a"]);
    }

    #[test]
    fn sort_by_empty_stream_outputs_nothing() {
        let out = collect(sort_by_stream(ok_stream(vec![]), field_path(".size"), false));
        assert!(out.is_empty());
    }

    #[test]
    fn sort_by_follows_nested_field_path() {
        let ranked = |name: &str, rank: i64| {
            rec(&[
                ("name", Value::Str(name.into())),
                ("owner", rec(&[("rank", Value::Int(rank))])),
            ])
        };
        let input = ok_stream(vec![ranked("low", 2), ranked("top", 1)]);
        let out = collect(sort_by_stream(input, field_path(".owner.rank"), false));
        assert_eq!(output_names(&out), vec!["top", "low"]);
    }

    #[test]
    fn get_extracts_field_value_per_item() {
        let input = ok_stream(vec![entry("a", 1), entry("b", 2)]);
        let out = collect(get_stream(input, field_path(".name")));
        assert_eq!(
            out,
            vec![
                Ok(Value::Str("a".into())),
                Ok(Value::Str("b".into())),
            ]
        );
    }

    #[test]
    fn get_follows_nested_field_path() {
        let input = ok_stream(vec![rec(&[(
            "owner",
            rec(&[("name", Value::Str("kria".into()))]),
        )])]);
        let out = collect(get_stream(input, field_path(".owner.name")));
        assert_eq!(out, vec![Ok(Value::Str("kria".into()))]);
    }

    #[test]
    fn get_missing_field_is_fatal_and_stops() {
        let input = ok_stream(vec![
            rec(&[("name", Value::Str("no-size".into()))]),
            entry("b", 2),
        ]);
        let out = collect(get_stream(input, field_path(".size")));
        assert_eq!(out.len(), 1);
        assert!(out[0].as_ref().unwrap_err().message.contains("字段不存在: size"));
    }

    #[test]
    fn get_rejects_non_record_input_and_stops() {
        let input = ok_stream(vec![Value::Int(1), entry("a", 1)]);
        let out = collect(get_stream(input, field_path(".name")));
        assert_eq!(out.len(), 1);
        assert!(out[0].as_ref().unwrap_err().message.contains("不是 Record"));
    }

    #[test]
    fn get_passes_upstream_errors_through_and_continues() {
        let input: Stream = Box::new(
            vec![
                Err(StreamError::item("读取失败")),
                Ok(entry("a", 1)),
            ]
            .into_iter(),
        );
        let out = collect(get_stream(input, field_path(".name")));
        assert_eq!(out.len(), 2);
        assert_eq!(out[0], Err(StreamError::item("读取失败")));
        assert_eq!(out[1], Ok(Value::Str("a".into())));
    }

    #[test]
    fn count_must_not_produce_result_after_upstream_fatal_error() {
        let input = ok_stream(vec![
            rec(&[("size", Value::Int(20))]),
            rec(&[("size", Value::Str("bad".into()))]),
            rec(&[("size", Value::Int(30))]),
        ]);
        let filtered = filter_stream(
            input,
            parse_expr(".size > 10").unwrap(),
            "filter",
            &BTreeMap::new(),
        );
        let out = collect(count_stream(filtered));
        assert_eq!(out.len(), 1, "上游求值错误后 count 不应再产出计数: {out:?}");
        assert!(out[0].is_err());
    }

    #[test]
    fn sort_must_not_produce_result_after_upstream_fatal_error() {
        let input = ok_stream(vec![
            rec(&[("size", Value::Int(20))]),
            rec(&[("size", Value::Str("bad".into()))]),
            rec(&[("size", Value::Int(30))]),
        ]);
        let filtered = filter_stream(
            input,
            parse_expr(".size > 10").unwrap(),
            "filter",
            &BTreeMap::new(),
        );
        let out = collect(sort_by_stream(filtered, field_path(".size"), false));
        assert_eq!(
            out.len(),
            1,
            "上游求值错误后 sort-by 不应产出排序结果: {out:?}"
        );
        assert!(out[0].is_err());
    }

    #[test]
    fn pick_and_get_stop_after_upstream_fatal_even_if_source_continues() {
        let make = || -> Stream {
            Box::new(
                vec![
                    Err(StreamError::fatal("上游求值失败")),
                    Ok(entry("a", 1)),
                ]
                .into_iter(),
            )
        };
        let picked = collect(pick_stream(make(), vec![field_path(".name")]));
        assert_eq!(picked.len(), 1);
        assert!(picked[0].as_ref().unwrap_err().fatal);

        let got = collect(get_stream(make(), field_path(".name")));
        assert_eq!(got.len(), 1);
        assert!(got[0].as_ref().unwrap_err().fatal);
    }

    #[test]
    fn barriers_forward_item_errors_before_a_later_fatal_error_and_emit_no_result() {
        let make = || -> Stream {
            Box::new(
                vec![
                    Err(StreamError::item("io-1")),
                    Ok(rec(&[("size", Value::Int(20))])),
                    Err(StreamError::fatal("boom")),
                    Ok(rec(&[("size", Value::Int(30))])),
                ]
                .into_iter(),
            )
        };

        let counted = collect(count_stream(make()));
        assert_eq!(counted.len(), 2, "不能产出计数: {counted:?}");
        assert_eq!(counted[0], Err(StreamError::item("io-1")));
        let err = counted[1].as_ref().unwrap_err();
        assert!(err.fatal);
        assert_eq!(err.message, "boom");

        let sorted = collect(sort_by_stream(make(), field_path(".size"), false));
        assert_eq!(sorted.len(), 2, "不能产出排序结果: {sorted:?}");
        assert_eq!(sorted[0], Err(StreamError::item("io-1")));
        assert!(sorted[1].as_ref().unwrap_err().fatal);
    }

    #[test]
    fn sort_by_supports_float_keys() {
        let make = || {
            ok_stream(vec![
                rec(&[("cpu", Value::Float(2.5))]),
                rec(&[("cpu", Value::Float(0.5))]),
            ])
        };
        let out = collect(sort_by_stream(make(), field_path(".cpu"), false));
        assert_eq!(out[0], Ok(rec(&[("cpu", Value::Float(0.5))])));
    }

    #[test]
    fn sort_by_rejects_nan_float_key() {
        let input = ok_stream(vec![
            rec(&[("cpu", Value::Float(2.0))]),
            rec(&[("cpu", Value::Float(f64::NAN))]),
            rec(&[("cpu", Value::Float(1.0))]),
        ]);
        let out = collect(sort_by_stream(input, field_path(".cpu"), false));
        assert_eq!(out.len(), 1, "NaN 应使整个排序停流，不能静默假装有序: {out:?}");
        let err = out[0].as_ref().unwrap_err();
        assert!(err.fatal);
        assert!(err.message.contains("不可排序"));
    }

    #[test]
    fn filter_reads_variable_environment() {
        let mut vars: BTreeMap<String, Value> = BTreeMap::new();
        vars.insert("min".to_string(), Value::Int(10));
        let input = ok_stream(vec![
            rec(&[("size", Value::Int(20))]),
            rec(&[("size", Value::Int(5))]),
        ]);
        let out = collect(filter_stream(
            input,
            parse_expr(".size > $min").unwrap(),
            "filter",
            &vars,
        ));
        assert_eq!(out, vec![Ok(rec(&[("size", Value::Int(20))]))]);
    }

    #[test]
    fn lines_stream_splits_and_ignores_trailing_newline() {
        let input = ok_stream(vec![
            Value::Str("a\nb\n".into()),
            Value::Str(String::new()),
            Value::Str("c\r\nd\n\ne".into()),
        ]);
        let out = collect(lines_stream(input));
        assert_eq!(
            out,
            vec![
                Ok(Value::Str("a".into())),
                Ok(Value::Str("b".into())),
                Ok(Value::Str("c".into())),
                Ok(Value::Str("d".into())),
                Ok(Value::Str(String::new())),
                Ok(Value::Str("e".into())),
            ]
        );
    }

    #[test]
    fn lines_stream_rejects_non_str_and_stops() {
        let input = ok_stream(vec![
            Value::Str("x\ny".into()),
            Value::Int(1),
            Value::Str("z".into()),
        ]);
        let out = collect(lines_stream(input));
        assert_eq!(out.len(), 3);
        assert!(out[0].is_ok() && out[1].is_ok());
        let err = out[2].as_ref().unwrap_err();
        assert!(err.fatal);
        assert!(err.message.contains("text.lines"));
    }

    #[test]
    fn lines_stream_passes_item_errors_then_continues() {
        let input: Stream = Box::new(
            vec![
                Err(StreamError::item("io-read-fail")),
                Ok(Value::Str("a\nb".into())),
            ]
            .into_iter(),
        );
        let out = collect(lines_stream(input));
        assert_eq!(out[0], Err(StreamError::item("io-read-fail")));
        assert_eq!(out[1], Ok(Value::Str("a".into())));
        assert_eq!(out[2], Ok(Value::Str("b".into())));
    }

    #[test]
    fn lines_stream_stops_on_upstream_fatal() {
        let input: Stream = Box::new(
            vec![
                Err(StreamError::fatal("boom")),
                Ok(Value::Str("never".into())),
            ]
            .into_iter(),
        );
        let out = collect(lines_stream(input));
        assert_eq!(out.len(), 1);
        assert!(out[0].as_ref().unwrap_err().fatal);
    }

    #[test]
    fn tail_returns_last_n_and_drains_upstream() {
        use crate::test_support::counted_stream;
        let (input, pulls) = counted_stream(vec![
            Ok(Value::Int(1)),
            Ok(Value::Int(2)),
            Ok(Value::Int(3)),
        ]);
        let out = collect(tail_stream(input, 2));
        assert_eq!(out, vec![Ok(Value::Int(2)), Ok(Value::Int(3))]);
        assert_eq!(pulls.get(), 4, "tail 必须收齐上游（3 项 + 1 次 None）");
    }

    #[test]
    fn tail_zero_does_not_pull_and_tail_beyond_end_returns_all() {
        use crate::test_support::counted_stream;
        let (input, pulls) = counted_stream(vec![Ok(Value::Int(1))]);
        assert!(collect(tail_stream(input, 0)).is_empty());
        assert_eq!(pulls.get(), 0);

        let input = ok_stream(vec![Value::Int(1), Value::Int(2), Value::Int(3)]);
        assert_eq!(
            collect(tail_stream(input, 5)),
            vec![Ok(Value::Int(1)), Ok(Value::Int(2)), Ok(Value::Int(3))]
        );
    }

    #[test]
    fn tail_forwards_item_errors_but_only_keeps_last_n_ok_items() {
        let input: Stream = Box::new(
            vec![
                Err(StreamError::item("io-1")),
                Ok(Value::Int(1)),
                Err(StreamError::item("io-2")),
                Ok(Value::Int(2)),
                Ok(Value::Int(3)),
            ]
            .into_iter(),
        );
        let out = collect(tail_stream(input, 2));
        assert_eq!(
            out,
            vec![
                Err(StreamError::item("io-1")),
                Err(StreamError::item("io-2")),
                Ok(Value::Int(2)),
                Ok(Value::Int(3)),
            ]
        );
    }

    #[test]
    fn tail_fatal_error_discards_tail_result() {
        let input: Stream = Box::new(
            vec![
                Ok(Value::Int(1)),
                Ok(Value::Int(2)),
                Err(StreamError::fatal("boom")),
                Ok(Value::Int(3)),
            ]
            .into_iter(),
        );
        let out = collect(tail_stream(input, 2));
        assert_eq!(out.len(), 1);
        let err = out[0].as_ref().unwrap_err();
        assert!(err.fatal);
        assert_eq!(err.message, "boom");
    }
}
