# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## 项目定位：Kria-Terminal 是对象流执行环境

**它不是终端模拟器，而是替代 shell 的执行环境**：所有命令（内建 + 外部）都是结构化对象流，人类界面只是它的一个前端。

```
       人（文本输入 / 屏幕渲染）         AI（结构化请求 / 类型化结果）
              │                                   │
    Interactive Interface               Agent Interface
              └───────────────┬───────────────────┘
                              ▼
                  Shared Execution Engine
                  ├─ Object Model      类型与对象
                  ├─ Pipeline Engine   对象流编排
                  ├─ System Runtime    文件 / 进程 / 网络 / 系统
                  └─ Security          权限与执行控制
                              ▼
                       Operating System
```

**两个入口共用同一个执行引擎、同一套对象模型和命令实现**，不是两条独立执行路径。人类敲 `fs.list` 与 AI 发 `fs.list` 调用同一个函数。

### 三种执行模式（第一版做前两种）

| 模式 | 代表 | 数据交互 | 第一版 |
| :--- | :--- | :--- | :--- |
| Native Command | `fs.list()`、`process.list()`、`sys.info()` | 类型化对象流 | **P0** |
| External Batch | `git`、`cargo`、`curl` | 子进程 stdin/stdout/stderr | **P0** |
| External Interactive | `vim`、`ssh`、`top` | PTY + 终端控制语义 | 推迟（P1） |

- **External Interactive 推迟**：难点不在转义（旧 `vt.rs` 曾实现 CSI/OSC/SGR 等大部分序列），而在终端控制语义——前台进程组、`SIGWINCH` resizing、raw/cooked `termios` 恢复、作业控制。旧的 `vt.rs` / `pty.rs` / `window.rs` 已删除，旧提交在 git 历史，留到 P1 复活。
- **Agent 不应为了看进程去起 `top` 再解析屏幕**——应调 `process.list()` 拿类型化信息。

### 目标平台：Linux

第一版以 Linux 系统能力为准。当前开发机是 Windows 11，代码里的 `#[cfg(windows)]` 分支（字体路径、剪贴板、键状态、`cmd.exe` 启动）只是开发机适配，不是长期方向。

### 架构变更史（2026-12 定案）

之前"双通道"理解（人走 PTY→真 shell，AI 走 ToolRunner→起子进程）**已废弃**。新理解是"两个入口、一个引擎、对象流"；外部交互式程序走独立的 P1 模式。

## 设计决策（2026-12 定案，尚未落到代码）

### 标识符原则：不靠上下文猜

| 写法 | 含义 |
| :--- | :--- |
| `.size` | 当前管道项的字段；`.owner.name` 可嵌套 |
| `$minSize` | 变量（`let` 定义）；`$config.owner` 变量内取字段 |
| `File` | 枚举成员 / 类型标签（PascalCase 首字母大写） |

**强制**：字段必须 `.size`，变量必须 `$minSize`，不接受裸标识符；即使同名（`let size` 与 `.size`）也无歧义。查看变量值只能用 `$x` 或 `vars get x`，不通过裸 `x` 猜。

### 变量：会话变量（`let`）与 OS 环境变量是两层

| 概念 | 归属 | 范围 | 命令 |
| :--- | :--- | :--- | :--- |
| **Kria 会话变量**（`let x = 20`） | Kria 运行时 | 只在 Kria 内部，子进程看不到 | `let`、`vars list` / `vars get x` / `vars clear` |
| **OS 环境变量**（`PATH`、`HOME`） | OS，每个进程一份 | 子进程继承 | `sys.env.list` / `sys.env.get` / `sys.env.set` / `sys.env.refresh` |
| **shell 状态**（cwd、上次目录） | Kria `Shell` | `cd` 改的 | `cd` |

`let` 是会话变量，不是 `export`。**环境刷新不必关闭重开**：`sys.env.refresh` 重新读取环境文件（`.profile` / `/etc/environment` 等）更新会话环境；OS 标准接口不会把父进程的新环境推给已有进程，这是平台边界不是缺陷。

### 示例（nushell 风格管道）

```nu
let minSize = 1MiB

fs.list "."
| filter { .size > $minSize && .type == File }
| sort-by .size --desc
| pick .name .size
| take 5
```

### P0 语法范围

| 类别 | 内容 |
| :--- | :--- |
| 语句 | `let name = expr`、管道 `\|` 连接 |
| 字面量 | 整数、字符串、布尔、带单位大小（`1MiB` = 1024 进制 / `1MB` = 1000 进制）、枚举 |
| 表达式 | 字段 `.x` / 嵌套 `.a.b`、变量 `$x`、比较 `> < >= <= == !=`、逻辑 `&& \|\| !` |
| 算子 | `filter { ... }`、`sort-by .field [--desc]`、`pick .f1 .f2`、`take <n>`、`count`、`get .field` |
| 值类型 | 通用 `Value`（Null/Bool/Int/Float/Str/Bytes/List/Record/Table）+ 领域对象 = 带 `type_tag` 的 Record |

**第一版不做**：算术 `+ - * /`、函数定义、字符串插值、`if/else`、闭包捕获、`map`/`reduce`/`join`、`GroupBy`、重定向、`$(...)` 命令替换、通配符语法糖（用 `fs.glob`）。遇到明确报"暂不支持"，不静默。

**变量作用域第一版只有一层**：`let` 全局可见；`filter { ... }` 里 `.x` 永远指管道当前项。
**对象形态**：领域对象是带 `type_tag: String` 的 `Record`（`fields: BTreeMap<String, Value>`），不是强类型 enum——加新命令不必改 enum 重新编译。

### 命令面

| 域 | P0 | P1 | P2（带 Security 分级） |
| :--- | :--- | :--- | :--- |
| **fs.*** | `fs.list`、`fs.stat`、`fs.read`、`fs.write`、`fs.delete`、`fs.mkdir` | `fs.glob`、`fs.exists` | — |
| **process.*** | — | `process.list`、`process.get` | `process.kill` |
| **sys.*** | — | `sys.info`、`sys.memory`、`sys.cpu`、`sys.disk`、`sys.load`、`sys.users`、`sys.env.list/get` | `sys.service`、`sys.hostname set`、`sys.mount/unmount`、`sys.shutdown`、`sys.reboot`、`sys.set-time` |
| **net.*** | — | — | `net.listen`、`net.connections` |
| **text.*** | — | `text.grep`、`text.lines` | — |
| **外部出口** | — | `run <program> <args...>`（External Batch，返回 `command.result`） | — |
| **变量** | `let`、`vars list/get/clear` | | — |

`fs.entry` 字段：`name`、`path`（绝对路径）、`relative_path`（相对项目根；根探测优先级：`.kria_terminal.toml` 显式文件 → `.git`/`Cargo.toml`/`package.json` 等标记 → cwd 回退）、`size`、`type`（`File`/`Dir`/`Symlink`）、`mode`、`modified`、`accessed`、`created`、`readonly`、`symlink_target`（时间字段缺省/非链接/跨盘符为 `Null`；`fs.stat` 与 `fs.list` 都不跟随符号链接）。
`process.info`：`pid`、`ppid`、`name`、`cmdline`、`state`、`mem_bytes`、`cpu_percent`；`net.port`：`protocol`、`local_addr`、`local_port`、`state`、`pid`；`text.match`：`path`、`line_no`、`line`；`command.result`：`program`、`args`、`exit_code`、`success`、`stdout`、`stderr`、`duration_ms`。

**sys.* 只读与写分离**：查询类（`sys.info`/`sys.memory`/`sys.disk`/...）安全、AI 可自由调；控制类（`shutdown`/`reboot`/`hostname`/`service`/`mount`/`set-time`）一律 `dangerous`/`destructive`，必须人工确认。

### 执行模型：惰性流式（2026-12 定案）

管道里传的是**惰性流**（迭代器），不是整包 List。命令签名统一 `Stream -> Stream`：

- source（`fs.list`）返回**惰性迭代器**：每拉取一项才读一个目录项、构造 Record、做 stat
- 过滤/变换算子（`filter`、`pick`、`take`、`get`）是迭代器适配器，拉一个处理一个
- `take <n>` 短路：凑够 n 个就不再拉后面的（`fs.list | filter | take 5` 不会遍历完整目录）
- **障碍算子**（`sort-by`、`count`，未来的 `group-by`）必须收齐全量，内部 collect 后再继续
- `let` 绑定是 eager 边界：变量存的是 List（值语义，可重复使用）；流只在管道内部存在
- 流中 item 是 `Result<Value, Error>`；程序性错误（如字段不存在、类型不匹配）中止：产出该错误后流停止，不再处理后续条目
- 渲染模式以最后产出数据的阶段为准：`stat` 之后又接 `fs.list`/`pwd`/`cd` 会回到 `Name`
- 输出时机：人侧可边消费边渲染（或收齐后画表格）；AI 侧 collect 成 JSON 数组
- 惰性流天然单遍，**不需要谓词下推**（「先造全量 List 再 filter」的模型已废弃）

### 架构约束

- **同一棵 AST，两个入口**：人的文本经 lexer/parser 成 AST；AI 的 JSON 也映射到同一 AST 节点。
- 表达式是 AST 节点，不是字符串；运行时做类型检查（字符串和 `1MiB` 比大小要报错）。
- 命名只用一套：`pick` / `sort-by` / `take` / `filter`，不做 `where` / `select` 别名。
- 中间对象在管道里靠引用传递，**不经过文本序列化**。
- 外部重型工具（`git`/`cargo`/`docker`）走库/API 而非 CLI 是长期方向；第一版统一走 External Batch。ssh 远端对象流需远端部署同一 runtime，属于后续专项。

## 当前代码结构（对象流原型）

旧文本 shell 与 GUI/VT/PTY 模块已删除（旧提交在 git 历史）；现在是最小的对象流原型：

```
main.rs      REPL 循环（读行 → parse → run_pipeline），`exit` 退出；只做模块接线
  ├─ syntax.rs   Stage / Arg{Word,Path,Quoted,Block} + split_stages / tokenize / parse
  ├─ path.rs     is_path_like 跨平台路径形态识别（PathStyle::{Auto,Posix,Windows,Any}）
  ├─ value.rs    Value{Null,Bool,Int,Str,Record} + Stream + CmpOp + compare（Null 比较语义）
  ├─ expr.rs     Expr / ETok / lex_expr / ExprParser / parse_expr / eval（filter/stat 条件）
  ├─ context.rs  Context{project_root}（discover / cd）、find_project_root、relative_under、home_dir
  ├─ fs_cmd.rs   fs.list / fs.stat → Stream；metadata_to_record；mode_string；format_time（本地时区）
  ├─ ops.rs      filter_stream（惰性过滤适配器）
  ├─ pipeline.rs run_pipeline：分派 fs.list / fs.stat / filter / stat / cd，串流并选渲染模式
  └─ render.rs   RenderMode{Name,Detail,Fields} + render_stream / detail_line / fields_block
```

已实现命令：`fs.list [path]`（默认 `.`）、`fs.stat <path...>`、`cd [path]`、`filter { 条件 }`、`stat [{ 条件 }]`（`ls -l` 风格详情视图）、`exit`。
`fs.entry` 字段：`name`、`path`（绝对路径）、`relative_path`（相对项目根；根探测优先级：`.kria_terminal.toml` 显式文件 → `.git`/`Cargo.toml`/`package.json` 等标记 → cwd 回退）、`size`、`type`（`File`/`Dir`/`Symlink`）、`mode`、`modified`、`accessed`、`created`、`readonly`、`symlink_target`（时间字段缺省/非链接/跨盘符为 `Null`；`fs.stat` 与 `fs.list` 都不跟随符号链接）。


### 测试布局

- 单元测试写在**模块内部**（`#[cfg(test)] mod tests`），当前只有 `src/path.rs` 的 2 个测试；旧的 `tests/unit/*` 与 `tests/clear.rs` 已随老 shell 一起删除。
- crate 是 **bin-only**（无 `src/lib.rs`），测试过滤直接 `cargo test <子串>`，**不要用 `--lib` / `--bin`**。

## 环境与命令

| 组件 | 路径 / 状态 |
| :--- | :--- |
| rustc / cargo | `D:\Computer_Language\Rust\.cargo\bin\`，版本 **1.95.0**（edition 2024） |
| python | `D:\Computer_Language\python\python.exe` |
| git | `D:\Computer_Language\mingw64\usr\bin\git.exe` |
| MSYS2 | `D:\Computer_Language\mingw64\`（自带 bash、gcc、make） |

**Rust 不在 Git Bash 的 PATH 里**，bash 里先 `export PATH="/d/Computer_Language/Rust/.cargo/bin:$PATH"` 或用绝对路径。Shell 是 Git Bash（MSYS2）：`/c/...` 路径。**查工具、查路径、查版本一律直接问用户**，不要用 `where`/`ls`/遍历 PATH 探测。

```bash
cargo build                       # 构建
cargo run                         # 交互式 REPL（Ctrl+D / exit 退出）
cargo test                        # 全部测试（当前 2 个 path 测试）
cargo test <子串>                 # 按测试名过滤，如 cargo test path
cargo clippy
cargo fmt
```

快速验证（stdin 喂命令）：`printf 'fs.list\n' | ./target/debug/kria-terminal.exe`

## 命名规范（Kria-16）

| 代码元素 | 命名方式 | 示例 |
| :--- | :--- | :--- |
| 结构体 / 枚举 / Trait / 类型别名 / 枚举成员 / 泛型 | PascalCase | `UserInfo`、`NetworkState`、`Connected` |
| 函数 / 方法 / 变量 / 参数 / 字段 / 模块 | snake_case | `calculate_max`、`user_name` |
| 常量 | SCREAMING_SNAKE_CASE | `MAX_BUFFER_SIZE` |

缩写按单词处理：`HttpRequest`、`JsonParser`、`TcpServer`。

## 协作方式（重要）

用户要的**不是**现成代码的交付，而是**被引导着一步步把代码写出来**，并且能用自己的话说清每一步在做什么、为什么这么做。

- 每次只推进一小步（一个模块 / 一个函数 / 一个技术决策），讲清动机与替代方案，再让他动手或确认。
- 每步结束用提问验收：让他不看代码复述这一步。复述不出来就停下补，而不是继续往下堆。
- 技术权衡摆成 pros & cons 表格，让他自己拍板。
- 所有回复与代码注释用**简体中文**；注释只在"为什么"不明显时写；Rust `unsafe` 用一行中文注明约束原因。
