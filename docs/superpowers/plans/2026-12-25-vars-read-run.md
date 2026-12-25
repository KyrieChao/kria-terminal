# 变量、读取文本与外部命令 实施计划（A/B/C）

> **For agentic workers:** 按 `executing-plans` 逐任务执行；行为先写失败测试再实现。步骤用 `- [x]` 跟踪。

**Goal:** 把上一轮给出的三个候选项都做完：
- **A** `let` / `$变量` / `vars list|get|clear`，以及 `Value::List` 与管道结果的 eager 绑定；
- **B** `fs.read <path>` 与 `text.lines [字符串]`；
- **C** `run <program> <args...>`（External Batch，返回 `command.result`）。

**Architecture:** 在现有 `execute_pipeline` 之上新增语句级入口 `execute_input(input, ctx)`，人侧 REPL 与 daemon 的 `exec` 都调用它，因此 `let` / 变量 / 新命令天然共用同一套引擎。`Context` 增加会话变量表；`Stream` / 错误语义不变。

**Tech Stack:** Rust 1.95 / edition 2024，bin-only crate，无新依赖。

**Spec:** 对话中确认的 A+B+C 范围；`CLAUDE.md` 的变量、惰性流与对象模型约定。

## 语义裁决（实现前定下）

### A 变量

- `Value::List(Vec<Value>)`，`to_json` 为 JSON 数组；人类渲染退化为紧凑 JSON 文本（与 Fields 中嵌套值一致）。
- `Context { project_root, vars: BTreeMap<String, Value> }`。本地 REPL 一份；daemon 的 `Session.context` 一份（跨 `exec` 保持）。
- `let name = rhs` 是**语句**，只在行首识别，不进管道：
  - 名字是合法标识符（首字符字母或 `_`，后续字母数字或 `_`）；`let` 后必须有空白。
  - rhs 一律先尝试表达式解析（`$x`、字面量、比较等，对空当前项求值）；解析失败才按管道（命令或 `$变量` 来源）解析。单个 `|` 不是合法表达式，所以管道自然走管道分支；含 `||` 的表达式不会被误判为管道。
  - 表达式求值成功：存该 `Value`。
  - 管道 rhs：eager 收齐。途中任何 Err → **不绑定**（旧值保持），把收到的 Err 项作为输出；否则 `0 项 → List([])`，`1 项 → 该 Value 本身`，`n 项 → List`。
  - 绑定成功不产出 items；mode 为 `Name`。语法错误（缺 `=`、非法变量名、空 rhs）是命令级 `Err(String)`。
- 变量引用：
  - 表达式里 `$name` / `$config.owner` → `Expr::Var(Vec<String>)`；与 `.field` 不同，变量根从 `ctx.vars` 取，后续段在 Record 里下钻。
  - 未定义变量 → 求值错误（filter 中为 fatal；let 表达式与 `$name` 来源里都是 fatal Err 流项）。
    `$name` 来源是否“在管道开头”用阶段下标判断（`cd` / `vars clear` 把 has_input 置回 false 也不会让它变成首阶段）。
  - `$name` 可作为管道最开头的来源（不接受参数）：值为 List 时逐项发出，否则作为单个值发出。
  - 表达式与 let 的字符串字面量遵循和命令参数相同的引号规则：仅 `\"` 与 `\\` 转义，其他反斜杠原样保留。
  - `vars list` → 每个变量一个 `Record { name, value }`（无变量时无输出）；`vars get <name[.path]>` → 一个该项值（也接受 `$name` 写法，路径允许点号）；`vars clear` → 清空且无输出。
  - 渲染模式：`vars list` → Fields；`vars get` / `vars clear` → Name。
- 变量作用域只有一层；`let` 同名覆盖；`cd` 不清变量；`vars clear` 清空。

### B 文本

- `fs.read <path>`：一次性读 UTF-8 文本为一个 `Str` 流项；恰好一个参数。打不开 / 非 UTF-8 是**源项 I/O 错误**（item），消息 `fs.read: {path}: ...`；成功后 mode Name。
- `text.lines`：
  - 无参数 → 对管道输入逐项处理（要求已有输入）：每个 Str 用 Rust `str::lines()` 拆成多个 Str 流项；空串不产出；末尾换行不产生额外空行。
  - 一个字符串参数 → 直接拆该参数（作为来源，忽略已有输入）；多于一个参数 / Block 参数报错。
  - 上游 Err 原样透传；非 Str 输入是 fatal（停流）。
  - mode Name。

### C `run`

- `run <program> <args...>`：`std::process::Command` 直接 exec，**不经过 shell**；stdin 为 null；继承当前进程环境与 cwd；同步等待并捕获 stdout/stderr。
- 输出单个 Record：`type_tag: "command.result"`、`program: Str`、`args: List<Str>`、`exit_code: Int | Null`（被信号终止时 Null）、`success: Bool`、`stdout: Str`、`stderr: Str`（输出用 lossy UTF-8 转文本）、`duration_ms: Int`。
- **非零退出码不是 Err**：正常产出 `command.result`，`success=false`。
- 进程起不来（找不到程序等）是源项 I/O 错误（item）；缺程序名 / Block 参数是命令级 Err。
- `run` 是来源（忽略上游流）；mode Fields。无超时、不支持交互式程序。

## 测试重点

- A：`$` 词法、`$x` 取值、`$config.owner` 嵌套、未定义变量；`let` 标量 / 管道 0/1/n 项 / 出错不绑定旧值；`vars list/get/clear`；变量作为管道来源；daemon/本地共享上下文的 `execute_input` 层测试；模式扫描。
- B：fs.read 成功、缺失、非法 UTF-8 的错误类别；text.lines 空串/末尾换行/多行/非 Str fatal/上游 Err 透传/参数形式。
- C：成功（stdout/字段齐全）、非零退出仍为 Ok 且 success=false/exit_code 对应、stderr 捕获、spawn 失败为 item Err、参数校验、与 get/text.lines 组合。
- 每步后全量 `cargo test`；最后 `cargo clippy --all-targets`、`cargo build`、CLI 与 `--agent` 会话实跑（tmp 会话目录，最后 `--free`）。

## 实现记录（2026-12-25）

- **范围完成**：A（`Value::List`、`Context.vars`、`let`、`$变量`、`vars`、`execute_input` 接入 main/daemon）、
  B（`fs.read`、`text.lines`）、C（`run` / `command.result`）全部落地；顺带修复 `pwd` 的 has_input，
  使 `pwd | count` 等下游算子可用。
- **验证**：`cargo test` → **97 passed, 0 failed**，无编译警告；`cargo clippy --all-targets` → 无警告；
  `cargo build` → 通过。
- **手工实跑**：
  - 本地 CLI：`let minSize = 50` → `fs.list src | filter { .size > $minSize } | ...`；`$names | count`；
    `let content = fs.read README.md` → `$content | text.lines | take 1`；`run powershell.exe ... | get .stdout`；
    `let q = "say \"hi\""` → `vars get q` 输出 `say "hi"`；`cd . | $min` 报“只能作为管道开头的来源”。
  - `--agent` + 临时 `--new` daemon 会话（`KRIA_SESSION_DIR` 指向 target 下临时目录，最后 `--free` 清理）：
    同一会话跨 11 条 `exec` 验证变量持久（`let` → filter → `vars get minSize` → `$names | count`）、
    `fs.read | text.lines`、`run ... | text.lines`、未定义 `$missing` 的 fatal errors、非法位置的命令级错误；
    `scripts` 输出确认 `mode` 为 Fields/Name 与 items/errors 形状正确。
  - `--attach` 人侧渲染（`let`、pick、`vars list`、`fs.read | text.lines`、`run | get .stdout`）实跑正常。
    命名管道在沙箱内连接被拒（os error 5），上述 daemon 实跑均在临时目录、完整权限下进行并在 finally 清理。
- **独立审查**（reviewer2，基于最新文件）：无 Critical / Important；3 条 Minor 已全部处理，无 deferred：
  1. `$变量` 出现在 `cd . | $min` / `vars clear | $min` 等无输出阶段之后曾被 has_input 误当成首阶段 →
     改为用**阶段下标**判断是否管道开头，并补回归断言；
  2. 计划文档写“未定义 `$name` 来源是命令级 Err”过时 → 实际为 fatal Err 流项（与表达式一致），文档已更正；
  3. 表达式 / `let` 字符串未处理 `\"`、`\\` 转义而命令参数处理 → 统一为同一引号规则（其他反斜杠原样保留），
     新增 `expression_strings_use_same_escapes_as_args` 测试。
- **未验证/限制**：被信号终止时 `exit_code` 为 Null 的路径未在 Windows 上实跑（代码走 `status.code()` 的 None）；
  沙箱下 git 仍报 signal pipe 错误，未建分支 / 未提交。`run` 无超时/取消与安全分级，交互式程序不支持。
