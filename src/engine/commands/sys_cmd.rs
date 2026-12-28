//! `process.list` 与 `sys.info`：基于 sysinfo 的只读系统信息对象。

use std::collections::BTreeMap;

use sysinfo::{ProcessesToUpdate, System};

use crate::engine::value::{Stream, StreamError, Value};

pub const PROCESS_INFO_TAG: &str = "process.info";
pub const SYS_INFO_TAG: &str = "sys.info";

fn process_record(process: &sysinfo::Process) -> Value {
    let mut fields = BTreeMap::new();
    fields.insert(
        "type_tag".to_string(),
        Value::Str(PROCESS_INFO_TAG.to_string()),
    );
    fields.insert(
        "pid".to_string(),
        Value::Int(process.pid().as_u32() as i64),
    );
    fields.insert(
        "ppid".to_string(),
        Value::Int(
            process
                .parent()
                .map(|p| p.as_u32() as i64)
                .unwrap_or(0),
        ),
    );
    fields.insert(
        "name".to_string(),
        Value::Str(process.name().to_string_lossy().into_owned()),
    );
    let cmdline: Vec<Value> = process
        .cmd()
        .iter()
        .map(|s| Value::Str(s.to_string_lossy().into_owned()))
        .collect();
    fields.insert("cmdline".to_string(), Value::List(cmdline));
    fields.insert(
        "state".to_string(),
        Value::Str(process.status().to_string()),
    );
    fields.insert(
        "mem_bytes".to_string(),
        Value::Int(process.memory() as i64),
    );
    fields.insert(
        "cpu_percent".to_string(),
        Value::Float(process.cpu_usage() as f64),
    );
    Value::Record(fields)
}

/// process.list：系统进程快照（每个进程一个 process.info Record，按 pid 升序）。
/// CPU 占用需要两次采样：new_all 后等待最小刷新间隔再刷新一次（约 200ms）。
pub fn process_list() -> Stream {
    let mut system = match System::new_all() {
        Ok(s) => s,
        Err(e) => {
            return Box::new(std::iter::once(Err(StreamError::item(format!(
                "process.list: {e}"
            )))));
        }
    };
    std::thread::sleep(sysinfo::MINIMUM_CPU_UPDATE_INTERVAL);
    system.refresh_processes(ProcessesToUpdate::All, true);
    let mut processes: Vec<&sysinfo::Process> = system.processes().values().collect();
    processes.sort_by_key(|p| p.pid().as_u32());
    let items: Vec<Result<Value, StreamError>> = processes
        .into_iter()
        .map(|p| Ok(process_record(p)))
        .collect();
    Box::new(items.into_iter())
}

/// sys.info：单个 sys.info Record；取不到的字符串字段用空串，uptime 取不到用 0。
pub fn sys_info() -> Stream {
    let mut fields = BTreeMap::new();
    fields.insert(
        "type_tag".to_string(),
        Value::Str(SYS_INFO_TAG.to_string()),
    );
    fields.insert(
        "os".to_string(),
        Value::Str(System::name().unwrap_or_default()),
    );
    fields.insert(
        "release".to_string(),
        Value::Str(System::kernel_version().unwrap_or_default()),
    );
    fields.insert(
        "hostname".to_string(),
        Value::Str(System::host_name().unwrap_or_default()),
    );
    fields.insert(
        "arch".to_string(),
        Value::Str(std::env::consts::ARCH.to_string()),
    );
    fields.insert(
        "uptime".to_string(),
        Value::Int(System::uptime().unwrap_or(0) as i64),
    );
    Box::new(std::iter::once(Ok(Value::Record(fields))))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::collect;

    #[test]
    fn process_list_includes_current_process_with_typed_fields() {
        let out = collect(process_list());
        assert!(!out.is_empty(), "至少应该有当前进程");
        assert!(out.iter().all(|r| r.is_ok()), "process.list 不该产出 Err");
        let me = std::process::id() as i64;
        let mut found_me = false;
        for item in &out {
            let Value::Record(fields) = item.as_ref().unwrap() else {
                panic!("process.info 应是 Record");
            };
            assert_eq!(
                fields.get("type_tag"),
                Some(&Value::Str(PROCESS_INFO_TAG.into()))
            );
            assert!(matches!(fields.get("pid"), Some(Value::Int(_))));
            assert!(matches!(fields.get("ppid"), Some(Value::Int(_))));
            assert!(matches!(fields.get("name"), Some(Value::Str(_))));
            assert!(matches!(fields.get("cmdline"), Some(Value::List(_))));
            assert!(matches!(fields.get("state"), Some(Value::Str(_))));
            assert!(matches!(fields.get("mem_bytes"), Some(Value::Int(_))));
            assert!(matches!(fields.get("cpu_percent"), Some(Value::Float(_))));
            if matches!(fields.get("pid"), Some(Value::Int(pid)) if *pid == me) {
                found_me = true;
            }
        }
        assert!(found_me, "process.list 应包含当前测试进程 pid={me}");
        // 按 pid 升序
        let pids: Vec<i64> = out
            .iter()
            .map(|r| match r.as_ref().unwrap() {
                Value::Record(f) => match f.get("pid") {
                    Some(Value::Int(n)) => *n,
                    _ => panic!("缺少 pid"),
                },
                _ => unreachable!(),
            })
            .collect();
        assert!(pids.windows(2).all(|w| w[0] <= w[1]), "应按 pid 升序: {pids:?}");
    }

    #[test]
    fn sys_info_has_documented_fields() {
        let out = collect(sys_info());
        assert_eq!(out.len(), 1);
        let Value::Record(fields) = out[0].as_ref().unwrap() else {
            panic!("sys.info 应是 Record");
        };
        assert_eq!(
            fields.get("type_tag"),
            Some(&Value::Str(SYS_INFO_TAG.into()))
        );
        assert!(matches!(fields.get("os"), Some(Value::Str(_))));
        assert!(matches!(fields.get("release"), Some(Value::Str(_))));
        assert!(matches!(fields.get("hostname"), Some(Value::Str(_))));
        match fields.get("arch") {
            Some(Value::Str(s)) => assert!(!s.is_empty()),
            other => panic!("arch 应是非空 Str: {other:?}"),
        }
        assert!(matches!(fields.get("uptime"), Some(Value::Int(_))));
    }
}
