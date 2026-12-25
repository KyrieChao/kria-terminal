use std::io::{self, Write};

use clap::Parser;

mod client;
mod context;
mod daemon;
mod expr;
mod fs_cmd;
mod ipc;
mod ops;
mod path;
mod pipeline;
mod protocol;
mod render;
mod session;
mod syntax;
#[cfg(test)]
mod test_support;
mod value;

#[derive(Parser, Debug)]
#[command(name = "kria-terminal", about = "Kria-Terminal 对象流执行环境")]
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
        return daemon::run_session(label, cli.tags, cli.cwd);
    }
    if cli.list {
        return client::list_sessions(cli.query.as_deref());
    }
    if let Some(id) = cli.attach {
        return client::attach(&id);
    }
    if cli.agent {
        return client::agent_loop(cli.session);
    }
    if let Some(id) = cli.free {
        return client::free_session(&id);
    }
    // 无参数：本地 REPL（不经过 daemon，保持原行为）
    let mut ctx = context::Context::discover();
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
                let stages = syntax::parse(input);
                if let Err(e) = pipeline::run_pipeline(stages, &mut ctx) {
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
