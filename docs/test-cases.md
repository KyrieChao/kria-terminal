# 测试案例

每条命令的典型用法与预期输出。前置条件：在项目根 `D:\Work\WorkPlan\rust\kria\Terminal` 下执行，`kria-terminal` 指向 `target/debug/kria-terminal.exe`（或加入 PATH）。

> 最近同步：2026-12-28（新增写侧 `fs.write` / `fs.mkdir` / `fs.delete`、`fs.glob` / `text.grep`、
> `process.list` / `sys.info`、单位字面量 `1MiB` 与 `take $n`）。
> 输出中的时间戳、文件大小、会话 id、pid 随环境会变。手工用例见第 10、11、12 节。

## 1. 本地 REPL（无参数）

```text
$ kria-terminal
> pwd
D:\Work\WorkPlan\rust\kria\Terminal
> fs.list
.git/  .gitignore  .kria_terminal.toml  .vscode/  c/  Cargo.lock  Cargo.toml  CLAUDE.md  demo.txt  docs/  kria-terminal.exe  README.md  src/  target/
> exit
```

预期：进入 `> ` 提示符；输入命令后输出；`exit` 或 Ctrl+D 退出，退出码 0。

REPL 层命令：`clear` 输出 ANSI 清屏序列（`\x1b[2J\x1b[H`）并继续提示，`--attach` 的输入循环也本地处理它，
不发送给 daemon；执行引擎与 `--agent` 不认 `clear`（`exec` 输入 `clear` 会得到 `未知命令: clear`）。
`kria-terminal --help` 与 `-h` 退出码 0：显示 CLI 选项 + REPL 常用命令/示例（含 `clear`/`exit`）。

## 2. `fs.list [path]`

| 案例 | 输入 | 预期 |
| :--- | :--- | :--- |
| 默认当前目录 | `fs.list` | 横向列出目录项，目录带 `/` 后缀 |
| 指定目录 | `fs.list src` | 列出 `src` 的直接子项（重组后为 `engine/`、`session/` 两个目录与 `main.rs`、`test_support.rs` 两个文件）；目录带 `/` |
| 非目录路径 | `fs.list Cargo.toml` | stderr: `错误: fs.list: Cargo.toml: 目录名称无效。 (os error 267)` |

```text
> fs.list src
engine/  main.rs  session/  test_support.rs
```

## 3. `fs.stat <path...>`

| 案例 | 输入 | 预期 |
| :--- | :--- | :--- |
| 单文件 | `fs.stat Cargo.toml` | 输出 11 字段块（含 `type_tag: fs.entry`），`path` 为绝对路径、`relative_path` 相对项目根 |
| 多路径 | `fs.stat Cargo.toml src` | 两段字段块，按参数顺序 |
| 不存在路径 | `fs.stat nope.txt` | stderr: `错误: fs.stat: nope.txt: 系统找不到指定的文件。 (os error 2)`，其余路径不受影响 |
| 无参数 | `fs.stat` | stderr: `错误: fs.stat 需要路径` |

```text
> fs.stat Cargo.toml
type_tag       fs.entry
path           D:\Work\WorkPlan\rust\kria\Terminal\Cargo.toml
relative_path  Cargo.toml
name           Cargo.toml
type           File
size           230
mode           -rw-rw-rw-
modified       2026-12-21 17:30:04 +08:00
accessed       2026-12-22 20:21:25 +08:00
created        2026-12-21 17:30:04 +08:00
symlink_target -
```

## 4. `cd [path]` / `pwd`

| 案例 | 输入 | 预期 |
| :--- | :--- | :--- |
| 切换目录 | `cd src` 然后 `pwd` | `D:\Work\WorkPlan\rust\kria\Terminal\src` |
| 回到主目录 | `cd`（无参数） | 切换到 HOME/USERPROFILE |
| 错误目录 | `cd nope` | stderr: `错误: cd: nope: 系统找不到指定的文件。 (os error 2)` |
| `pwd` 不接受参数 | `pwd x` | stderr: `错误: pwd 不接受参数` |

`cd` 后 `fs.stat main.rs` 的 `relative_path` 仍为 `src\main.rs`（相对项目根，不随 cwd 变）。

## 5. `filter { 条件 }`

| 案例 | 输入 | 预期 |
| :--- | :--- | :--- |
| 类型过滤 | `fs.list | filter { .type == File }` | 只列出文件 |
| 组合条件 | `fs.list | filter { .type == File && .size > 100 }` | 大小 > 100 字节的文件 |
| 反向 | `fs.list | filter { .type != Dir }` | 排除目录 |
| 裸标识符 | `fs.list | filter { type == File }` | stderr: `错误: 字段必须写 .type 形式：不接受裸标识符`（不再把 `type` 当字段） |
| 类型不匹配 | `fs.list | filter { .size == "abc" }` | 遇首个错误即中止流：仅一行 stderr `错误: 类型不匹配: Int(N) 与 Str("abc")`，后续条目不再处理；Agent 侧 `errors` 1 条、`items` 为空、`ok` 仍为 true |
| 字段不存在 | `fs.list | filter { .nosuchfield == 1 }` | 同类型不匹配：遇首个错误即中止，stderr `错误: 字段不存在: nosuchfield`；Agent 侧 `errors` 1 条、`items` 为空、`ok` 仍为 true |
| 无输入 | `filter { .type == File }` | stderr: `错误: filter 需要管道输入` |

## 6. `stat [{ 条件 }]`

| 案例 | 输入 | 预期 |
| :--- | :--- | :--- |
| 全部详情 | `fs.list | stat` | `ls -l` 风格：权限、大小、时间、名字 |
| 带过滤 | `fs.list | stat { .type == Dir }` | 仅目录的详情行 |
| 模式覆盖 | `fs.list | stat { .type == Dir } | fs.list src` | 渲染模式以最后产出数据的阶段为准：回到 `Name`（横向列 `src` 下文件），Agent 响应 `mode: "Name"` |

```text
> fs.list | stat { .type == Dir }
drw-rw-rw-          0 2026-12-21 17:57:42 +08:00 .git
drw-rw-rw-          0 2026-12-16 17:16:12 +08:00 .vscode
drw-rw-rw-          0 2026-12-21 16:54:07 +08:00 c
drw-rw-rw-          0 2026-12-22 20:19:51 +08:00 docs
drw-rw-rw-          0 2026-12-22 20:19:28 +08:00 src
drw-rw-rw-          0 2026-12-22 20:18:28 +08:00 target
```

## 7. 会话命令

以下命令共用同一注册表目录（默认 `~/.kria/sessions`，可用环境变量 `KRIA_SESSION_DIR` 覆盖）。注册文件形如 `~/.kria/sessions/<id>.json`：

```json
{
  "id": "s-48920-5064",
  "label": "x",
  "tags": ["t"],
  "project_root": "D:\\Work\\WorkPlan\\rust\\kria\\Terminal",
  "pid": 48920,
  "endpoint": "\\\\.\\pipe\\kria-terminal-s-48920-5064"
}
```

### 7.1 `--new <label> [--tag t] [--cwd d]`

```text
$ kria-terminal --new "Kria 构建" --tag rust --tag build --cwd "D:\Work\WorkPlan\rust\kria\Terminal"
Kria 会话已启动: id=s-28684-a414 endpoint=\\.\pipe\kria-terminal-s-28684-a414
使用 --attach s-28684-a414 或 --agent 连接；Ctrl+C 结束
```

预期：阻塞运行，Ctrl+C 退出时自动删除注册文件。

### 7.2 `--list [--query q]`

```text
$ kria-terminal --list
s-28684-a414	Kria 构建	[rust,build]	D:\Work\WorkPlan\rust\kria\Terminal	pid=28684
$ kria-terminal --list --query rust
s-28684-a414	Kria 构建	[rust,build]	D:\Work\WorkPlan\rust\kria\Terminal	pid=28684
$ kria-terminal --list --query nope
没有匹配的会话
```

预期：只列存活会话；死会话的残留注册文件会被探测并清理。

### 7.3 `--attach <id>`

```text
$ kria-terminal --attach s-28684-a414
已挂载会话 s-28684-a414 [Kria 构建]  项目根 D:\Work\WorkPlan\rust\kria\Terminal  (输入 exit 退出)
[s-28684-a414]> cd src
[s-28684-a414]> pwd
D:\Work\WorkPlan\rust\kria\Terminal\src
[s-28684-a414]> exit
```

预期：`exit` 只退出挂载，daemon 继续运行。挂载后执行的 `cd` 会改变会话状态，其他客户端（Agent）能看到。注意：`cd src` 后 cwd 已切到 `...\src`，后续用相对路径 `fs.stat Cargo.toml` 会找不到（正常表现，用绝对路径或先 `cd ..`）。

### 7.4 `--free <id>`

```text
$ kria-terminal --free s-28684-a414
已释放会话 s-28684-a414
```

预期：终止对应 daemon 进程并删除注册文件；对已死的会话则仅清理残留注册文件；对不存在的会话退出码 1、stderr `错误: 会话不存在: s-nope`。之后 `--list` 显示 `没有匹配的会话`。

### 7.5 `--agent`（JSON Lines）

```text
$ printf '{"cmd":"list"}\n' | kria-terminal --agent
{"ok":true,"data":[{"endpoint":"\\\\.\\pipe\\kria-terminal-s-28684-a414","id":"s-28684-a414","label":"Kria 构建","pid":28684,"project_root":"D:\\Work\\WorkPlan\\rust\\kria\\Terminal","tags":["rust","build"]}]}

$ printf '{"cmd":"list","query":"rust"}\n' | kria-terminal --agent
{"ok":true,"data":[...同上...]}

$ printf '{"cmd":"attach","session":"s-28684-a414"}\n' | kria-terminal --agent
{"ok":true,"data":{"endpoint":"\\\\.\\pipe\\kria-terminal-s-28684-a414","id":"s-28684-a414","label":"Kria 构建","project_root":"D:\\...\\Terminal","tags":["rust","build"]}}

$ printf '{"cmd":"exec","session":"s-28684-a414","input":"pwd"}\n' | kria-terminal --agent
{"ok":true,"data":{"cwd":"D:\\...\\Terminal\\src","errors":[],"items":["D:\\...\\Terminal\\src"],"mode":"Name","session":"s-28684-a414"}}

$ printf '{"cmd":"exec","session":"s-28684-a414","input":"fs.list | stat { .type == Dir }"}\n' | kria-terminal --agent
{"ok":true,"data":{"cwd":"...","errors":[],"items":[{...},{...}],"mode":"Detail","session":"s-28684-a414"}}
```

响应语义：

- `ok:true` 仅表示命令级成功；流内执行错误放进 `data.errors`（字符串数组），`ok` 仍为 true。
- **成功判据为 `ok && data.errors.is_empty()`**。
- 错误分两类（见 README「流错误语义」）：源项 I/O 错误是项错误（如 `fs.stat` 的一个路径不存在），
  该 Err 之后的 `Ok` 项照常进入 `items`（例：`fs.stat nope.txt Cargo.toml | count` → `errors` 1 条且 `items:[1]`）；
  算子求值错误是 `fatal`（如类型不匹配），遇首个即停流，`errors` 1 条、之后不再产出项
  （如 `fs.list | filter { .size == "abc" } | count` → `items` 为空，不产出计数）。
- `attach` 只校验会话存在并返回元数据，不维持连接；后续 `exec` 仍需带 `session`（或启动时用 `--agent --session` 绑定）。

错误案例：

| 输入 | 预期 |
| :--- | :--- |
| `{"cmd":"exec","session":"s-nope","input":"pwd"}` | `{"ok":false,"error":"会话不存在: s-nope"}` |
| `not json` | `{"ok":false,"error":"请求解析失败: expected ident at line 1 column 2"}` |
| `{"cmd":"exec","session":"<id>","input":"nosuchcmd"}` | `{"ok":false,"error":"未知命令: nosuchcmd"}` |
| `{"cmd":"exec","session":"<id>","input":"fs.list | filter { .nosuchfield == 1 }"}` | `{"ok":true,"data":{...,"errors":["字段不存在: nosuchfield"],"items":[],...}}` |
| `{"cmd":"exec","session":"<id>","input":"fs.list | filter { .size == \"abc\" }"}` | `{"ok":true,"data":{...,"errors":["类型不匹配: Int(0) 与 Str(\"abc\")"],"items":[],...}}` |
| `{"cmd":"free","session":"<id>"}` | `{"ok":true,"data":{"freed":"<id>"}}` |
| `{"cmd":"free","session":"s-nope"}` | `{"ok":false,"error":"会话不存在: s-nope"}` |

### 7.6 `--agent --session <id>`（绑定默认会话）

```text
$ printf '{"cmd":"exec","input":"pwd"}\n{"cmd":"exec","session":"s-28684-a414","input":"fs.stat Cargo.toml"}\n' | kria-terminal --agent --session s-52888-e8ec
{"ok":true,"data":{"session":"s-52888-e8ec","mode":"Name","items":["D:\\...\\Terminal"],"errors":[],"cwd":"D:\\...\\Terminal",...}}
{"ok":true,"data":{"session":"s-28684-a414","mode":"Fields","items":[],"errors":["fs.stat: Cargo.toml: 系统找不到指定的文件。 (os error 2)"],...}}
```

（第二行报错是因为另一个会话的 cwd 已在 `src`——共享状态的预期表现。）

预期：`exec` 省略 `session` 时落到 `--session` 绑定值；显式带 `session` 时以请求为准；未绑定且省略时返回 `{"ok":false,"error":"exec 需要 session 字段，或启动时使用 --agent --session <id>"}`。`list` / `attach` / `free` 不受绑定影响。

## 8. 完整生命周期测试脚本

```bash
# 1) 启动会话（后台）
kria-terminal --new "test" --tag demo --cwd "$PWD" &
sleep 1

# 2) 列出，拿到 id
kria-terminal --list

# 3) Agent 查询并执行
printf '{"cmd":"list"}\n' | kria-terminal --agent

# 4) 挂载交互（另开终端）
kria-terminal --attach <id>

# 5) 释放
kria-terminal --free <id>

# 6) 确认已消失
kria-terminal --list   # → 没有匹配的会话
```

注意：用 `KRIA_SESSION_DIR` 覆盖目录时，daemon 与所有客户端必须一致；Git Bash 中 `export` 写在 `&` 后台命令同一行只作用于第一个子 shell，客户端会读默认的 `~/.kria/sessions`。用单独一行 `export`，或直接用默认路径。

## 9. 回归检查

```bash
cargo build
cargo test                 # 全过
printf 'fs.list\nfs.list | stat { .type == Dir }\nfs.stat Cargo.toml\npwd\nexit\n' | ./target/debug/kria-terminal.exe
```

## 10. P0 算子（take / tail / count / pick / get / sort-by）

以下对应当前重组后的 `src/` 目录：顶层直接子项为 `engine/`、`main.rs`、`session/`、`test_support.rs`，`.rs` 文件共 21 个（分布在顶层、`engine/`、`engine/commands/`、`session/`）。文件大小与 `fs.list` 枚举顺序随代码变化，升/降序断言以字段值为准。

| 案例 | 输入 | 预期 |
| :--- | :--- | :--- |
| take 短路 | `fs.list src \| take 2` | 只输出前两个名字（顺序由目录枚举决定） |
| take 0 | `fs.list src \| take 0` | 无输出 |
| tail | `fs.list src/engine \| sort-by .name \| tail 2 \| get .name` | `syntax.rs`、`value.rs`（收齐后取最后 2 个） |
| tail 变量 | `let n = 1`，然后 `fs.list src/engine \| sort-by .name \| tail $n \| get .name` | `value.rs` |
| tail 0 | `fs.list src/engine \| tail 0` | 无输出，且不拉取上游 |
| 非法 take | `fs.list src \| take abc` | stderr: `错误: take 需要非负整数: abc` |
| count | `fs.list src \| count` | 输出一个整数（当前为 `4`：两个目录 + 两个顶层文件） |
| pick | `fs.list src \| filter { .type == File } \| sort-by .size --desc \| pick .name .size \| take 2` | 两段只含 `name` / `size` 的字段块（没有 `type_tag`）；当前是 `main.rs`、`test_support.rs` |
| get | `fs.list src \| get .name \| take 2` | 两个名字各占一行（标量输出不带 `Str(...)` 调试外衣） |
| sort-by 升序 | `fs.list src \| sort-by .name \| get .name \| take 3` | `engine`、`main.rs`、`session` |
| sort-by 降序 | `fs.list src \| sort-by --desc .name \| get .name \| take 3` | `test_support.rs`、`session`、`main.rs` |
| 字段必须带点 | `fs.list src \| sort-by size` | stderr: `错误: sort-by: 字段必须写 .name 形式（实际: size）` |
| 投影缺字段 | `fs.list src \| pick .nosuch` | stderr: `错误: 字段不存在: nosuch`（停流，不产出该行） |
| 裸字段（filter） | `fs.list src \| filter { type == File }` | stderr: `错误: 字段必须写 .type 形式：不接受裸标识符` |

`sort-by` 的混合类型、空流、`Null` 位置、稳定性与 `take` 的真实短路由 `cargo test ops` 覆盖（构造的内存流无法从 CLI 造字面量数据）。

## 11. 变量、读取文本与外部命令

### 11.1 `let` / `$变量` / `vars`

| 案例 | 输入 | 预期 |
| :--- | :--- | :--- |
| 标量变量 | `let minSize = 50`，然后 `vars get minSize` | 前者无输出；后者输出 `50` |
| 条件里用变量 | `fs.list src \| filter { .size > $minSize } \| get .name` | 只列出大于 minSize 字节的源文件 |
| 管道结果绑定 | `let names = fs.list src \| get .name \| take 2`，然后 `$names \| count` | 前者无输出、`names` 是 `List<Str>`（有 2 项）；后者输出 `2` |
| 单项结果不是 List | `let first = fs.stat Cargo.toml`，然后 `$first.name` | 变量直接是 `fs.entry` Record；`$first.name` 输出 `Cargo.toml` |
| 变量作来源 | `$names` | 逐项输出两个名字（每项一行） |
| 列出变量 | `vars list` | 每个变量一段字段块：`name` / `value`（`value` 为 List 时显示紧凑 JSON） |
| 清零 | `vars clear`，然后 `vars list` | 前者无输出；后者也无输出 |
| 未定义变量 | `let x = $missing` | stderr: `错误: 变量不存在: missing`；旧值（若已有同名变量）保持不变 |
| 非法 let | `let 1x = 1`、`let x =` | stderr: `错误: let: 非法变量名: 1x` / `错误: let 语法: 等号右侧不能为空` |

`let` 行首语句的管道右侧是 eager：`let none = fs.list src | filter { .size > 999999 }` 绑定 `List([])`；
`let bad = fs.list src | filter { .size == "abc" }` 出错时不绑定。

### 11.2 `fs.read` / `text.lines`

| 案例 | 输入 | 预期 |
| :--- | :--- | :--- |
| 读文本 | `fs.read README.md \| take 1` | 一个 Str 项（整文件内容，含换行；`take` 不拆内容） |
| 按行 | `fs.read README.md \| text.lines \| take 1` | `# Kria-Terminal`（空行成为空 Str 项；末尾换行不产生额外项） |
| 变量里读文件 | `let text = fs.read README.md`，然后 `$text \| text.lines \| take 1` | 同上；`text` 是单个 Str（不是一个元素的 List） |
| 按行参数 | `text.lines "only one line"` | 输出 `only one line`（参数形式直接拆该字符串） |
| 打不开 | `fs.read nope.txt` | stderr: `错误: fs.read: nope.txt: ...`（item 错误，可继续） |
| 非字符串输入 | `fs.list src \| text.lines` | stderr: `错误: text.lines: 输入不是 Str: ...`（fatal，停流） |

### 11.3 `run`

| 案例 | 输入 | 预期 |
| :--- | :--- | :--- |
| 成功 | `run powershell.exe -NoProfile -NonInteractive -Command "Write-Output hello" \| get .stdout` | 输出 `hello`（Unix 把程序/参数换成 `sh -c "printf hello"`） |
| 退出码非零 | `run powershell.exe -NoProfile -NonInteractive -Command "exit 3" \| pick .exit_code .success` | `exit_code 3`、`success false`；`ok:true`，不是 Err |
| 起不来 | `run no-such-program-xyz` | stderr: `错误: run: no-such-program-xyz: ...`（item 错误） |
| 缺程序名 | `run` | stderr: `错误: run 需要程序名` |

Windows 上本项目环境的 `cmd.exe` 启动时会多打印一行 `Invalid macro definition.`（是机器环境问题，不是 `run` 的输出处理），
所以手工用例用 `powershell.exe`；`run` 本身只负责直接起进程并捕获它的 stdout/stderr。

## 12. 写侧 / 搜索 / 系统信息 / 语法补丁（2026-12-28）

### 12.1 `fs.write` / `fs.mkdir` / `fs.delete`

以下用例都在临时目录 `<tmp>` 下进行，`<tmp>` 自行新建；**不要拿项目文件试 `--recursive`**。
三条命令的 I/O 失败都以 `fs.op-result`（`success: false`）返回，不是 Err；命令级用法错误才是 Err。

`fs.op-result` 字段：`type_tag`（固定 `"fs.op-result"`）、`action`（`"write"` / `"mkdir"` / `"delete"`）、
`path`（调用时传入的路径串，原样回显）、`success`（Bool）、`error`（`Str` 或 `Null`）。
Fields 模式下五字段按顺序显示；`error` 为 `Null` 时人侧渲染为 `-`。

| 案例 | 输入 | 预期 |
| :--- | :--- | :--- |
| 递归建目录 | `fs.mkdir "<tmp>\a\b"` | `fs.op-result`：`action mkdir`、`path <tmp>\a\b`、`success true`、`error -`；`<tmp>\a\b` 已生成 |
| 已存在目录算成功 | `fs.mkdir "<tmp>\a\b"`（再执行一次） | 仍 `success true`（`create_dir_all` 幂等） |
| 写文本 | `fs.write "<tmp>\hello.txt" "hello"` | `action write`、`success true`；`fs.read "<tmp>\hello.txt"` 读回 `hello` |
| 覆盖 | 再 `fs.write "<tmp>\hello.txt" "bye"` | 内容变为 `bye`（覆盖，不 append） |
| 管道写 | `let text = "from pipe"`，然后 `$text \| fs.write "<tmp>\piped.txt"` | `success true`，文件内容 `from pipe` |
| 管道要求恰好一个 Str | `fs.list "<空目录>" \| fs.write "<tmp>\x.txt"` | fatal stderr：`错误: fs.write: 管道输入需要恰好一个 Str 项（实际 0 项）`；不创建文件 |
| 管道项不是 Str | `let n = 1`，然后 `$n \| fs.write "<tmp>\x.txt"` | fatal stderr：`错误: fs.write: 管道输入不是 Str: Int(1)`；不创建文件 |
| 无 data 也无管道 | `fs.write "<tmp>\x.txt"` | 命令级错误：`错误: fs.write 需要 <data> 或管道输入一个 Str` |
| I/O 失败不是 Err | `fs.write "<tmp>\a" "x"`（目标是已存在的目录） | 仍是一个 `fs.op-result`：`action write`、`success false`、`error` 为非空字符串；不是 stderr 错误 |
| 删文件 | `fs.delete "<tmp>\hello.txt"` | `fs.op-result`：`action delete`、`success true`，文件消失 |
| 删空目录 | `fs.delete "<tmp>\a"`（空目录） | `success true`，目录消失 |
| 非空目录保护 | `fs.delete "<tmp>\nonempty"` | `success false`、`error` 非空，目录及其内容仍在 |
| 危险开关 | `fs.delete --recursive "<tmp>\nonempty"` | `success true`，整棵目录树删除（**无人工确认，小心**） |
| 不存在路径 | `fs.delete "<tmp>\nope.txt"` | `success false`，`error` 含系统错误信息；不是命令级错误 |
| 参数校验 | `fs.write`（= 无参数）、`fs.mkdir a b`、`fs.delete`（无路径）、`fs.delete --nope a` | 命令级错误（不是 op-result）：分别为 `需要 <path> 或 <path> <data>`、`需要且只需要一个路径`、`需要路径`、`未知参数: --nope` |
| 重复开关 | `fs.delete --recursive --recursive a` | 命令级错误：`fs.delete 的 --recursive 只能写一次` |

`fs.write` 的管道输入若是 Err（上游失败），只转发 Err、不写文件；见 7.5 的流错误语义。

### 12.2 `fs.glob` / `text.grep`

`fs.glob <pattern>`：`*` 匹配段内任意字符、`?` 匹配单个字符、整段 `**` 匹配零或多段目录。
从第一个通配符之前的字面目录开始递归，`/` 与 `\` 分隔符归一化；不跟随符号链接目录；
返回匹配的文件和目录（`fs.entry`，按路径 `to_string_lossy` 升序）；无匹配为空流（不是错误）；渲染模式 Name。
Windows 下匹配大小写不敏感。

`text.grep --pattern <p> [--in <file>...]`：字面量与逐行匹配，**不是正则、区分大小写**，每行用 `str::lines()`。
产出 `text.match`：`type_tag`（固定 `"text.match"`）、`path`（调用时给的文件路径串原样回显）、
`line_no`（从 1 起的 Int）、`line`（该行文本）；渲染模式 Fields。
`--in` 只接受文件路径（不递归目录）；不给 `--in` 时消费管道里的 `Str` 路径或带 `path` 字段的 Record
（接 `fs.glob ... | filter { .type == File }` 时每项 `path` 是绝对路径）。
单个文件读不了/非 UTF-8 是该文件项的 item 错误（继续下一个文件），非路径输入是 fatal；不给 `--in` 且无管道输入是命令级错误。

| 案例 | 输入 | 预期 |
| :--- | :--- | :--- |
| 单层通配 | `fs.glob "src/*.rs" \| count` | 输出 `2`（`src` 顶层当前只有 `main.rs`、`test_support.rs` 两个 `.rs`） |
| 递归通配 | `fs.glob "src/**/*.rs" \| count` | 输出 `21`（`**` 可匹配零层或多层目录，覆盖 engine/commands/session） |
| 问号 | `fs.glob "a?.txt"`（测试夹具含 `a1.txt` / `a12.txt`） | 只匹配 `a1.txt` |
| 通配到目录 | `fs.glob "src/*"` | 匹配 `src` 下全部直接条目（当前 4 个：`engine/`、`main.rs`、`session/`、`test_support.rs`，含两个目录），按路径排序 |
| 无匹配 | `fs.glob "src/*.txt"` | 无输出（空流，不是错误） |
| 产出 fs.entry | `fs.glob "src/*.rs" \| take 1` | Name 模式输出一个 `.rs` 文件名；可接 `filter { .type == File }` |
| grep 字面量（管道） | `fs.glob "src/**/*.rs" \| filter { .type == File } \| text.grep --pattern "pub fn execute_input" \| take 1` | 一条 `text.match`：`type_tag text.match`、`path ...\src\engine\pipeline.rs`、`line_no` 为真实行号、`line` 是含该子串的整行 |
| grep --in | `text.grep --pattern "Kria" --in README.md \| take 2` | 两条 `text.match`（`path` 回显 `README.md`，`line_no` 从 1 起）；大小写敏感、非正则 |
| 大小写敏感 | `text.grep --pattern "kria" --in README.md` | 不含 `Kria` 大写模式的那些行（与上例互补，不报错） |
| 非正则 | `text.grep --pattern "a.c" --in README.md` | 只有真的含字面 `a.c` 才匹配；`.` 不是通配（与上一条同理） |
| 文件读不了 | `text.grep --pattern "x" --in "<不存在的文件>"` | 一条 `text.grep: <路径>: ...` 的 item 错误（不是 fatal，继续下一个文件） |
| 管道项是 Record | `fs.glob "src/**/*.rs" \| filter { .type == File } \| text.grep --pattern "a"` | 每个 `fs.entry` 取 `path` 字段当文件读并逐行 grep，命中则输出 `text.match`（`line_no` 从 1 起）；不是错误 |
| 管道项非路径形态 | `let n = 1`，`$n \| text.grep --pattern "a"` | fatal 错误：`错误: text.grep: 输入不是路径 Str 或带 path 的 Record: Int(1)` |
| 用法错误 | `text.grep`、`text.grep --pattern x`（无 `--in` 且无管道输入）、`text.grep --pattern x --in`、`text.grep --pattern x --nope README.md` | 命令级错误（不是 item 错误），依次：`需要 --pattern <模式>`、`需要 --in <文件...> 或管道输入文件路径`、`--in 后面需要至少一个文件路径`、`未知参数: --nope` |

### 12.3 `process.list` / `sys.info`

`process.list`：每个进程一条 `process.info`（`type_tag: "process.info"`、`pid`、`ppid`、`name`、`cmdline: List<Str>`、
`state`、`mem_bytes`、`cpu_percent: Float`），按 pid 升序；渲染模式 Fields；
`cpu_percent` 为 `0.0` 这类 Float，人侧显示为 `0.0` 以与 JSON 文本一致（不显示成裸 `0`）。
sysinfo 需要约 200ms 采样两次。`sys.info`：`type_tag: "sys.info"`、`os`、`release`、`hostname`、`arch`、`uptime`（秒，Int）；
取不到的字符串是空串；Fields。两条命令都拒绝任何参数。

| 案例 | 输入 | 预期 |
| :--- | :--- | :--- |
| 系统信息 | `sys.info` | 一个 `sys.info` Record：`os Windows`、`release`、`hostname`、`arch x86_64`、`uptime`（秒）；Fields |
| 进程列表 | `process.list \| take 2` | 两条 `process.info` 字段块；`cmdline` 为 `List`（JSON 数组文本，如 `[]` 或 `["kria-terminal.exe", ...]`）；`cpu_percent` 为小数文本（如 `0.0`） |
| pid 升序 | `process.list \| get .pid \| take 5` | 每行一个 pid；前几个 pid 一般单调升序（系统 pid 排序的预期） |
| 过滤进程 | `process.list \| filter { .name == "cargo" } \| count` | 当前无 cargo 时输出 `0`；有则其数量 |
| 取系统信息字段 | `sys.info \| get .os` | 输出 `Windows`（或当前平台 OS 串）；该项为单个 Str |
| 用法错误 | `process.list x`、`sys.info x` | 命令级错误（`不接受参数`），不是 op-result |

### 12.4 单位字面量与 `take $n`

单位字面量只在表达式/`let` 里生效（不经参数分词），结果为 `Value::Int` 字节数：
`B`=1；`KB`/`MB`/`GB`/`TB`=1000 进制；`KiB`/`MiB`/`GiB`/`TiB`=1024 进制；未知后缀/溢出报命令级错误。
`take` 的个数参数可用 `$变量`（须是 `>= 0` 的 Int，支持 `$cfg.n` 这类嵌套路径），其他算子参数暂不支持变量。

| 案例 | 输入 | 预期 |
| :--- | :--- | :--- |
| 二进制单位 | `let m = 1MiB`，然后 `vars get m` | `1048576` |
| 十进制单位 | `let m = 1MB`，然后 `vars get m` | `1000000` |
| TiB | `let t = 1TiB`，然后 `vars get t` | `1099511627776` |
| B 为单位 | `let b = 1B`，然后 `vars get b` | `1` |
| 在条件里用 | `fs.list src \| filter { .size > 100KiB } \| get .name` | 只列出大于 102400 字节的文件 |
| 未知单位 | `let x = 1XB` | stderr：`错误: 未知大小单位: XB`（命令级错误，不绑定） |
| 变量个数 | `let n = 2`，然后 `fs.list src \| take $n` | 输出前两个名字 |
| 零 | `let z = 0`，然后 `fs.list src \| take $z` | 无输出 |
| 负数 | `let z = -1` | 命令级错误：`错误: 未知命令: -1`（负数不是 `let` 值表达式的一部分，见 12.4 的说明） |
| 错误值 | `let label = "x"` 后 `fs.list src \| take $label` | stderr：`错误: take 需要非负整数: 变量 $label 不是 Int（Str("x")）` |
| 未定义变量 | `fs.list src \| take $nope` | stderr：`错误: 变量不存在: nope` |
