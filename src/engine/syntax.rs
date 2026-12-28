use crate::engine::path;

#[derive(Debug)]
pub struct Stage {
    pub cmd: String,
    pub args: Vec<Arg>,
}

#[derive(Debug)]
pub enum Arg {
    Word(String),   // 普通 token
    Path(String),   // 像路径的 token（如 . 、src/main.rs、C:\Windows）
    Quoted(String), // "..." 里的
    Block(String),  // { ... } 整块，保存内部表达式
}

impl Arg {
    /// 普通文本参数（Word / Path / Quoted）；Block 返回 None
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Arg::Word(s) | Arg::Path(s) | Arg::Quoted(s) => Some(s),
            Arg::Block(_) => None,
        }
    }
}

fn split_stages(input: &str) -> Vec<&str> {
    let mut stages = Vec::new();
    let mut start = 0;
    let mut depth = 0usize;
    let mut in_quote = false;
    let mut escaped = false;

    for (i, c) in input.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match c {
            // 双引号内只把 \" 和 \\ 当转义，其余反斜杠原样保留（Windows 路径 C:\foo）
            '\\' if in_quote => {
                let next = input[i + 1..].chars().next();
                if matches!(next, Some('"') | Some('\\')) {
                    escaped = true;
                }
            }
            '"' => in_quote = !in_quote,
            '{' | '(' | '[' if !in_quote => depth += 1,
            '}' | ')' | ']' if !in_quote => depth = depth.saturating_sub(1),
            '|' if !in_quote && depth == 0 => {
                stages.push(&input[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    stages.push(&input[start..]);
    stages
}

fn tokenize(seg: &str) -> Vec<Arg> {
    let mut out = Vec::new();
    let mut chars = seg.trim().chars().peekable();

    while let Some(&c) = chars.peek() {
        if c.is_whitespace() {
            chars.next();
            continue;
        }

        if c == '"' {
            chars.next();
            let mut s = String::new();
            while let Some(ch) = chars.next() {
                if ch == '\\' {
                    match chars.peek() {
                        Some(&'"') | Some(&'\\') => s.push(chars.next().unwrap()),
                        _ => s.push('\\'),
                    }
                } else if ch == '"' {
                    break;
                } else {
                    s.push(ch);
                }
            }
            out.push(Arg::Quoted(s));
        } else if c == '{' {
            chars.next();
            let mut s = String::new();
            let mut depth = 1;
            for ch in chars.by_ref() {
                if ch == '{' {
                    depth += 1;
                }
                if ch == '}' {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
                s.push(ch);
            }
            out.push(Arg::Block(s));
        } else {
            let mut s = String::new();
            while let Some(&ch) = chars.peek() {
                if ch.is_whitespace() || ch == '|' || ch == '{' {
                    break;
                }
                s.push(ch);
                chars.next();
            }
            if path::is_path_like(&s) {
                out.push(Arg::Path(s));
            } else {
                out.push(Arg::Word(s));
            }
        }
    }
    out
}

pub fn parse(input: &str) -> Vec<Stage> {
    split_stages(input)
        .iter()
        .map(|seg| {
            let mut args = tokenize(seg);
            let cmd = match args.first().and_then(|a| a.as_str()) {
                Some(w) => {
                    let c = w.to_string();
                    args.remove(0);
                    c
                }
                None => String::new(),
            };
            Stage { cmd, args }
        })
        .collect()
}
