use std::time::{Duration, Instant};

/// 终端数据流过滤器与行聚合器
/// 职责：
/// 1. 为日志流 (DeviceRx) 汇聚字符输入：当用户在终端打字（如 vi /etc/config）时，按键单字符不切断，
///    直到敲回车（\n）或命令结束，整合成完整单行指令输出，杜绝单字符碎片。
/// 2. 识别交互提示符（如 root@host:~# 或 msh />）：在提示符出现后空闲短暂停留（~150ms）后输出给日志流。
/// 3. 过滤全屏 TUI 应用（vi, top, nano）的屏幕重绘噪音（连续 ~ 符号、纯光标定位 ANSI 码、空白行）。
/// 4. 感知进入/退出 Alternate Screen（\x1b[?1049h / \x1b[?1049l），在全屏应用运行期间阻断重绘刷屏。
pub struct TerminalStreamProcessor {
    line_buf: Vec<u8>,
    last_recv_time: Instant,
    in_alt_screen: bool,
    recent_bytes: Vec<u8>,
}

impl TerminalStreamProcessor {
    pub fn new() -> Self {
        Self {
            line_buf: Vec::with_capacity(4096),
            last_recv_time: Instant::now(),
            in_alt_screen: false,
            recent_bytes: Vec::with_capacity(64),
        }
    }

    /// 处理新接收到的字节块，返回（状态通知提示信息, 收集到的完整有效行列表）
    pub fn process_chunk(&mut self, chunk: &[u8]) -> (Option<String>, Vec<String>) {
        self.last_recv_time = Instant::now();
        let mut status_notice = None;

        // 1. 监测 Alternate Screen Buffer 切换（全屏 TUI 模式识别）
        // 拼接最近几个字节防止转义码被切在 chunk 边界
        self.recent_bytes.extend_from_slice(chunk);
        if self.recent_bytes.len() > 64 {
            let drain_len = self.recent_bytes.len() - 32;
            self.recent_bytes.drain(0..drain_len);
        }

        // 检测进入全屏 TUI：\x1b[?1049h, \x1b[?47h, \x1b[?1047h
        if !self.in_alt_screen {
            if contains_subslice(&self.recent_bytes, b"\x1b[?1049h")
                || contains_subslice(&self.recent_bytes, b"\x1b[?47h")
                || contains_subslice(&self.recent_bytes, b"\x1b[?1047h")
            {
                self.in_alt_screen = true;
                self.line_buf.clear();
                self.recent_bytes.clear();
                status_notice = Some("🖥️ [全屏交互] 进入应用界面 (vi/top/nano) - 终端实时交互中".to_string());
            }
        } else {
            // 检测退出全屏 TUI：\x1b[?1049l, \x1b[?47l, \x1b[?1047l
            if contains_subslice(&self.recent_bytes, b"\x1b[?1049l")
                || contains_subslice(&self.recent_bytes, b"\x1b[?47l")
                || contains_subslice(&self.recent_bytes, b"\x1b[?1047l")
            {
                self.in_alt_screen = false;
                self.line_buf.clear();
                self.recent_bytes.clear();
                status_notice = Some("🖥️ [全屏交互] 已退出应用界面，恢复常规控制台".to_string());
            }
        }

        // 2. 如果当前处于全屏 TUI 交互中，抑制局部屏幕重绘帧流入按行日志，避免刷屏噪音
        if self.in_alt_screen {
            return (status_notice, Vec::new());
        }

        // 3. 常规行切分与清洗
        let mut lines = Vec::new();
        for &b in chunk {
            if b == b'\n' {
                while self.line_buf.ends_with(&[b'\r']) {
                    self.line_buf.pop();
                }
                let raw_line = String::from_utf8_lossy(&self.line_buf).to_string();
                self.line_buf.clear();
                if let Some(cleaned) = sanitize_log_line(&raw_line) {
                    lines.push(cleaned);
                }
            } else {
                self.line_buf.push(b);
                if self.line_buf.len() >= 4096 {
                    let raw_line = String::from_utf8_lossy(&self.line_buf).to_string();
                    self.line_buf.clear();
                    if let Some(cleaned) = sanitize_log_line(&raw_line) {
                        lines.push(cleaned);
                    }
                }
            }
        }

        (status_notice, lines)
    }

    /// 检查行缓冲区是否需要因空闲超时而刷出（例如提示符无换行符，或者停顿时间超过阈值）
    pub fn check_flush_timeout(&mut self) -> Option<String> {
        if self.line_buf.is_empty() || self.in_alt_screen {
            return None;
        }

        let elapsed = self.last_recv_time.elapsed();
        let raw_text = String::from_utf8_lossy(&self.line_buf);
        let is_prompt = is_prompt_like(&raw_text);

        // 如果是终端提示符：空闲 150ms 即可刷出让用户和 AI 看到当前提示符
        // 如果是普通字符（如敲打中的指令）：等待 1200ms 以上空闲才刷出，绝不在用户敲键打字过程中拆散单字
        let should_flush = if is_prompt {
            elapsed >= Duration::from_millis(150)
        } else {
            elapsed >= Duration::from_millis(1200)
        };

        if should_flush {
            while self.line_buf.ends_with(&[b'\r']) {
                self.line_buf.pop();
            }
            let raw_line = String::from_utf8_lossy(&self.line_buf).to_string();
            self.line_buf.clear();
            sanitize_log_line(&raw_line)
        } else {
            None
        }
    }
}

/// 判断当前行文本是否类似于控制台交互提示符
pub fn is_prompt_like(raw: &str) -> bool {
    let plain = strip_ansi_codes(raw);
    let t = plain.trim();
    if t.is_empty() {
        return false;
    }

    // 常见提示符结尾标志
    if t.ends_with('#')
        || t.ends_with('$')
        || t.ends_with('>')
        || t.ends_with('%')
        || t.ends_with(':')
        || t.ends_with('?')
    {
        return true;
    }

    false
}

/// 清洗单行终端日志：剔除非 SGR 的光标移动转义码、vi 空行填充符、空白行
pub fn sanitize_log_line(raw: &str) -> Option<String> {
    let mut cleaned_bytes: Vec<u8> = Vec::with_capacity(raw.len());
    let bytes = raw.as_bytes();
    let mut i = 0;

    while i < bytes.len() {
        if bytes[i] == 0x1b {
            // ESC
            let esc_start = i;
            i += 1;
            if i < bytes.len() {
                if bytes[i] == b'[' {
                    // CSI sequence: ESC [ ...
                    i += 1;
                    let mut csi_end = false;
                    while i < bytes.len() {
                        let b = bytes[i];
                        i += 1;
                        if (0x40..=0x7E).contains(&b) {
                            csi_end = true;
                            // 如果是 'm'，这是 SGR 颜色/样式代码，保留在输出中以便保留色彩
                            if b == b'm' {
                                cleaned_bytes.extend_from_slice(&bytes[esc_start..i]);
                            }
                            // 其他 CSI 代码（如光标定位 'H', 清屏 'J', 滚动 'r' 等）直接忽略过滤
                            break;
                        }
                    }
                    if !csi_end {
                        // 未闭合则放弃
                    }
                } else if bytes[i] == b']' {
                    // OSC sequence: ESC ] ... (BEL 或 ESC \)
                    i += 1;
                    while i < bytes.len() {
                        if bytes[i] == 0x07 {
                            i += 1;
                            break;
                        } else if bytes[i] == 0x1b && i + 1 < bytes.len() && bytes[i + 1] == b'\\' {
                            i += 2;
                            break;
                        }
                        i += 1;
                    }
                } else {
                    // 2 字节简单转义：ESC x
                    i += 1;
                }
            }
        } else if bytes[i] == 0x08 || bytes[i] == 0x7F {
            // 退格符 Backspace：按完整 UTF-8 字符擦除（避免从中间切断多字节字符）
            while let Some(b) = cleaned_bytes.pop() {
                if (b & 0xC0) != 0x80 {
                    break;
                }
            }
            i += 1;
        } else if bytes[i] < 0x20 && bytes[i] != b'\t' && bytes[i] != b' ' {
            // 过滤不可见控制符 (如 BEL, NUL 等)
            i += 1;
        } else {
            cleaned_bytes.push(bytes[i]);
            i += 1;
        }
    }

    let cleaned = String::from_utf8_lossy(&cleaned_bytes).to_string();

    // 计算纯文本（去掉可能保留的 SGR 颜色码）以检查有效性
    let plain = strip_ansi_codes(&cleaned);
    let trimmed_plain = plain.trim();

    // 1. 过滤完全为空或纯空白行（避免日志流出现只有时间戳的空白条目）
    if trimmed_plain.is_empty() {
        return None;
    }

    // 2. 过滤 vi 等文本编辑器的空白行标志（如 "~", "~~~", "~  ~"）
    if trimmed_plain.chars().all(|c| c == '~' || c.is_whitespace()) {
        return None;
    }

    // 3. 去除 vi 报错或行首残留的多个波浪号（例如 "~~~~~'/config/' is not a regular file" -> "'/config/' is not a regular file"）
    let result = if trimmed_plain.starts_with("~~") {
        let trimmed_leading = trimmed_plain.trim_start_matches('~').trim();
        if trimmed_leading.is_empty() {
            return None;
        }
        trimmed_leading.to_string()
    } else {
        cleaned.trim().to_string()
    };

    Some(result)
}

/// 纯文本提取函数：去除所有 ANSI CSI 和 OSC 转义序列（完整保留 UTF-8 多字节字符）
pub fn strip_ansi_codes(input: &str) -> String {
    let mut out_bytes = Vec::with_capacity(input.len());
    let bytes = input.as_bytes();
    let mut i = 0;

    while i < bytes.len() {
        if bytes[i] == 0x1b {
            i += 1;
            if i < bytes.len() {
                if bytes[i] == b'[' {
                    i += 1;
                    while i < bytes.len() {
                        let b = bytes[i];
                        i += 1;
                        if (0x40..=0x7E).contains(&b) {
                            break;
                        }
                    }
                } else if bytes[i] == b']' {
                    i += 1;
                    while i < bytes.len() {
                        if bytes[i] == 0x07 {
                            i += 1;
                            break;
                        } else if bytes[i] == 0x1b && i + 1 < bytes.len() && bytes[i + 1] == b'\\' {
                            i += 2;
                            break;
                        }
                        i += 1;
                    }
                } else {
                    i += 1;
                }
            }
        } else if bytes[i] >= 0x20 || bytes[i] == b'\t' || bytes[i] == b'\n' || bytes[i] == b'\r' {
            out_bytes.push(bytes[i]);
            i += 1;
        } else {
            i += 1;
        }
    }

    String::from_utf8_lossy(&out_bytes).into_owned()
}

/// 判断行文本是否看起来像控制台交互提示符 (如 root@host:~#, / #, ~, $, >, =>)
pub fn is_shell_prompt(line: &str) -> bool {
    let t = line.trim();
    if t.is_empty() {
        return false;
    }
    if t == "#" || t == "$" || t == ">" || t == "%" {
        return true;
    }
    if t.ends_with('#') || t.ends_with('$') || t.ends_with('>') || t.ends_with('%') {
        if t.contains('@')
            || t.contains('/')
            || t.contains('~')
            || t.contains(':')
            || t.contains(']')
            || t.starts_with('(')
            || t.starts_with('=')
        {
            return true;
        }
    }
    false
}

/// 专为大模型优化：对串口执行返回的原始文本进行清洗，剥离回显、ANSI颜色码与尾部提示符，最大化节约 Token
pub fn clean_command_output(
    raw: &str,
    command: &str,
    clean_ansi: bool,
    strip_echo: bool,
    strip_prompt: bool,
) -> String {
    // 1. 去除 ANSI 控制字符
    let text = if clean_ansi {
        strip_ansi_codes(raw)
    } else {
        raw.to_string()
    };

    // 2. 统一将 \r\n, \r 归一化为 \n
    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");

    let lines: Vec<&str> = normalized.split('\n').collect();
    let mut kept_lines: Vec<&str> = Vec::with_capacity(lines.len());

    let cmd_trimmed = command.trim();
    let mut echo_skipped = !strip_echo;

    for (idx, line) in lines.iter().enumerate() {
        let t = line.trim();

        // 剥离第一行输入回显
        if !echo_skipped {
            if t == cmd_trimmed || t.starts_with(cmd_trimmed) {
                echo_skipped = true;
                continue;
            }
        }

        // 剥离最后一行命令提示符
        if strip_prompt && idx == lines.len() - 1 && is_shell_prompt(t) {
            continue;
        }

        kept_lines.push(*line);
    }

    // 再次检查最后一行是否为 prompt
    if strip_prompt {
        while let Some(last) = kept_lines.last() {
            if is_shell_prompt(last.trim()) {
                kept_lines.pop();
            } else {
                break;
            }
        }
    }

    // 去除首尾的多余空行
    while let Some(first) = kept_lines.first() {
        if first.trim().is_empty() {
            kept_lines.remove(0);
        } else {
            break;
        }
    }
    while let Some(last) = kept_lines.last() {
        if last.trim().is_empty() {
            kept_lines.pop();
        } else {
            break;
        }
    }

    kept_lines.join("\n")
}

fn contains_subslice(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_clean_command_output() {
        let raw = "ls -la\r\n\x1b[01;34mbin\x1b[0m\r\n\x1b[01;34metc\x1b[0m\r\n/ # ";
        let cleaned = clean_command_output(raw, "ls -la", true, true, true);
        assert_eq!(cleaned, "bin\netc");
    }

    #[test]
    fn test_sanitize_clean_line() {
        let line = "[Kernel] CPU0: core temp=42.1C";
        assert_eq!(sanitize_log_line(line), Some(line.to_string()));
    }

    #[test]
    fn test_sanitize_empty_and_whitespace() {
        assert_eq!(sanitize_log_line(""), None);
        assert_eq!(sanitize_log_line("   \r\n"), None);
        assert_eq!(sanitize_log_line("\x1b[2J"), None);
    }

    #[test]
    fn test_sanitize_vi_tildes() {
        assert_eq!(sanitize_log_line("~"), None);
        assert_eq!(sanitize_log_line("~~~~~"), None);
        assert_eq!(sanitize_log_line("~   ~"), None);
        assert_eq!(
            sanitize_log_line("~~~~~'/config/' is not a regular file"),
            Some("'/config/' is not a regular file".to_string())
        );
    }

    #[test]
    fn test_is_prompt_like() {
        assert!(is_prompt_like("root@OpenWrt:~# "));
        assert!(is_prompt_like("user@ubuntu:~$ "));
        assert!(is_prompt_like("msh /> "));
        assert!(is_prompt_like("login: "));
        assert!(!is_prompt_like("v"));
        assert!(!is_prompt_like("vi"));
        assert!(!is_prompt_like("vi /config"));
    }

    #[test]
    fn test_strip_ansi_codes_utf8_chinese() {
        let raw = "\x1b[32m系统启动成功\x1b[0m：温度=42℃";
        assert_eq!(strip_ansi_codes(raw), "系统启动成功：温度=42℃");
    }

    #[test]
    fn test_clean_command_output_chinese() {
        let raw = "echo 你好世界\r\n\x1b[01;34m你好世界\x1b[0m\r\n\x1b[01;32m测试通过\x1b[0m\r\n/ # ";
        let cleaned = clean_command_output(raw, "echo 你好世界", true, true, true);
        assert_eq!(cleaned, "你好世界\n测试通过");
    }

    #[test]
    fn test_sanitize_backspace_utf8() {
        let raw = "你好中\x08文";
        assert_eq!(sanitize_log_line(raw), Some("你好文".to_string()));
    }

    #[test]
    fn test_alt_screen_toggle_no_stale_retrigger() {
        let mut proc = TerminalStreamProcessor::new();
        let (notice_enter, lines_enter) = proc.process_chunk(b"\x1b[?1049h");
        assert!(notice_enter.is_some());
        assert!(lines_enter.is_empty());

        // 处于 alt screen 期间普通数据不产生日志行，也不会误退出
        let (notice_mid, lines_mid) = proc.process_chunk(b"top output\n");
        assert!(notice_mid.is_none());
        assert!(lines_mid.is_empty());

        let (notice_exit, _) = proc.process_chunk(b"\x1b[?1049l");
        assert!(notice_exit.is_some());

        // 退出后普通数据不应被残留的 enter 序列再次拉回 alt screen
        let (notice_after, lines_after) = proc.process_chunk(b"hello world\n");
        assert!(notice_after.is_none());
        assert_eq!(lines_after, vec!["hello world".to_string()]);
    }
}
