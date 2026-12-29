use crate::models::{MessageSource, PortCommand, PortInfo, SerialEvent};
use chrono::Local;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Weak};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::{broadcast, mpsc, watch, RwLock};
use tokio_serial::SerialPortBuilderExt;

#[derive(Clone, Debug)]
pub struct PortBacklog {
    chunks: VecDeque<String>,
    total_bytes: usize,
    max_bytes: usize,
}

impl PortBacklog {
    pub fn new(max_bytes: usize) -> Self {
        Self {
            chunks: VecDeque::new(),
            total_bytes: 0,
            max_bytes,
        }
    }

    pub fn push(&mut self, text: String) {
        self.total_bytes += text.len();
        self.chunks.push_back(text);
        while self.total_bytes > self.max_bytes && !self.chunks.is_empty() {
            if let Some(front) = self.chunks.pop_front() {
                self.total_bytes = self.total_bytes.saturating_sub(front.len());
            }
        }
    }

    pub fn get_all(&self) -> String {
        let mut out = String::with_capacity(self.total_bytes);
        for c in &self.chunks {
            out.push_str(c);
        }
        out
    }

    pub fn get_tail(&self, max_bytes: usize) -> String {
        if self.total_bytes <= max_bytes {
            return self.get_all();
        }
        let mut remaining = max_bytes;
        let mut tail_slices: Vec<&str> = Vec::new();
        for c in self.chunks.iter().rev() {
            if remaining == 0 {
                break;
            }
            if c.len() <= remaining {
                tail_slices.push(c.as_str());
                remaining -= c.len();
            } else {
                let mut start = c.len() - remaining;
                while start < c.len() && !c.is_char_boundary(start) {
                    start += 1;
                }
                if start < c.len() {
                    tail_slices.push(&c[start..]);
                }
                break;
            }
        }
        let total_len: usize = tail_slices.iter().map(|s| s.len()).sum();
        let mut out = String::with_capacity(total_len);
        for s in tail_slices.into_iter().rev() {
            out.push_str(s);
        }
        out
    }

    pub fn clear(&mut self) {
        self.chunks.clear();
        self.total_bytes = 0;
    }
}

#[allow(dead_code)]
pub struct PortHandle {
    pub port_name: String,
    pub is_mock: bool,
    pub baud_rate: u32,
    pub tx_sender: mpsc::Sender<PortCommand>,
    pub cancel_tx: Arc<watch::Sender<bool>>,
    pub ssh_host: Option<String>,
    pub ssh_port: Option<u16>,
    pub ssh_username: Option<String>,
}

pub struct PortManager {
    ports: Arc<RwLock<HashMap<String, PortHandle>>>,
    opening_ports: Arc<RwLock<HashSet<String>>>,
    reconnect_tasks: Arc<RwLock<HashMap<String, Arc<watch::Sender<bool>>>>>,
    ports_version_tx: watch::Sender<u64>,
    global_broadcast: broadcast::Sender<SerialEvent>,
    ring_buffer: Arc<RwLock<VecDeque<SerialEvent>>>,
    max_history: usize,
    counter: Arc<AtomicU64>,
    terminal_backlogs: Arc<RwLock<HashMap<String, PortBacklog>>>,
    exec_mutexes: Arc<RwLock<HashMap<String, Arc<tokio::sync::Mutex<()>>>>>,
    config_lock: Arc<tokio::sync::Mutex<()>>,
}

impl PortManager {
    pub fn new(max_history: usize) -> Self {
        let (tx, _rx) = broadcast::channel(4096);
        let (ports_version_tx, _ports_version_rx) = watch::channel(0u64);
        Self {
            ports: Arc::new(RwLock::new(HashMap::new())),
            opening_ports: Arc::new(RwLock::new(HashSet::new())),
            reconnect_tasks: Arc::new(RwLock::new(HashMap::new())),
            ports_version_tx,
            global_broadcast: tx,
            ring_buffer: Arc::new(RwLock::new(VecDeque::with_capacity(max_history))),
            max_history,
            counter: Arc::new(AtomicU64::new(1)),
            terminal_backlogs: Arc::new(RwLock::new(HashMap::new())),
            exec_mutexes: Arc::new(RwLock::new(HashMap::new())),
            config_lock: Arc::new(tokio::sync::Mutex::new(())),
        }
    }

    /// 判定串口读写错误是否为硬件断开/句柄失效等致命错误（覆盖 Windows 常见驱动错误码）
    pub fn is_fatal_serial_error(e: &std::io::Error) -> bool {
        if matches!(
            e.kind(),
            std::io::ErrorKind::NotFound
                | std::io::ErrorKind::BrokenPipe
                | std::io::ErrorKind::PermissionDenied
                | std::io::ErrorKind::UnexpectedEof
                | std::io::ErrorKind::ConnectionReset
                | std::io::ErrorKind::ConnectionAborted
        ) {
            return true;
        }
        matches!(
            e.raw_os_error(),
            Some(2 | 5 | 6 | 22 | 31 | 116 | 170 | 433 | 995 | 1167)
        )
    }

    async fn cancel_reconnect(&self, port_name: &str) {
        if let Some(tx) = self.reconnect_tasks.write().await.remove(port_name) {
            let _ = tx.send(true);
        }
    }

    async fn cancel_all_reconnects(&self) {
        let mut map = self.reconnect_tasks.write().await;
        for (_, tx) in map.drain() {
            let _ = tx.send(true);
        }
    }

    /// 在物理串口意外断开/热拔出后启动后台自动重连任务（每 2s 探测一次）
    pub fn schedule_serial_reconnect(self: &Arc<Self>, port_name: String, baud_rate: u32) {
        let pm = self.clone();
        tokio::spawn(async move {
            let (stop_tx, mut stop_rx) = watch::channel(false);
            let stop_tx = Arc::new(stop_tx);
            {
                let mut map = pm.reconnect_tasks.write().await;
                if let Some(prev) = map.insert(port_name.clone(), stop_tx.clone()) {
                    let _ = prev.send(true);
                }
            }

            loop {
                tokio::select! {
                    changed = stop_rx.changed() => {
                        if changed.is_err() || *stop_rx.borrow() {
                            break;
                        }
                    }
                    _ = tokio::time::sleep(tokio::time::Duration::from_secs(2)) => {}
                }

                if *stop_rx.borrow() {
                    break;
                }

                if pm.ports.read().await.contains_key(&port_name) {
                    break;
                }

                let check_name = port_name.clone();
                let present = tokio::task::spawn_blocking(move || {
                    serialport::available_ports()
                        .map(|list| list.iter().any(|p| p.port_name == check_name))
                        .unwrap_or(false)
                })
                .await
                .unwrap_or(false);

                if !present {
                    continue;
                }

                if *stop_rx.borrow() {
                    break;
                }

                match pm.open_port_internal(port_name.clone(), baud_rate, false, false).await {
                    Ok(()) => {
                        Self::push_event(
                            &pm.counter,
                            &pm.ring_buffer,
                            &pm.global_broadcast,
                            pm.max_history,
                            &pm.terminal_backlogs,
                            &port_name,
                            MessageSource::System,
                            format!("✅ 串口 {} 已自动重连 ({})", port_name, baud_rate),
                        )
                        .await;
                        break;
                    }
                    Err(e) => {
                        eprintln!("[Serial] 自动重连 {} 暂未成功: {}", port_name, e);
                    }
                }
            }

            let mut map = pm.reconnect_tasks.write().await;
            if let Some(cur) = map.get(&port_name) {
                if Arc::ptr_eq(cur, &stop_tx) {
                    map.remove(&port_name);
                }
            }
        });
    }

    pub fn subscribe_ports_changed(&self) -> watch::Receiver<u64> {
        self.ports_version_tx.subscribe()
    }

    pub fn notify_ports_changed(&self) {
        Self::notify_ports_changed_tx(&self.ports_version_tx);
    }

    pub fn notify_ports_changed_tx(tx: &watch::Sender<u64>) {
        tx.send_modify(|v| *v = v.wrapping_add(1));
    }

    /// 获取指定端口的终端历史回放数据 (ANSI 原始流)
    pub async fn get_terminal_backlog(&self, port_id: &str) -> Option<String> {
        let map = self.terminal_backlogs.read().await;
        map.get(port_id).map(|b| b.get_all())
    }

    /// 获取所有处于开启状态端口的终端历史回放数据 (尾部截断版，避免建连全量推爆 WebView)
    pub async fn get_all_terminal_backlogs_tail(&self, max_bytes_per_port: usize) -> HashMap<String, String> {
        let map = self.terminal_backlogs.read().await;
        let mut res = HashMap::with_capacity(map.len());
        for (k, v) in map.iter() {
            let data = v.get_tail(max_bytes_per_port);
            if !data.is_empty() {
                res.insert(k.clone(), data);
            }
        }
        res
    }

    /// 获取所有处于开启状态端口的终端历史回放数据
    #[allow(dead_code)]
    pub async fn get_all_terminal_backlogs(&self) -> HashMap<String, String> {
        let map = self.terminal_backlogs.read().await;
        let mut res = HashMap::with_capacity(map.len());
        for (k, v) in map.iter() {
            let data = v.get_all();
            if !data.is_empty() {
                res.insert(k.clone(), data);
            }
        }
        res
    }

    /// 优雅关闭所有活跃连接（不修改 config.json，确保下次启动时能恢复已开启设备）
    pub async fn shutdown_all_ports(&self) {
        self.cancel_all_reconnects().await;
        let mut ports = self.ports.write().await;
        for (_, handle) in ports.drain() {
            let _ = handle.cancel_tx.send(true);
        }
        drop(ports);
        self.notify_ports_changed();
    }

    /// 清空指定端口的终端回放缓存（若 port_id 为 ALL 则清空所有端口）
    pub async fn clear_terminal_backlog(&self, port_id: &str) {
        let mut map = self.terminal_backlogs.write().await;
        if port_id == "ALL" {
            for (_, b) in map.iter_mut() {
                b.clear();
            }
        } else if let Some(b) = map.get_mut(port_id) {
            b.clear();
        }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<SerialEvent> {
        self.global_broadcast.subscribe()
    }

    /// 全局统一配置文件路径 (根据开发调试工作区与打包运行自动归一)
    pub fn config_path() -> std::path::PathBuf {
        crate::path_utils::get_config_path()
    }
    /// 终端历史回放环形缓冲池上限（默认 32 MB，可保存数十万行终端历史，电脑内存零压力）
    pub const DEFAULT_BACKLOG_MAX_BYTES: usize = 32 * 1024 * 1024;

    /// 从统一 config.json 读取完整配置
    pub async fn read_config() -> crate::models::AppConfig {
        let path = Self::config_path();
        if let Ok(content) = tokio::fs::read_to_string(&path).await {
            if let Ok(cfg) = serde_json::from_str::<crate::models::AppConfig>(&content) {
                return cfg;
            }
        }
        crate::models::AppConfig::default()
    }

    /// 从统一 config.json 读取已保存的 SSH 凭据
    #[allow(dead_code)]
    pub async fn read_existing_ssh_config() -> Vec<crate::models::SavedSshConfig> {
        Self::read_config().await.ssh_sessions
    }

    /// 持久化配置到统一 config.json（先写临时文件再原子重命名，防并发写损）
    pub async fn save_config(&self, config: &crate::models::AppConfig) -> Result<(), String> {
        let path = Self::config_path();
        let json = serde_json::to_string_pretty(config)
            .map_err(|e| format!("序列化配置失败: {}", e))?;
        let tmp_path = path.with_extension("json.tmp");
        if tokio::fs::write(&tmp_path, &json).await.is_ok() {
            if tokio::fs::rename(&tmp_path, &path).await.is_ok() {
                return Ok(());
            }
            let _ = tokio::fs::remove_file(&tmp_path).await;
        }
        tokio::fs::write(&path, json)
            .await
            .map_err(|e| format!("写入配置文件 {} 失败: {}", path.display(), e))?;
        Ok(())
    }

    pub fn default_quick_commands() -> Vec<crate::models::QuickCommandItem> {
        vec![
            crate::models::QuickCommandItem { id: "qc_1".into(), label: "ps".into(), cmd: "ps".into(), auto_enter: true, is_hex: false },
            crate::models::QuickCommandItem { id: "qc_2".into(), label: "top".into(), cmd: "top".into(), auto_enter: true, is_hex: false },
            crate::models::QuickCommandItem { id: "qc_3".into(), label: "dmesg".into(), cmd: "dmesg | tail -n 25".into(), auto_enter: true, is_hex: false },
            crate::models::QuickCommandItem { id: "qc_4".into(), label: "ifconfig".into(), cmd: "ifconfig".into(), auto_enter: true, is_hex: false },
            crate::models::QuickCommandItem { id: "qc_5".into(), label: "free".into(), cmd: "free -m".into(), auto_enter: true, is_hex: false },
            crate::models::QuickCommandItem { id: "qc_6".into(), label: "reboot".into(), cmd: "reboot".into(), auto_enter: true, is_hex: false },
            crate::models::QuickCommandItem { id: "qc_7".into(), label: "HEX探测".into(), cmd: "55 AA 01 00 00 A2".into(), auto_enter: false, is_hex: true },
        ]
    }

    /// 获取快捷指令列表（优先从 config.json 读取，若为空则返回默认并写入初始配置）
    pub async fn get_quick_commands(&self) -> Vec<crate::models::QuickCommandItem> {
        let _cfg_guard = self.config_lock.lock().await;
        let cfg = Self::read_config().await;
        if !cfg.quick_commands.is_empty() {
            cfg.quick_commands
        } else {
            let defaults = Self::default_quick_commands();
            let mut updated_cfg = cfg;
            updated_cfg.quick_commands = defaults.clone();
            let _ = self.save_config(&updated_cfg).await;
            defaults
        }
    }

    /// 保存快捷指令到 config.json
    pub async fn save_quick_commands(&self, cmds: Vec<crate::models::QuickCommandItem>) -> Result<(), String> {
        let _cfg_guard = self.config_lock.lock().await;
        let mut cfg = Self::read_config().await;
        cfg.quick_commands = cmds;
        self.save_config(&cfg).await
    }

    /// 添加候选设备/会话到配置池（默认处于未连接状态 enabled = false）
    pub async fn add_candidate(&self, req: crate::models::AddCandidateRequest) -> Result<(), String> {
        let _cfg_guard = self.config_lock.lock().await;
        let mut cfg = Self::read_config().await;
        if req.is_ssh == Some(true) {
            let host = req.host.ok_or_else(|| "SSH 主机 IP 不能为空".to_string())?;
            let port = req.port.unwrap_or(22);
            let username = req.username.unwrap_or_else(|| "root".to_string());
            let alias = req.port_name.unwrap_or_else(|| format!("SSH:{}", host));
            if let Some(existing) = cfg.ssh_sessions.iter_mut().find(|s| s.host == host || s.alias.as_deref() == Some(&alias)) {
                existing.port = port;
                existing.username = username;
                if req.password.is_some() {
                    existing.password = req.password;
                }
            } else {
                cfg.ssh_sessions.push(crate::models::SavedSshConfig {
                    alias: Some(alias),
                    host,
                    port,
                    username,
                    password: req.password,
                    enabled: false,
                });
            }
        } else {
            let port_name = req.port_name.ok_or_else(|| "串口名不能为空".to_string())?;
            let baud_rate = req.baud_rate.unwrap_or(115200);
            let is_mock = req.is_mock.unwrap_or(false);
            if let Some(existing) = cfg.ports.iter_mut().find(|p| p.port_name == port_name) {
                existing.baud_rate = baud_rate;
                existing.is_mock = is_mock;
            } else {
                cfg.ports.push(crate::models::SavedPortConfig {
                    port_name,
                    baud_rate,
                    is_mock,
                    enabled: false,
                });
            }
        }
        let res = self.save_config(&cfg).await;
        if res.is_ok() {
            self.notify_ports_changed();
        }
        res
    }

    /// 从设备池彻底移除设备
    pub async fn remove_candidate(&self, port_name: &str) -> Result<(), String> {
        self.cancel_reconnect(port_name).await;
        // 如果当前处于打开状态，先关闭它
        let _ = self.close_port(port_name).await;

        let _cfg_guard = self.config_lock.lock().await;
        let mut cfg = Self::read_config().await;
        let was_mock = port_name == "COM1_SOC"
            || port_name == "COM2_MCU"
            || cfg.ports.iter().any(|p| p.port_name == port_name && p.is_mock);
        if was_mock {
            cfg.auto_mock = false;
        }
        cfg.ports.retain(|p| p.port_name != port_name);
        cfg.ssh_sessions.retain(|s| {
            s.alias.as_deref() != Some(port_name) && format!("SSH:{}", s.host) != port_name
        });
        let res = self.save_config(&cfg).await;
        if res.is_ok() {
            self.notify_ports_changed();
        }
        res
    }

    /// 启动时加载保存的配置并并发自动重连已保存设备（单个驱动卡顿不再阻塞其他串口或 SSH）
    pub async fn load_saved_config_and_connect(self: &Arc<Self>) {
        let path = Self::config_path();
        if path.exists() {
            let cfg = Self::read_config().await;
            println!("[Config] 发现历史持久化配置 {} (auto_mock={}, 已存硬件端口={})", path.display(), cfg.auto_mock, cfg.ports.len());

            // 1. 如果历史配置中开启了模拟串口，则并发开启模拟串口
            if cfg.auto_mock {
                println!("[Config] 恢复模拟演示串口 COM1_SOC & COM2_MCU...");
                let pm1 = self.clone();
                tokio::spawn(async move {
                    let _ = pm1.open_port("COM1_SOC".to_string(), 115200, true).await;
                });
                let pm2 = self.clone();
                tokio::spawn(async move {
                    let _ = pm2.open_port("COM2_MCU".to_string(), 115200, true).await;
                });
            }

            // 2. 并发自动恢复已保存且 enabled == true 的真实硬件串口
            for p in cfg.ports {
                if p.enabled && !p.is_mock {
                    let pm = self.clone();
                    tokio::spawn(async move {
                        println!("[Config] 自动重连硬件串口 {} @ {}...", p.port_name, p.baud_rate);
                        if let Err(e) = pm.open_port(p.port_name.clone(), p.baud_rate, false).await {
                            eprintln!("[Config] 提示: 硬件串口 {} 暂未接入或已被占用 ({})", p.port_name, e);
                        }
                    });
                }
            }

            // 3. 并发自动恢复已保存且 enabled == true 的 SSH 会话
            for s in cfg.ssh_sessions {
                if s.enabled {
                    let pm = self.clone();
                    tokio::spawn(async move {
                        println!("[Config] 自动重连 SSH 会话 {}@{}:{}...", s.username, s.host, s.port);
                        if let Err(e) = pm.open_ssh_port(s.alias, s.host.clone(), s.port, s.username, s.password).await {
                            eprintln!("[Config] 提示: SSH {} 暂无法连接 ({})", s.host, e);
                        }
                    });
                }
            }
            return;
        }

        // 首次运行 (从未保存过配置): 初始化两个演示用模拟串口，并创建初始 config.json
        println!("[Config] 首次运行，初始化开箱模拟演示串口...");
        let _ = self.open_port("COM1_SOC".to_string(), 115200, true).await;
        let _ = self.open_port("COM2_MCU".to_string(), 115200, true).await;
        let initial_cfg = crate::models::AppConfig {
            auto_mock: true,
            ports: vec![],
            ssh_sessions: vec![],
            quick_commands: Self::default_quick_commands(),
        };
        let _ = self.save_config(&initial_cfg).await;
    }

    /// 将字节切片转换为标准大写空格分隔的十六进制字符串（如 "55 AA 01 02"）
    pub fn bytes_to_hex(bytes: &[u8]) -> String {
        let mut s = String::with_capacity(bytes.len() * 3);
        for (i, &b) in bytes.iter().enumerate() {
            if i > 0 {
                s.push(' ');
            }
            use std::fmt::Write;
            let _ = write!(s, "{:02X}", b);
        }
        s
    }

    /// 解析用户输入的 HEX 字符串，支持各类常见格式：
    /// - 空格分隔: "55 AA 01 02"
    /// - 0x 前缀: "0x55 0xAA 0x01 0x02"
    /// - 逗号/分号: "55, AA, 01, 02"
    /// - 连续字符: "55AA0102"
    pub fn parse_hex_string(input: &str) -> Result<Vec<u8>, String> {
        let clean = input.trim();
        if clean.is_empty() {
            return Ok(Vec::new());
        }

        let tokens: Vec<&str> = clean
            .split(|c: char| c.is_whitespace() || c == ',' || c == ';')
            .filter(|s| !s.is_empty())
            .collect();

        let mut result = Vec::new();
        if tokens.len() > 1 || (tokens.len() == 1 && (tokens[0].starts_with("0x") || tokens[0].starts_with("0X"))) {
            for token in tokens {
                let t = token.strip_prefix("0x").or_else(|| token.strip_prefix("0X")).unwrap_or(token);
                if t.is_empty() {
                    continue;
                }
                if t.len() == 1 {
                    let byte = u8::from_str_radix(t, 16).map_err(|e| format!("无效的十六进制字符 '{}': {}", t, e))?;
                    result.push(byte);
                } else if t.len() % 2 == 0 {
                    for i in (0..t.len()).step_by(2) {
                        let byte = u8::from_str_radix(&t[i..i+2], 16).map_err(|e| format!("无效的十六进制字符 '{}': {}", &t[i..i+2], e))?;
                        result.push(byte);
                    }
                } else {
                    let padded = format!("0{}", t);
                    for i in (0..padded.len()).step_by(2) {
                        let byte = u8::from_str_radix(&padded[i..i+2], 16).map_err(|e| format!("无效的十六进制字符 '{}': {}", &padded[i..i+2], e))?;
                        result.push(byte);
                    }
                }
            }
        } else {
            let t = tokens[0];
            let t_clean: String = t.chars().filter(|c| !c.is_whitespace()).collect();
            let s = if t_clean.len() % 2 != 0 {
                format!("0{}", t_clean)
            } else {
                t_clean
            };
            for i in (0..s.len()).step_by(2) {
                let byte = u8::from_str_radix(&s[i..i+2], 16).map_err(|e| format!("无效的十六进制字符 '{}': {}", &s[i..i+2], e))?;
                result.push(byte);
            }
        }

        Ok(result)
    }

    pub async fn push_event(
        counter: &AtomicU64,
        ring_buffer: &RwLock<VecDeque<SerialEvent>>,
        broadcast_tx: &broadcast::Sender<SerialEvent>,
        max_history: usize,
        terminal_backlogs: &RwLock<HashMap<String, PortBacklog>>,
        port_id: &str,
        source: MessageSource,
        text: String,
    ) {
        Self::push_event_with_hex(
            counter,
            ring_buffer,
            broadcast_tx,
            max_history,
            terminal_backlogs,
            port_id,
            source,
            text,
            None,
        )
        .await;
    }

    pub async fn push_event_with_hex(
        counter: &AtomicU64,
        ring_buffer: &RwLock<VecDeque<SerialEvent>>,
        broadcast_tx: &broadcast::Sender<SerialEvent>,
        max_history: usize,
        terminal_backlogs: &RwLock<HashMap<String, PortBacklog>>,
        port_id: &str,
        source: MessageSource,
        text: String,
        hex: Option<String>,
    ) {
        let now = Local::now();
        // 过滤串口偶发杂波中的 \x0e (ASCII 14 Shift Out)，防止 VT100 终端被误锁在 DEC 制表符模式 (英文字母变横线/丁字符号)
        let filtered_text = if source == MessageSource::DeviceRaw {
            text.replace('\x0e', "")
        } else {
            text
        };

        let event = SerialEvent {
            id: counter.fetch_add(1, Ordering::Relaxed),
            port_id: port_id.to_string(),
            timestamp_ms: now.timestamp_millis(),
            time_str: now.format("%H:%M:%S%.3f").to_string(),
            source: source.clone(),
            text: filtered_text.clone(),
            hex,
        };

        if source == MessageSource::DeviceRaw {
            // 存入对应端口的终端回放环形缓冲区（上限 32MB 原始 ANSI 文本，可保存数十万行终端历史）
            let mut map = terminal_backlogs.write().await;
            let backlog = map
                .entry(port_id.to_string())
                .or_insert_with(|| PortBacklog::new(Self::DEFAULT_BACKLOG_MAX_BYTES));
            backlog.push(filtered_text);
        } else {
            let mut buf = ring_buffer.write().await;
            if buf.len() >= max_history {
                buf.pop_front();
            }
            buf.push_back(event.clone());
        }

        // 广播给所有活跃客户端（忽略无接收者错误）
        let _ = broadcast_tx.send(event);
    }

    /// 批量写入事件：在单次写锁中完成所有日志的历史入队与广播，大幅降低高频刷屏时的锁竞争与时间格式化开销
    pub async fn push_events_batch(
        counter: &AtomicU64,
        ring_buffer: &RwLock<VecDeque<SerialEvent>>,
        broadcast_tx: &broadcast::Sender<SerialEvent>,
        max_history: usize,
        port_id: &str,
        source: MessageSource,
        lines: Vec<String>,
    ) {
        if lines.is_empty() {
            return;
        }

        let now = Local::now();
        let timestamp_ms = now.timestamp_millis();
        let time_str = now.format("%H:%M:%S%.3f").to_string();

        let mut events = Vec::with_capacity(lines.len());
        for text in lines {
            events.push(SerialEvent {
                id: counter.fetch_add(1, Ordering::Relaxed),
                port_id: port_id.to_string(),
                timestamp_ms,
                time_str: time_str.clone(),
                source: source.clone(),
                text,
                hex: None,
            });
        }

        if source != MessageSource::DeviceRaw {
            let mut buf = ring_buffer.write().await;
            for ev in &events {
                if buf.len() >= max_history {
                    buf.pop_front();
                }
                buf.push_back(ev.clone());
            }
        }

        for ev in events {
            let _ = broadcast_tx.send(ev);
        }
    }

    /// 扫描物理串口和当前打开的端口
    pub async fn list_ports(&self) -> Vec<PortInfo> {
        let active_ports = self.ports.read().await;
        let cfg = Self::read_config().await;
        let mut result = Vec::new();

        // 1. 获取物理硬件可用端口
        if let Ok(available) = serialport::available_ports() {
            for p in available {
                let is_open = active_ports.contains_key(&p.port_name);
                let saved_cfg = cfg.ports.iter().find(|cp| cp.port_name == p.port_name);
                let is_candidate = is_open || saved_cfg.is_some();
                let baud = active_ports
                    .get(&p.port_name)
                    .map(|h| h.baud_rate)
                    .or_else(|| saved_cfg.map(|cp| cp.baud_rate))
                    .unwrap_or(115200);
                let is_mock = active_ports
                    .get(&p.port_name)
                    .map(|h| h.is_mock)
                    .unwrap_or(false);

                let desc = match &p.port_type {
                    serialport::SerialPortType::UsbPort(info) => {
                        let mfg = info.manufacturer.as_deref().unwrap_or("USB");
                        let prod = info.product.as_deref().unwrap_or("Serial Adapter");
                        format!("{} - {} [VID:{:04x} PID:{:04x}]", mfg, prod, info.vid, info.pid)
                    }
                    serialport::SerialPortType::PciPort => "PCI 原生串口设备".to_string(),
                    serialport::SerialPortType::BluetoothPort => "蓝牙串口设备".to_string(),
                    serialport::SerialPortType::Unknown => "系统标准串口".to_string(),
                };

                result.push(PortInfo {
                    port_name: p.port_name.clone(),
                    is_open,
                    baud_rate: baud,
                    is_mock,
                    description: desc,
                    is_candidate,
                    ssh_host: None,
                    ssh_port: None,
                    ssh_username: None,
                });
            }
        }

        // 2. 补齐虚拟/测试端口与 SSH 远程连接（不在物理串口枚举列表中）
        for (name, handle) in active_ports.iter() {
            if !result.iter().any(|p| &p.port_name == name) {
                let desc = if handle.ssh_host.is_some() || name.starts_with("SSH") {
                    format!("SSH Remote Terminal (Port {})", handle.baud_rate)
                } else if handle.is_mock {
                    "Virtual AI Simulation Port".to_string()
                } else {
                    "Active Custom Port".to_string()
                };
                result.push(PortInfo {
                    port_name: name.clone(),
                    is_open: true,
                    baud_rate: handle.baud_rate,
                    is_mock: handle.is_mock,
                    description: desc,
                    is_candidate: true,
                    ssh_host: handle.ssh_host.clone(),
                    ssh_port: handle.ssh_port,
                    ssh_username: handle.ssh_username.clone(),
                });
            }
        }

        // 3. 补齐 config.json 中保存但未开启 (离线/未连接) 的候选端口与 SSH 会话
        for p in cfg.ports {
            if !result.iter().any(|r| r.port_name == p.port_name) {
                result.push(PortInfo {
                    port_name: p.port_name,
                    is_open: false,
                    baud_rate: p.baud_rate,
                    is_mock: p.is_mock,
                    description: "已配置的候选串口 (未连接)".to_string(),
                    is_candidate: true,
                    ssh_host: None,
                    ssh_port: None,
                    ssh_username: None,
                });
            }
        }
        for s in cfg.ssh_sessions {
            let alias = s.alias.unwrap_or_else(|| format!("SSH:{}", s.host));
            if !result.iter().any(|r| r.port_name == alias) {
                result.push(PortInfo {
                    port_name: alias.clone(),
                    is_open: false,
                    baud_rate: s.port as u32,
                    is_mock: false,
                    description: format!("SSH 会话 {}@{}:{} (未连接)", s.username, s.host, s.port),
                    is_candidate: true,
                    ssh_host: Some(s.host),
                    ssh_port: Some(s.port),
                    ssh_username: Some(s.username),
                });
            }
        }

        result
    }

    /// 打开指定端口（真实硬件或模拟端口，带防重入保护）
    pub async fn open_port(
        self: &Arc<Self>,
        port_name: String,
        baud_rate: u32,
        is_mock: bool,
    ) -> Result<(), String> {
        self.cancel_reconnect(&port_name).await;
        self.open_port_internal(port_name, baud_rate, is_mock, true).await
    }

    async fn open_port_internal(
        self: &Arc<Self>,
        port_name: String,
        baud_rate: u32,
        is_mock: bool,
        persist_config: bool,
    ) -> Result<(), String> {
        {
            let ports = self.ports.read().await;
            if ports.contains_key(&port_name) {
                return Err(format!("端口 {} 已处于开启状态", port_name));
            }
        }
        {
            let mut opening = self.opening_ports.write().await;
            if !opening.insert(port_name.clone()) {
                return Err(format!("端口 {} 正在连接中，请稍候", port_name));
            }
        }

        let res: Result<(), String> = async {
            let (tx_sender, rx_receiver) = mpsc::channel::<PortCommand>(256);
            let (cancel_tx, cancel_rx) = watch::channel(false);
            let cancel_tx = Arc::new(cancel_tx);

            if is_mock {
                // 启动虚拟模拟端口协程
                Self::spawn_mock_worker(
                    port_name.clone(),
                    rx_receiver,
                    cancel_rx,
                    self.counter.clone(),
                    self.ring_buffer.clone(),
                    self.global_broadcast.clone(),
                    self.max_history,
                    self.terminal_backlogs.clone(),
                );
            } else {
                // 启动真实硬件串口协程（独立读任务 + 断线自动重连）
                Self::spawn_hardware_worker(
                    Arc::downgrade(self),
                    port_name.clone(),
                    baud_rate,
                    rx_receiver,
                    cancel_tx.clone(),
                    cancel_rx,
                    self.ports.clone(),
                    self.ports_version_tx.clone(),
                    self.counter.clone(),
                    self.ring_buffer.clone(),
                    self.global_broadcast.clone(),
                    self.max_history,
                    self.terminal_backlogs.clone(),
                )
                .await?;
            }

            {
                let mut ports = self.ports.write().await;
                if ports.contains_key(&port_name) {
                    let _ = cancel_tx.send(true);
                    return Err(format!("端口 {} 已处于开启状态", port_name));
                }
                ports.insert(
                    port_name.clone(),
                    PortHandle {
                        port_name: port_name.clone(),
                        is_mock,
                        baud_rate,
                        tx_sender,
                        cancel_tx,
                        ssh_host: None,
                        ssh_port: None,
                        ssh_username: None,
                    },
                );
            }

            self.notify_ports_changed();

            // 发送系统提示
            let counter = self.counter.clone();
            let ring = self.ring_buffer.clone();
            let bcast = self.global_broadcast.clone();
            let backlogs = self.terminal_backlogs.clone();
            let max_h = self.max_history;
            let port_clone = port_name.clone();
            tokio::spawn(async move {
                Self::push_event(
                    &counter,
                    &ring,
                    &bcast,
                    max_h,
                    &backlogs,
                    &port_clone,
                    MessageSource::System,
                    format!("端口 {} 已成功打开 (波特率: {})", port_clone, baud_rate),
                )
                .await;
            });

            if persist_config {
                let _cfg_guard = self.config_lock.lock().await;
                let mut cfg = Self::read_config().await;
                if let Some(existing) = cfg.ports.iter_mut().find(|p| p.port_name == port_name) {
                    existing.enabled = true;
                    existing.baud_rate = baud_rate;
                    existing.is_mock = is_mock;
                } else {
                    cfg.ports.push(crate::models::SavedPortConfig {
                        port_name: port_name.clone(),
                        baud_rate,
                        is_mock,
                        enabled: true,
                    });
                }
                let _ = self.save_config(&cfg).await;
            }

            Ok(())
        }
        .await;

        self.opening_ports.write().await.remove(&port_name);
        res
    }

    /// 打开 SSH 远程终端端口（带防重入保护）
    pub async fn open_ssh_port(
        &self,
        name: Option<String>,
        host: String,
        port: u16,
        username: String,
        password: Option<String>,
    ) -> Result<String, String> {
        let port_name = name
            .map(|n| n.trim().to_string())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| format!("SSH:{}", host));

        {
            let ports = self.ports.read().await;
            if ports.contains_key(&port_name) {
                return Err(format!("连接或端口 {} 已处于开启状态", port_name));
            }
        }
        {
            let mut opening = self.opening_ports.write().await;
            if !opening.insert(port_name.clone()) {
                return Err(format!("SSH 会话 {} 正在连接中，请稍候", port_name));
            }
        }

        let res: Result<String, String> = async {
            let (tx_sender, rx_receiver) = mpsc::channel::<PortCommand>(256);
            let (cancel_tx, cancel_rx) = watch::channel(false);
            let cancel_tx = Arc::new(cancel_tx);

            // 如果未传入密码，自动从已存配置查找之前保存的密码（不持有全局 ports 写锁）
            let final_password = if password.as_deref().map(|s| !s.is_empty()).unwrap_or(false) {
                password
            } else {
                let cfg = Self::read_config().await;
                cfg.ssh_sessions
                    .iter()
                    .find(|s| s.host == host || s.alias.as_deref() == Some(&port_name))
                    .and_then(|s| s.password.clone())
            };

            // 启动 SSH 客户端协程（网络连接与握手期间不持有任何锁，避免拖死整个服务）
            crate::ssh_worker::spawn_ssh_worker(
                port_name.clone(),
                host.clone(),
                port,
                username.clone(),
                final_password.clone(),
                rx_receiver,
                cancel_tx.clone(),
                cancel_rx,
                self.ports.clone(),
                self.ports_version_tx.clone(),
                self.counter.clone(),
                self.ring_buffer.clone(),
                self.global_broadcast.clone(),
                self.max_history,
                self.terminal_backlogs.clone(),
            )
            .await?;

            {
                let mut ports = self.ports.write().await;
                if ports.contains_key(&port_name) {
                    let _ = cancel_tx.send(true);
                    return Err(format!("连接或端口 {} 已处于开启状态", port_name));
                }
                ports.insert(
                    port_name.clone(),
                    PortHandle {
                        port_name: port_name.clone(),
                        is_mock: false,
                        baud_rate: port as u32,
                        tx_sender,
                        cancel_tx,
                        ssh_host: Some(host.clone()),
                        ssh_port: Some(port),
                        ssh_username: Some(username.clone()),
                    },
                );
            }

            self.notify_ports_changed();

            // 记录 SSH 会话至持久化配置并标记 enabled = true
            let _cfg_guard = self.config_lock.lock().await;
            let mut cfg = Self::read_config().await;
            if let Some(existing) = cfg.ssh_sessions.iter_mut().find(|s| s.host == host || s.alias.as_deref() == Some(&port_name)) {
                existing.alias = Some(port_name.clone());
                existing.port = port;
                existing.username = username.clone();
                if final_password.is_some() {
                    existing.password = final_password;
                }
                existing.enabled = true;
            } else {
                cfg.ssh_sessions.push(crate::models::SavedSshConfig {
                    alias: Some(port_name.clone()),
                    host,
                    port,
                    username,
                    password: final_password,
                    enabled: true,
                });
            }
            let _ = self.save_config(&cfg).await;

            Ok(port_name.clone())
        }
        .await;

        self.opening_ports.write().await.remove(&port_name);
        res
    }

    /// 关闭端口
    pub async fn close_port(&self, port_name: &str) -> Result<(), String> {
        self.cancel_reconnect(port_name).await;
        let removed_handle = {
            let mut ports = self.ports.write().await;
            ports.remove(port_name)
        };

        let was_mock_handle = removed_handle.as_ref().map(|h| h.is_mock).unwrap_or(false);
        if let Some(handle) = removed_handle {
            let _ = handle.cancel_tx.send(true);
            let counter = self.counter.clone();
            let ring = self.ring_buffer.clone();
            let bcast = self.global_broadcast.clone();
            let backlogs = self.terminal_backlogs.clone();
            let max_h = self.max_history;
            let p_name = port_name.to_string();

            tokio::spawn(async move {
                Self::push_event(
                    &counter,
                    &ring,
                    &bcast,
                    max_h,
                    &backlogs,
                    &p_name,
                    MessageSource::System,
                    format!("端口 {} 已关闭", p_name),
                )
                .await;
            });
        }

        // 更新持久化配置中的 enabled = false，保留设备在候选池中！
        let _cfg_guard = self.config_lock.lock().await;
        let mut cfg = Self::read_config().await;
        let is_mock_port = was_mock_handle
            || port_name == "COM1_SOC"
            || port_name == "COM2_MCU"
            || cfg.ports.iter().any(|p| p.port_name == port_name && p.is_mock);
        if is_mock_port {
            cfg.auto_mock = false;
        }
        if let Some(p) = cfg.ports.iter_mut().find(|p| p.port_name == port_name) {
            p.enabled = false;
        }
        if let Some(s) = cfg.ssh_sessions.iter_mut().find(|s| s.alias.as_deref() == Some(port_name) || format!("SSH:{}", s.host) == port_name) {
            s.enabled = false;
        }
        let _ = self.save_config(&cfg).await;
        drop(_cfg_guard);
        self.notify_ports_changed();
        Ok(())
    }

    /// 向指定端口发送指令（并自动向所有客户端全网广播回显）
    pub async fn send_command(
        &self,
        port_id: &str,
        command: String,
        source: MessageSource,
    ) -> Result<(), String> {
        self.send_command_ext(port_id, command, source, false).await
    }

    /// 向指定端口发送指令（支持普通文本按行发送与原始十六进制二进制发送，并全网广播回显）
    pub async fn send_command_ext(
        &self,
        port_id: &str,
        command: String,
        source: MessageSource,
        is_hex: bool,
    ) -> Result<(), String> {
        let ports = self.ports.read().await;
        let handle = ports
            .get(port_id)
            .ok_or_else(|| format!("端口 {} 未处于开启状态", port_id))?;

        if is_hex {
            let bytes = Self::parse_hex_string(&command)?;
            if bytes.is_empty() {
                return Ok(());
            }
            let formatted_hex = Self::bytes_to_hex(&bytes);

            // 1. 发送原始二进制字节流给设备（不加换行符，原样写入）
            handle
                .tx_sender
                .send(PortCommand::Raw(bytes))
                .await
                .map_err(|e| format!("发送 HEX 指令失败: {}", e))?;

            // 2. 全网广播 HEX 指令回显（携带精准 hex 字段）
            Self::push_event_with_hex(
                &self.counter,
                &self.ring_buffer,
                &self.global_broadcast,
                self.max_history,
                &self.terminal_backlogs,
                port_id,
                source,
                format!("[HEX TX] {}", formatted_hex),
                Some(formatted_hex),
            )
            .await;
        } else {
            // 1. 投递到端口写队列
            handle
                .tx_sender
                .send(PortCommand::Line(command.clone()))
                .await
                .map_err(|e| format!("发送指令失败: {}", e))?;

            // 2. 全网广播指令回显（让所有人及 AI 都清楚谁发了什么指令）
            Self::push_event(
                &self.counter,
                &self.ring_buffer,
                &self.global_broadcast,
                self.max_history,
                &self.terminal_backlogs,
                port_id,
                source,
                command,
            )
            .await;
        }

        Ok(())
    }

    /// 向指定端口发送原始字节流（供 xterm 终端按键即时响应，如 Tab, Ctrl+C, vi 方向键）
    pub async fn send_raw(&self, port_id: &str, data: Vec<u8>) -> Result<(), String> {
        let ports = self.ports.read().await;
        let handle = ports
            .get(port_id)
            .ok_or_else(|| format!("端口 {} 未处于开启状态", port_id))?;

        handle
            .tx_sender
            .send(PortCommand::Raw(data))
            .await
            .map_err(|e| format!("发送按键流失败: {}", e))?;

        Ok(())
    }

    /// 向指定端口同步终端窗口尺寸（仅 SSH 会话实际转发 PTY window_change）
    pub async fn resize_port(&self, port_id: &str, cols: u32, rows: u32) -> Result<(), String> {
        if cols == 0 || rows == 0 {
            return Ok(());
        }
        let sender = {
            let ports = self.ports.read().await;
            ports.get(port_id).map(|h| h.tx_sender.clone())
        };
        if let Some(tx) = sender {
            let _ = tx.send(PortCommand::Resize { cols, rows }).await;
        }
        Ok(())
    }

    /// 一键重连指定串口或 SSH 会话（彻底释放旧句柄并等待驱动清理后重新打开）
    pub async fn reopen_port(self: &Arc<Self>, port_name: &str) -> Result<(), String> {
        self.cancel_reconnect(port_name).await;

        // 1. 若当前仍持有句柄，先记录参数并立即取消释放（不改写 config.json 中的 enabled）
        let prev = {
            let mut ports = self.ports.write().await;
            ports.remove(port_name).map(|h| {
                let _ = h.cancel_tx.send(true);
                (h.is_mock, h.baud_rate, h.ssh_host, h.ssh_port, h.ssh_username)
            })
        };
        if prev.is_some() {
            self.notify_ports_changed();
            tokio::time::sleep(tokio::time::Duration::from_millis(180)).await;
        }

        // 2. 若之前是 SSH 或配置中存在对应 SSH，走 SSH 重连；否则走串口重连
        if let Some((_, _, Some(host), port, username)) = prev {
            self.open_ssh_port(
                Some(port_name.to_string()),
                host,
                port.unwrap_or(22),
                username.unwrap_or_else(|| "root".to_string()),
                None,
            )
            .await?;
            return Ok(());
        }

        if let Some((is_mock, baud_rate, None, _, _)) = prev {
            return self.open_port(port_name.to_string(), baud_rate, is_mock).await;
        }

        let cfg = Self::read_config().await;
        if let Some(s) = cfg.ssh_sessions.into_iter().find(|s| {
            s.alias.as_deref() == Some(port_name) || format!("SSH:{}", s.host) == port_name
        }) {
            self.open_ssh_port(Some(port_name.to_string()), s.host, s.port, s.username, s.password)
                .await?;
            return Ok(());
        }

        if let Some(p) = cfg.ports.into_iter().find(|p| p.port_name == port_name) {
            return self.open_port(p.port_name, p.baud_rate, p.is_mock).await;
        }

        self.open_port(port_name.to_string(), 115200, false).await
    }

    /// 供外部 AI Agent / LLM 调用的同步阻塞执行指令通道
    /// 自动监测 Shell 提示符或数据静默窗口，过滤 ANSI 颜色码、命令输入回显与尾部提示符，最大化节约 Token
    pub async fn exec_command(
        &self,
        req: crate::models::ExecCommandRequest,
    ) -> Result<crate::models::ExecCommandResponse, String> {
        // 1. 检查目标端口是否已开启
        {
            let ports = self.ports.read().await;
            if !ports.contains_key(&req.port_id) {
                return Err(format!("目标端口或会话 {} 未处于开启状态", req.port_id));
            }
        }

        // 2. 获取该端口专属的命令执行互斥锁，确保同一端口并发命令有序串行化
        let port_mutex = {
            let mut map = self.exec_mutexes.write().await;
            map.entry(req.port_id.clone())
                .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(())))
                .clone()
        };
        let _guard = port_mutex.lock().await;

        // 3. 在发送指令前订阅全局广播流
        let mut broadcast_rx = self.global_broadcast.subscribe();

        // 4. 以 AI 身份 (MessageSource::AiTx) 发送指令，网页前端 xterm 将高亮显示 [AI指令]
        let start_time = tokio::time::Instant::now();
        self.send_command(&req.port_id, req.command.clone(), MessageSource::AiTx)
            .await?;

        // 5. 持续捕获设备返回的输出，直到识别到提示符、或输出静默、或达到超时/输出上限
        const MAX_EXEC_OUTPUT_BYTES: usize = 512 * 1024;
        let timeout_duration = tokio::time::Duration::from_millis(req.timeout_ms);
        let silence_duration = tokio::time::Duration::from_millis(req.wait_silence_ms);

        let mut accumulated_raw = String::new();
        let mut received_bytes = false;
        let mut completed_by_prompt = false;
        let mut truncated = false;

        let silence_sleep = tokio::time::sleep(silence_duration);
        tokio::pin!(silence_sleep);

        let total_timeout = tokio::time::sleep(timeout_duration);
        tokio::pin!(total_timeout);

        loop {
            tokio::select! {
                event_res = broadcast_rx.recv() => {
                    match event_res {
                        Ok(event) => {
                            if event.port_id == req.port_id && event.source == MessageSource::DeviceRaw {
                                accumulated_raw.push_str(&event.text);
                                received_bytes = true;

                                if accumulated_raw.len() >= MAX_EXEC_OUTPUT_BYTES {
                                    truncated = true;
                                    break;
                                }

                                // 设备吐出了新字节，重置静默计时器
                                silence_sleep.as_mut().reset(tokio::time::Instant::now() + silence_duration);

                                // 提取最后一行检查是否已出现终端提示符
                                let last_line = accumulated_raw
                                    .rsplit(|c| c == '\n' || c == '\r')
                                    .next()
                                    .unwrap_or(&accumulated_raw);
                                let plain_last = crate::terminal_filter::strip_ansi_codes(last_line);
                                let trimmed_last = plain_last.trim();

                                let is_matched = if let Some(ref pat) = req.prompt_pattern {
                                    trimmed_last.contains(pat)
                                } else {
                                    crate::terminal_filter::is_shell_prompt(trimmed_last)
                                };

                                if is_matched {
                                    completed_by_prompt = true;
                                    break;
                                }
                            }
                        }
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                            // 广播队列过载跳帧，继续读取
                        }
                        Err(_) => {
                            break;
                        }
                    }
                }
                _ = &mut silence_sleep, if received_bytes => {
                    // 设备已产生过输出，且连续 wait_silence_ms 毫秒无新数据 -> 判定命令执行完毕
                    break;
                }
                _ = &mut total_timeout => {
                    // 触发硬超时保护
                    break;
                }
            }
        }

        let duration_ms = start_time.elapsed().as_millis() as u64;

        // 6. 对原始输出进行清洗（剥离 ANSI 颜色码、命令输入回显、末尾提示符），为大模型节约 Token
        let final_output = if req.clean_output {
            crate::terminal_filter::clean_command_output(
                &accumulated_raw,
                &req.command,
                true,
                req.strip_echo,
                req.strip_prompt,
            )
        } else {
            accumulated_raw
        };

        let status = if completed_by_prompt || (received_bytes && !truncated && duration_ms < req.timeout_ms) {
            "completed".to_string()
        } else {
            "timeout".to_string()
        };
        let is_ok = status == "completed";
        let message = if truncated {
            Some(format!("输出达到上限 ({} 字节) 已截断", MAX_EXEC_OUTPUT_BYTES))
        } else if !is_ok {
            Some("命令执行超时，未收到完整响应".to_string())
        } else {
            None
        };

        Ok(crate::models::ExecCommandResponse {
            success: is_ok,
            port_id: req.port_id,
            command: req.command,
            output: final_output,
            duration_ms,
            status,
            message,
        })
    }

    /// 获取历史日志
    pub async fn get_history(
        &self,
        ports: Option<Vec<String>>,
        tail: usize,
    ) -> Vec<SerialEvent> {
        let buf = self.ring_buffer.read().await;
        let iter = buf.iter().filter(|e| {
            if let Some(ref p_list) = ports {
                p_list.contains(&e.port_id)
            } else {
                true
            }
        });

        let mut collected: Vec<SerialEvent> = iter.cloned().collect();
        if collected.len() > tail {
            let start = collected.len() - tail;
            collected.split_off(start)
        } else {
            collected
        }
    }

    /// 模拟 AI 对当前日志进行智能诊断
    pub async fn ai_diagnose(&self, target_port: Option<String>) -> Result<String, String> {
        let filter = target_port.clone().map(|p| vec![p]);
        let recent_logs = self.get_history(filter, 40).await;

        let port_label = target_port.as_deref().unwrap_or("全局订阅端口");
        if recent_logs.is_empty() {
            let msg = format!("AI 诊断报告 ({}): 当前尚无足够日志记录，等待设备上报数据...", port_label);
            Self::push_event(
                &self.counter,
                &self.ring_buffer,
                &self.global_broadcast,
                self.max_history,
                &self.terminal_backlogs,
                target_port.as_deref().unwrap_or("SYSTEM"),
                MessageSource::AiInsight,
                msg.clone(),
            )
            .await;
            return Ok(msg);
        }

        // 提取日志特征
        let error_count = recent_logs
            .iter()
            .filter(|l| {
                let low = l.text.to_lowercase();
                low.contains("err") || low.contains("fail") || low.contains("panic") || low.contains("warn")
            })
            .count();

        let total = recent_logs.len();
        let analysis_text = if error_count > 0 {
            format!(
                "🚨 [AI 异常预警] 分析了 {} 最近 {} 条日志，检测到 {} 处潜在异常或警告关键字。\n建议：1. 检查物理外设供电与连线；2. 发送 `status` 或 `dmesg -T` 进一步抓取崩溃现场。",
                port_label, total, error_count
            )
        } else {
            format!(
                "✅ [AI 状态评估] 分析了 {} 最近 {} 条日志，通信时序平稳，无崩溃与超时迹象。\n当前数据流吞吐正常，硬件心跳保活正常。",
                port_label, total
            )
        };

        Self::push_event(
            &self.counter,
            &self.ring_buffer,
            &self.global_broadcast,
            self.max_history,
            &self.terminal_backlogs,
            target_port.as_deref().unwrap_or("AI"),
            MessageSource::AiInsight,
            analysis_text.clone(),
        )
        .await;

        Ok(analysis_text)
    }

    // 启动物理硬件串口 Worker（独立读任务避免 select 取消 ReadFile 造成假死 + 致命错误即时释放并自动重连）
    async fn spawn_hardware_worker(
        weak_pm: Weak<PortManager>,
        port_name: String,
        baud_rate: u32,
        mut tx_rx: mpsc::Receiver<PortCommand>,
        cancel_tx: Arc<watch::Sender<bool>>,
        mut cancel_rx: watch::Receiver<bool>,
        ports: Arc<RwLock<HashMap<String, PortHandle>>>,
        ports_version_tx: watch::Sender<u64>,
        counter: Arc<AtomicU64>,
        ring_buffer: Arc<RwLock<VecDeque<SerialEvent>>>,
        broadcast_tx: broadcast::Sender<SerialEvent>,
        max_history: usize,
        terminal_backlogs: Arc<RwLock<HashMap<String, PortBacklog>>>,
    ) -> Result<(), String> {
        // 将可能阻塞的 Windows 驱动打开动作放入 spawn_blocking，防止卡住 Tokio 异步工作线程
        let rt_handle = tokio::runtime::Handle::current();
        let port_name_open = port_name.clone();
        let port = tokio::task::spawn_blocking(move || {
            let _enter = rt_handle.enter();
            tokio_serial::new(&port_name_open, baud_rate)
                .data_bits(tokio_serial::DataBits::Eight)
                .parity(tokio_serial::Parity::None)
                .stop_bits(tokio_serial::StopBits::One)
                .flow_control(tokio_serial::FlowControl::None)
                .open_native_async()
        })
        .await
        .map_err(|e| format!("打开串口 {} 线程异常: {}", port_name, e))?
        .map_err(|e| format!("打开串口 {} 失败: {}", port_name, e))?;

        #[cfg(windows)]
        let probe_handle = {
            use std::os::windows::io::AsRawHandle;
            match win_serial_probe::duplicate_probe_handle(port.as_raw_handle()) {
                Ok(h) => Some(Arc::new(h)),
                Err(e) => {
                    eprintln!("[Serial] 复制串口 {} 探活句柄失败，降级为无探活模式: {}", port_name, e);
                    None
                }
            }
        };

        tokio::spawn(async move {
            let (worker_stop_tx, worker_stop_rx) = watch::channel(false);
            let (probe_err_tx, mut probe_err_rx) = mpsc::channel::<String>(1);
            #[cfg(windows)]
            let probe_task = if let Some(probe_h) = probe_handle {
                let probe_port_name = port_name.clone();
                let mut stop_rx = worker_stop_rx;
                Some(tokio::spawn(async move {
                    let mut interval = tokio::time::interval(tokio::time::Duration::from_secs(2));
                    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
                    // 先消耗掉 interval 的立即首次触发，使第一次探活在 +2s 后执行
                    interval.tick().await;
                    let mut consecutive_failures = 0u32;

                    loop {
                        tokio::select! {
                            changed = stop_rx.changed() => {
                                if changed.is_err() || *stop_rx.borrow() {
                                    break;
                                }
                            }
                            _ = interval.tick() => {}
                        }
                        if *stop_rx.borrow() {
                            break;
                        }

                        let h_clone = probe_h.clone();
                        let mut blocking = tokio::task::spawn_blocking(move || {
                            win_serial_probe::clear_comm_error(&h_clone)
                        });

                        tokio::select! {
                            changed = stop_rx.changed() => {
                                if changed.is_err() || *stop_rx.borrow() {
                                    win_serial_probe::cancel_io_ex(&probe_h);
                                    let _ = tokio::time::timeout(tokio::time::Duration::from_millis(200), &mut blocking).await;
                                    break;
                                }
                            }
                            _ = tokio::time::sleep(tokio::time::Duration::from_secs(3)) => {
                                win_serial_probe::cancel_io_ex(&probe_h);
                                let _ = tokio::time::timeout(tokio::time::Duration::from_millis(200), &mut blocking).await;
                                eprintln!("[Serial] {} ClearCommError 探活超时 (>3s 无响应)", probe_port_name);
                                let _ = probe_err_tx
                                    .send("串口驱动探活超时 (>3s 无响应)".to_string())
                                    .await;
                                break;
                            }
                            res = &mut blocking => {
                                match res {
                                    Ok(Ok(comm_errors)) => {
                                        consecutive_failures = 0;
                                        if comm_errors != 0 {
                                            eprintln!(
                                                "[Serial] {} ClearCommError 自动清除线路错误标志: {}",
                                                probe_port_name,
                                                win_serial_probe::format_comm_errors(comm_errors)
                                            );
                                        }
                                    }
                                    Ok(Err(io_err)) => {
                                        consecutive_failures += 1;
                                        let fatal = Self::is_fatal_serial_error(&io_err) || consecutive_failures >= 2;
                                        eprintln!(
                                            "[Serial] {} ClearCommError 失败 (fatal={}, count={}): {}",
                                            probe_port_name, fatal, consecutive_failures, io_err
                                        );
                                        if fatal {
                                            let _ = probe_err_tx
                                                .send(format!("串口状态探活失败: {}", io_err))
                                                .await;
                                            break;
                                        }
                                    }
                                    Err(join_err) => {
                                        eprintln!("[Serial] {} 探活线程异常: {}", probe_port_name, join_err);
                                        break;
                                    }
                                }
                            }
                        }
                    }
                }))
            } else {
                drop(probe_err_tx);
                None
            };
            #[cfg(windows)]
            let mut probe_enabled = probe_task.is_some();
            #[cfg(not(windows))]
            let mut probe_enabled = {
                drop(worker_stop_rx);
                drop(probe_err_tx);
                false
            };

            let (mut reader, mut writer) = tokio::io::split(port);
            let (chunk_tx, mut chunk_rx) = mpsc::channel::<Result<Vec<u8>, std::io::Error>>(64);

            // 独立读任务：防止 50ms flush_timer 反复 cancel Windows overlapped ReadFile 引发驱动僵尸卡死
            let read_port_name = port_name.clone();
            let read_task = tokio::spawn(async move {
                let mut read_buf = [0u8; 4096];
                let mut consecutive_zeros = 0u32;
                let mut consecutive_errors = 0u32;
                loop {
                    match reader.read(&mut read_buf).await {
                        Ok(0) => {
                            consecutive_zeros += 1;
                            if consecutive_zeros >= 10 {
                                let _ = chunk_tx
                                    .send(Err(std::io::Error::new(
                                        std::io::ErrorKind::UnexpectedEof,
                                        "设备持续返回空读取 (EOF)",
                                    )))
                                    .await;
                                break;
                            }
                            tokio::time::sleep(tokio::time::Duration::from_millis(20)).await;
                        }
                        Ok(n) => {
                            consecutive_zeros = 0;
                            consecutive_errors = 0;
                            if chunk_tx.send(Ok(read_buf[..n].to_vec())).await.is_err() {
                                break;
                            }
                        }
                        Err(e) => {
                            consecutive_errors += 1;
                            let fatal = Self::is_fatal_serial_error(&e) || consecutive_errors >= 5;
                            eprintln!(
                                "[Serial] 读取 {} 异常 (fatal={}, count={}): {}",
                                read_port_name, fatal, consecutive_errors, e
                            );
                            if fatal {
                                let _ = chunk_tx.send(Err(e)).await;
                                break;
                            }
                            tokio::time::sleep(tokio::time::Duration::from_millis(40)).await;
                        }
                    }
                }
            });

            let mut stream_proc = crate::terminal_filter::TerminalStreamProcessor::new();
            let mut flush_timer = tokio::time::interval(tokio::time::Duration::from_millis(50));
            let mut unexpected_disconnect: Option<String> = None;

            loop {
                if *cancel_rx.borrow() {
                    break;
                }
                tokio::select! {
                    changed = cancel_rx.changed() => {
                        if changed.is_err() || *cancel_rx.borrow() {
                            break;
                        }
                    }
                    maybe_chunk = chunk_rx.recv() => {
                        match maybe_chunk {
                            Some(Ok(chunk)) => {
                                let hex_str = Self::bytes_to_hex(&chunk);

                                // 1. 广播原始字节块给 xterm.js 实时交互终端
                                let raw_text = String::from_utf8_lossy(&chunk).to_string();
                                Self::push_event_with_hex(
                                    &counter,
                                    &ring_buffer,
                                    &broadcast_tx,
                                    max_history,
                                    &terminal_backlogs,
                                    &port_name,
                                    MessageSource::DeviceRaw,
                                    raw_text,
                                    Some(hex_str),
                                ).await;

                                // 2. 经过智能终端流处理器
                                let (status_notice, lines_batch) = stream_proc.process_chunk(&chunk);

                                if let Some(notice) = status_notice {
                                    Self::push_event(
                                        &counter,
                                        &ring_buffer,
                                        &broadcast_tx,
                                        max_history,
                                        &terminal_backlogs,
                                        &port_name,
                                        MessageSource::System,
                                        notice,
                                    ).await;
                                }

                                if !lines_batch.is_empty() {
                                    Self::push_events_batch(
                                        &counter,
                                        &ring_buffer,
                                        &broadcast_tx,
                                        max_history,
                                        &port_name,
                                        MessageSource::DeviceRx,
                                        lines_batch,
                                    ).await;
                                }
                            }
                            Some(Err(e)) => {
                                unexpected_disconnect = Some(format!("{}", e));
                                break;
                            }
                            None => {
                                unexpected_disconnect = Some("读取协程已退出".to_string());
                                break;
                            }
                        }
                    }
                    probe_res = probe_err_rx.recv(), if probe_enabled => {
                        match probe_res {
                            Some(probe_reason) => {
                                unexpected_disconnect = Some(probe_reason);
                                break;
                            }
                            None => {
                                probe_enabled = false;
                            }
                        }
                    }
                    _ = flush_timer.tick() => {
                        if let Some(flushed_line) = stream_proc.check_flush_timeout() {
                            Self::push_event(
                                &counter,
                                &ring_buffer,
                                &broadcast_tx,
                                max_history,
                                &terminal_backlogs,
                                &port_name,
                                MessageSource::DeviceRx,
                                flushed_line,
                            ).await;
                        }
                    }
                    cmd = tx_rx.recv() => {
                        match cmd {
                            Some(PortCommand::Line(c)) => {
                                let mut payload = c.into_bytes();
                                if !payload.ends_with(b"\n") {
                                    payload.push(b'\n');
                                }
                                if let Err(e) = writer.write_all(&payload).await {
                                    eprintln!("写入串口 {} 错误: {}", port_name, e);
                                    if Self::is_fatal_serial_error(&e) {
                                        unexpected_disconnect = Some(format!("写入失败: {}", e));
                                        break;
                                    }
                                }
                            }
                            Some(PortCommand::Raw(bytes)) => {
                                if let Err(e) = writer.write_all(&bytes).await {
                                    eprintln!("写入串口 {} 原始按键流错误: {}", port_name, e);
                                    if Self::is_fatal_serial_error(&e) {
                                        unexpected_disconnect = Some(format!("写入失败: {}", e));
                                        break;
                                    }
                                }
                            }
                            Some(PortCommand::Resize { .. }) => {}
                            None => break,
                        }
                    }
                }
            }

            // 通知探活任务退出并等待回收（防止悬空句柄探测）
            let _ = worker_stop_tx.send(true);
            #[cfg(windows)]
            if let Some(pt) = probe_task {
                let _ = tokio::time::timeout(tokio::time::Duration::from_millis(300), pt).await;
            }

            // 立即终止读任务，确保读写半句柄全部释放，归还系统 COM 口
            read_task.abort();
            drop(writer);
            let _ = read_task.await;

            // 协程退出时自动清理活跃端口句柄（仅匹配当前 cancel 令牌）并通知前端
            let mut removed = false;
            {
                let mut map = ports.write().await;
                if let Some(entry) = map.get(&port_name) {
                    if Arc::ptr_eq(&entry.cancel_tx, &cancel_tx) {
                        map.remove(&port_name);
                        removed = true;
                    }
                }
            }
            if removed {
                Self::notify_ports_changed_tx(&ports_version_tx);
            }

            if let Some(reason) = unexpected_disconnect {
                if !*cancel_rx.borrow() {
                    Self::push_event(
                        &counter,
                        &ring_buffer,
                        &broadcast_tx,
                        max_history,
                        &terminal_backlogs,
                        &port_name,
                        MessageSource::System,
                        format!("⚠️ 串口 {} 通信中断 ({})，已释放句柄并启动自动重连...", port_name, reason),
                    )
                    .await;
                    if let Some(pm) = weak_pm.upgrade() {
                        pm.schedule_serial_reconnect(port_name, baud_rate);
                    }
                }
            }
        });

        Ok(())
    }

    // 启动模拟/虚拟串口 Worker（极方便开发与免硬件演示）
    fn spawn_mock_worker(
        port_name: String,
        mut tx_rx: mpsc::Receiver<PortCommand>,
        mut cancel_rx: watch::Receiver<bool>,
        counter: Arc<AtomicU64>,
        ring_buffer: Arc<RwLock<VecDeque<SerialEvent>>>,
        broadcast_tx: broadcast::Sender<SerialEvent>,
        max_history: usize,
        terminal_backlogs: Arc<RwLock<HashMap<String, PortBacklog>>>,
    ) {
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(tokio::time::Duration::from_millis(1500));
            let mut tick = 0u64;

            loop {
                if *cancel_rx.borrow() {
                    break;
                }
                tokio::select! {
                    changed = cancel_rx.changed() => {
                        if changed.is_err() || *cancel_rx.borrow() {
                            break;
                        }
                    }
                    _ = interval.tick() => {
                        tick += 1;
                        let mock_line = match port_name.as_str() {
                            "COM1" | "COM1_SOC" => {
                                match tick % 5 {
                                    0 => "[Kernel] CPU0: core temp=42.1C, load=0.12".to_string(),
                                    1 => "[App] IPC poll request sent to MCU".to_string(),
                                    2 => "[Network] Eth0 link up 1000Mbps, IP=192.168.1.100".to_string(),
                                    3 => "[Storage] Syncing cache to flash storage... OK".to_string(),
                                    _ => "[Heartbeat] System uptime: 1042s, memory free: 64%".to_string(),
                                }
                            }
                            "COM2" | "COM2_MCU" => {
                                match tick % 5 {
                                    0 => "[Sensor] I2C IMU: ax=0.02, ay=-0.01, az=0.98 g".to_string(),
                                    1 => "[Power] Battery voltage: 4.12V, current: 85mA".to_string(),
                                    2 => "[CAN] Recv CAN-ID:0x180, Data:[01, 2F, 88, 00]".to_string(),
                                    3 => "[ADC] Ambient light sensor reading: 340 Lux".to_string(),
                                    _ => "[Watchdog] WDT ping OK, tick count: 20489".to_string(),
                                }
                            }
                            _ => {
                                format!("[Dev] Simulated stream from {} (seq={})", port_name, tick)
                            }
                        };

                        // 广播原始块 (携带十六进制 hex 字符串)
                        let mock_raw = format!("{}\r\n", mock_line);
                        let hex_str = Self::bytes_to_hex(mock_raw.as_bytes());
                        Self::push_event_with_hex(
                            &counter,
                            &ring_buffer,
                            &broadcast_tx,
                            max_history,
                            &terminal_backlogs,
                            &port_name,
                            MessageSource::DeviceRaw,
                            mock_raw,
                            Some(hex_str),
                        ).await;

                        Self::push_event(
                            &counter,
                            &ring_buffer,
                            &broadcast_tx,
                            max_history,
                            &terminal_backlogs,
                            &port_name,
                            MessageSource::DeviceRx,
                            mock_line,
                        ).await;
                    }
                    cmd = tx_rx.recv() => {
                        match cmd {
                            Some(PortCommand::Line(c)) => {
                                let reply = format!("[Ack] {} 收到指令: '{}' -> 执行成功 (ret=0)", port_name, c.trim());
                                tokio::time::sleep(tokio::time::Duration::from_millis(60)).await;
                                Self::push_event(
                                    &counter,
                                    &ring_buffer,
                                    &broadcast_tx,
                                    max_history,
                                    &terminal_backlogs,
                                    &port_name,
                                    MessageSource::DeviceRaw,
                                    format!("{}\r\n[MockShell]# ", reply),
                                ).await;
                                Self::push_event(
                                    &counter,
                                    &ring_buffer,
                                    &broadcast_tx,
                                    max_history,
                                    &terminal_backlogs,
                                    &port_name,
                                    MessageSource::DeviceRx,
                                    reply,
                                ).await;
                            }
                            Some(PortCommand::Raw(bytes)) => {
                                let hex_recv = Self::bytes_to_hex(&bytes);
                                if bytes.starts_with(&[0x55, 0xAA]) {
                                    // 模拟对 HEX 握手/心跳/探测包的硬件自动应答 (Wireshark 完美应答)
                                    let ack_bytes = vec![0x55, 0xAA, 0x01, 0x00, 0x01, 0xA3];
                                    let ack_hex = Self::bytes_to_hex(&ack_bytes);
                                    let ack_raw = String::from_utf8_lossy(&ack_bytes).to_string();
                                    tokio::time::sleep(tokio::time::Duration::from_millis(50)).await;
                                    Self::push_event_with_hex(
                                        &counter,
                                        &ring_buffer,
                                        &broadcast_tx,
                                        max_history,
                                        &terminal_backlogs,
                                        &port_name,
                                        MessageSource::DeviceRaw,
                                        ack_raw,
                                        Some(ack_hex),
                                    ).await;
                                } else {
                                    let text = String::from_utf8_lossy(&bytes);
                                    if text == "\r" || text == "\n" {
                                        Self::push_event(
                                            &counter,
                                            &ring_buffer,
                                            &broadcast_tx,
                                            max_history,
                                            &terminal_backlogs,
                                            &port_name,
                                            MessageSource::DeviceRaw,
                                            "\r\n[MockShell]# ".to_string(),
                                        ).await;
                                    } else {
                                        Self::push_event_with_hex(
                                            &counter,
                                            &ring_buffer,
                                            &broadcast_tx,
                                            max_history,
                                            &terminal_backlogs,
                                            &port_name,
                                            MessageSource::DeviceRaw,
                                            text.to_string(),
                                            Some(hex_recv),
                                        ).await;
                                    }
                                }
                            }
                            Some(PortCommand::Resize { .. }) => {}
                            None => break,
                        }
                    }
                }
            }
        });
    }
}

#[cfg(windows)]
mod win_serial_probe {
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle, RawHandle};

    const DUPLICATE_SAME_ACCESS: u32 = 0x0000_0002;
    pub const CE_RXOVER: u32 = 0x0001;
    pub const CE_OVERRUN: u32 = 0x0002;
    pub const CE_RXPARITY: u32 = 0x0004;
    pub const CE_FRAME: u32 = 0x0008;
    pub const CE_BREAK: u32 = 0x0010;
    pub const CE_TXFULL: u32 = 0x0100;

    #[repr(C)]
    struct ComStat {
        flags: u32,
        cb_in_que: u32,
        cb_out_que: u32,
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn ClearCommError(
            h_file: *mut core::ffi::c_void,
            lp_errors: *mut u32,
            lp_stat: *mut ComStat,
        ) -> i32;
        fn GetCurrentProcess() -> *mut core::ffi::c_void;
        fn DuplicateHandle(
            h_source_process: *mut core::ffi::c_void,
            h_source_handle: *mut core::ffi::c_void,
            h_target_process: *mut core::ffi::c_void,
            lp_target_handle: *mut *mut core::ffi::c_void,
            dw_desired_access: u32,
            b_inherit_handle: i32,
            dw_options: u32,
        ) -> i32;
        fn CancelIoEx(
            h_file: *mut core::ffi::c_void,
            lp_overlapped: *mut core::ffi::c_void,
        ) -> i32;
    }

    pub fn duplicate_probe_handle(raw: RawHandle) -> std::io::Result<OwnedHandle> {
        let mut dup: *mut core::ffi::c_void = core::ptr::null_mut();
        let ok = unsafe {
            let proc_handle = GetCurrentProcess();
            DuplicateHandle(
                proc_handle,
                raw,
                proc_handle,
                &mut dup,
                0,
                0,
                DUPLICATE_SAME_ACCESS,
            )
        };
        if ok == 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(unsafe { OwnedHandle::from_raw_handle(dup) })
    }

    pub fn clear_comm_error(handle: &OwnedHandle) -> std::io::Result<u32> {
        let mut errors: u32 = 0;
        let mut stat = ComStat {
            flags: 0,
            cb_in_que: 0,
            cb_out_que: 0,
        };
        let ok = unsafe { ClearCommError(handle.as_raw_handle(), &mut errors, &mut stat) };
        if ok == 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(errors)
    }

    pub fn cancel_io_ex(handle: &OwnedHandle) {
        unsafe {
            let _ = CancelIoEx(handle.as_raw_handle(), core::ptr::null_mut());
        }
    }

    pub fn format_comm_errors(mask: u32) -> String {
        if mask == 0 {
            return "NONE".to_string();
        }
        let mut parts = Vec::new();
        let mut known = 0u32;
        for (bit, name) in [
            (CE_RXOVER, "CE_RXOVER"),
            (CE_OVERRUN, "CE_OVERRUN"),
            (CE_RXPARITY, "CE_RXPARITY"),
            (CE_FRAME, "CE_FRAME"),
            (CE_BREAK, "CE_BREAK"),
            (CE_TXFULL, "CE_TXFULL"),
        ] {
            if mask & bit != 0 {
                parts.push(name.to_string());
                known |= bit;
            }
        }
        let unknown = mask & !known;
        if unknown != 0 {
            parts.push(format!("0x{:X}", unknown));
        }
        parts.join("|")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_is_fatal_serial_error() {
        assert!(PortManager::is_fatal_serial_error(&std::io::Error::from_raw_os_error(31)));
        assert!(PortManager::is_fatal_serial_error(&std::io::Error::from_raw_os_error(995)));
        assert!(PortManager::is_fatal_serial_error(&std::io::Error::from_raw_os_error(1167)));
        assert!(PortManager::is_fatal_serial_error(&std::io::Error::from_raw_os_error(6)));
        assert!(PortManager::is_fatal_serial_error(&std::io::Error::new(
            std::io::ErrorKind::UnexpectedEof,
            "eof"
        )));
        assert!(!PortManager::is_fatal_serial_error(&std::io::Error::new(
            std::io::ErrorKind::TimedOut,
            "timeout"
        )));
    }

    #[cfg(windows)]
    #[test]
    fn test_format_comm_errors() {
        use win_serial_probe::*;
        assert_eq!(format_comm_errors(0), "NONE");
        assert_eq!(
            format_comm_errors(CE_BREAK | CE_FRAME | CE_OVERRUN),
            "CE_OVERRUN|CE_FRAME|CE_BREAK"
        );
        assert_eq!(format_comm_errors(CE_RXPARITY | 0x80), "CE_RXPARITY|0x80");
    }

    #[cfg(windows)]
    #[test]
    fn test_duplicate_probe_handle_invalid() {
        let err = win_serial_probe::duplicate_probe_handle(core::ptr::null_mut())
            .expect_err("null handle should fail DuplicateHandle");
        assert!(PortManager::is_fatal_serial_error(&err));
    }
}
