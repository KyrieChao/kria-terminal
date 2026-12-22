use crate::expr::{Expr, eval};
use crate::value::{Stream, Value};

/// 过滤算子：对每个 Record 求值条件，true 才放行（惰性，拉一个判一个）
/// 程序性错误（类型不匹配、非 Record）中止流：产出该错误后不再等待后续项
pub fn filter_stream(input: Stream, expr: Expr, cmd: &str) -> Stream {
    let cmd = cmd.to_string();
    let mut input = input;
    let mut stopped = false;
    Box::new(std::iter::from_fn(move || {
        if stopped {
            return None;
        }
        loop {
            let item = input.next()?;
            match item {
                Err(e) => return Some(Err(e)),
                Ok(Value::Record(fields)) => match eval(&expr, &fields) {
                    Ok(Value::Bool(true)) => return Some(Ok(Value::Record(fields))),
                    Ok(Value::Bool(false)) => continue,
                    Ok(other) => {
                        stopped = true;
                        return Some(Err(format!("{cmd}: 条件不是布尔值: {other:?}")));
                    }
                    Err(e) => {
                        stopped = true;
                        return Some(Err(e));
                    }
                },
                Ok(other) => {
                    stopped = true;
                    return Some(Err(format!("{cmd}: 输入不是 Record: {other:?}")));
                }
            }
        }
    }))
}
