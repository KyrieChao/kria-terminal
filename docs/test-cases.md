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

## 2. `fs.list [path]`

| 案例 | 输入 | 预期 |
| :--- | :--- | :--- |
| 默认当前目录 | `fs.list` | 横向列出目录项，目录带 `/` 后缀 |
| 指定目录 | `fs.list src` | 列出 `src` 下所有 `.rs` 文件，均不带 `/` |
| 非目录路径 | `fs.list Cargo.toml` | stderr: `错误: fs.list: Cargo.toml: 目录名称无效。 (os error 267)` |

```text
> fs.list src
client.rs  context.rs  daemon.rs  expr.rs  fs_cmd.rs  ipc.rs  main.rs  ops.rs  path.rs  pipeline.rs  protocol.rs  render.rs  run_cmd.rs  search.rs  session.rs  syntax.rs  sys_cmd.rs  test_support.rs  value.rs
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

## 10. P0 算子（take / count / pick / get / sort-by）

以下对应当前 `src/` 目录（19 个源文件）；文件大小与 `fs.list` 枚举顺序随代码变化，升/降序断言以字段值为准。

| 案例 | 输入 | 预期 |
| :--- | :--- | :--- |
| take 短路 | `fs.list src \| take 2` | 只输出前两个名字（顺序由目录枚举决定） |
| take 0 | `fs.list src \| take 0` | 无输出 |
| 非法 take | `fs.list src \| take abc` | stderr: `错误: take 需要非负整数: abc` |
| count | `fs.list src \| count` | 输出一个整数（当前为 `19`） |
| pick | `fs.list src \| filter { .type == File } \| sort-by .size --desc \| pick .name .size \| take 2` | 两段只含 `name` / `size` 的字段块（没有 `type_tag`）；当前第一段是 `pipeline.rs`、`ops.rs` |
| get | `fs.list src \| get .name \| take 2` | 两个名字各占一行（标量输出不带 `Str(...)` 调试外衣） |
| sort-by 升序 | `fs.list src \| sort-by .name \| get .name \| take 3` | `client.rs`、`context.rs`、`daemon.rs` |
| sort-by 降序 | `fs.list src \| sort-by --desc .name \| get .name \| take 3` | 与上行相反顺序的前三个 |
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

在临时目录 `<tmp>` 下测试，不要拿项目文件试 `--recursive`。

| 案例 | 输入 | 预期 |
| :--- | :--- | :--- |
| 递归建目录 | `fs.mkdir "<tmp>\a\b"` | `fs.op-result`：`action mkdir`、`success true`、`error -`（Null）、`path` 回显传入路径 |
| 写文本 | `fs.write "<tmp>\hello.txt" "hello"` | `action write`、`success true`；`fs.read` 读回 `hello` |
| 覆盖 | 再 `fs.write "<tmp>\hello.txt" "bye"` | 内容变为 `bye`（不 append） |
| 管道写 | `let text = "from pipe"`，然后 `$text \| fs.write "<tmp>\piped.txt"` | `success true`，文件内容 `from pipe` |
| 管道要求恰好一个 Str | `fs.list "<空目录>" \| fs.write "<tmp>\x.txt"` | stderr：`错误: fs.write: 管道输入需要恰好一个 Str 项（实际 0 项）`；不创建文件 |
| I/O 失败不是 Err | `fs.write "<tmp>\a" "x"`（目标是目录） | 仍是一个 `fs.op-result`：`success false`、`error` 为非空字符串 |
| 删文件/空目录 | `fs.delete "<tmp>\hello.txt"` / `fs.delete "<tmp>\a"` | `success true`，文件/空目录消失 |
| 非空目录保护 | `fs.delete "<tmp>\nonempty"` | `success false`，目录仍在；加 `--recursive` 才删 |
| 危险开关 | `fs.delete --recursive "<tmp>\nonempty"` | `success true`，整棵目录树删除（**无人工确认，小心**） |
| 参数校验 | `fs.write`、`fs.mkdir a b`、`fs.delete --nope a` | 命令级错误（不是 op-result） |

### 12.2 `fs.glob` / `text.grep`

| 案例 | 输入 | 预期 |
| :--- | :--- | :--- |
| 单层通配 | `fs.glob "src/*.rs" \| count` | 输出 `19`（当前 src 下 19 个 .rs） |
| 递归通配 | `fs.glob "src/**/*.rs" \| count` | 也输出 `19`（`**` 可匹配零层目录） |
| 问号 | `fs.glob "a?.txt"`（测试夹具里有 a1.txt / a12.txt） | 只匹配 `a1.txt` |
| 无匹配 | `fs.glob "src/*.txt"` | 无输出（空流，不是错误） |
| 产出 fs.entry | `fs.glob "src/*.rs" \| take 1` | Name 模式输出一个 `.rs` 文件名；可接 `filter { .type == File }` |
| grep 字面量 | `fs.glob "src/*.rs" \| filter { .type == File } \| text.grep --pattern "pub fn execute_input" \| take 1` | 一条 `text.match`：`path ...\src\pipeline.rs`、`line_no` 为真实行号、`line` 是 `pub fn execute_input(...)` 那一行 |
| grep --in | `text.grep --pattern "Kria" --in README.md \| take 2` | 两条 text.match（path README.md，line_no 1 与含 Kria 的后一行）；大小写敏感、非正则 |
| 文件读不了 | `text.grep --pattern "x" --in "<不存在的文件>"` | 一条 `text.grep: <路径>: ...` 的 item 错误（不是 fatal） |
| 用法错误 | `text.grep`、`text.grep --pattern x`（无 --in 且无管道输入）、`text.grep --pattern x --in` | 命令级错误 |

### 12.3 `process.list` / `sys.info`

| 案例 | 输入 | 预期 |
| :--- | :--- | :--- |
| 系统信息 | `sys.info` | 一个 `sys.info` Record：`os Windows`、`release`、`hostname`、`arch x86_64`、`uptime`（秒）；Fields |
| 进程列表 | `process.list \| take 2` | 两条 `process.info` 字段块；`cmdline` 是 JSON 数组文本；`cpu_percent` 为小数 |
| 过滤进程 | `process.list \| filter { .name == "cargo" } \| count` | 当前无 cargo 时输出 `0`；有则其数量 |
| 用法错误 | `process.list x`、`sys.info x` | 命令级错误（不接受参数） |

### 12.4 单位字面量与 `take $n`

| 案例 | 输入 | 预期 |
| :--- | :--- | :--- |
| 二进制单位 | `let m = 1MiB`，然后 `vars get m` | `1048576` |
| 十进制单位 | `let m = 1MB`，然后 `vars get m` | `1000000` |
| 在条件里用 | `fs.list src \| filter { .size > 100KiB } \| get .name` | 只列出大于 102400 字节的文件 |
| 未知单位 | `let x = 1XB` | stderr：`错误: 未知大小单位: XB`（命令级错误，不绑定） |
| 变量个数 | `let n = 2`，然后 `fs.list src \| take $n` | 输出前两个名字 |
| 零 | `let z = 0`，然后 `fs.list src \| take $z` | 无输出 |
| 错误值 | `let label = "x"` 后 `fs.list src \| take $label` | stderr：`错误: take 需要非负整数: 变量 $label 不是 Int（Str("x")）` |
| 未定义变量 | `fs.list src \| take $nope` | stderr：`错误: 变量不存在: nope` |
