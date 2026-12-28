# 写侧 / 搜索 / 系统信息 / 语法小补丁 实施计划（A/B/C/D）

> **For agentic workers:** 按 `executing-plans` 逐任务执行；行为先写失败测试再实现。步骤用 `- [x]` 跟踪。

**Goal:** 把上一轮列出的四个候选项全部做完：
- **A** 写侧：`fs.write` / `fs.mkdir` / `fs.delete` 与 `fs.op-result`
- **B** 搜索：`fs.glob` 与 `text.grep`（`text.match`）
- **C** 系统信息：`process.list` 与 `sys.info`（`sysinfo`）
- **D** 语法小补丁：带单位大小字面量（`1MiB` / `1MB` 等）与 `take <变量>`（`take $n`）

**Architecture:** 继续用 `pipeline::execute_input` 语句入口与 `execute_pipeline` 的 `Stream -> Stream` 分派；`Value` 增加 `Float`；搜索放新 `search.rs`，系统信息放新 `sys_cmd.rs`；不新增依赖（`sysinfo` 已在 Cargo.toml）。

## 语义裁决

### A 写侧

- `fs.op-result` Record：`type_tag: "fs.op-result"`、`action: "write" | "mkdir" | "delete"`、`path`（调用时给的路径串）、`success: Bool`、`error: Str | Null`。
  I/O 失败是 `Ok(op-result{success:false,error:...})`，不是 Err；只有用法错误（参数/输入类型）才是 Err。
- `fs.write <path> <data>`：按 UTF-8 覆盖写（不 append，不自动建父目录）。两参数时 `data` 是字面量，忽略上游（如其它来源）。
  `fs.write <path>`（只一个参数）从管道取内容：必须**恰好一个 `Str` 项**；0 项、多项、非 Str 是 fatal 错误，不写文件；
  上游有 Err 时只转发错误、不写。成功后产出 `op-result` 并可作为下游来源。
- `fs.mkdir <path>`：递归创建 `create_dir_all`；目录已存在视为成功；已有同名文件则 `success:false`。
- `fs.delete <path> [--recursive]`：默认只删文件/符号链接或**空**目录；非空目录需 `--recursive`（`remove_dir_all`）；
  文件加 `--recursive` 也可以。缺失路径 → `success:false`。`--recursive` 与路径可互换顺序；未知参数/多个路径报错。
  **未做人工确认**（Security 分级仍未实现）；`--recursive` 是显式危险开关，文档必须标明。
- `fs.write` / `fs.mkdir` / `fs.delete` 的渲染模式为 Fields（都是 op-result）；可继续接 `filter { .success }` 等。
- 空 data（`""`）也是合法写入：创建空文件。

### B 搜索

- `fs.glob <pattern>`：模式按 cwd 解析（内部用 `std::path::absolute` 转绝对后匹配），支持 `/` 与 `\` 作为分隔符（归一化为 `/`）；
  段内 `*`（任意非 `/` 字符序列）、`?`（单个字符），整段 `**`（零或多段目录）。不支持字符类 `[..]`。
  - 从模式中第一个含通配符的段之前的字面前缀目录开始遍历；对每个匹配的条目（文件与目录都返回）产出 fs.entry Record（与原 fs.stat 同形状，含 `type_tag: "fs.entry"`）。
  - 不跟随符号链接目录（避免环）；不存在的起始目录/无匹配 → 空流。结果按规范化绝对路径字符串排序（确定性）。
  - 恰好一个参数；无/多参数报错。mode Name。
- `text.grep --pattern <p> [--in <file>...]`：按**字面子串**（不是正则，区分大小写）逐行匹配文件；输出 `text.match` Record：
  `type_tag: "text.match"`、`path: Str`、`line_no: Int`（1 起）、`line: Str`（不含换行，`str::lines()` 规则）。
  - 给 `--in`：每个路径是文件（不自动递归目录）；忽略管道输入（来源）。可多次 `--in` / 多个路径。
  - 不给 `--in`：消费管道输入，每项可为 `Str` 路径或带 `path` 字段的 `fs.entry` Record（典型：`fs.glob ... | filter { .type == File } | text.grep --pattern TODO`）。
    其他输入类型是 fatal；上游 Err 原样透传并继续；文件打不开/非 UTF-8 是 item 错误并继续下一项。
  - 两种来源都没有 / 缺 `--pattern` / 未知 `--` 参数 → 命令级 Err。空模式 `""` 匹配每一行。
  - mode Fields；成功（空匹配结果也合法）。

### C 系统信息

- `Value::Float(f64)` 加入：`to_json` 用 `Number::from_f64`（非有限值退化为 Null），`scalar_text` 用普通十进制文本，
  `compare` 支持 Float 与 Float 的六种比较；`sort-by` 可排序 Float（与 Float）；Int 与 Float 混排仍报类型不一致。
- 新 `sys_cmd.rs`，用已在依赖里的 `sysinfo`：
  - `process.list`（无参数）→ 每个进程一条 `process.info` Record：`type_tag: "process.info"`、`pid: Int`、`ppid: Int`（无父则 0）、
    `name: Str`、`cmdline: List<Str>`、`state: Str`、`mem_bytes: Int`、`cpu_percent: Float`。
    平台差异导致不可得的文本用空串；列表按 pid 升序并稳定。为让 CPU% 有意义允许短暂刷新（`new_all` 后 sleep `MINIMUM_CPU_UPDATE_INTERVAL` 再 `refresh_processes(All,true)`；测试可接受约 200ms）。
    sysinfo 构造失败是 item 错误。mode Fields。
  - `sys.info`（无参数）→ 单个 `sys.info` Record：`type_tag: "sys.info"`、`os: Str`、`release: Str`、`hostname: Str`、`arch: Str`、`uptime: Int`（秒，`sysinfo::System::uptime`）；取不到用空串（uptime 0）。mode Fields。
  - 两者不接受参数；不接受管道输入覆盖（如其它 source 一样忽略上游）。只读、无副作用。

### D 语法

- 整数后紧跟字母后缀是单位字面量，仍有 `Expr::Lit(Value::Int(bytes))`：
  `B=1`；`KB=1000`、`MB=1000^2`、`GB=1000^3`、`TB=1000^4`；`KiB=1024`、`MiB=1024^2`、`GiB=1024^3`、`TiB=1024^4`。
  区分大小写；未知后缀报“未知大小单位: X”；`checked_mul` 溢出报“数字超出范围”。只用于表达式/let（不经 `syntax` 参数分词）。
- `take $n`：`take` 的个数参数可以是 `$变量`（或 `$变量.字段`）；变量必须是 Int 且 >= 0，否则命令级 Err；字面量写法不变。
  `$变量` 在其它算子参数中仍不支持（文档注明）。

## 测试重点

- A：write 字面量/管道（恰好一个 Str）/覆盖/空串/目录失败 result；管道 0、多项、非 Str、上游 Err 不写；mkdir 递归/已存在/同名文件冲突；delete 文件/空目录/非空需 recursive/缺失；参数校验；模式 Fields；op-result 字段。
- B：glob `*.rs`、`**/*.rs`、`?`、绝对/相对、无匹配、不跨越字符类；glob 产出 fs.entry 可接 filter；grep 字面量/大小写/行号/CRLF/空行/空模式；`--in` 多文件；管道 `fs.entry`/Str；非 Str fatal；缺失文件 item 续流；上游 Err 透传；未知参数/缺 pattern 报错；模式 Fields。
- C：Float JSON/compare/sort；`process.list` 非空、含当前 pid、字段齐全（pid 自洽、ppid/mem/cpu 类型）；`sys.info` 字段非空有 arch/uptime 类型；拒绝参数；mode Fields。
- D：`1MiB`/`1MB`/`1KiB`/`1B`/`2GiB` 值、比较、let 绑定；未知单位/溢出；`take $n` 正常、0、负数、非 Int、未定义、嵌套路径；字面量仍工作。
- 每步后全量 `cargo test`；最后 `cargo clippy --all-targets`、`cargo build`、CLI + `--agent` 临时会话实跑并 `--free` 清理。

## 实现记录

### 2026-12-28

- **范围完成**：A（`fs.write` / `fs.mkdir` / `fs.delete` / `fs.op-result`）、B（`fs.glob` / `text.grep` / `text.match`）、
  C（`Value::Float` / `process.list` / `sys.info`）、D（单位字面量 / `take $变量`）全部落地。
  新增模块 `src/search.rs`（glob 匹配 + grep）、`src/sys_cmd.rs`（sysinfo）；其余改动在 fs_cmd / pipeline / expr / value / ops / render。
- **验证**：`cargo test` → **119 passed, 0 failed**，无编译警告；`cargo clippy --all-targets` → 无警告；`cargo build` → 通过。
- **手工实跑**：
  - CLI：`let big = 1MiB` → `vars get big` = 1048576；`let n = 2` → `fs.list src | take $n` 两名字；
    `fs.glob "src/*.rs" | count` = 19；`fs.glob "src/**/*.rs" | filter { .type == File } | text.grep --pattern "pub fn execute_input"`
    产出 text.match；`fs.mkdir` / `fs.write` / `fs.read | text.lines` / `fs.delete` 的 op-result；`sys.info`。
  - `--agent` 临时 daemon 会话（`KRIA_SESSION_DIR` 指向 target 下临时目录，最后 `--free` 清理）：14 条 exec 验证
    let/变量跨 exec、take $n、fs.glob、glob|filter|text.grep、fs.mkdir/fs.write/管道写/非空目录 delete 失败→--recursive 成功、
    sys.info、process.list|count 的 items/errors/mode 形状；直接文件检查确认 out.txt/piped.txt 内容正确。
    命名管道在沙箱内被拒（os error 5），daemon 验证在临时目录 + 完整权限下进行并清理。
- **实现中的修正**：`let x = 1XB` 曾因 let 的“表达式失败→当管道”回退而报“未知命令: 1XB”；
  现在若 RHS 以数字/引号/括号/点开头，解析错误直接作为命令级错误返回（`未知大小单位: XB` / `数字超出范围`），并加测试。
  `process.list` 读取 `Process::name()` 为 `&OsStr`（用 to_string_lossy），cmdline 固定 List<Str>。
- **限制**：`fs.delete --recursive` 与其余写操作没有人工确认（Security 分级未实现）；`text.grep` 是字面子串非正则；
  `fs.glob` 不支持字符类；`Float` 无字面量语法；`$变量` 仅 `take` 数量参数额外支持。git 在沙箱不可用，未建分支/未提交。
- **独立复查 reviewer3**：无 Critical；3 条 Important + 4 条 Minor 全部处理（无 deferred）：
  1. Windows 目录 junction / 目录符号链接删除失败 → `fs_delete` 用 `FileTypeExt::is_symlink_dir()`，对目录链接走 `remove_dir`
     （`--recursive` 也一样只删链接）；新增 junction 测试，断言链接消失、目标内容保留；
  2. `sort-by` 对 NaN 用 `unwrap_or(Equal)` 会静默乱序 → `sortable_kind` 拒绝 NaN，产出 fatal“不可排序”，不再产出部分排序结果；加测试；
  3. Windows glob 仅 ASCII 小写折叠 → 改 `str::to_lowercase()`；新增 Unicode 文件名（Ä/ä）glob 测试；
  4. 纯数字位溢出报“数字解析失败” → 改为“数字超出范围”，加测试；
  5. `fs.mkdir ""` 因 create_dir_all("") 的 no-op Ok 假成功 → 空路径显式返回 success:false + error；加测试；
  6. README / ops 注释的 sort-by 类型列表补 Float 与 NaN 说明；
  7. 本地 `scalar_text(Float)` 与 `--attach` JSON 数字文本不一致（0 vs 0.0）→ 本地用 `serde_json::Number` 的文本表示，加
     render/client 测试。
  另核实：含 junction 的普通目录递归删除**不会**跟随链接删目标；最终 `cargo test` 119 passed、clippy/build clean。
