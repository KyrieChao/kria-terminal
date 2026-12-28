//! 共享执行引擎：对象模型、表达式、惰性流管线、渲染与内建命令。
//! 人类 REPL 与 Agent 入口都通过这里执行，不依赖 IPC / 会话层。

pub mod commands;
pub mod context;
pub mod expr;
pub mod ops;
pub mod path;
pub mod pipeline;
pub mod render;
pub mod syntax;
pub mod value;
