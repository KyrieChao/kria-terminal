use std::collections::BTreeMap;

use crate::value::{CmpOp, Value, compare};

#[derive(Debug, Clone)]
pub enum Expr {
    Field(Vec<String>),
    Lit(Value),
    Cmp {
        op: CmpOp,
        left: Box<Expr>,
        right: Box<Expr>,
    },
    And(Box<Expr>, Box<Expr>),
    Or(Box<Expr>, Box<Expr>),
    Not(Box<Expr>),
}

#[derive(Debug, Clone, PartialEq)]
enum ETok {
    Ident(String),
    /// `.name` 或 `.a.b`：字段引用必须带点
    Field(Vec<String>),
    Int(i64),
    Str(String),
    Op(CmpOp),
    And,
    Or,
    Not,
    LParen,
    RParen,
}

fn lex_expr(s: &str) -> Result<Vec<ETok>, String> {
    let cs: Vec<char> = s.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < cs.len() {
        let c = cs[i];
        if c.is_whitespace() {
            i += 1;
            continue;
        }
        match c {
            '(' => {
                out.push(ETok::LParen);
                i += 1;
            }
            ')' => {
                out.push(ETok::RParen);
                i += 1;
            }
            '&' => {
                if cs.get(i + 1) == Some(&'&') {
                    out.push(ETok::And);
                    i += 2;
                } else {
                    return Err("未知字符: &".into());
                }
            }
            '|' => {
                if cs.get(i + 1) == Some(&'|') {
                    out.push(ETok::Or);
                    i += 2;
                } else {
                    return Err("未知字符: |".into());
                }
            }
            '=' if cs.get(i + 1) == Some(&'=') => {
                out.push(ETok::Op(CmpOp::Eq));
                i += 2;
            }
            '!' if cs.get(i + 1) == Some(&'=') => {
                out.push(ETok::Op(CmpOp::Ne));
                i += 2;
            }
            '!' => {
                out.push(ETok::Not);
                i += 1;
            }
            '<' => {
                if cs.get(i + 1) == Some(&'=') {
                    out.push(ETok::Op(CmpOp::Le));
                    i += 2;
                } else {
                    out.push(ETok::Op(CmpOp::Lt));
                    i += 1;
                }
            }
            '>' => {
                if cs.get(i + 1) == Some(&'=') {
                    out.push(ETok::Op(CmpOp::Ge));
                    i += 2;
                } else {
                    out.push(ETok::Op(CmpOp::Gt));
                    i += 1;
                }
            }
            '"' => {
                i += 1;
                let mut s = String::new();
                while i < cs.len() && cs[i] != '"' {
                    s.push(cs[i]);
                    i += 1;
                }
                if i >= cs.len() {
                    return Err("字符串未闭合".into());
                }
                i += 1;
                out.push(ETok::Str(s));
            }
            '.' => {
                i += 1;
                let mut path = Vec::new();
                loop {
                    let start = i;
                    match cs.get(i) {
                        Some(c) if c.is_alphabetic() || *c == '_' => i += 1,
                        _ => return Err("字段必须写 .name 形式".into()),
                    }
                    while i < cs.len() && (cs[i].is_alphanumeric() || cs[i] == '_') {
                        i += 1;
                    }
                    path.push(cs[start..i].iter().collect::<String>());
                    if cs.get(i) == Some(&'.') {
                        i += 1;
                        continue;
                    }
                    break;
                }
                out.push(ETok::Field(path));
            }
            c if c.is_ascii_digit() => {
                let start = i;
                while i < cs.len() && cs[i].is_ascii_digit() {
                    i += 1;
                }
                let n: i64 = cs[start..i]
                    .iter()
                    .collect::<String>()
                    .parse()
                    .map_err(|_| "数字解析失败".to_string())?;
                out.push(ETok::Int(n));
            }
            c if c.is_alphabetic() || c == '_' => {
                let start = i;
                while i < cs.len() && (cs[i].is_alphanumeric() || cs[i] == '_') {
                    i += 1;
                }
                out.push(ETok::Ident(cs[start..i].iter().collect()));
            }
            _ => return Err(format!("未知字符: {c}")),
        }
    }
    Ok(out)
}

struct ExprParser {
    toks: Vec<ETok>,
    pos: usize,
}

impl ExprParser {
    fn peek(&self) -> Option<&ETok> {
        self.toks.get(self.pos)
    }

    fn next(&mut self) -> Option<ETok> {
        let t = self.toks.get(self.pos).cloned();
        if t.is_some() {
            self.pos += 1;
        }
        t
    }

    fn parse_or(&mut self) -> Result<Expr, String> {
        let mut left = self.parse_and()?;
        while matches!(self.peek(), Some(ETok::Or)) {
            self.next();
            let right = self.parse_and()?;
            left = Expr::Or(Box::new(left), Box::new(right));
        }
        Ok(left)
    }

    fn parse_and(&mut self) -> Result<Expr, String> {
        let mut left = self.parse_cmp()?;
        while matches!(self.peek(), Some(ETok::And)) {
            self.next();
            let right = self.parse_cmp()?;
            left = Expr::And(Box::new(left), Box::new(right));
        }
        Ok(left)
    }

    fn parse_cmp(&mut self) -> Result<Expr, String> {
        let left = self.parse_unary()?;
        if let Some(ETok::Op(op)) = self.peek().cloned() {
            self.next();
            let right = self.parse_unary()?;
            Ok(Expr::Cmp {
                op,
                left: Box::new(left),
                right: Box::new(right),
            })
        } else {
            Ok(left)
        }
    }

    fn parse_unary(&mut self) -> Result<Expr, String> {
        if matches!(self.peek(), Some(ETok::Not)) {
            self.next();
            let e = self.parse_unary()?;
            return Ok(Expr::Not(Box::new(e)));
        }
        self.parse_primary()
    }

    fn parse_primary(&mut self) -> Result<Expr, String> {
        match self.next() {
            // 首字母大写按枚举字面量（File/Dir/Symlink），小写按字段；null/true/false 是关键字字面量
            Some(ETok::Ident(name)) => match name.as_str() {
                "null" => Ok(Expr::Lit(Value::Null)),
                "true" => Ok(Expr::Lit(Value::Bool(true))),
                "false" => Ok(Expr::Lit(Value::Bool(false))),
                _ if name.chars().next().is_some_and(|c| c.is_uppercase()) => {
                    Ok(Expr::Lit(Value::Str(name)))
                }
                _ => Err(format!("字段必须写 .{name} 形式：不接受裸标识符")),
            },
            Some(ETok::Field(path)) => Ok(Expr::Field(path)),
            Some(ETok::Int(n)) => Ok(Expr::Lit(Value::Int(n))),
            Some(ETok::Str(s)) => Ok(Expr::Lit(Value::Str(s))),
            Some(ETok::LParen) => {
                let e = self.parse_or()?;
                match self.next() {
                    Some(ETok::RParen) => Ok(e),
                    _ => Err("缺少右括号".into()),
                }
            }
            other => Err(format!("表达式不完整: {other:?}")),
        }
    }
}

pub fn parse_expr(s: &str) -> Result<Expr, String> {
    let toks = lex_expr(s)?;
    let mut p = ExprParser { toks, pos: 0 };
    let e = p.parse_or()?;
    if p.pos != p.toks.len() {
        return Err(format!("表达式有多余内容: {:?}", &p.toks[p.pos..]));
    }
    Ok(e)
}

/// 把算子参数里的字段引用（如 `.size`、`.owner.name`）解析成路径段
pub fn parse_field_path(s: &str) -> Result<Vec<String>, String> {
    let mut parts = s.split('.');
    if parts.next() != Some("") {
        return Err(format!("字段必须写 .name 形式（实际: {s}）"));
    }
    let mut path = Vec::new();
    for part in parts {
        let mut chars = part.chars();
        let valid = matches!(chars.next(), Some(c) if c.is_alphabetic() || c == '_')
            && chars.all(|c| c.is_alphanumeric() || c == '_');
        if !valid {
            return Err(format!("字段必须写 .name 形式（实际: {s}）"));
        }
        path.push(part.to_string());
    }
    if path.is_empty() {
        return Err(format!("字段必须写 .name 形式（实际: {s}）"));
    }
    Ok(path)
}

/// 按字段路径取值：`.a.b` 先取 a，再在 a 的 Record 里取 b
pub fn get_path<'a>(
    fields: &'a BTreeMap<String, Value>,
    path: &[String],
) -> Result<&'a Value, String> {
    let mut parts = path.iter();
    let first = parts.next().ok_or_else(|| "字段路径为空".to_string())?;
    let mut current = fields
        .get(first)
        .ok_or_else(|| format!("字段不存在: {first}"))?;
    let mut prefix = first.clone();
    for part in parts {
        let next_prefix = format!("{prefix}.{part}");
        match current {
            Value::Record(inner) => {
                current = inner
                    .get(part)
                    .ok_or_else(|| format!("字段不存在: {next_prefix}"))?;
            }
            _ => return Err(format!("字段访问失败: {prefix} 不是 Record")),
        }
        prefix = next_prefix;
    }
    Ok(current)
}

pub fn eval(expr: &Expr, fields: &BTreeMap<String, Value>) -> Result<Value, String> {
    match expr {
        Expr::Field(path) => get_path(fields, path).cloned(),
        Expr::Lit(v) => Ok(v.clone()),
        Expr::Not(e) => Ok(Value::Bool(!as_bool(eval(e, fields)?)?)),
        Expr::And(a, b) => {
            if !as_bool(eval(a, fields)?)? {
                return Ok(Value::Bool(false));
            }
            Ok(Value::Bool(as_bool(eval(b, fields)?)?))
        }
        Expr::Or(a, b) => {
            if as_bool(eval(a, fields)?)? {
                return Ok(Value::Bool(true));
            }
            Ok(Value::Bool(as_bool(eval(b, fields)?)?))
        }
        Expr::Cmp { op, left, right } => {
            let l = eval(left, fields)?;
            let r = eval(right, fields)?;
            Ok(Value::Bool(compare(*op, &l, &r)?))
        }
    }
}

fn as_bool(v: Value) -> Result<bool, String> {
    match v {
        Value::Bool(b) => Ok(b),
        other => Err(format!("条件不是布尔值: {other:?}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fields(pairs: &[(&str, Value)]) -> BTreeMap<String, Value> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.clone()))
            .collect()
    }

    #[test]
    fn dotted_field_is_required() {
        let ast = parse_expr(".size > 10").unwrap();
        let f = fields(&[("size", Value::Int(20))]);
        assert_eq!(eval(&ast, &f).unwrap(), Value::Bool(true));

        let err = parse_expr("size > 10").unwrap_err();
        assert!(err.contains("字段必须写"), "错误信息: {err}");
    }

    #[test]
    fn literals_are_not_mistaken_for_fields() {
        let f = fields(&[]);
        assert_eq!(
            eval(&parse_expr("true").unwrap(), &f).unwrap(),
            Value::Bool(true)
        );
        assert_eq!(
            eval(&parse_expr("false").unwrap(), &f).unwrap(),
            Value::Bool(false)
        );
        assert_eq!(
            eval(&parse_expr("null").unwrap(), &f).unwrap(),
            Value::Null
        );
        assert_eq!(
            eval(&parse_expr("File").unwrap(), &f).unwrap(),
            Value::Str("File".into())
        );
    }

    #[test]
    fn nested_field_path_is_followed() {
        let owner = Value::Record(fields(&[("name", Value::Str("kria".into()))]));
        let f = fields(&[("owner", owner)]);
        assert_eq!(
            eval(&parse_expr(".owner.name == \"kria\"").unwrap(), &f).unwrap(),
            Value::Bool(true)
        );
        assert!(
            eval(&parse_expr(".owner.missing").unwrap(), &f)
                .unwrap_err()
                .contains("字段不存在")
        );
        let f2 = fields(&[("owner", Value::Int(1))]);
        assert!(
            eval(&parse_expr(".owner.name").unwrap(), &f2)
                .unwrap_err()
                .contains("不是 Record")
        );
    }

    #[test]
    fn parse_field_path_rejects_bare_and_empty_segments() {
        assert_eq!(
            parse_field_path(".a.b").unwrap(),
            vec!["a".to_string(), "b".to_string()]
        );
        assert!(parse_field_path("a.b").is_err());
        assert!(parse_field_path(".a.").is_err());
        assert!(parse_field_path(".a..b").is_err());
        assert!(parse_field_path(".").is_err());
        assert!(parse_field_path(".1a").is_err());
    }
}
