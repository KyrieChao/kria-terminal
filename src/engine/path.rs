/// 判断 token 是否"像路径"：用于把 Arg::Path 和普通 Arg::Word 分开
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)] // Posix / Windows / Auto 供测试与后续调用方使用；当前生产路径只走 Any
pub enum PathStyle {
    Auto,
    Posix,
    Windows,
    Any,
}

fn contains_url_scheme(s: &str) -> bool {
    s.contains("://")
}

fn is_drive_prefix(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':'
}

fn is_posix_path(s: &str) -> bool {
    if s.is_empty() {
        return false;
    }
    let b = s.as_bytes();
    if b[0] == b'/' {
        return true;
    }
    if b[0] == b'~' && (s.len() == 1 || b[1] == b'/') {
        return true;
    }
    if s == "." || s == ".." {
        return true;
    }
    if s.starts_with("./") || s.starts_with("../") {
        return true;
    }
    s.contains('/')
}

fn is_windows_path(s: &str) -> bool {
    if s.is_empty() {
        return false;
    }
    let b = s.as_bytes();
    if b.len() >= 2 && b[0] == b'\\' && b[1] == b'\\' {
        return true; // UNC / \\?\ / \\.\
    }
    if is_drive_prefix(s) {
        return true;
    }
    if b[0] == b'\\' {
        return true;
    }
    if s == "." || s == ".." {
        return true;
    }
    if s.starts_with("./")
        || s.starts_with("../")
        || s.starts_with(".\\")
        || s.starts_with("..\\")
    {
        return true;
    }
    s.contains('\\') || s.contains('/')
}

pub fn is_path_like_style(s: &str, style: PathStyle) -> bool {
    if s.is_empty() {
        return false;
    }
    if contains_url_scheme(s) {
        return false;
    }
    match style {
        PathStyle::Posix => is_posix_path(s),
        PathStyle::Windows => is_windows_path(s),
        PathStyle::Any => is_posix_path(s) || is_windows_path(s),
        PathStyle::Auto => {
            if cfg!(windows) {
                is_windows_path(s)
            } else {
                is_posix_path(s)
            }
        }
    }
}

/// 默认跨平台识别：Windows / Linux 形态都认
pub fn is_path_like(s: &str) -> bool {
    is_path_like_style(s, PathStyle::Any)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn basic() {
        let cases: &[(&str, bool)] = &[
            ("", false),
            (".", true),
            ("..", true),
            ("./foo", true),
            ("../foo", true),
            ("/", true),
            ("/etc/passwd", true),
            ("foo/bar", true),
            ("foo\\bar", true),
            ("C:", true),
            ("C:\\", true),
            ("C:\\Windows", true),
            ("C:/Windows", true),
            ("C:foo", true),
            ("\\\\server\\share", true),
            ("~", true),
            ("~/foo", true),
            ("foo", false),
            ("http://example.com", false),
            ("https://example.com/a/b", false),
            ("2024/01/01", true),
            ("a:b", true),
            ("mailto:foo", false),
        ];
        for (s, expect) in cases {
            assert_eq!(is_path_like(s), *expect, "input: {:?}", s);
        }
    }

    #[test]
    fn styles() {
        assert!(is_path_like_style("/a/b", PathStyle::Posix));
        assert!(!is_path_like_style("C:\\a", PathStyle::Posix));
        assert!(is_path_like_style("C:\\a", PathStyle::Windows));
        assert!(is_path_like_style("C:\\a", PathStyle::Any));
        assert!(is_path_like_style("/a/b", PathStyle::Any));
    }
}
