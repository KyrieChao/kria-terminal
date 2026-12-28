# Kria-Terminal

对象流执行环境原型：命令输入与输出都是结构化对象流，用管道编排。

> 当前处于早期原型阶段，仅实现了最小可运行的 P0 子集；完整的长期设计见 [CLAUDE.md](CLAUDE.md)。

## 已实现功能

### 命令与算子

| 命令 / 算子 | 说明 | 示例 |
| :--- | :--- | :--- |
| `fs.list [path]` | 惰性列出目录项，默认当前目录 `.`；名称横向输出，目录带 `/` 后缀 | `fs.list`、`fs.list src` |
| `fs.read <path>` | 读取一个 UTF-8 文本文件，产出单个 `Str` 项 | `fs.read README.md` |
| `fs.write <path> [data]` | 写 UTF-8 文件（覆盖）：`<data>` 是字面量，或管道中恰好一个 Str；产出 `fs.op-result` | `fs.write out.txt "hello"`、`$text \| fs.write out.txt` |
| `fs.mkdir <path>` | 递归创建目录，产出 `fs.op-result` | `fs.mkdir logs/2026` |
| `fs.delete <path> [--recursive]` | 删文件或空目录；非空目录必须显式 `--recursive`，产出 `fs.op-result` | `fs.delete out.txt` |
| `fs.stat <path...>` | 输出一个或多个路径的全部字段块 | `fs.stat Cargo.toml src` |
| `fs.glob <pattern>` | 按 glob 找路径（`*` / `?` / `**`），产出 `fs.entry` 流 | `fs.glob "src/**/*.rs"` |
| `cd [path]` | 切换当前目录并重新探测项目根，默认回到用户主目录 | `cd src`、`cd` |
| `pwd` | 输出当前工作目录的绝对路径 | `pwd` |
| `filter { 条件 }` | 惰性过滤管道项，条件为真时放行 | `fs.list \| filter { .type == File }` |
| `stat [{ 条件 }]` | 切换为 `ls -l` 风格详情视图，可选带条件块过滤 | `fs.list \| stat { .type == File }` |
| `take <n>` | 取前 n 个流项；凑够后立即停止，不再向上游拉取（`n = 0` 不拉取）；n 可以是 `$变量` | `fs.list \| take 5`、`fs.list \| take $n` |
| `tail <n>` | 取最后 n 个 `Ok` 流项（障碍算子，先收齐上游）；`n = 0` 不拉取上游；n 可以是 `$变量` | `fs.read README.md \| text.lines \| tail 5` |
| `count` | 收齐输入并计数，产出 `Int` | `fs.list \| count` |
| `pick .f1 .f2 ...` | 投影所选字段，产出普通 Record（不自动保留 `type_tag`） | `fs.list \| pick .name .size` |
| `get .field` | 逐项取出字段值作为新的流项 | `fs.list \| get .name` |
| `sort-by .field [--desc]` | 按字段稳定排序，`--desc` 降序 | `fs.list \| sort-by .size --desc` |
| `text.lines [字符串]` | 无参数：拆管道里的 Str；有参数：直接拆该字符串 | `fs.read README.md \| text.lines` |
| `text.grep --pattern <p> [--in <file>...]` | 按字面子串逐行搜索文件，产出 `text.match`（path / line_no / line） | `fs.glob "src/**/*.rs" \| text.grep --pattern todo` |
| `run <program> <args...>` | 直接起外部程序（不经 shell），产出 `command.result` | `run git --version` |
| `process.list` | 进程快照流（`process.info`），按 pid 升序 | `process.list \| filter { .name == "cargo" }` |
| `sys.info` | 单个 `sys.info` Record（os / release / hostname / arch / uptime） | `sys.info` |
| `let name = ...` | 定义会话变量（行首**语句**，不进管道） | `let minSize = 1024` |
| `vars list` / `vars get <name>` / `vars clear` | 列出 / 取一个 / 清空会话变量 | `vars get minSize` |
| `clear` | 清屏（仅本地 REPL 与 `--attach` 的输入循环；不进引擎 / daemon / `--agent`） | `clear` |
| `exit` | 退出 REPL | `exit` |

### 管道与惰性流

- 阶段之间用 `|` 连接，`fs.list` 产出的目录项是惰性迭代器：每拉取一项才读取目录项并构造对象。
- `filter` / `take` / `pick` / `get` / `text.lines` 是惰性适配器，拉一项处理一项；`stat` 只改变渲染模式，不物化整包数据。
- `tail` / `count` / `sort-by` 是障碍算子：必须收齐上游才能给出结果；`take <n>` 凑够 n 项即短路，不再拉取后面的项。
- 管道内传递的是 `Value` 对象，不经过文本序列化。

### 算子语义

- 字段引用必须带点：`filter { .size > 10 }`、`sort-by .size`、`pick .name .size`。
  支持嵌套路径（如 `.owner.name`）；裸标识符 `type == File` 会报错，不再当作字段。
- `take <n>`：只产出前 n 个流项（`Err` 项也占一个名额），到 n 就返回 `None`。
- `tail <n>`：收齐上游后只产出最后 n 个 `Ok` 项（`n = 0` 直接返回空流、不拉上游；超过长度则全部产出）。
  途中项错误先转发并继续、不占名额；`fatal` 只转发错误、不产出尾部结果；与 `take` 一样 `n` 可写 `$变量`、不改渲染模式。
- `count`：只统计 `Ok` 项；最后产出一个 `Value::Int`。
- `pick .f1 .f2 ...`：每个 Record 变成一个只含所选字段的新 Record；字段按原结构重建
  （`.owner.name` → `owner: { name: ... }`）。投影结果不自动保留 `type_tag`。
- `get .field`：每个 Record 产出它的字段值；嵌套路径同样可用。
- `sort-by .field [--desc]`：稳定排序；升序时 `Null` 排最前、降序时排最后（`null` 可与非空键混排）；
  非空键必须同属 `Int` / `Float` / `Str` / `Bool` 之一，类型不一致即报错；`Float` 的 `NaN` 不可排序（fatal）。
  `--desc` 可写在字段前后。
- 渲染模式以最后产出数据的阶段为准：`pick` → `Fields`，`count` / `get` → `Name`（标量输出），
  `filter` / `sort-by` / `take` 不改变模式；`run` / `vars list` / `text.lines` / `fs.read` 的类型见以下各节。

### 会话变量：`let` / `$变量` / `vars`

- `let name = rhs` 只识别为行首语句（`let` 后面必须是空白或行尾；管道里的 `let` 不算）。
- rhs 先按值表达式尝试：字面量、比较、`$变量`（如 `let min = 10`、`let copy = $min`、`let ok = $min > 5`）；
  表达式解析失败才按管道解析（如 `let files = fs.list src | filter { .size > 100 }`）。
- 表达式绑定单个 `Value`。管道 rhs 是 eager 边界：收齐全部流项后，0 项 → `List([])`、1 项 → 该项本身、
  n 项 → `Value::List`。任何 Err（项错误或 fatal）都会让本次绑定失败：旧值保持不变，收到的 Err 照常输出。
- `$name` 可用在 `filter` / `stat` 条件表达式中，`$config.owner` 会在 Record 里继续下钻；未定义变量报错。
- `$name` 也可作为管道最开头的来源：值为 `List` 时逐项展开，其他值作为单个项发出；不能在管道中间、
  不能带参数。例如 `$files | pick .name | take 5`。
- `vars list`：每个变量产出一条 `Record { name, value }`（按变量名排序；没有变量时无输出）；
  `vars get <name[.path]>`（也接受 `$name` 写法）取一个值；`vars clear` 清空。
- 只有一层作用域，同名 `let` 覆盖；`cd` 不清变量。本地 REPL 一份变量表；daemon 的变量在会话 Context 里，
  跨多次 `exec` 保持（`--attach` 与 `--agent` 共享）。
- `take` 的个数参数可以写 `$n`（变量须是 >= 0 的 `Int`；`$cfg.n` 这样在 Record 里下钻也支持）；其它算子参数里的 `$变量` 暂不支持。

### 文本：`fs.read` 与 `text.lines`

- `fs.read <path>`：读一个 UTF-8 文本文件，产出单个 `Str`（保留原始换行）。打不开或不是合法 UTF-8
  是**源项 I/O 错误**（item），消息以 `fs.read: <path>:` 开头；不是二进制/大文件分块 API。
- `text.lines`：无参数时消费管道输入，每个 `Str` 用 Rust `str::lines()` 拆成多个 `Str` 流项
  （`\n` / `\r\n` 都算换行；空串不产出，末尾换行不产生额外空行）；有恰好一个字符串参数时直接拆该参数
  （作为来源，忽略上游）；多于一个参数报错。上游 Err 透传，非 Str 输入是 fatal。

### 外部命令：`run`

- `run <program> <args...>`：用 `std::process::Command` 直接起子进程，**不经过 shell**；参数逐个传入，
  stdin 关闭（null），继承当前环境变量和 cwd，同步等待并捕获 stdout/stderr。
- 产出单个 `type_tag: "command.result"` 的 Record，字段：`program: Str`、`args: List<Str>`、
  `exit_code: Int | Null`（被信号终止时为 Null）、`success: Bool`、`stdout: Str`、`stderr: Str`、
  `duration_ms: Int`。stdout/stderr 用 lossy UTF-8 转成文本。
- **非零退出码不是错误**：照常产出 `command.result`，看 `.success` 与 `.exit_code`。
  只有进程起不来（找不到程序等）才是源项 I/O 错误（item）。`run` 是来源；mode 为 Fields。
- 目前没有超时/取消，不支持交互式程序；安全分级还没实现（`run` 会直接执行程序）。
  Kria 会话变量不会自动变成子进程的 OS 环境变量。

### 写文件：`fs.write` / `fs.mkdir` / `fs.delete`

- 三者都产出 `fs.op-result` Record：`type_tag: "fs.op-result"`、`action: "write" | "mkdir" | "delete"`、
  `path`（调用时给的路径串）、`success: Bool`、`error: Str | Null`。
  I/O 失败（权限、不存在、目标是目录……）是 `success:false` 的正常结果，不是 Err；用法错误（参数/输入类型）才是命令级 Err。
- `fs.write <path> <data>` 按 UTF-8 覆盖写（不 append、不自动建父目录），空串也是合法数据。
  只给 `<path>` 时从管道取内容：必须**恰好一个 `Str` 项**（0 项、多项、非 Str 都是 fatal，且不写文件）；
  上游有 Err 时只转发错误、不写文件。
- `fs.mkdir <path>` 递归创建父目录（`create_dir_all`）；目录已存在算成功；同名文件则 `success:false`。
- `fs.delete <path> [--recursive]` 默认只删文件/符号链接或**空**目录；非空目录必须显式 `--recursive`
  （`fs.delete --recursive <path>` 也可以）。**目前没有人工确认**（Security 分级尚未实现）；
  `--recursive` 是唯一保护，属于危险命令。
- 三者 mode 均为 Fields，op-result 可继续接 `filter { .success }` 等。

### 搜索：`fs.glob` 与 `text.grep`

- `fs.glob <pattern>`：相对模式按 cwd 解析（也接受绝对路径），`/` 与 `\` 都算分隔符。
  支持段内 `*`（任意非 `/` 字符序列）、`?`（单个字符）、整段 `**`（零或多段目录）；不支持字符类 `[..]`。
  从第一个通配符之前的字面目录开始递归（不跟随符号链接目录）；文件与目录都返回（`fs.entry`），按路径排序；
  无匹配 / 起始目录不存在 → 空流。mode Name。
- `text.grep --pattern <p> [--in <file>...]`：**字面子串**匹配（非正则，区分大小写），逐行按 `str::lines()`；
  每个匹配行产出 `text.match` Record：`type_tag: "text.match"`、`path`、`line_no`（从 1 起）、`line`（不含换行）。
  - 给了 `--in`：每个路径必须是文件（不自动递归目录），忽略管道输入；可写多个路径。
  - 不给 `--in`：消费管道输入，每项可为 `Str` 路径或带 `path` 字段的 `fs.entry` Record
    （例：`fs.glob "src/**/*.rs" | filter { .type == File } | text.grep --pattern "pub fn"`）。
  - 文件打不开 / 非 UTF-8 是 item 错误并继续下一项；非路径输入是 fatal；上游 Err 原样透传；空 pattern 匹配每一行。mode Fields。

### 系统信息：`process.list` / `sys.info`

- `process.list`：每个进程一个 `process.info` Record，字段 `type_tag`、`pid`、`ppid`、`name`、
  `cmdline: List<Str>`、`state`、`mem_bytes`、`cpu_percent: Float`；按 pid 升序。
  CPU% 需两次采样，调用可能等待约 200ms（sysinfo 最小刷新间隔）。
- `sys.info`：单个 `sys.info` Record：`type_tag`、`os`、`release`、`hostname`、`arch`、`uptime`（秒）；取不到的字符串给空串、uptime 给 0。
- 两者不收参数；mode Fields。`Value` 现在也有 `Float`（JSON 数字 / 排序 / 比较；NaN 的 JSON 退化为 Null、`sort-by` 判为不可排序）。

### 流错误语义

- **源项的 I/O 错误是项错误**（`StreamError::item`）：产出 `Err` 项后继续。例：`fs.stat` 中某个路径不存在，
  后面的路径照常处理；`fs.list` 读某个目录项失败只影响该项。
- **算子求值错误是程序错误**（`StreamError::fatal`）：产出 `Err` 项后立即停流，后续项不再处理。
  例：`filter` 条件类型不匹配、`pick` / `get` 字段不存在、输入不是 Record、
  `sort-by` 类型不一致。求值错误不会产出半截结果（如排序结果）。
- 上游 `Err` 对下游原样透传并保留类别；下游遇到 `fatal` 也会停止向上游拉取。
- `count` / `sort-by` 先把途中收到的项错误转发出去；只要上游出现过 `fatal`，就把它转发后停流，
  不再产出计数 / 排序结果。没有 `fatal` 时 `count` 只数 `Ok` 项，`sort-by` 只排序 `Ok` 项。
- `take` 按流项计数（`Err` 也占名额）；遇到 `fatal` 后不再向上游拉取。

### `fs.entry` 对象字段

`fs.list` 与 `fs.stat` 返回同一形状的对象：

| 字段 | 说明 |
| :--- | :--- |
| `type_tag` | 领域对象标签，固定为 `fs.entry`；渲染层据此识别目录项，而不是猜字段形状 |
| `name` | 条目名称 |
| `path` | 绝对路径（不解析符号链接） |
| `relative_path` | 相对项目根的路径；不在项目内时为 `Null` |
| `size` | 字节数 |
| `type` | `File` / `Dir` / `Symlink`（`fs.stat` 与 `fs.list` 均不跟随符号链接） |
| `mode` | 权限位整数（八进制 `0o666` 在 JSON 里表现为十进制 `438`）；人侧渲染时转为 `-rw-rw-rw-` 这类 rwx 串（Windows 上为只读近似 `0o444` / `0o666`） |
| `modified` / `accessed` / `created` | Unix 时间戳（`Int`），缺省为 `Null`；渲染时转为本地时区 `YYYY-MM-DD HH:MM:SS +08:00` |
| `symlink_target` | 符号链接目标，非链接或跨盘符时为 `Null` |

### 项目根探测

`relative_path` 依赖项目根，按优先级探测：

1. 显式项目文件 `.kria_terminal.toml`
2. 启发式标记：`.git`、`.hg`、`Cargo.toml`、`package.json`、`pyproject.toml`、`go.mod`、`pom.xml`
3. 回退到当前工作目录

启动时解析一次并缓存在 `Context` 中，`cd` 后重新探测。

### 条件表达式

`filter` / `stat` 的 `{ ... }` 块支持：

- 字段访问：必须写 `.type`、`.size`；嵌套路径 `.owner.name` 先在当前项取 `owner` 再取 `name`
- 变量引用 `$name` / `$config.owner`（见「会话变量」一节）；`$` 开头必须是合法变量名
- 字面量：整数、带单位大小（`1KiB`=1024、`1MiB`=1048576、`1MB`=1000000；`B`/`KB`/`MB`/`GB`/`TB` 为 1000 进制，`KiB`/`MiB`/`GiB`/`TiB` 为 1024 进制）、
  双引号字符串、`true` / `false`、`null`、PascalCase 枚举标签（如 `File` 被解析为字符串 `"File"`）
- 比较：`==` `!=` `<` `<=` `>` `>=`；逻辑：`&&`、`||`、`!`，以及圆括号
- 单位字面量超出 i64 报“数字超出范围”，未知后缀报“未知大小单位”；目前没有浮点字面量语法（`Float` 只来自 `process.list` 的 cpu_percent）

Null 比较语义：`null == null` 为真；涉及 `Null` 的大小比较一律为 `false`，不报错。

### 路径与引号

- 参数识别为 `Word` / `Path` / `Quoted` / `Block` 四类，路径形态支持 POSIX 与 Windows 风格。
- 双引号内仅 `\"` 与 `\\` 为转义，其余反斜杠原样保留（兼容 `"C:\foo"` 等 Windows 路径）；
  表达式 / `let` 的字符串字面量也遵循同一规则。

## 尚未实现（规划中的 P0 子集）

- 值类型与语法：`Bytes`、`Table`、`List` 字面量、浮点字面量、算术、`if/else`、字符串插值、
  除 `take $n` 之外的算子参数里用 `$变量`
- 其他命令：`fs.exists`、`process.get` / `process.kill`、其余 `sys.*`（内存/CPU/磁盘/环境等）、`net.*`
- `run` 的超时/取消/流式输出；交互式 PTY 程序；Security 分级与确认流程（含 `fs.delete --recursive` 的人工确认）

## 构建与运行

需要 Rust 工具链（当前使用 1.95.0 / edition 2024）。

```bash
cargo build                       # 构建
cargo run                         # 交互式 REPL（Ctrl+D / exit 退出）
cargo test                        # 运行测试
```

快速验证（stdin 喂命令）：

```bash
printf 'pwd\nfs.list\nfs.list | stat {.type == File}\nexit\n' | ./target/debug/kria-terminal.exe
```

`--help` / `-h` 打印全部 CLI 选项以及 REPL 常用命令与示例；在本地 REPL 或 `--attach`
里输入 `clear` 清屏、`exit` 退出（`clear` 是 REPL 层的界面命令，不是执行引擎命令）。

## 示例

```text
> pwd
D:\Work\WorkPlan\rust\kria\Terminal
> fs.list
.git/  .gitignore  .kria_terminal.toml  Cargo.lock  Cargo.toml  CLAUDE.md  docs/  src/  target/
> fs.list | stat {.type == Dir}
drw-rw-rw-          0 2026-12-21 17:46:05 +08:00 .git
drw-rw-rw-          0 2026-12-21 17:43:34 +08:00 docs
drw-rw-rw-          0 2026-12-21 17:50:06 +08:00 src
> cd src
> fs.stat main.rs
type_tag       fs.entry
path           D:\Work\WorkPlan\rust\kria\Terminal\src\main.rs
relative_path  src\main.rs
name           main.rs
type           File
...
> fs.list src/engine | sort-by .size --desc | pick .name .size | take 2
name           pipeline.rs
size           80136
name           ops.rs
size           40468
```

变量、读取文本与外部命令：

```text
> let minSize = 50
> fs.list src/engine | filter { .size > $minSize } | sort-by .size --desc | pick .name .size | take 1
name           pipeline.rs
size           80136
> let text = fs.read README.md
> $text | text.lines | take 1
# Kria-Terminal
> run powershell.exe -NoProfile -NonInteractive -Command "Write-Output hello" | get .stdout
hello
```

## 会话与 Agent 入口

会话（Session）是常驻实体：启动后待机，持有自己的 cwd、项目根与会话变量；人（`--attach`）与 Agent（`--agent`）可以挂到同一个会话上，共享状态（包括 `let` 定义的变量）。会话元数据写在 `~/.kria/sessions/<id>.json`（可用环境变量 `KRIA_SESSION_DIR` 覆盖目录）。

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

`exec` 响应字段：`ok`、`data.session`、`data.mode`（Name/Detail/Fields）、`data.items`（对象数组，每个 `Value` 转 JSON）、`data.errors`、`data.cwd`。

典型 Agent 流程：

1. `{"cmd":"list","query":"rust"}` 按标签或项目根找匹配会话；
2. 找到则 `{"cmd":"exec","session":"<id>","input":"..."}` 直接继续，无需 `cd` 或重建环境；
3. 没找到就启动新会话 `--new <label> --tag ...`，再 `exec`。

### 数据目录

- 会话注册表：`~/.kria/sessions/<id>.json`（daemon 启动写入；`KRIA_SESSION_DIR` 可覆盖）

## 目录结构

能力分三层：**engine**（共享执行引擎，不依赖 IPC）→ **session**（会话与进程间通信）→ **main**（CLI 入口）。

```text
src/
├─ main.rs              CLI 参数/分派、本地 REPL、--help 文本
├─ test_support.rs      仅测试编译的小工具（collect / counted_stream / TempDir）
├─ engine/              共享执行引擎（人与 Agent 共用，不依赖 IPC）
│  ├─ mod.rs            子模块声明
│  ├─ syntax.rs         Stage / Arg 分词与阶段切分
│  ├─ path.rs           跨平台路径形态识别
│  ├─ value.rs          Value / Stream / StreamError / compare / to_json
│  ├─ expr.rs           表达式词法/语法/求值、字段与变量路径、单位字面量
│  ├─ context.rs        Context { project_root, vars }、项目根探测
│  ├─ ops.rs            filter / take / count / pick / get / sort-by / text.lines
│  ├─ pipeline.rs       execute_input（let 或管道）、execute_pipeline、渲染模式、run_input
│  ├─ render.rs         Name / Detail / Fields 渲染 + clear_screen
│  └─ commands/         域命令
│     ├─ mod.rs
│     ├─ fs_cmd.rs      fs.list / fs.stat / fs.read / fs.write / fs.mkdir / fs.delete / op-result
│     ├─ run_cmd.rs     run → command.result
│     ├─ search.rs      fs.glob + text.grep → text.match
│     └─ sys_cmd.rs     process.list + sys.info
└─ session/             会话与进程间通信层
   ├─ mod.rs            SessionMeta / 注册表读写 / Session（原 session.rs）
   ├─ protocol.rs       Request / Response 与 endpoint_for
   ├─ ipc.rs            Windows 命名管道 / Unix socket
   ├─ daemon.rs         常驻会话 daemon，处理 list / attach / exec
   └─ client.rs         --list / --attach / --agent 客户端
```

## 测试

单元测试写在模块内部（`#[cfg(test)] mod tests`）：表达式字段/变量规则、各算子的惰性/错误语义、
`let` / `vars` 与语句级入口、`fs.read` / `text.lines`、`run` 的字段与退出码语义、
管线分派与渲染模式、客户端字段块格式化、路径形态，以及临时目录上的端到端管线。
跑全部测试用 `cargo test`（crate 是 bin-only，不要加 `--lib` / `--bin`）。

## 平台说明

长期目标平台为 Linux；当前开发机为 Windows 11，代码中的 `#[cfg(windows)]` 分支仅用于开发机适配（如时区读取、权限串近似），不是长期方向。
