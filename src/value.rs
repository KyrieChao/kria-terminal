use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Null,
    Bool(bool),
    Int(i64),
    Str(String),
    Record(BTreeMap<String, Value>),
}

/// 管道里的惰性流：每次 next() 才产出一个对象
pub type Stream = Box<dyn Iterator<Item = Result<Value, String>>>;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum CmpOp {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

pub fn compare(op: CmpOp, l: &Value, r: &Value) -> Result<bool, String> {
    // Null 语义：null == null 为 true，null 与任何非空值 == 为 false、大小比较一律 false（不报错）
    if matches!(l, Value::Null) || matches!(r, Value::Null) {
        return Ok(match op {
            CmpOp::Eq => matches!(l, Value::Null) && matches!(r, Value::Null),
            CmpOp::Ne => !(matches!(l, Value::Null) && matches!(r, Value::Null)),
            _ => false,
        });
    }
    match (l, r) {
        (Value::Int(a), Value::Int(b)) => Ok(match op {
            CmpOp::Eq => a == b,
            CmpOp::Ne => a != b,
            CmpOp::Lt => a < b,
            CmpOp::Le => a <= b,
            CmpOp::Gt => a > b,
            CmpOp::Ge => a >= b,
        }),
        (Value::Str(a), Value::Str(b)) => match op {
            CmpOp::Eq => Ok(a == b),
            CmpOp::Ne => Ok(a != b),
            _ => Err("字符串只支持 == / !=".into()),
        },
        (Value::Bool(a), Value::Bool(b)) => match op {
            CmpOp::Eq => Ok(a == b),
            CmpOp::Ne => Ok(a != b),
            _ => Err("布尔值只支持 == / !=".into()),
        },
        _ => Err(format!("类型不匹配: {l:?} 与 {r:?}")),
    }
}
