use std::collections::BTreeMap;

use serde_json::{Map, Value as Json};

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(String),
    List(Vec<Value>),
    Record(BTreeMap<String, Value>),
}

impl Value {
    pub fn to_json(&self) -> Json {
        match self {
            Value::Null => Json::Null,
            Value::Bool(b) => Json::Bool(*b),
            Value::Int(n) => Json::from(*n),
            Value::Float(f) => serde_json::Number::from_f64(*f)
                .map(Json::Number)
                .unwrap_or(Json::Null),
            Value::Str(s) => Json::String(s.clone()),
            Value::List(items) => Json::Array(items.iter().map(Value::to_json).collect()),
            Value::Record(f) => {
                let mut map = Map::new();
                for (k, v) in f {
                    map.insert(k.clone(), v.to_json());
                }
                Json::Object(map)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list_to_json_is_array() {
        let v = Value::List(vec![
            Value::Int(1),
            Value::Str("a".into()),
            Value::List(vec![Value::Bool(true)]),
        ]);
        assert_eq!(v.to_json(), serde_json::json!([1, "a", [true]]));
    }

    #[test]
    fn float_to_json_handles_finite_and_non_finite() {
        assert_eq!(Value::Float(1.5).to_json(), serde_json::json!(1.5));
        assert_eq!(Value::Float(f64::NAN).to_json(), serde_json::Value::Null);
    }
}

/// 流项错误。必须带上“能不能继续”的类别，下游障碍算子才分得清：
/// 源项的 I/O 错误（item）可以继续；算子求值错误（fatal）之后流必须停，不能再产出计数/排序结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StreamError {
    pub message: String,
    pub fatal: bool,
}

impl StreamError {
    /// 源项 I/O 错误：产出后流继续
    pub fn item(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            fatal: false,
        }
    }

    /// 算子求值错误：产出后流停止；下游障碍算子也不能再产出结果
    pub fn fatal(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            fatal: true,
        }
    }
}

impl std::fmt::Display for StreamError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

/// 管道里的惰性流：每次 next() 才产出一个对象
pub type Stream = Box<dyn Iterator<Item = Result<Value, StreamError>>>;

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
        (Value::Float(a), Value::Float(b)) => Ok(match op {
            CmpOp::Eq => a == b,
            CmpOp::Ne => a != b,
            CmpOp::Lt => a < b,
            CmpOp::Le => a <= b,
            CmpOp::Gt => a > b,
            CmpOp::Ge => a >= b,
        }),
        _ => Err(format!("类型不匹配: {l:?} 与 {r:?}")),
    }
}
