use crate::expr::{Expr, eval};
use crate::value::{Stream, Value};

/// 过滤算子：对每个 Record 求值条件，true 才放行（惰性，拉一个判一个）
pub fn filter_stream(input: Stream, expr: Expr) -> Stream {
    Box::new(input.filter_map(move |item| match item {
        Err(e) => Some(Err(e)),
        Ok(Value::Record(fields)) => match eval(&expr, &fields) {
            Ok(Value::Bool(true)) => Some(Ok(Value::Record(fields))),
            Ok(Value::Bool(false)) => None,
            Ok(other) => Some(Err(format!("filter: 条件不是布尔值: {other:?}"))),
            Err(e) => Some(Err(e)),
        },
        Ok(other) => Some(Err(format!("filter: 输入不是 Record: {other:?}"))),
    }))
}
