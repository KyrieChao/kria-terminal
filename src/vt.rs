use crate::screen::Screen;
use crate::window::{BG_COLOR, FG_COLOR};

#[cfg(test)]
#[path = "../tests/unit/vt.rs"]
mod tests;

/// 最小 VT 解析器：把字节流转换成对屏幕网格的操作。
pub struct Parser {
    state: State,
    csi: String,
    /// 程序发来的 DSR 请求（ESC[6n），需要终端回一个光标位置
    pub pending_dsr: bool,
    /// UTF-8 多字节字符的拼接缓冲
    utf8: Vec<u8>,
    /// 当前 SGR 前景/背景色，写入每个字符时套用
    fg: u32,
    bg: u32,
    /// 粗体：把 30-37 的前景色换用亮色版本
    bold: bool,
}

enum State {
    Ground,
    Escape,
    Csi,
    /// OSC 序列 `ESC ] ... BEL`（常见于 `ESC]0;标题 BEL`）
    Osc,
}

impl Parser {
    pub fn new() -> Self {
        Self {
            state: State::Ground,
            csi: String::new(),
            pending_dsr: false,
            utf8: Vec::new(),
            fg: FG_COLOR,
            bg: BG_COLOR,
            bold: false,
        }
    }

    pub fn feed(&mut self, bytes: &[u8], screen: &mut Screen) {
        for &b in bytes {
            self.feed_byte(b, screen);
        }
    }

    fn feed_byte(&mut self, b: u8, screen: &mut Screen) {
        match self.state {
            State::Ground => match b {
                0x1b => self.state = State::Escape,
                b'\n' => screen.line_feed(),
                b'\r' => screen.carriage_return(),
                0x08 => screen.backspace(),
                b'\t' => screen.write_char(' ', self.fg, self.bg),
                0x20..=0x7e => screen.write_char(b as char, self.fg, self.bg),
                // 高位字节：可能是 UTF-8 多字节字符的开头或续字节
                _ => self.feed_utf8(b, screen),
            },
            State::Escape => match b {
                b'[' => {
                    self.csi.clear();
                    self.state = State::Csi;
                }
                // OSC：ESC ] ... BEL
                b']' => self.state = State::Osc,
                // 其他两字符转义序列（如 ESC =）：直接回 Ground
                _ => self.state = State::Ground,
            },
            State::Csi => match b {
                // 最终字节 0x40-0x7E 表示序列结束
                0x40..=0x7e => {
                    self.handle_csi(b, screen);
                    self.state = State::Ground;
                }
                _ => self.csi.push(b as char),
            },
            State::Osc => match b {
                // BEL 或 ESC 都表示 OSC 结束
                0x07 | 0x1b => self.state = State::Ground,
                // 标题文字等内容直接丢弃，不上屏
                _ => {}
            },
        }
    }

    /// 累积 UTF-8 字节，凑成一个完整字符后写到屏幕上
    fn feed_utf8(&mut self, b: u8, screen: &mut Screen) {
        self.utf8.push(b);
        match std::str::from_utf8(&self.utf8) {
            Ok(s) => {
                for ch in s.chars() {
                    screen.write_char(ch, self.fg, self.bg);
                }
                self.utf8.clear();
            }
            // 字节还不够长，继续等
            Err(e) if e.error_len().is_none() => {}
            // 真的非法：丢掉缓冲，避免污染后续
            Err(_) => self.utf8.clear(),
        }
    }

    fn handle_csi(&mut self, final_byte: u8, screen: &mut Screen) {
        match final_byte {
            // 清屏
            b'J' if self.csi == "2" => screen.clear(),
            // 光标定位：CSI {row};{col} H，空参数默认 1
            b'H' => {
                let (row, col) = parse_cursor_pos(&self.csi);
                screen.move_to(col, row);
            }
            // 设备状态报告：程序问"光标在哪"，必须回复否则程序会卡住
            b'n' if self.csi == "6" => self.pending_dsr = true,
            // 选择图形再现：颜色与样式
            b'm' => self.handle_sgr(&self.csi.clone()),
            _ => {}
        }
    }

    fn handle_sgr(&mut self, params: &str) {
        let nums: Vec<u32> = if params.is_empty() {
            vec![0]
        } else {
            params
                .split(';')
                .map(|s| s.parse().unwrap_or(0))
                .collect()
        };

        let mut i = 0;
        while i < nums.len() {
            match nums[i] {
                0 => {
                    self.fg = FG_COLOR;
                    self.bg = BG_COLOR;
                    self.bold = false;
                }
                1 => self.bold = true,
                22 => self.bold = false,
                30..=37 => self.fg = palette16((nums[i] - 30) as u8, self.bold),
                39 => self.fg = FG_COLOR,
                40..=47 => self.bg = palette16((nums[i] - 40) as u8, false),
                49 => self.bg = BG_COLOR,
                90..=97 => self.fg = palette16((nums[i] - 90 + 8) as u8, false),
                100..=107 => self.bg = palette16((nums[i] - 100 + 8) as u8, false),
                // 38;5;n / 38;2;r;g;b —— 扩展前景色
                38 => {
                    if let Some((color, consumed)) = parse_ext_color(&nums[i..]) {
                        self.fg = color;
                        i += consumed;
                    }
                }
                // 48;... —— 扩展背景色
                48 => {
                    if let Some((color, consumed)) = parse_ext_color(&nums[i..]) {
                        self.bg = color;
                        i += consumed;
                    }
                }
                _ => {}
            }
            i += 1;
        }
    }
}

/// 解析 CSI 的参数部分 `"r;c"`，返回 0 基的 (row, col)
fn parse_cursor_pos(params: &str) -> (usize, usize) {
    let mut parts = params.split(';');
    let row = parse_param(parts.next());
    let col = parse_param(parts.next());
    (row, col)
}

/// CSI 参数从 1 开始计数，空参数按 1 处理；转成 0 基
fn parse_param(s: Option<&str>) -> usize {
    s.and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(1)
        .saturating_sub(1)
}

/// 标准 16 色（VGA 配色）。粗体时用 8-15 的亮色版本。
fn palette16(idx: u8, bold: bool) -> u32 {
    const COLORS: [u32; 16] = [
        0x000000, // black
        0xAA0000, // red
        0x00AA00, // green
        0xAA5500, // yellow
        0x0000AA, // blue
        0xAA00AA, // magenta
        0x00AAAA, // cyan
        0xAAAAAA, // white
        0x555555, // bright black
        0xFF5555, // bright red
        0x55FF55, // bright green
        0xFFFF55, // bright yellow
        0x5555FF, // bright blue
        0xFF55FF, // bright magenta
        0x55FFFF, // bright cyan
        0xFFFFFF, // bright white
    ];
    let i = if bold && idx < 8 { idx + 8 } else { idx };
    COLORS[i as usize]
}

/// 256 色调色板：0-15 标准色，16-231 是 6×6×6 色立方，232-255 是灰阶
fn color_256(idx: u8) -> u32 {
    match idx {
        0..=15 => palette16(idx, false),
        16..=231 => {
            let n = idx - 16;
            let steps = [0u32, 95, 135, 175, 215, 255];
            let r = steps[(n / 36) as usize];
            let g = steps[((n / 6) % 6) as usize];
            let b = steps[(n % 6) as usize];
            (r << 16) | (g << 8) | b
        }
        _ => {
            let v = 8 + (idx - 232) as u32 * 10;
            (v << 16) | (v << 8) | v
        }
    }
}

/// 解析 `38;5;n` 或 `38;2;r;g;b`，返回 (颜色, 额外消耗的参数个数)
fn parse_ext_color(nums: &[u32]) -> Option<(u32, usize)> {
    match nums.get(1)? {
        5 => {
            let n = *nums.get(2)?;
            Some((color_256(n as u8), 2))
        }
        2 => {
            let r = *nums.get(2)?;
            let g = *nums.get(3)?;
            let b = *nums.get(4)?;
            Some((((r & 0xFF) << 16) | ((g & 0xFF) << 8) | (b & 0xFF), 4))
        }
        _ => None,
    }
}
