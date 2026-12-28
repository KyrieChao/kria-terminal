# Kria-Terminal 命令面

本文档定义 Kria-Terminal 的对象模型命令面，按域分组。优先级：**P0** 第一版必须、**P1** 第一版之后、**P2** 带 Security 分级。

## 约定

- 所有命令返回结构化对象，不是文本。
- 领域对象是带 `type_tag` 的 `Record`，字段扁平化。
- 字段引用 `.field`，变量引用 `$var`，枚举 `PascalCase`，不靠上下文猜。
- Security 分级：`safe`（直接执行）/ `dangerous`（人工确认）/ `destructive`（强制人工确认）。
- 当前已实现的语义以 `README.md` 为准（`pick` 的投影是普通 Record，不自动保留 `type_tag`；显式选 `.type_tag` 时照常保留）。
  已实现范围包括本文件的 `fs.list` / `fs.stat` / `fs.read` / `fs.write` / `fs.mkdir` / `fs.delete` / `fs.glob`、`let` / `vars`、`run`、`text.lines` / `text.grep`、`process.list`、`sys.info`，以及全部 P0 算子；其余命令仍是规划。

---

## 一、`fs.*` —— 文件系统

| 命令 | 优先级 | 作用 | 输入 | 输出 |
| :--- | :--- | :--- | :--- | :--- |
| `fs.list <path>` | P0 | 列目录 | — | `List<fs.entry>` |
| `fs.stat <path>` | P0 | 单个文件信息 | — | `fs.entry` |
| `fs.read <path>` | P0 | 读文本 | — | `Str` |
| `fs.write <path> [data]` | P0 | 覆盖写 UTF-8；给 data 用字面量，否则管道恰好一个 Str | 可接管道 | `fs.op-result` |
| `fs.delete <path> [--recursive]` | P0 | 删文件/空目录；非空目录需显式 `--recursive` | — | `fs.op-result` |
| `fs.mkdir <path>` | P0 | 建目录 | — | `fs.op-result` |
| `fs.glob <pattern>` | P1 | 按模式找路径（`*` / `?` / `**`；文件与目录都返回） | — | `fs.entry` 流 |
| `fs.exists <path>` | P1 | 是否存在 | — | `Bool` |

### `fs.entry`

| 字段 | 类型 | 说明 |
| :--- | :--- | :--- |
| `type_tag` | `Str` | 领域对象标签，固定为 `"fs.entry"` |
| `name` | `Str` | 文件名 |
| `path` | `Str` | 绝对路径（不解析符号链接） |
| `relative_path` | `Str` / `Null` | 相对项目根的路径；项目根按 `.kria_terminal.toml` 显式文件 → `.git`/`Cargo.toml`/`package.json` 等标记 → cwd 回退的顺序解析，会话启动时缓存一次；不在项目内为 `Null` |
| `size` | `Int` | 字节数 |
| `type` | `File` / `Dir` / `Symlink` | 类型 |
| `mode` | `Int` | 权限位（八进制 `0o666`，JSON 里为十进制 `438`）；人侧渲染为 `-rw-r--r--` 权限串 |
| `modified` | `Int` / `Null` | 修改时间（Unix 时间戳；文件系统不支持时为 `Null`） |
| `accessed` | `Int` / `Null` | 访问时间（Unix 时间戳；文件系统不支持时为 `Null`） |
| `created` | `Int` / `Null` | 创建时间（Unix 时间戳；文件系统不支持时为 `Null`） |
| `symlink_target` | `Str` / `Null` | 符号链接目标；非符号链接为 `Null` |

`fs.stat` / `fs.list` 对符号链接都不跟随（`symlink_metadata` / `DirEntry::metadata` 语义），`type` 报 `Symlink`。
`Null` 比较语义：`null == null` 为 true，`null == 0` 为 false，四则大小比较一律 false（不报错）。

### `fs.op-result`

已实现：`type_tag: "fs.op-result"`、`action: "write" | "mkdir" | "delete"`、`path`（调用时给的路径串）、
`success: Bool`、`error: Str | Null`。I/O 失败是 `success:false` 的正常 Record，不是 Err；
用法错误才是命令级 Err。`fs.write` 的管道输入不是恰好一个 Str 时是 fatal 且不写文件；
`fs.mkdir` 递归创建（`create_dir_all`）；`fs.delete` 默认只删文件/链接或空目录，`--recursive` 删非空目录（无人工确认，危险）。
`fs.glob` 不跟随符号链接目录，按路径排序；无匹配为空流；mode Name。

---

## 二、`process.*` —— 进程

| 命令 | 优先级 | 作用 | 输出 | Security |
| :--- | :--- | :--- | :--- | :--- |
| `process.list` | P1 | 列所有进程 | `List<process.info>` | `safe` |
| `process.get <pid>` | P1 | 单个进程 | `process.info` | `safe` |
| `process.kill <pid>` | P2 | 杀进程 | `process.op-result` | `destructive` |

### `process.info`

| 字段 | 类型 | 说明 |
| :--- | :--- | :--- |
| `pid` | `Int` | 进程 ID |
| `ppid` | `Int` | 父进程 ID |
| `name` | `Str` | 进程名 |
| `cmdline` | `List<Str>` 或 `Str` | 完整命令行 |
| `state` | `Str` | 运行状态（running / sleeping / ...） |
| `mem_bytes` | `Int` | 内存占用 |
| `cpu_percent` | `Float` | CPU 占用百分比 |

`process.list` 已实现：每条 `process.info` 另带 `type_tag: "process.info"`，`cmdline` 固定为 `List<Str>`，按 pid 升序；
CPU% 需要两次采样（可能约 200ms）。当前没有 `process.get` / `process.kill`。

---

## 三、`sys.*` —— 系统

### 只读（`safe`，AI 可自由调用）

| 命令 | 优先级 | 作用 | 输出 |
| :--- | :--- | :--- | :--- |
| `sys.info` | P1 | OS、内核版本、主机名、架构、启动时长 | `sys.info` 对象 |
| `sys.memory` | P1 | 总内存 / 可用 / 缓存 / swap | `sys.memory` 对象 |
| `sys.cpu` | P1 | 核数、每核负载、频率 | `sys.cpu` 对象 |
| `sys.disk` | P1 | 各挂载点用量、剩余空间 | `List<sys.disk>` |
| `sys.load` | P1 | 负载均值 | `sys.load` 对象 |
| `sys.uptime` | P1 | 启动时长 | `Int` 或对象 |
| `sys.time` | P1 | 当前时间 | `sys.time` 对象 |
| `sys.users` | P1 | 登录用户、会话 | `List<sys.user>` |
| `sys.whoami` | P1 | 当前用户 | `sys.user` / `Str` |
| `sys.env.list` | P1 | 查看 OS 环境（当前进程快照） | `List<sys.env-var>` |
| `sys.env.get <name>` | P1 | 取单个 OS 环境变量 | `Str` |
| `sys.devices` | P2 | 设备列表 | `List<sys.device>` |

### 环境变量与控制（非只读）

| 命令 | 优先级 | 作用 | Security | 说明 |
| :--- | :--- | :--- | :--- | :--- |
| `sys.env.set <name> <value>` | P1 | 设置会话环境变量 | `dangerous` | 影响后续子进程 |
| `sys.env.unset <name>` | P1 | 移除环境变量 | `dangerous` | |
| `sys.env.refresh` | P1 | 重新读取环境文件更新会话环境 | `dangerous` | 读 `.profile` / `/etc/environment` 等；OS 标准接口不会把父进程新环境推给已有进程 |
| `sys.umask` | P2 | 查看/设置文件权限继承 | `dangerous` | |
| `sys.limits` | P2 | 查看/设置资源限制 | `dangerous` | |
| `sys.service` | P2 | 启停服务（systemd） | `destructive` | |
| `sys.hostname set <name>` | P2 | 改主机名 | `destructive` | |
| `sys.set-time <time>` | P2 | 改系统时间 | `destructive` | |
| `sys.mount` / `sys.unmount` | P2 | 挂载、卸载 | `destructive` | |
| `sys.shutdown` | P2 | 关机 | `destructive` | |
| `sys.reboot` | P2 | 重启 | `destructive` | |

### 系统对象字段（概要）

- `sys.info`（已实现）：`os`、`release`、`hostname`、`arch`、`uptime`，另带 `type_tag: "sys.info"`；取不到的字符串为空串，`uptime` 为秒（Int）
- `sys.memory`：`total`、`available`、`cached`、`swap_total`、`swap_free`
- `sys.cpu`：`cores`、`per_core_load`、`freq_mhz`
- `sys.disk`：`mount`、`total`、`used`、`available`、`fs_type`
- `sys.load`：`one`、`five`、`fifteen`
- `sys.user`：`name`、`uid`、`tty`、`login_time`

---

## 四、`net.*` —— 网络

| 命令 | 优先级 | 作用 | 输出 | Security |
| :--- | :--- | :--- | :--- | :--- |
| `net.listen` | P2 | 当前监听端口 | `List<net.port>` | `safe`（只读） |
| `net.connections` | P2 | 当前连接 | `List<net.connection>` | `safe`（只读） |

### `net.port`

| 字段 | 类型 | 说明 |
| :--- | :--- | :--- |
| `protocol` | `Str` | `tcp` / `udp` |
| `local_addr` | `Str` | 监听地址 |
| `local_port` | `Int` | 端口 |
| `state` | `Str` | 监听/连接状态 |
| `pid` | `Int` | 所属进程 |

---

## 五、跨域算子与出口

### 对象算子（管道里使用）

| 算子 | 作用 |
| :--- | :--- |
| `filter { ... }` | 惰性条件过滤（Stream -> Stream） |
| `stat [{ 条件 }]` | 详情视图（等价于 `ls -l`：权限 / 大小 / 修改时间 / 名字）；带条件块时先过滤 |
| `sort-by .field [--desc]` | 障碍算子：按字段稳定排序；升序 `Null` 最前、降序最后，非空键必须同类型（Int / Float / Str / Bool；NaN 不可排序） |
| `pick .f1 .f2` | 投影字段，产出普通 Record |
| `take <n>` | 取前 n 个 |
| `tail <n>` | 障碍算子：收齐上游后取最后 n 个 `Ok` 项（`n = 0` 不拉上游；项错误先转发；`fatal` 不产出尾部结果） |
| `count` | 障碍算子：计数（只数 `Ok` 项），产出 `Int` |
| `get .field` | 逐项取字段值作为新的流项 |

已实现算子（`filter` / `take` / `count` / `pick` / `get` / `sort-by` / `text.lines` / `text.grep`）的详细语义见 `README.md`「算子语义」「流错误语义」两节。字段引用必须写 `.field`（支持 `.a.b`），裸标识符报错。`take` 的个数可为 `$变量`；表达式支持单位字面量（`1KiB`=1024、`1MiB`=1024²、`1MB`=1000² 等）。

### 变量

| 命令 | 说明 |
| :--- | :--- |
| `let name = expr` | 定义 Kria 会话变量（不传给子进程） |
| `vars list` | 列出全部会话变量 |
| `vars get <name>` | 取单个会话变量 |
| `vars clear` | 清空会话变量 |

已实现。`let` 是行首语句：rhs 先试值表达式（字面量 / `$变量` / 比较），否则按管道 eager 收齐；
管道 0 项 → `List([])`、1 项 → 该项本身、多项 → `Value::List`；任何 Err 不绑定且旧值保持。
表达式里可用 `$name` / `$config.owner`；`$name` 也可作管道开头来源（List 逐项展开）。
`vars list` 每个变量产出一条 `Record { name, value }`；`vars get` 支持 `name[.path]`（或 `$name`）。
变量只在 Kria 会话内（本地 REPL 一份；daemon 的 `Context` 跨 `exec` 保持），不进入子进程环境。

### 外部出口

| 命令 | 优先级 | 作用 | 输出 |
| :--- | :--- | :--- | :--- |
| `run <program> <args...>` | P1 | External Batch：起子进程（不走 shell 拼接） | `command.result` |

`command.result` 已实现。字段：`type_tag`、`program`、`args: List<Str>`、`exit_code: Int | Null`（被信号终止时为 Null）、
`success: Bool`、`stdout: Str`、`stderr: Str`（lossy UTF-8）、`duration_ms: Int`。
直接 `Command` 子进程、不经过 shell，stdin 为 null，继承 env/cwd。**非零退出码不是 Err**（看 `success` / `exit_code`）；
只有进程起不来才是源项 I/O 错误（item）。无超时、无安全分级确认。

### `text.*`（文本处理）

| 命令 | 优先级 | 作用 | 输出 |
| :--- | :--- | :--- | :--- |
| `text.grep --pattern <p> [--in <file>...]` | P1 | 字面子串逐行搜索（不给 --in 时读管道里的路径） | `text.match` 流 |
| `text.lines [字符串]` | P1 | 按行拆（无参数拆管道里的 Str；有参数拆该字符串）；已实现 | `Stream<Str>` |

`text.match` 已实现：`type_tag: "text.match"`、`path`、`line_no`（从 1 起）、`line`。
`text.grep` 的 `--in` 只接受文件（不递归目录，可与 `fs.glob ... | filter { .type == File }` 配对）；不是正则、区分大小写。
`text.lines` 用 Rust `str::lines()`：空串不产出、末尾换行不产生额外空行；非 Str 输入是 fatal。
