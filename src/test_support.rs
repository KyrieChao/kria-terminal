//! 只在测试编译时存在的小工具：收集流、计数源、临时目录夹具。

use std::cell::Cell;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::engine::value::{Stream, StreamError, Value};

/// 把一个流收成 Vec，便于断言顺序、错误和产出项。
pub fn collect(stream: Stream) -> Vec<Result<Value, StreamError>> {
    stream.collect()
}

/// 构造一个带拉取计数的流：每调用一次 next()，计数 +1（返回 None 也算一次）。
pub fn counted_stream(items: Vec<Result<Value, StreamError>>) -> (Stream, Rc<Cell<usize>>) {
    let pulls = Rc::new(Cell::new(0));
    let counter = Rc::clone(&pulls);
    let mut items = items.into_iter();
    let stream: Stream = Box::new(std::iter::from_fn(move || {
        counter.set(counter.get() + 1);
        items.next()
    }));
    (stream, pulls)
}

/// 测试用临时目录：Drop 时尽力清理。
pub struct TempDir {
    path: PathBuf,
}

impl TempDir {
    pub fn new(tag: &str) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "kria-terminal-test-{tag}-{}-{n}",
            std::process::id()
        ));
        fs::create_dir_all(&path).expect("创建测试临时目录失败");
        TempDir { path }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// 在临时目录里写一个内容为 `size` 个字节的文件。
    pub fn file(&self, name: &str, size: usize) -> PathBuf {
        let path = self.path.join(name);
        fs::write(&path, vec![b'x'; size]).expect("写入测试文件失败");
        path
    }

    /// 在临时目录里建一个子目录。
    pub fn dir(&self, name: &str) -> PathBuf {
        let path = self.path.join(name);
        fs::create_dir_all(&path).expect("创建测试子目录失败");
        path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}
