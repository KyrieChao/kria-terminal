# Kria-Terminal 命令与算子清单

## 语句（行首，不进管道）

| 语句 | 说明 |
| :--- | :--- |
| `let <name> = <expr 或管道>` | 定义 Kria 会话变量（仅 Kria 内部可见，不进子进程 env） |
| `exit` | 退出本地 REPL / 退出挂载（`--attach`） |
| `clear` | 清屏（仅本地 REPL 与 `--attach` 的输入循环；不是引擎命令） |

## 域命令

### fs
- `fs.list [path]`
- `fs.stat <path...>`
- `fs.read <path>`
- `fs.write <path> [data]`
- `fs.mkdir <path>`
- `fs.delete <path> [--recursive]`
- `fs.glob <pattern>`

### process
- `process.list`

### sys
- `sys.info`

### text
- `text.lines [字符串]`
- `text.grep --pattern <p> [--in <file>...]`

### run（外部批处理）
- `run <program> <args...>`

### vars（会话变量）
- `vars list`
- `vars get <name>`
- `vars clear`

### 目录（无前缀）
- `cd [path]`
- `pwd`

## 管道算子

- `filter { 条件 }`
- `stat [{ 条件 }]`
- `take <n>`
- `tail <n>`（障碍算子：收齐后取末尾 n 项，短按流项计）
- `count`
- `pick .f1 .f2 ...`
- `get .field`
- `sort-by .field [--desc]`

## 变量来源

- `$name`（作为管道开头来源；List 逐项展开，其他值单项）
