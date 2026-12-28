//! `run <program> <args...>`：External Batch。直接起子进程，不经过 shell。

use std::collections::BTreeMap;
use std::process::{Command, Stdio};
use std::time::Instant;

use crate::engine::value::{Stream, StreamError, Value};

pub const COMMAND_RESULT_TAG: &str = "command.result";

/// 运行外部程序并产出单个 `command.result`。非零退出码不是 Err；
/// 进程起不来才是源项 I/O 错误（item）。
pub fn run_command(program: &str, args: &[String]) -> Stream {
    let started = Instant::now();
    let output = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .output();
    let duration_ms = started.elapsed().as_millis() as i64;

    match output {
        Ok(output) => {
            let exit_code = output
                .status
                .code()
                .map(|c| Value::Int(c as i64))
                .unwrap_or(Value::Null);
            let args_value =
                Value::List(args.iter().map(|a| Value::Str(a.clone())).collect());
            let mut fields = BTreeMap::new();
            fields.insert(
                "type_tag".to_string(),
                Value::Str(COMMAND_RESULT_TAG.to_string()),
            );
            fields.insert("program".to_string(), Value::Str(program.to_string()));
            fields.insert("args".to_string(), args_value);
            fields.insert("exit_code".to_string(), exit_code);
            fields.insert(
                "success".to_string(),
                Value::Bool(output.status.success()),
            );
            fields.insert(
                "stdout".to_string(),
                Value::Str(String::from_utf8_lossy(&output.stdout).into_owned()),
            );
            fields.insert(
                "stderr".to_string(),
                Value::Str(String::from_utf8_lossy(&output.stderr).into_owned()),
            );
            fields.insert("duration_ms".to_string(), Value::Int(duration_ms));
            Box::new(std::iter::once(Ok(Value::Record(fields))))
        }
        Err(e) => Box::new(std::iter::once(Err(StreamError::item(format!(
            "run: {program}: {e}"
        ))))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::collect;

    fn run_fields(program: &str, args: &[&str]) -> BTreeMap<String, Value> {
        let args: Vec<String> = args.iter().map(|s| s.to_string()).collect();
        let out = collect(run_command(program, &args));
        assert_eq!(out.len(), 1, "一次 run 只产出一个结果: {out:?}");
        match out.into_iter().next().unwrap() {
            Ok(Value::Record(fields)) => fields,
            other => panic!("期望 command.result Record，得到: {other:?}"),
        }
    }

    #[cfg(windows)]
    fn success_cmd() -> (&'static str, Vec<&'static str>) {
        (
            "powershell.exe",
            vec![
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "Write-Output hello",
            ],
        )
    }
    #[cfg(unix)]
    fn success_cmd() -> (&'static str, Vec<&'static str>) {
        ("sh", vec!["-c", "printf hello"])
    }
    #[cfg(windows)]
    fn exit3_cmd() -> (&'static str, Vec<&'static str>) {
        (
            "powershell.exe",
            vec!["-NoProfile", "-NonInteractive", "-Command", "exit 3"],
        )
    }
    #[cfg(unix)]
    fn exit3_cmd() -> (&'static str, Vec<&'static str>) {
        ("sh", vec!["-c", "exit 3"])
    }
    #[cfg(windows)]
    fn stderr_cmd() -> (&'static str, Vec<&'static str>) {
        (
            "powershell.exe",
            vec![
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "[Console]::Error.Write('oops')",
            ],
        )
    }
    #[cfg(unix)]
    fn stderr_cmd() -> (&'static str, Vec<&'static str>) {
        ("sh", vec!["-c", "printf 'oops' >&2"])
    }

    #[test]
    fn run_success_collects_output_and_all_fields() {
        let (program, args) = success_cmd();
        let fields = run_fields(program, &args);
        assert_eq!(
            fields.get("type_tag"),
            Some(&Value::Str("command.result".into()))
        );
        assert_eq!(fields.get("program"), Some(&Value::Str(program.into())));
        match fields.get("args") {
            Some(Value::List(items)) => {
                let got: Vec<String> = items
                    .iter()
                    .map(|v| match v {
                        Value::Str(s) => s.clone(),
                        other => panic!("args 里应是 Str: {other:?}"),
                    })
                    .collect();
                assert_eq!(got, args);
            }
            other => panic!("args 应是 List<Str>，得到: {other:?}"),
        }
        assert_eq!(fields.get("exit_code"), Some(&Value::Int(0)));
        assert_eq!(fields.get("success"), Some(&Value::Bool(true)));
        match fields.get("stdout") {
            Some(Value::Str(s)) => assert_eq!(s.trim_end(), "hello"),
            other => panic!("stdout 应是 Str，得到: {other:?}"),
        }
        assert_eq!(fields.get("stderr"), Some(&Value::Str(String::new())));
        assert!(matches!(fields.get("duration_ms"), Some(Value::Int(ms)) if *ms >= 0));
    }

    #[test]
    fn run_nonzero_exit_is_a_normal_result_not_an_error() {
        let (program, args) = exit3_cmd();
        let fields = run_fields(program, &args);
        assert_eq!(fields.get("exit_code"), Some(&Value::Int(3)));
        assert_eq!(fields.get("success"), Some(&Value::Bool(false)));
        // 依然产出了完整的 command.result Record（不是 Err）
        assert_eq!(
            fields.get("type_tag"),
            Some(&Value::Str("command.result".into()))
        );
    }

    #[test]
    fn run_captures_stderr_separately() {
        let (program, args) = stderr_cmd();
        let fields = run_fields(program, &args);
        assert_eq!(fields.get("success"), Some(&Value::Bool(true)));
        match fields.get("stderr") {
            Some(Value::Str(s)) => assert_eq!(s.trim_end(), "oops"),
            other => panic!("stderr 应是 Str，得到: {other:?}"),
        }
        assert_eq!(fields.get("stdout"), Some(&Value::Str(String::new())));
    }

    #[test]
    fn run_spawn_failure_is_an_item_error() {
        let out = collect(run_command("kria-definitely-no-such-program-xyz", &[]));
        assert_eq!(out.len(), 1);
        let err = out[0].as_ref().unwrap_err();
        assert!(!err.fatal, "进程起不来是源项 I/O 错误（可继续）");
        assert!(
            err.message.contains("run: kria-definitely-no-such-program-xyz"),
            "错误信息: {}",
            err.message
        );
    }
}
