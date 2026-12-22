use std::collections::BTreeMap;

use serde_json::{Map, Value as Json};

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Null,
    Bool(bool),
    Int(i64),
    Str(String),
    Record(BTreeMap<String, Value>),
}

impl Value {
    pub fn to_json(&self) -> Json {
        match self {
            Value::Null => Json::Null,
            Value::Bool(b) => Json::Bool(*b),
            Value::Int(n) => Json::from(*n),
            Value::Str(s) => Json::String(s.clone()),
            Value::Record(f) => {
                let mut map = Map::new();
                for (k, v) in f {
                    map.insert(k.clone(), v.to_json());
                }
                Json::Object(map)
            }
        }
    }

    pub fn from_json(v: &Json) -> Self {
        match v {
            Json::Null => Value::Null,
            Json::Bool(b) => Value::Bool(*b),
            Json::Number(n) => {
                Value::Int(n.as_i64().unwrap_or_else(|| n.as_f64().unwrap_or(0.0) as i64))
            }
            Json::String(s) => Value::Str(s.clone()),
            Json::Array(arr) => Value::Record(
                arr.iter()
                    .enumerate()
                    .map(|(i, item)| (i.to_string(), Value::from_json(item)))
                    .collect(),
            ),
            Json::Object(obj) => Value::Record(
                obj.iter()
                    .map(|(k, v)| (k.clone(), Value::from_json(v)))
                    .collect(),
            ),
        }
    }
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
