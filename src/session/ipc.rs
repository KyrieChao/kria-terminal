//! 本地进程间通信：Windows 命名管道 / Unix domain socket
//! 协议为按行分隔的 JSON 文本，每条消息一行，以 '\n' 结尾。

use std::io::{BufRead, BufReader, Write};

#[cfg(windows)]
mod win {
    use std::ffi::OsStr;
    use std::fs::File;
    use std::io;
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::io::{AsRawHandle, FromRawHandle};
    use std::ptr;

    pub const PIPE_ACCESS_DUPLEX: u32 = 0x0000_0003;
    pub const FILE_FLAG_FIRST_PIPE_INSTANCE: u32 = 0x0008_0000;
    pub const PIPE_TYPE_BYTE: u32 = 0x0000_0000;
    pub const PIPE_READMODE_BYTE: u32 = 0x0000_0000;
    pub const PIPE_WAIT: u32 = 0x0000_0000;
    pub const PIPE_REJECT_REMOTE_CLIENTS: u32 = 0x0000_0008;
    pub const PIPE_UNLIMITED_INSTANCES: u32 = 255;
    pub const GENERIC_READ: u32 = 0x8000_0000;
    pub const GENERIC_WRITE: u32 = 0x4000_0000;
    pub const OPEN_EXISTING: u32 = 3;
    pub const INVALID_HANDLE_VALUE: isize = -1;

    #[repr(C)]
    pub struct SecurityAttributes {
        pub n_length: u32,
        pub lp_security_descriptor: *mut core::ffi::c_void,
        pub b_inherit_handle: i32,
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        pub fn CreateNamedPipeW(
            lp_name: *const u16,
            dw_open_mode: u32,
            dw_pipe_mode: u32,
            n_max_instances: u32,
            n_out_buffer_size: u32,
            n_in_buffer_size: u32,
            n_default_time_out: u32,
            lp_security_attributes: *mut SecurityAttributes,
        ) -> isize;
        pub fn ConnectNamedPipe(h_named_pipe: isize, lp_overlapped: *mut core::ffi::c_void) -> i32;
        pub fn DisconnectNamedPipe(h_named_pipe: isize) -> i32;
        pub fn CreateFileW(
            lp_file_name: *const u16,
            dw_desired_access: u32,
            dw_share_mode: u32,
            lp_security_attributes: *mut SecurityAttributes,
            dw_creation_disposition: u32,
            dw_flags_and_attributes: u32,
            h_template_file: isize,
        ) -> isize;
    }

    pub fn wide(s: &str) -> Vec<u16> {
        OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
    }

    /// 创建命名管道服务端实例
    pub fn create_server_pipe(name: &str, first: bool) -> io::Result<File> {
        let wname = wide(name);
        let mut open_mode = PIPE_ACCESS_DUPLEX;
        if first {
            open_mode |= FILE_FLAG_FIRST_PIPE_INSTANCE;
        }
        let pipe_mode = PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS;
        // unsafe 约束：只调用 Win32 CreateNamedPipeW，传入宽字符名字指针与空安全属性，不跨线程共享
        let handle = unsafe {
            CreateNamedPipeW(
                wname.as_ptr(),
                open_mode,
                pipe_mode,
                PIPE_UNLIMITED_INSTANCES,
                65536,
                65536,
                0,
                ptr::null_mut(),
            )
        };
        if handle == INVALID_HANDLE_VALUE || handle == 0 {
            return Err(io::Error::last_os_error());
        }
        // unsafe 约束：handle 是 CreateNamedPipeW 返回的有效句柄，转交给 File 后由其负责关闭
        Ok(unsafe { File::from_raw_handle(handle as _) })
    }

    /// 等待客户端连接
    pub fn connect_server_pipe(file: &File) -> io::Result<()> {
        // unsafe 约束：只调用 ConnectNamedPipe，传入 CreateNamedPipeW 创建的有效句柄，阻塞等待客户端
        let ok = unsafe { ConnectNamedPipe(file.as_raw_handle() as isize, ptr::null_mut()) };
        if ok == 0 {
            let err = io::Error::last_os_error();
            // ERROR_PIPE_CONNECTED = 535：客户端已经连上
            if err.raw_os_error() != Some(535) {
                return Err(err);
            }
        }
        Ok(())
    }

    /// 断开一个管道实例（客户端断开后复用）
    pub fn disconnect_server_pipe(file: &File) -> io::Result<()> {
        // unsafe 约束：只调用 DisconnectNamedPipe，传入服务端有效句柄
        let ok = unsafe { DisconnectNamedPipe(file.as_raw_handle() as isize) };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    /// 客户端连接命名管道
    pub fn connect_client_pipe(name: &str) -> io::Result<File> {
        let wname = wide(name);
        // unsafe 约束：只调用 CreateFileW 打开命名管道，传入宽字符名字指针与空安全属性
        let handle = unsafe {
            CreateFileW(
                wname.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                0,
                ptr::null_mut(),
                OPEN_EXISTING,
                0,
                0,
            )
        };
        if handle == INVALID_HANDLE_VALUE || handle == 0 {
            return Err(io::Error::last_os_error());
        }
        // unsafe 约束：handle 是 CreateFileW 返回的有效句柄，转交给 File 后由其负责关闭
        Ok(unsafe { File::from_raw_handle(handle as _) })
    }
}

#[cfg(windows)]
type Conn = std::fs::File;

#[cfg(unix)]
type Conn = std::os::unix::net::UnixStream;

/// 客户端：连接到 endpoint，逐行收发
pub struct Client {
    reader: BufReader<Conn>,
}

impl Client {
    pub fn connect(endpoint: &str) -> Result<Self, String> {
        let conn = open_conn(endpoint)?;
        Ok(Client {
            reader: BufReader::new(conn),
        })
    }

    pub fn send(&mut self, line: &str) -> Result<String, String> {
        let conn = self.reader.get_mut();
        writeln!(conn, "{line}").map_err(|e| format!("发送失败: {e}"))?;
        conn.flush().map_err(|e| format!("刷新失败: {e}"))?;
        let mut resp = String::new();
        self.reader
            .read_line(&mut resp)
            .map_err(|e| format!("读取响应失败: {e}"))?;
        if resp.is_empty() {
            return Err("连接已关闭".into());
        }
        Ok(resp.trim_end().to_string())
    }
}

#[cfg(windows)]
fn open_conn(endpoint: &str) -> Result<Conn, String> {
    win::connect_client_pipe(endpoint).map_err(|e| format!("连接 {endpoint} 失败: {e}"))
}

#[cfg(unix)]
fn open_conn(endpoint: &str) -> Result<Conn, String> {
    std::os::unix::net::UnixStream::connect(endpoint)
        .map_err(|e| format!("连接 {endpoint} 失败: {e}"))
}

/// 服务端：阻塞监听 endpoint，每个连接按行读请求、按行写响应
/// handler 接收一行请求文本，返回一行响应文本
#[cfg(windows)]
pub fn serve<F>(endpoint: &str, handler: F) -> Result<(), String>
where
    F: Fn(&str) -> String + Send + Sync + 'static,
{
    use std::io::{BufReader, Write};
    use std::sync::Arc;
    use std::thread;

    let handler: Arc<dyn Fn(&str) -> String + Send + Sync> = Arc::new(handler);
    let mut first = true;
    loop {
        let pipe = win::create_server_pipe(endpoint, first)
            .map_err(|e| format!("创建命名管道 {endpoint} 失败: {e}"))?;
        first = false;
        if let Err(e) = win::connect_server_pipe(&pipe) {
            let _ = win::disconnect_server_pipe(&pipe);
            return Err(format!("等待连接失败: {e}"));
        }
        let h = handler.clone();
        thread::spawn(move || {
            let reader = match pipe.try_clone() {
                Ok(c) => BufReader::new(c),
                Err(_) => return,
            };
            let mut writer = pipe;
            for line in reader.lines() {
                let Ok(line) = line else { break };
                let resp = h(&line);
                if writeln!(writer, "{resp}").is_err() {
                    break;
                }
                if writer.flush().is_err() {
                    break;
                }
            }
            let _ = win::disconnect_server_pipe(&writer);
        });
    }
}

#[cfg(unix)]
pub fn serve<F>(endpoint: &str, handler: F) -> Result<(), String>
where
    F: Fn(&str) -> String + Send + Sync + 'static,
{
    use std::io::{BufReader, Write};
    use std::os::unix::net::UnixListener;
    use std::sync::Arc;

    let _ = std::fs::remove_file(endpoint);
    let listener =
        UnixListener::bind(endpoint).map_err(|e| format!("绑定 {endpoint} 失败: {e}"))?;
    let handler: Arc<dyn Fn(&str) -> String + Send + Sync> = Arc::new(handler);
    for conn in listener.incoming() {
        let Ok(mut conn) = conn else { continue };
        let h = handler.clone();
        std::thread::spawn(move || {
            let reader = match conn.try_clone() {
                Ok(c) => BufReader::new(c),
                Err(_) => return,
            };
            for line in reader.lines() {
                let Ok(line) = line else { break };
                let resp = h(&line);
                if writeln!(conn, "{resp}").is_err() {
                    break;
                }
                if conn.flush().is_err() {
                    break;
                }
            }
        });
    }
    Ok(())
}
