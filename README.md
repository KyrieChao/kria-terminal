# Kria-Terminal

对象流执行环境原型：命令输入与输出都是结构化对象流，用管道编排。

> 当前处于早期原型阶段，仅实现了最小可运行的 P0 子集；完整的长期设计见 [CLAUDE.md](CLAUDE.md)。

## 已实现功能

### 命令

| 命令 | 说明 | 示例 |
| :--- | :--- | :--- |
| `fs.list [path]` | 惰性列出目录项，默认当前目录 `.`；名称横向输出，目录带 `/` 后缀 | `fs.list`、`fs.list src` |
| `fs.stat <path...>` | 输出一个或多个路径的全部字段块 | `fs.stat Cargo.toml src` |
| `cd [path]` | 切换当前目录并重新探测项目根，默认回到用户主目录 | `cd src`、`cd` |
| `pwd` | 输出当前工作目录的绝对路径 | `pwd` |
| `filter { 条件 }` | 惰性过滤管道项，条件为真时放行 | `fs.list \| filter { type == File }` |
| `stat [{ 条件 }]` | 切换为 `ls -l` 风格详情视图，可选带条件块过滤 | `fs.list \| stat { type == File }` |
| `exit` | 退出 REPL | `exit` |

### 管道与惰性流

- 阶段之间用 `|` 连接，`fs.list` 产出的目录项是惰性迭代器：每拉取一项才读取目录项并构造对象。
- `filter` 是惰性适配器，拉一项处理一项；`stat` 只改变渲染模式，不物化整包数据。
- 管道内传递的是 `Value` 对象，不经过文本序列化。

### `fs.entry` 对象字段

`fs.list` 与 `fs.stat` 返回同一形状的对象：

| 字段 | 说明 |
| :--- | :--- |
| `name` | 条目名称 |
| `path` | 绝对路径（不解析符号链接） |
| `relative_path` | 相对项目根的路径；不在项目内时为 `Null` |
| `size` | 字节数 |
| `type` | `File` / `Dir` / `Symlink`（`fs.stat` 与 `fs.list` 均不跟随符号链接） |
| `mode` | 权限串，如 `-rw-r--r--`（Windows 上为只读近似） |
| `modified` / `accessed` / `created` | Unix 时间戳（`Int`），缺省为 `Null`；渲染时转为本地时区 `YYYY-MM-DD HH:MM:SS +08:00` |
| `readonly` | 是否只读 |
| `symlink_target` | 符号链接目标，非链接或跨盘符时为 `Null` |

### 项目根探测

`relative_path` 依赖项目根，按优先级探测：

1. 显式项目文件 `.kria_terminal.toml`
2. 启发式标记：`.git`、`.hg`、`Cargo.toml`、`package.json`、`pyproject.toml`、`go.mod`、`pom.xml`
3. 回退到当前工作目录

启动时解析一次并缓存在 `Context` 中，`cd` 后重新探测。

### 条件表达式

`filter` / `stat` 的 `{ ... }` 块支持：

- 字段访问：`.type`、`.size`（原型中 `.` 会被词法跳过，`type` 与 `.type` 等价）
- 字面量：整数、双引号字符串、`true` / `false`、`null`、PascalCase 枚举标签（如 `File` 被解析为字符串 `"File"`）
- 比较：`==` `!=` `<` `<=` `>` `>=`
- 逻辑：`&&`、`||`、`!`，以及圆括号

Null 比较语义：`null == null` 为真；涉及 `Null` 的大小比较一律为 `false`，不报错。

### 路径与引号

- 参数识别为 `Word` / `Path` / `Quoted` / `Block` 四类，路径形态支持 POSIX 与 Windows 风格。
- 双引号内仅 `\"` 与 `\\` 为转义，其余反斜杠原样保留（兼容 `"C:\foo"` 等 Windows 路径）。

## 尚未实现（规划中的 P0 子集）

- 语句：`let name = expr`、`vars list/get/clear`
- 算子：`sort-by`（`--desc`）、`pick`、`take`（短路）、`count`、`get`
- 命令：`fs.read`、`fs.write`、`fs.delete`、`fs.mkdir`
- 值类型与语法：`Float`、`Bytes`、`List`、`Table`、带单位大小（`1MiB`）、算术、`if/else`、`$变量` 引用等
- External Batch：`run <program> <args...>`

## 构建与运行

需要 Rust 工具链（当前使用 1.95.0 / edition 2024）。

```bash
cargo build                       # 构建
cargo run                         # 交互式 REPL（Ctrl+D / exit 退出）
cargo test                        # 运行测试
```

快速验证（stdin 喂命令）：

```bash
printf 'pwd\nfs.list\nfs.list | stat {type == File}\nexit\n' | ./target/debug/kria-terminal.exe
```

## 示例

```text
> pwd
D:\Work\WorkPlan\rust\kria\Terminal
> fs.list
.git/  .gitignore  .kria_terminal.toml  Cargo.lock  Cargo.toml  CLAUDE.md  docs/  src/  target/
> fs.list | stat {type == Dir}
drw-rw-rw-          0 2026-12-21 17:46:05 +08:00 .git
drw-rw-rw-          0 2026-12-21 17:43:34 +08:00 docs
drw-rw-rw-          0 2026-12-21 17:50:06 +08:00 src
> cd src
> fs.stat main.rs
path           D:\Work\WorkPlan\rust\kria\Terminal\src\main.rs
relative_path  src\main.rs
name           main.rs
type           File
...
```

## 会话与 Agent 入口

会话（Session）是常驻实体：启动后待机，持有自己的 cwd、项目根和最近执行结果；人（`--attach`）与 Agent（`--agent`）可以挂到同一个会话上，共享状态。会话元数据写在 `~/.kria/sessions/<id>.json`（可用环境变量 `KRIA_SESSION_DIR` 覆盖目录）。

### 启动常驻会话

```bash
./target/debug/kria-terminal.exe --new "Kria 构建" --tag rust --tag build --cwd "D:\Work\WorkPlan\rust\kria\Terminal"
```

输出会给出会话 id 与本地 IPC 端点（Windows 命名管道 `\\.\pipe\kria-terminal-<id>`，Unix socket `/tmp/kria-terminal-<id>.sock`）。`Ctrl+C` 结束 daemon。

### 人使用：列出与挂载

```bash
# 列出所有会话（可按标签/项目/名字子串过滤）
./target/debug/kria-terminal.exe --list
./target/debug/kria-terminal.exe --list --query rust

# 挂载到已有会话，进入交互式 REPL
./target/debug/kria-terminal.exe --attach s-49424-1efc
```

挂载后每个输入会转发给会话 daemon 执行，输出按 Name / Detail / Fields 模式渲染；`exit` 退出挂载（不结束 daemon）。

### Agent 使用：JSON Lines

`--agent` 从 stdin 逐行读 JSON 请求，每行返回一个 JSON 响应：

```bash
printf '{"cmd":"list"}\n' | ./target/debug/kria-terminal.exe --agent
```

启动时可用 `--agent --session <id>` 绑定默认会话，之后 `exec` 可以省略 `session` 字段；请求里显式带 `session` 时以请求为准。

| 请求 | 含义 |
| :--- | :--- |
| `{"cmd":"list","query":"rust"}` | 列出会话，`query` 可省略，按 id/label/tags/project_root 子串匹配 |
| `{"cmd":"attach","session":"s-1"}` | 确认挂载到会话，返回元数据 |
| `{"cmd":"exec","session":"s-1","input":"fs.list"}` | 在指定会话执行文本命令，返回结构化结果；`session` 可省略（用 `--session` 绑定值） |
| `{"cmd":"free","session":"s-1"}` | 终止会话 daemon 并删除注册文件 |
| `--agent --session <id>` | 启动参数：为本进程绑定默认会话，`exec` 省略 `session` 时使用 |

`exec` 响应字段：`ok`、`data.session`、`data.mode`（Name/Detail/Fields）、`data.items`（对象数组，每个 `Value` 转 JSON）、`data.errors`、`data.cwd`、`data.last_results`（该会话最近 10 条结果）。

典型 Agent 流程：

1. `{"cmd":"list","query":"rust"}` 按标签或项目根找匹配会话；
2. 找到则 `{"cmd":"exec","session":"<id>","input":"..."}` 直接继续，无需 `cd` 或重建环境；
3. 没找到就启动新会话 `--new <label> --tag ...`，再 `exec`。

### 数据目录

- 会话注册表：`~/.kria/sessions/<id>.json`（daemon 启动写入；`KRIA_SESSION_DIR` 可覆盖）
- 最近执行结果：会话内存中保存最近 10 条，进程结束即丢失

## 目录结构

| 文件 | 职责 |
| :--- | :--- |
| `src/main.rs` | CLI 参数与入口分派（`--new` / `--list` / `--attach` / `--agent` / 本地 REPL） |
| `src/syntax.rs` | 阶段切分与参数分词（`Stage` / `Arg`） |
| `src/path.rs` | 跨平台路径形态识别 |
| `src/value.rs` | `Value` 对象模型、`Stream`、比较语义、JSON 互转 |
| `src/expr.rs` | 条件表达式词法、语法与求值 |
| `src/context.rs` | 会话上下文、项目根探测 |
| `src/fs_cmd.rs` | `fs.list` / `fs.stat` 实现与本地时间格式化 |
| `src/ops.rs` | 惰性过滤等算子 |
| `src/pipeline.rs` | `execute_pipeline` 执行层、渲染模式扫描、`run_pipeline` 薄壳 |
| `src/render.rs` | 三种渲染模式（`Name` / `Detail` / `Fields`） |
| `src/session.rs` | `SessionMeta` / 注册表读写 / `Session`（含最近结果） |
| `src/protocol.rs` | Agent JSON Lines 协议（`Request` / `Response`）与本地 IPC 端点名 |
| `src/ipc.rs` | 本地进程间通信：Windows 命名管道 / Unix socket |
| `src/daemon.rs` | 常驻会话 daemon，处理 Agent 的 `list` / `attach` / `exec` |
| `src/client.rs` | 客户端：`--list`、`--attach` 交互 REPL、`--agent` JSON 循环 |

## 平台说明

长期目标平台为 Linux；当前开发机为 Windows 11，代码中的 `#[cfg(windows)]` 分支仅用于开发机适配（如时区读取、权限串近似），不是长期方向。
