use std::io::{self, Write};

mod context;
mod expr;
mod fs_cmd;
mod ops;
mod path;
mod pipeline;
mod render;
mod syntax;
mod value;

fn main() {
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
}
