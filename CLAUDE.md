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

## 设计决策（2026-12 定案；已落地部分见「当前代码结构」）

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

`fs.entry` 字段：`type_tag`（固定 `"fs.entry"`）、`name`、`path`（绝对路径）、`relative_path`（相对项目根；根探测优先级：`.kria_terminal.toml` 显式文件 → `.git`/`Cargo.toml`/`package.json` 等标记 → cwd 回退）、`size`、`type`（`File`/`Dir`/`Symlink`）、`mode`（权限位 `Int`，八进制权限值在 JSON 里表现为十进制）、`modified`、`accessed`、`created`、`symlink_target`（时间字段缺省/非链接/跨盘符为 `Null`；`fs.stat` 与 `fs.list` 都不跟随符号链接）。
`process.info`：`pid`、`ppid`、`name`、`cmdline`、`state`、`mem_bytes`、`cpu_percent`；`net.port`：`protocol`、`local_addr`、`local_port`、`state`、`pid`；`text.match`：`path`、`line_no`、`line`；`command.result`：`program`、`args`、`exit_code`、`success`、`stdout`、`stderr`、`duration_ms`。

**sys.* 只读与写分离**：查询类（`sys.info`/`sys.memory`/`sys.disk`/...）安全、AI 可自由调；控制类（`shutdown`/`reboot`/`hostname`/`service`/`mount`/`set-time`）一律 `dangerous`/`destructive`，必须人工确认。

### 执行模型：惰性流式（2026-12 定案）

管道里传的是**惰性流**（迭代器），不是整包 List。命令签名统一 `Stream -> Stream`：

- source（`fs.list`）返回**惰性迭代器**：每拉取一项才读一个目录项、构造 Record、做 stat
- 过滤/变换算子（`filter`、`pick`、`take`、`get`）是迭代器适配器，拉一个处理一个
- `take <n>` 短路：凑够 n 个就不再拉后面的（`fs.list | filter | take 5` 不会遍历完整目录）
- **障碍算子**（`sort-by`、`count`，未来的 `group-by`）必须收齐全量，内部 collect 后再继续
- `let` 绑定是 eager 边界：管道 rhs 收齐后 0 项 → `List([])`、1 项 → 该项本身、n 项 → `Value::List`（值语义，可重复使用）；流只在管道内部存在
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

## 当前代码结构（对象流原型 + 会话 / Agent 入口）

旧文本 shell 与 GUI/VT/PTY 模块已删除（旧提交在 git 历史）；现在分两层：**共享执行引擎**（管道解析 + 执行，人与 Agent 共用）和**会话 / 进程间通信层**（常驻 daemon + 客户端入口）。

### 共享执行引擎（`src/engine/`，文本命令入口）

分层：`engine` 不依赖 IPC / 会话层；`commands/` 是域命令实现。

```
src/engine/
  mod.rs        子模块声明
  syntax.rs     Stage / Arg{Word,Path,Quoted,Block} + split_stages / tokenize / parse
  path.rs       is_path_like 跨平台路径形态识别（PathStyle::{Auto,Posix,Windows,Any}）
  value.rs      Value{Null,Bool,Int,Float,Str,List,Record} + Stream + StreamError{message,fatal} + CmpOp + compare（Null 比较语义）+ to_json
  expr.rs       Expr / ETok / lex_expr / ExprParser / parse_expr / eval_with_vars（filter/stat 条件）
                + parse_field_path / parse_var_path（`.a.b` / `$a.b`）+ get_path / get_var（嵌套取值）；裸字段报错
                + 单位字面量（1KiB=1024 / 1MiB=1024^2；1KB=1000 / 1MB=1000^2 …）
  context.rs    Context{project_root, vars: BTreeMap<String, Value>}（discover / cd）、find_project_root、relative_under、home_dir
  ops.rs        filter_stream（带变量环境）/ take_stream（惰性适配器）/ tail_stream（障碍算子）/ count_stream / pick_stream /
                get_stream / sort_by_stream（障碍算子）/ lines_stream（text.lines）
  pipeline.rs   execute_input（语句级入口：let 或管道）+ execute_pipeline（返回惰性 Stream）+ scan_render_mode
                + run_input（execute_input + render 的薄壳）
  render.rs     RenderMode{Name,Detail,Fields} + render_stream / detail_line / fields_block + clear_screen
  commands/
    mod.rs      域命令模块声明
    fs_cmd.rs   fs.list / fs.stat / fs.read → Stream；fs.write / fs.mkdir / fs.delete → fs.op-result；
                fs_write_from_stream；record_for_path（供 glob/grep）；metadata_to_record；mode_string；format_time（本地时区）
    run_cmd.rs  run_command：External Batch，直接 Command 子进程，产出 command.result Record
    search.rs   fs.glob（*、?、** 匹配 + 有限定起点遍历，产出 fs.entry）+ text_grep（字面子串逐行，产出 text.match）
    sys_cmd.rs  process.list（process.info 流，按 pid 升序，cpu_percent Float）+ sys.info（os/release/hostname/arch/uptime）
```

### 会话与 Agent 入口（`src/session/`，与人类入口共用同一执行引擎）

```
src/main.rs   CLI 分派：--new / --list / --attach / --agent / --free / --query；无参数走本地 REPL（不经 daemon）；
              模块根只声明 engine / session / cfg(test) test_support
src/session/
  mod.rs      SessionMeta（id/label/tags/project_root/pid/endpoint）、注册表 ~/.kria/sessions/<id>.json
              （KRIA_SESSION_DIR 可覆盖）、Session{Context}、new_id（原 session.rs）
  protocol.rs Request{List/Exec/Attach/Free} / Response{ok,data,error} JSON Lines 协议、endpoint_for、values_to_json
  ipc.rs      本地 IPC：Windows 命名管道 / Unix socket，按行分隔 JSON，服务端每个连接一个线程
  daemon.rs   daemon::run_session：创建会话、写元数据、监听 IPC；exec_in_session 调 engine::pipeline::execute_input
              （与人类 REPL 同一函数，含 let / 变量）并收集 items/errors
  client.rs   --list（存活探测并清理死会话）、--attach（交互式 REPL，转发 Exec）、--agent（JSON Lines 循环）、
              --free（终止 daemon + 删元数据）；print_exec_result 做客户端侧渲染 + 本地 clear 清屏
src/test_support.rs  仅测试编译（collect / counted_stream / TempDir）
```

**架构要点**：`exec_in_session` 与本地 REPL 都走 `pipeline::execute_input` →（`let` 则单独处理）`execute_pipeline`，这是“两个入口、一个引擎”的落地方式；`execute_pipeline` 只负责分派与串流、返回 `Stream`，渲染与 stdout 在 `pipeline::run_input` / `render_stream`；客户端 `client.rs` 的 `print_exec_result` 是从 JSON 重新还原 Name/Detail/Fields 渲染（daemon 返回 JSON，不返回预渲染文本）。daemon 返回的 `cwd` 目前取 `std::env::current_dir()`（进程级），而 `cd` 在 `Context::cd` 里也是 `set_current_dir`，两者一致但意味着会话 cwd 是进程全局的。

已实现命令与算子：`fs.list [path]`（默认 `.`）、`fs.read <path>`、`fs.write <path> [data]`、`fs.mkdir <path>`、`fs.delete <path> [--recursive]`、`fs.stat <path...>`、`fs.glob <pattern>`、`cd [path]`、`pwd`、`filter { 条件 }`、`stat [{ 条件 }]`（`ls -l` 风格详情视图）、`take <n>`（数值可用 `$变量`）、`tail <n>`（数值可用 `$变量`）、`count`、`pick .f1 .f2 ...`、`get .field`、`sort-by .field [--desc]`、`text.lines [字符串]`、`text.grep --pattern <p> [--in <file>...]`、`run <program> <args...>`、`process.list`、`sys.info`、`let name = ...`、`vars list/get/clear`、`exit`。
**REPL 界面 / help**：`clear` 是 REPL 层界面命令，只在本地 REPL（main.rs）与 `--attach` 输入循环（client.rs）本地处理——输出 `render::CLEAR_SCREEN_SEQUENCE`（`\x1b[2J\x1b[H`）并 continue，不发送给 daemon、不进 `execute_input`、`--agent` exec 会得到 `未知命令: clear`。`--help` / `-h` 由 clap 提供（退出码 0）；`HELP_TEXT` 通过 `after_help` / `after_long_help` 列出 REPL 常用命令与示例。
`fs.entry` 字段：`type_tag`（固定 `"fs.entry"`，领域对象标签）、`name`、`path`（绝对路径）、`relative_path`（相对项目根；根探测优先级：`.kria_terminal.toml` 显式文件 → `.git`/`Cargo.toml`/`package.json` 等标记 → cwd 回退）、`size`、`type`（`File`/`Dir`/`Symlink`）、`mode`（权限位 `Int`，八进制权限值在 JSON 里表现为十进制）、`modified`、`accessed`、`created`、`symlink_target`（时间字段缺省/非链接/跨盘符为 `Null`；`fs.stat` 与 `fs.list` 都不跟随符号链接）。`readonly` 已删除——可由 `mode` 推出。人侧渲染把 `mode` 位转回 rwx 串。

**算子语义（已实现）**：字段引用强制 `.field` 并支持 `.a.b`；`pick` 产出只含所选字段的普通 Record（不自动保留 `type_tag`，显式选 `.type_tag` 时照常保留）；`count` 产出 `Int`；`get` 逐项取字段值；`take` 凑够 n 项即短路；`tail <n>` 收齐上游后只产出最后 n 个 `Ok` 项（`n=0` 不拉上游；项错误先转发、不占名额；`fatal` 不产出尾部结果）；`count` / `sort-by` / `tail` 收齐上游，`sort-by` 稳定排序且升序 `Null` 最前、降序最后，非空键必须同类型（Int / Float / Str / Bool；NaN 不可排序）；`Value::Float` 支持 JSON 数字、比较与排序（暂无浮点字面量）。

**错误语义（已实现）**：`StreamError { message, fatal }` 区分两类错误。源项 I/O 错误是项错误（`item`，产出 Err 后继续，如 `fs.stat` 个别路径失败）；算子求值错误是程序错误（`fatal`，产出 Err 后停流，不产出排序/投影的半截结果）；上游 Err 原样透传并保留类别，下游遇 `fatal` 也停止拉取；障碍算子转发途中项错误，遇 `fatal` 只转发错误、不产出计数/排序结果；`take` 按流项计数（Err 也占名额）。

**变量 / 文本 / 外部命令（已实现）**：
- `let` 是行首语句。rhs 先试值表达式（字面量/`$变量`/比较），否则按管道 eager 收齐：
  0 项 → `List([])`、1 项 → 该项、n 项 → `Value::List`；任何 Err 不绑定且旧值保持。
- 表达式里 `$name` / `$config.owner` 读 `Context.vars`；`$name` 也能作为管道开头来源（List 逐项展开，其他值单项）。
  `vars list` → 每变量一条 `Record{name,value}`；`vars get name[.path]` → 一个值；`vars clear` 清空。
  变量只在 Kria 会话内，不进入子进程环境；本地 REPL 一份、daemon 的 Context 跨 `exec` 保持。
- `fs.read <path>` 读 UTF-8 文本为单个 `Str`；打不开/非 UTF-8 是 item 错误。
  `text.lines`（无参数→拆管道里的 Str；一个字符串参数→拆该字符串）用 `str::lines()`，非 Str 是 fatal。
- `run <program> <args...>` 直接起子进程（不经过 shell，stdin null，继承 env/cwd），产出 `command.result`：
  `type_tag`、`program`、`args: List<Str>`、`exit_code: Int|Null`、`success: Bool`、`stdout`、`stderr`、`duration_ms`。
  非零退出码是正常结果（`success=false`），只有进程起不来才是 item 错误。无超时、无安全分级。

**写侧 / 搜索 / 系统信息 / 语法（已实现）**：
- 写操作：`fs.write <path> [data]`（字面量或管道恰好一个 `Str`，0/多项/非 Str 是 fatal 不写；上游 Err 只转发不写）、
  `fs.mkdir <path>`（create_dir_all，已存在目录成功）、`fs.delete <path> [--recursive]`（默认文件/空目录；非空目录需显式 --recursive）。
  都产出 `fs.op-result`：`type_tag`、`action`("write"/"mkdir"/"delete")、`path`、`success`、`error`(Str|Null)；
  I/O 失败是 `success:false` 的 Record，不是 Err；mode Fields。暂无人工确认，`--recursive` 是唯一保护。
- `fs.glob <pattern>`：`*`（段内任意）、`?`（单字符）、整段 `**`（零或多段目录）；从第一个通配符之前的字面目录开始递归，
  `/` 与 `\` 分隔符归一化；不跟随 symlink 目录；返回匹配的文件与目录（`fs.entry`，按路径排序）；无匹配 → 空流；mode Name。
- `text.grep --pattern <p> [--in <file>...]`：字面子串（非正则、区分大小写），逐行 `str::lines()`，产出 `text.match`
  （`type_tag`、`path`、`line_no` 从 1 起、`line`）；`--in` 给文件路径（不递归目录），否则消费管道里的 `Str` 路径或带 `path` 的 Record；
  文件打不开/非 UTF-8 是 item 错误继续，非路径输入 fatal；mode Fields。
- `process.list`：每个进程一条 `process.info`（`type_tag`、`pid`、`ppid`、`name`、`cmdline: List<Str>`、`state`、`mem_bytes`、`cpu_percent: Float`），
  按 pid 升序；sysinfo 需约 200ms 采样两次。`sys.info`：`type_tag`、`os`、`release`、`hostname`、`arch`、`uptime`（秒）。均拒绝参数、mode Fields。
- 单位字面量：`B`=1；`KB/MB/GB/TB`=1000 进制；`KiB/MiB/GiB/TiB`=1024 进制；结为 `Value::Int` 字节数；未知后缀/溢出报错；
  只用于表达式/let（不经参数分词）。`take` 的个数参数可用 `$变量`（>=0 的 Int，支持 `$cfg.n`），其它算子参数尚不支持。

### 会话与 Agent 运行时约定

- 会话元数据注册表：`~/.kria/sessions/<id>.json`（`KRIA_SESSION_DIR` 覆盖），daemon 启动写入、`--free` 或退出时删除。会话 id 形如 `s-<pid>-<时间戳低位>`。
- IPC endpoint：Windows 命名管道 `\\.\pipe\kria-terminal-<id>`；Unix `/tmp/kria-terminal-<id>.sock`。协议是每行一条 JSON（`Request` / `Response`）。
- Agent 入口是 `--agent` 的 JSON Lines：stdin 逐行读请求、stdout 逐行写响应；`--agent --session <id>` 绑定默认会话，`exec` 可省略 `session`。`list` / `attach` / `free` 由客户端直接处理（读注册表或直连 daemon），`exec` 由客户端转发给会话 daemon。
- `exec` 响应字段：`ok`、`data.session`、`data.mode`（Name/Detail/Fields）、`data.items`、`data.errors`、`data.cwd`。
- `--list` / `list` 会做存活探测：连不上 endpoint 的会话自动清理残留注册文件；`--free` 存活则终止 pid（Windows `taskkill` / Unix `kill`）再删元数据。
- 本地 REPL（无参数）不经过 daemon，`Context::discover` 在本地完成；`--attach` 的 REPL 走 daemon。

### 测试布局

- 单元测试写在**模块内部**（`#[cfg(test)] mod tests`）：`engine/path.rs`（路径形态）、`engine/expr.rs`（字段/变量规则、嵌套求值、单位字面量）、`engine/ops.rs`（算子惰性与错误语义、text.lines、Float 排序）、`engine/pipeline.rs`（分派、渲染模式、`let`/`vars`、`fs.read`/`text.lines`、`run`、写侧、glob/grep、process.list/sys.info 等临时目录端到端）、`engine/commands/{run_cmd,search,sys_cmd}.rs`、`engine/value.rs`（List/Float to_json）、`engine/render.rs`、`session/client.rs`（字段块格式化）。测试专用工具在 `src/test_support.rs`（`#[cfg(test)]`）。会话 / IPC / daemon 侧目前没有自动化测试（由手工 `--agent` 实跑覆盖）。
- crate 是 **bin-only**（无 `src/lib.rs`），测试过滤直接 `cargo test <子串>`，**不要用 `--lib` / `--bin`**。

### 参考文档

- `README.md`：当前已实现功能、命令表、会话与 Agent 入口的 CLI 用法与响应字段。
- `docs/commands.md`：完整命令面（P0/P1/P2 与各领域对象字段）规划，CLAUDE.md 的命令面表格是它的摘要。
- `docs/test-cases.md`：会话/Agent/IPC 相关的手工测试用例。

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
cargo test                        # 全部测试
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
