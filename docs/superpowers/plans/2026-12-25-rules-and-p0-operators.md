# 规则收口与 P0 算子 实施计划

> **For agentic workers:** 按 `executing-plans` 逐任务执行；每个行为都先写失败测试再实现。步骤用 `- [ ]` 跟踪。

**Goal:** 把 A（规则收口：`type_tag`、强制 `.field`、统一错误语义、测试助手）与 B（`take` / `count` / `pick` / `sort-by` / `get`）都做完，让一条真实有用的管道跑通：
`fs.list | filter { .type == File } | sort-by .size --desc | pick .name .size | take 5`。

**Architecture:** 继续用 `Stream = Box<dyn Iterator<Item = Result<Value, StreamError>>>` 与现有的 `execute_pipeline` 分派；新算子全部是 `Stream -> Stream` 适配器（`take`）或障碍算子（`count`、`sort-by`）。不新增依赖，不引入 `let` / `vars` / `fs.read` / `run`。

**Tech Stack:** Rust 1.95 / edition 2024，bin-only crate，`cargo test <子串>`。

**Spec:** 对话中确认的 A + B 范围，以及 `CLAUDE.md` 的 P0 语法 / 值模型 / 错误语义约定。

## Global Constraints

- 回复和注释用简体中文；命名按 Kria-16。
- 字段引用必须写 `.field`，支持 `.a.b`；`File` 等 PascalCase 仍是枚举字面量，`true` / `false` / `null` 仍是关键字。
- `fs.entry` 是带 `type_tag: "fs.entry"` 的 Record。`pick` 的结果是普通 Record（只含所选字段，不自动带 `type_tag`）。
- `count` 输出一个 `Value::Int`；`get .f` 对每一项取出字段作为新的流项。
- 错误语义：`StreamError { message, fatal }`；源项的 I/O 错误是项错误（`item`），产出 Err 后继续；算子求值错误（字段不存在、类型不匹配、输入不是 Record 等）是 `fatal`，产出 Err 后立即停流，后续 `next()` 返回 `None`；上游 Err 原样透传并保留类别；障碍算子只在没有 `fatal` 时产出结果，途中项错误照常转发、只用 `Ok` 参与计算。
- `sort-by .f [--desc]`：稳定排序；`Null` 在升序时排最前、降序时排最后；非空键类型必须一致（Int / Str / Bool），混合即求值错误。
- `pick` 的字段参数按给定路径重建嵌套 Record（如 `.owner.name`）；重复取同一字段去重即可。
- `scan_render_mode`：`pick` → Fields；`count` / `get` → Name；`filter` / `sort-by` / `take` 不改变模式。
- 不引入新依赖；不实现 `let` / `vars` / `fs.read` / `run`。
- 注意：本机沙箱下 git 无法创建信号管道（`Win32 error 5`），无法建分支与提交；改动直接落在工作区，最终报告里说明。

## Review Focus

- 表达式里不写 `.` 的裸字段（`type == File`）必须报错，而不是被当成字段。
- 枚举字面量 `File`、关键字 `true` / `false` / `null` 不能被误伤。
- `take 0`、`take n` 的短路（不许多拉一项）；`take` 在流里遇到 Err 时按项计数。
- `sort-by` 对 `Null`、混合类型、重复键（稳定性）、空流的行为。
- 缺失字段 / 非 Record 输入在 `pick` / `get` / `sort-by` 里是停流错误，且不产出半截结果。
- 空 `pick`、无参 `count`、`sort-by` 缺字段或多参数等用法错误必须是 `Err`，不能 panic。

---

### Task 1: `fs.entry` 带 `type_tag`

**Files:** `src/fs_cmd.rs`、`src/render.rs`、`src/client.rs`、`README.md`

**Interfaces:** `fs.entry` 的 Record 增加 `type_tag: "fs.entry"`；人侧 Name 渲染改为按 `type_tag == "fs.entry"` 判断目录/名字，而不是猜字段形状。

- [x] 在 `src/pipeline.rs`（或新增测试模块）写失败测试：`execute_pipeline(parse("fs.list <fixture>"), ctx)` 的第一项有 `type_tag == "fs.entry"`。运行确认失败。
- [x] `metadata_to_record` 插入 `type_tag`；Fields 渲染与客户端渲染包含它，且能显示任意 Record 的额外字段（`pick` 的结果）。
- [x] 跑通测试；更新 README 字段表。

### Task 2: 强制 `.field`，支持嵌套

**Files:** `src/expr.rs`、`src/syntax.rs`（若需要共享路径解析）、`README.md`、`docs/test-cases.md`

**Interfaces:** `Expr::Field(Vec<String>)`；`eval` 按路径下钻，中间值不是 Record 或字段缺失返回 `Err`；公开 `parse_field_path(&str) -> Result<Vec<String>, String>` 供算子的参数复用。

- [x] 失败测试：`.type == File` 通过且为 true；`type == File` 解析报错；`File` / `true` / `null` 仍是字面量；`.owner.name == "kria"` 在嵌套 Record 上求值正确。
- [x] 改词法：`.` 后必须跟合法标识符链；裸小写标识符报“字段必须写 .xxx”。
- [x] 更新 README 和文档里所有 `filter { type ... }`、`stat { type ... }` 示例。

### Task 3: 错误语义与测试助手

**Files:** `src/ops.rs`、`src/test_support.rs`、`src/main.rs`、`README.md`

**Interfaces:** `#[cfg(test)] mod test_support` 提供 `collect(Stream) -> Vec<Result<Value, StreamError>>`（以及需要的小助手）。

- [x] 失败测试：`filter_stream` 自身求值错误后不再产出后续项；上游 Err 透传后继续；`fs.stat <missing> <valid>` 产生一项 Err 再一项 Ok。
- [x] 将规则写进 README；新算子按此规则实现。

### Task 4: `take <n>`

**Files:** `src/ops.rs`、`src/pipeline.rs`

**Interfaces:** `pub fn take_stream(input: Stream, n: usize) -> Stream`。

- [x] 失败测试：三元素流 `take 2` 只拉两次（用计数源）；`take 0` 一次也不拉；多出的输入不会被消费。
- [x] 实现并在 `execute_pipeline` 分派；`take` 缺参数 / 非数字报错。

### Task 5: `count`

**Files:** `src/ops.rs`、`src/pipeline.rs`、`src/render.rs`、`src/client.rs`

**Interfaces:** `pub fn count_stream(input: Stream) -> Stream`，结尾产出 `Value::Int`。

- [x] 失败测试：空流 → `Int(0)`；N 项 → `Int(N)`；项错误被转发且只数 Ok。
- [x] 实现；标量在 Name 模式按人类可读文本输出（`Int(24)` 不能带 `Int(...)` 调试外衣）。

### Task 6: `pick .f1 .f2 ...`

**Files:** `src/ops.rs`、`src/pipeline.rs`

**Interfaces:** `pub fn pick_stream(input: Stream, fields: Vec<Vec<String>>) -> Stream`。

- [x] 失败测试：`pick .name .size` 产出只含这两个键的 Record；缺失字段 / 非 Record 是停流错误；至少一个字段。
- [x] 实现；`scan_render_mode` 把 `pick` 记为 Fields。

### Task 7: `sort-by .field [--desc]`

**Files:** `src/ops.rs`、`src/pipeline.rs`

**Interfaces:** `pub fn sort_by_stream(input: Stream, field: Vec<String>, desc: bool) -> Stream`。

- [x] 失败测试：升序、`--desc`、稳定性、Null 位置、混合类型报错、缺失字段停流、项错误转发。
- [x] 实现；`--desc` 可写在字段前后，但只能一个字段。

### Task 8: `get .field`

**Files:** `src/ops.rs`、`src/pipeline.rs`

**Interfaces:** `pub fn get_stream(input: Stream, field: Vec<String>) -> Stream`。

- [x] 失败测试：取出标量、嵌套字段、缺失字段停流、非 Record 报错。
- [x] 实现；`scan_render_mode` 把 `get` 记回 Name。

### Task 9: 管线、渲染、客户端、文档总收口

**Files:** `src/pipeline.rs`、`src/render.rs`、`src/client.rs`、`README.md`、`CLAUDE.md`

- [x] `execute_pipeline` 分派五个算子；缺输入、参数错误信息清晰。
- [x] Name 渲染按 `type_tag` 识别 `fs.entry`，普通 Record 走字段块；scalar（Int/Str/Bool/Null）在任意模式可读输出。
- [x] 客户端 `print_exec_result` 同步上述展示（`--attach` / `--agent --attach` 与本地输出一致到可接受程度）。
- [x] 端到端测试：临时目录上的 `fs.list <dir> | filter { .type == File } | sort-by .size --desc | pick .name .size | take 2 | get .name` 输出预期文件名。
- [x] 实跑 CLI 管道与 agent JSON Lines，核对 items / errors / mode。
- [x] `cargo test` 全绿、`cargo clippy` 无新增警告、README/CLAUDE.md 状态与代码一致。

## 执行记录（2026-12-25）

- 范围：A1–A3、B 五个算子、渲染 / 客户端 / 文档，全部完成。
- 验证：`cargo test` → 68 passed, 0 failed；`cargo clippy --all-targets` → 无警告；`cargo build` → 无警告。
  CLI 实跑见 `docs/test-cases.md` 第 10 节；`--new` + `--agent` + `--attach` + `--free` 在完整权限下核对通过
  （沙箱内命名管道连接被拒 os error 5；完整权限下返回正确 items / mode / errors）。
- 裁定（Rulings）：
  - 错误语义定为两类：源项 I/O 错误续流，算子求值错误停流。流项错误携带类别
    `StreamError { message, fatal }`（`item` 可继续、`fatal` 必停）。最初只用 String 时，
    障碍算子会把上游 fatal 当项错误、继续产出计数 / 排序——`count_must_not_produce_result_after_upstream_fatal_error`
    与 `sort_must_not_produce_result_after_upstream_fatal_error` 两个测试先复现了这个问题，
    改成类型化错误后修复。代价：流项类型不再能直接写成 `Result<Value, String>`。
    这比“所有 Err 都停流”更贴近 `fs.stat` 既有行为与“程序性错误中止”的原约定。
  - `pick` 的嵌套路径重建嵌套 Record，且投影不保留 `type_tag`（若以后要求“列投影仍属原领域对象”再议）。
  - `sort-by` 升序 `Null` 最前 / 降序最后；非空键混类型报错；使用稳定排序。
  - 删除 `Value::from_json`：它会把 JSON 数组静默变为数字键 Record，是未被引用的危险死代码；
    等 `List` 进入值模型时再按新语义实现。
  - 环境裁定：沙箱下 git 报 `couldn't create signal pipe, Win32 error 5`，无法建分支与提交；
    因此改动留在工作区，未提交。执行方式为 inline，未用 subagent 实现。
- 测试助手：`src/test_support.rs` 仅在 `#[cfg(test)]` 下编译，提供 `collect` / `counted_stream` / `TempDir`。
- 最终审查：独立 reviewer 检查后无 Critical / Important；6 项 Minor 已全部处理，无 deferred：
  Detail 模式缺失 `size` / `modified` 时本地与 client 对齐（显示 `-`，不再是 `-1` / 1970 纪元时间）；
  更新 `docs/test-cases.md` 响应语义、README 的 `fs.stat` 示例、`docs/commands.md` 的字段类型、
  `CLAUDE.md` 的 `type_tag` 清单与 `pick` 措辞；补充 `pick` / `get` 遇上游 fatal、barrier 先项错误后 fatal
  的顺序、`fs.list` 根错误类别、`fs.stat … | count` 四组测试，以及 `detail_line` / client Detail 的测试。
