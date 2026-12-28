use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::Path;
use std::time::UNIX_EPOCH;

use crate::engine::context::relative_under;
use crate::engine::value::{Stream, StreamError, Value};

/// 目录项领域对象的类型标签；渲染层按它识别对象，而不是猜字段形状
pub const FS_ENTRY_TAG: &str = "fs.entry";

pub fn fs_list(path: &str, project_root: &Path) -> Stream {
    let root = project_root.to_path_buf();
    match fs::read_dir(path) {
        Ok(rd) => Box::new(rd.map(move |entry| {
            let entry = entry.map_err(|e| StreamError::item(format!("fs.list: {e}")))?;
            entry_to_record(&entry, &root).map_err(StreamError::item)
        })),
        Err(e) => Box::new(std::iter::once(Err(StreamError::item(format!(
            "fs.list: {path}: {e}"
        ))))),
    }
}

/// fs.read：把文本文件一次读成一个 Str 流项；打不开 / 非 UTF-8 是源项 I/O 错误
pub fn fs_read(path: &str) -> Stream {
    match fs::read_to_string(path) {
        Ok(text) => Box::new(std::iter::once(Ok(Value::Str(text)))),
        Err(e) => Box::new(std::iter::once(Err(StreamError::item(format!(
            "fs.read: {path}: {e}"
        ))))),
    }
}

/// 写操作统一结果：I/O 失败也是正常 Record（success=false + error），而不是 Err
fn op_result(action: &str, path: &str, outcome: io::Result<()>) -> Value {
    let (success, error) = match outcome {
        Ok(()) => (true, Value::Null),
        Err(e) => (false, Value::Str(e.to_string())),
    };
    let mut fields = BTreeMap::new();
    fields.insert("type_tag".to_string(), Value::Str("fs.op-result".to_string()));
    fields.insert("action".to_string(), Value::Str(action.to_string()));
    fields.insert("path".to_string(), Value::Str(path.to_string()));
    fields.insert("success".to_string(), Value::Bool(success));
    fields.insert("error".to_string(), error);
    Value::Record(fields)
}

/// fs.write 的字面量形式：覆盖写 UTF-8 文本（不 append、不自动建父目录）
pub fn fs_write(path: &str, data: &str) -> Value {
    op_result("write", path, fs::write(path, data))
}

/// fs.write 的管道形式：必须恰好一个 Str 项；否则产出 fatal 错误且不写文件
pub fn fs_write_from_stream(input: Stream, path: &str) -> Stream {
    let mut items = Vec::new();
    let mut errors = Vec::new();
    for item in input {
        match item {
            Ok(v) => items.push(v),
            Err(e) => errors.push(e),
        }
    }
    if !errors.is_empty() {
        return Box::new(errors.into_iter().map(Err));
    }
    let data = match items.as_slice() {
        [Value::Str(s)] => s.clone(),
        [other] => {
            return Box::new(std::iter::once(Err(StreamError::fatal(format!(
                "fs.write: 管道输入不是 Str: {other:?}"
            )))));
        }
        _ => {
            return Box::new(std::iter::once(Err(StreamError::fatal(format!(
                "fs.write: 管道输入需要恰好一个 Str 项（实际 {} 项）",
                items.len()
            )))));
        }
    };
    Box::new(std::iter::once(Ok(fs_write(path, &data))))
}

/// fs.mkdir：递归创建目录；目录已存在算成功，同名文件则失败结果
pub fn fs_mkdir(path: &str) -> Value {
    let outcome = if path.is_empty() {
        // create_dir_all("") 是 no-op 的 Ok，不能把“什么都没建”报成成功
        Err(io::Error::new(io::ErrorKind::InvalidInput, "路径为空"))
    } else {
        fs::create_dir_all(path)
    };
    op_result("mkdir", path, outcome)
}

/// fs.delete：默认只删文件/链接或空目录；非空目录必须 recursive=true（remove_dir_all）
pub fn fs_delete(path: &str, recursive: bool) -> Value {
    let outcome = (|| -> io::Result<()> {
        let md = fs::symlink_metadata(path)?;
        let ft = md.file_type();
        if ft.is_dir() {
            if recursive {
                fs::remove_dir_all(path)
            } else {
                fs::remove_dir(path)
            }
        } else {
            #[cfg(windows)]
            {
                use std::os::windows::fs::FileTypeExt;
                // 目录符号链接 / junction：只移除链接本身，不递归目标
                if ft.is_symlink_dir() {
                    return fs::remove_dir(path);
                }
            }
            fs::remove_file(path)
        }
    })();
    op_result("delete", path, outcome)
}

/// 供 fs.glob / text.grep 把任意路径变成与 fs.stat 同形的 fs.entry（不跟随符号链接）
pub fn record_for_path(path: &Path, project_root: &Path) -> Result<Value, String> {
    stat_one(&path.to_string_lossy(), project_root)
}

/// fs.stat：对每个路径产出一项；单个路径失败只产生一个 Err 项，不中断其余路径
pub fn fs_stat(paths: Vec<String>, project_root: &Path) -> Stream {
    let root = project_root.to_path_buf();
    Box::new(
        paths
            .into_iter()
            .map(move |p| stat_one(&p, &root).map_err(StreamError::item)),
    )
}

// symlink_metadata 不跟随符号链接，与 fs.list 的 DirEntry::metadata 语义一致
fn stat_one(path: &str, project_root: &Path) -> Result<Value, String> {
    let p = Path::new(path);
    let md = fs::symlink_metadata(p).map_err(|e| format!("fs.stat: {path}: {e}"))?;
    let target = if md.file_type().is_symlink() {
        fs::read_link(p).ok()
    } else {
        None
    };
    Ok(metadata_to_record(p, &md, &target, project_root))
}

fn entry_to_record(entry: &fs::DirEntry, project_root: &Path) -> Result<Value, String> {
    let md = entry.metadata().map_err(|e| format!("fs.list: {e}"))?;
    let target = if md.file_type().is_symlink() {
        fs::read_link(entry.path()).ok()
    } else {
        None
    };
    Ok(metadata_to_record(&entry.path(), &md, &target, project_root))
}

fn type_name(md: &fs::Metadata) -> &'static str {
    let ft = md.file_type();
    if ft.is_symlink() {
        "Symlink"
    } else if ft.is_dir() {
        "Dir"
    } else {
        "File"
    }
}

/// 时间不可用（如 Linux 老文件系统无 birth time）用 Null 表示
fn time_value(t: io::Result<std::time::SystemTime>) -> Value {
    match t.ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()) {
        Some(d) => Value::Int(d.as_secs() as i64),
        None => Value::Null,
    }
}

fn metadata_to_record(
    path: &Path,
    md: &fs::Metadata,
    symlink_target: &Option<std::path::PathBuf>,
    project_root: &Path,
) -> Value {
    let tp = type_name(md);
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string_lossy().into_owned());

    // absolute 不解析符号链接、不要求路径存在，适合作为对象的稳定绝对路径
    let abs = std::path::absolute(path).ok();
    let relative = abs
        .as_ref()
        .and_then(|a| relative_under(project_root, a));

    let mut fields = BTreeMap::new();
    fields.insert(
        "type_tag".to_string(),
        Value::Str(FS_ENTRY_TAG.to_string()),
    );
    fields.insert("name".to_string(), Value::Str(name));
    fields.insert(
        "path".to_string(),
        match &abs {
            Some(p) => Value::Str(p.to_string_lossy().into_owned()),
            None => Value::Str(path.to_string_lossy().into_owned()),
        },
    );
    fields.insert(
        "relative_path".to_string(),
        match relative {
            Some(p) => Value::Str(p.to_string_lossy().into_owned()),
            None => Value::Null,
        },
    );
    fields.insert("size".to_string(), Value::Int(md.len() as i64));
    fields.insert("type".to_string(), Value::Str(tp.to_string()));
    fields.insert("mode".to_string(), Value::Int(mode_bits(md)));
    fields.insert("modified".to_string(), time_value(md.modified()));
    fields.insert("accessed".to_string(), time_value(md.accessed()));
    fields.insert("created".to_string(), time_value(md.created()));
    fields.insert(
        "symlink_target".to_string(),
        match symlink_target {
            Some(t) => Value::Str(t.to_string_lossy().into_owned()),
            None => Value::Null,
        },
    );
    Value::Record(fields)
}

/// 权限位：Unix 上取低 9 位（owner/group/other 的 rwx，形如 0o666）；Windows 上用只读标志近似为 0o444 或 0o666
#[cfg(unix)]
fn mode_bits(md: &fs::Metadata) -> i64 {
    use std::os::unix::fs::PermissionsExt;
    (md.permissions().mode() & 0o777) as i64
}

// Windows 开发机适配：没有 Unix mode 位，用只读标志近似
#[cfg(not(unix))]
fn mode_bits(md: &fs::Metadata) -> i64 {
    if md.permissions().readonly() {
        0o444
    } else {
        0o666
    }
}

/// 权限位 → ls -l 风格权限串（如 -rw-r--r--、drwxr-xr-x），供人侧渲染使用
pub fn mode_string(bits: i64, tp: &str) -> String {
    let type_char = match tp {
        "Dir" => 'd',
        "Symlink" => 'l',
        _ => '-',
    };
    let mut s = String::with_capacity(10);
    s.push(type_char);
    for shift in [6, 3, 0] {
        s.push(if bits & (4 << shift) != 0 { 'r' } else { '-' });
        s.push(if bits & (2 << shift) != 0 { 'w' } else { '-' });
        s.push(if bits & (1 << shift) != 0 { 'x' } else { '-' });
    }
    s
}

/// Unix 时间戳 → 本地时间 "YYYY-MM-DD HH:MM:SS +08:00"（24 小时制，带时区偏移）
pub fn format_time(secs: i64) -> String {
    let offset = local_offset_secs(secs);
    let (y, mo, d, h, mi, s) = civil_from_secs(secs + offset);
    let sign = if offset < 0 { '-' } else { '+' };
    let abs = offset.abs();
    format!(
        "{y:04}-{mo:02}-{d:02} {h:02}:{mi:02}:{s:02} {sign}{:02}:{:02}",
        abs / 3600,
        (abs % 3600) / 60
    )
}

fn civil_from_secs(secs: i64) -> (i64, i64, i64, i64, i64, i64) {
    let days = secs.div_euclid(86400);
    let sod = secs.rem_euclid(86400);
    let (h, mi, s) = (sod / 3600, (sod % 3600) / 60, sod % 60);
    let z = days + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let mut y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let mo = if mp < 10 { mp + 3 } else { mp - 9 };
    if mo <= 2 {
        y += 1;
    }
    (y, mo, d, h, mi, s)
}

#[cfg(windows)]
fn local_offset_secs(_secs: i64) -> i64 {
    #[repr(C)]
    struct SystemTime {
        w_year: u16,
        w_month: u16,
        w_day_of_week: u16,
        w_day: u16,
        w_hour: u16,
        w_minute: u16,
        w_second: u16,
        w_milliseconds: u16,
    }
    #[repr(C)]
    struct TimeZoneInformation {
        bias: i32,
        standard_name: [u16; 32],
        standard_date: SystemTime,
        standard_bias: i32,
        daylight_name: [u16; 32],
        daylight_date: SystemTime,
        daylight_bias: i32,
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetTimeZoneInformation(lp: *mut TimeZoneInformation) -> u32;
    }
    // unsafe 约束：只调用 Win32 GetTimeZoneInformation，传入栈上全零结构体指针，不跨线程共享
    unsafe {
        let mut tz: TimeZoneInformation = std::mem::zeroed();
        let id = GetTimeZoneInformation(&mut tz);
        // Bias 单位是分钟且方向相反：本地时间 = UTC - Bias
        let bias_min = if id == 2 {
            tz.bias + tz.daylight_bias
        } else {
            tz.bias + tz.standard_bias
        };
        -(bias_min as i64) * 60
    }
}

// Unix（glibc/musl 64 位布局）用 localtime_r 取该时间戳对应的本地偏移（含夏令时）
#[cfg(all(unix, target_pointer_width = "64"))]
fn local_offset_secs(secs: i64) -> i64 {
    #[repr(C)]
    struct Tm {
        tm_sec: i32,
        tm_min: i32,
        tm_hour: i32,
        tm_mday: i32,
        tm_mon: i32,
        tm_year: i32,
        tm_wday: i32,
        tm_yday: i32,
        tm_isdst: i32,
        tm_gmtoff: i64,
        tm_zone: *const i8,
    }
    unsafe extern "C" {
        fn localtime_r(timep: *const i64, result: *mut Tm) -> *mut Tm;
    }
    // unsafe 约束：localtime_r 将结果写入本地 tm 结构体，tm_gmtoff 按 glibc/musl 64 位布局读取
    unsafe {
        let mut tm: Tm = std::mem::zeroed();
        if localtime_r(&secs, &mut tm).is_null() {
            0
        } else {
            tm.tm_gmtoff
        }
    }
}

#[cfg(not(any(windows, all(unix, target_pointer_width = "64"))))]
fn local_offset_secs(_secs: i64) -> i64 {
    0
}
