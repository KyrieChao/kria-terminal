use std::collections::BTreeMap;

use crate::engine::value::{CmpOp, Value, compare};

#[derive(Debug, Clone)]
pub enum Expr {
    Field(Vec<String>),
    /// `$name` 或 `$config.owner`：从会话变量表取值
    Var(Vec<String>),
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
    /// `$name` 或 `$config.owner`：变量引用必须带 $
    Var(Vec<String>),
    Int(i64),
    Str(String),
    Op(CmpOp),
    And,
    Or,
    Not,
    LParen,
    RParen,
}

/// 扫描 `.` / `$` 之后的多段标识符（`a` 或 `a.b.c`）；失败返回 None
fn scan_ident_path(cs: &[char], i: &mut usize) -> Option<Vec<String>> {
    let mut path = Vec::new();
    loop {
        let start = *i;
        match cs.get(*i) {
            Some(c) if c.is_alphabetic() || *c == '_' => *i += 1,
            _ => return None,
        }
        while *i < cs.len() && (cs[*i].is_alphanumeric() || cs[*i] == '_') {
            *i += 1;
        }
        path.push(cs[start..*i].iter().collect::<String>());
        if cs.get(*i) == Some(&'.') {
            *i += 1;
            continue;
        }
        break;
    }
    Some(path)
}

/// 单位字面量的字节倍率：KB/MB/... 为 1000 进制，KiB/MiB/... 为 1024 进制
fn size_unit_factor(suffix: &str) -> Option<i64> {
    Some(match suffix {
        "B" => 1,
        "KB" => 1_000,
        "MB" => 1_000_000,
        "GB" => 1_000_000_000,
        "TB" => 1_000_000_000_000,
        "KiB" => 1024,
        "MiB" => 1_048_576,
        "GiB" => 1_073_741_824,
        "TiB" => 1_099_511_627_776,
        _ => return None,
    })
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
                while i < cs.len() {
                    let ch = cs[i];
                    if ch == '\\' {
                        // 与命令参数的分词规则一致：只有 \" 和 \\ 是转义，其他反斜杠原样保留
                        match cs.get(i + 1) {
                            Some(&'"') | Some(&'\\') => {
                                s.push(cs[i + 1]);
                                i += 2;
                            }
                            _ => {
                                s.push('\\');
                                i += 1;
                            }
                        }
                    } else if ch == '"' {
                        break;
                    } else {
                        s.push(ch);
                        i += 1;
                    }
                }
                if i >= cs.len() || cs[i] != '"' {
                    return Err("字符串未闭合".into());
                }
                i += 1;
                out.push(ETok::Str(s));
            }
            '.' => {
                i += 1;
                match scan_ident_path(&cs, &mut i) {
                    Some(path) => out.push(ETok::Field(path)),
                    None => return Err("字段必须写 .name 形式".into()),
                }
            }
            '$' => {
                i += 1;
                match scan_ident_path(&cs, &mut i) {
                    Some(path) => out.push(ETok::Var(path)),
                    None => return Err("变量必须写 $name 形式".into()),
                }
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
                    .map_err(|_| "数字超出范围".to_string())?;
                // 紧跟数字的字母后缀是大小单位（1MiB / 1MB ...）
                let suffix_start = i;
                while i < cs.len() && cs[i].is_ascii_alphabetic() {
                    i += 1;
                }
                let suffix: String = cs[suffix_start..i].iter().collect();
                let n = if suffix.is_empty() {
                    n
                } else {
                    let factor = size_unit_factor(&suffix)
                        .ok_or_else(|| format!("未知大小单位: {suffix}"))?;
                    n.checked_mul(factor).ok_or_else(|| "数字超出范围".to_string())?
                };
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
            Some(ETok::Var(path)) => Ok(Expr::Var(path)),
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

/// 把变量引用 `$name` / `$config.owner` 解析成路径段（必须带 `$`）
pub fn parse_var_path(s: &str) -> Result<Vec<String>, String> {
    let Some(rest) = s.strip_prefix('$') else {
        return Err(format!("变量必须写 $name 形式（实际: {s}）"));
    };
    let mut path = Vec::new();
    for part in rest.split('.') {
        let mut chars = part.chars();
        let valid = matches!(chars.next(), Some(c) if c.is_alphabetic() || c == '_')
            && chars.all(|c| c.is_alphanumeric() || c == '_');
        if !valid {
            return Err(format!("变量必须写 $name 形式（实际: {s}）"));
        }
        path.push(part.to_string());
    }
    if path.is_empty() {
        return Err(format!("变量必须写 $name 形式（实际: {s}）"));
    }
    Ok(path)
}

/// 从变量表按路径取值：`$config.owner` 先在变量表取 config，再在它的 Record 里取 owner
pub fn get_var<'a>(
    vars: &'a BTreeMap<String, Value>,
    path: &[String],
) -> Result<&'a Value, String> {
    let mut parts = path.iter();
    let first = parts.next().ok_or_else(|| "变量路径为空".to_string())?;
    let mut current = vars
        .get(first)
        .ok_or_else(|| format!("变量不存在: {first}"))?;
    let mut prefix = first.clone();
    for part in parts {
        let next_prefix = format!("{prefix}.{part}");
        match current {
            Value::Record(inner) => {
                current = inner
                    .get(part)
                    .ok_or_else(|| format!("变量不存在: {next_prefix}"))?;
            }
            _ => return Err(format!("变量访问失败: {prefix} 不是 Record")),
        }
        prefix = next_prefix;
    }
    Ok(current)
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

/// 不带变量环境的求值便捷入口；生产代码一律用 `eval_with_vars`
#[cfg(test)]
pub fn eval(expr: &Expr, fields: &BTreeMap<String, Value>) -> Result<Value, String> {
    eval_with_vars(expr, fields, &BTreeMap::new())
}

/// 带变量环境的求值：`.x` 永远看当前管道项 fields，`$x` 永远看会话变量表 vars
pub fn eval_with_vars(
    expr: &Expr,
    fields: &BTreeMap<String, Value>,
    vars: &BTreeMap<String, Value>,
) -> Result<Value, String> {
    match expr {
        Expr::Field(path) => get_path(fields, path).cloned(),
        Expr::Var(path) => get_var(vars, path).cloned(),
        Expr::Lit(v) => Ok(v.clone()),
        Expr::Not(e) => Ok(Value::Bool(!as_bool(eval_with_vars(e, fields, vars)?)?)),
        Expr::And(a, b) => {
            if !as_bool(eval_with_vars(a, fields, vars)?)? {
                return Ok(Value::Bool(false));
            }
            Ok(Value::Bool(as_bool(eval_with_vars(b, fields, vars)?)?))
        }
        Expr::Or(a, b) => {
            if as_bool(eval_with_vars(a, fields, vars)?)? {
                return Ok(Value::Bool(true));
            }
            Ok(Value::Bool(as_bool(eval_with_vars(b, fields, vars)?)?))
        }
        Expr::Cmp { op, left, right } => {
            let l = eval_with_vars(left, fields, vars)?;
            let r = eval_with_vars(right, fields, vars)?;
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

    #[test]
    fn variable_reference_reads_from_env() {
        let ast = parse_expr(".size > $min").unwrap();
        let f = fields(&[("size", Value::Int(20))]);
        let vars = fields(&[("min", Value::Int(10))]);
        assert_eq!(
            eval_with_vars(&ast, &f, &vars).unwrap(),
            Value::Bool(true)
        );

        let err = eval_with_vars(&parse_expr("$missing").unwrap(), &f, &vars).unwrap_err();
        assert!(err.contains("变量不存在: missing"), "错误信息: {err}");
        // 没传变量环境时（旧 eval）变量依然按“未定义”报错，而不是 Panic
        assert!(eval(&parse_expr("$min").unwrap(), &f).is_err());
    }

    #[test]
    fn variable_field_path_and_non_record_errors() {
        let config = Value::Record(fields(&[("owner", Value::Str("kria".into()))]));
        let vars = fields(&[("config", config)]);
        let f = fields(&[]);
        assert_eq!(
            eval_with_vars(
                &parse_expr("$config.owner == \"kria\"").unwrap(),
                &f,
                &vars
            )
            .unwrap(),
            Value::Bool(true)
        );
        let missing = eval_with_vars(&parse_expr("$config.missing").unwrap(), &f, &vars)
            .unwrap_err();
        assert!(missing.contains("变量不存在: config.missing"));

        let scalar = fields(&[("x", Value::Int(1))]);
        let err = eval_with_vars(&parse_expr("$x.y").unwrap(), &f, &scalar).unwrap_err();
        assert!(err.contains("不是 Record"), "错误信息: {err}");
    }

    #[test]
    fn unit_size_literals_use_binary_and_decimal_bases() {
        let f = fields(&[]);
        let vars = fields(&[]);
        for (src, expect) in [
            ("1B", 1),
            ("1KB", 1_000),
            ("1MB", 1_000_000),
            ("1GB", 1_000_000_000),
            ("1KiB", 1024),
            ("1MiB", 1_048_576),
            ("2GiB", 2 * 1_073_741_824),
            ("1TiB", 1_099_511_627_776),
        ] {
            assert_eq!(
                eval_with_vars(&parse_expr(src).unwrap(), &f, &vars).unwrap(),
                Value::Int(expect),
                "{src}"
            );
        }
        let ast = parse_expr(".size > 1MiB").unwrap();
        let f = fields(&[("size", Value::Int(1_048_577))]);
        assert_eq!(
            eval_with_vars(&ast, &f, &vars).unwrap(),
            Value::Bool(true)
        );
    }

    #[test]
    fn unit_size_literals_reject_unknown_suffix_and_overflow() {
        let err = parse_expr("1XB").unwrap_err();
        assert!(err.contains("未知大小单位"), "{err}");
        let err = parse_expr("9223372036854775807KiB").unwrap_err();
        assert!(err.contains("数字超出范围"), "{err}");
        let err = parse_expr("9223372036854775808B").unwrap_err();
        assert!(err.contains("数字超出范围"), "{err}");
    }

    #[test]
    fn expression_strings_use_same_escapes_as_args() {
        let f = fields(&[]);
        let vars = fields(&[]);
        assert_eq!(
            eval_with_vars(&parse_expr("\"say \\\"hi\\\"\"").unwrap(), &f, &vars).unwrap(),
            Value::Str("say \"hi\"".into())
        );
        assert_eq!(
            eval_with_vars(&parse_expr("\"a\\\\b\"").unwrap(), &f, &vars).unwrap(),
            Value::Str("a\\b".into())
        );
        // 其他反斜杠原样保留（兼容 Windows 路径）
        assert_eq!(
            eval_with_vars(&parse_expr("\"C:\\foo\"").unwrap(), &f, &vars).unwrap(),
            Value::Str("C:\\foo".into())
        );
    }

    #[test]
    fn variable_syntax_requires_dollar_and_valid_segments() {
        assert!(parse_expr("$").is_err());
        assert!(parse_expr("$1x").is_err());
        assert!(parse_expr("$a..b").is_err());
        assert_eq!(
            parse_var_path("$a.b").unwrap(),
            vec!["a".to_string(), "b".to_string()]
        );
        assert!(parse_var_path("a.b").is_err());
        assert!(parse_var_path("$").is_err());
        assert!(parse_var_path("$a.").is_err());
    }
}
