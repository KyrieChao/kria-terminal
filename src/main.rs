use std::io::{self, Write};

use clap::Parser;

mod engine;
mod session;
#[cfg(test)]
mod test_support;

const HELP_TEXT: &str = "\
交互式 REPL（无参数，或 --attach）常用输入：
  clear                       清屏（只处理 REPL 输入，不进管道 / 不发给 daemon）
  exit                        退出本地 REPL 或退出挂载
  fs.list [path]              列目录
  fs.read <path>              读 UTF-8 文本
  fs.write <path> [data]      写文件（管道形式需要恰好一个 Str）
  fs.mkdir <path>             递归建目录
  fs.delete <path> [--recursive]  删文件/空目录；非空目录需 --recursive
  fs.stat <path...> / fs.glob <pattern>
  filter { .size > 1MiB } | sort-by .size --desc | pick .name .size | take 5
  text.lines / text.grep --pattern <p> [--in <file>...]
  run <program> <args...> / process.list / sys.info
  let name = ... / vars list | vars get <name> | vars clear
说明：REPL 一行一条语句；管道用 |；字段写 .name、变量写 $name。
完整命令与语义见 README.md 与 docs/commands.md。
";

#[derive(Parser, Debug)]
#[command(
    name = "kria-terminal",
    about = "Kria-Terminal 对象流执行环境",
    after_help = HELP_TEXT,
    after_long_help = HELP_TEXT
)]
struct Cli {
    /// 启动一个常驻会话 daemon（会话标签）
    #[arg(long)]
    new: Option<String>,
    /// 标签数组（配合 --new 使用，可重复）
    #[arg(long = "tag")]
    tags: Vec<String>,
    /// 启动会话时的工作目录
    #[arg(long)]
    cwd: Option<String>,
    /// 列出所有会话（可按标签/项目/名字子串过滤）
    #[arg(long)]
    list: bool,
    /// 挂载到已有会话进入交互式 REPL
    #[arg(long)]
    attach: Option<String>,
    /// 以 Agent 模式运行：stdin 逐行 JSON 请求，stdout 逐行 JSON 响应
    #[arg(long)]
    agent: bool,
    /// 配合 --agent：绑定默认会话，exec 可省略 session 字段
    #[arg(long)]
    session: Option<String>,
    /// 释放会话：终止对应 daemon 并删除注册文件
    #[arg(long)]
    free: Option<String>,
    /// 过滤会话的查询词（配合 --list）
    #[arg(long)]
    query: Option<String>,
}

fn main() {
    let cli = Cli::parse();
    let result = run(cli);
    if let Err(e) = result {
        eprintln!("错误: {e}");
        std::process::exit(1);
    }
}

fn run(cli: Cli) -> Result<(), String> {
    if let Some(label) = cli.new {
        return session::daemon::run_session(label, cli.tags, cli.cwd);
    }
    if cli.list {
        return session::client::list_sessions(cli.query.as_deref());
    }
    if let Some(id) = cli.attach {
        return session::client::attach(&id);
    }
    if cli.agent {
        return session::client::agent_loop(cli.session);
    }
    if let Some(id) = cli.free {
        return session::client::free_session(&id);
    }
    // 无参数：本地 REPL（不经过 daemon，保持原行为）
    let mut ctx = engine::context::Context::discover();
    loop {
        print!("> ");
        io::stdout().flush().unwrap();
        let mut line = String::new();
        match io::stdin().read_line(&mut line) {
            Ok(0) => break,
            Ok(_) => {
                let input = line.trim();
                if input.is_empty() {
                    continue;
                }
                if input == "exit" {
                    break;
                }
                if input == "clear" {
                    engine::render::clear_screen();
                    continue;
                }
                if let Err(e) = engine::pipeline::run_input(input, &mut ctx) {
                    eprintln!("错误: {e}");
                }
            }
            Err(e) => {
                eprintln!("读输入失败: {e}");
                break;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;
    use clap::error::ErrorKind;

    #[test]
    fn help_and_short_help_include_repl_commands() {
        let short = Cli::command().render_help().to_string();
        assert!(short.contains("-h, --help"), "{short}");
        assert!(short.contains("clear"), "{short}");
        assert!(short.contains("fs.glob"), "{short}");
        let long = Cli::command().render_long_help().to_string();
        assert!(long.contains("clear"), "{long}");

        for arg in ["--help", "-h"] {
            let err = Cli::try_parse_from(["kria-terminal", arg]).unwrap_err();
            assert_eq!(err.kind(), ErrorKind::DisplayHelp, "arg = {arg}");
        }
    }
}
