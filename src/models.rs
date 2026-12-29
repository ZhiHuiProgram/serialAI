use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MessageSource {
    DeviceRx,    // 物理或虚拟设备发出的按行打印（带时间戳）
    DeviceRaw,   // 物理或虚拟设备发出的原始字节块（供 xterm 终端实时渲染）
    HumanTx,     // 人类在前端下发的指令
    AiTx,        // AI Agent 下发的指令
    AiInsight,   // AI 分析出的诊断/警报/建议
    System,      // 系统内部事件（连接、断开等）
}

#[derive(Debug, Clone)]
pub enum PortCommand {
    Line(String),               // 普通按行指令（自动补 \n）
    Raw(Vec<u8>),               // 终端原生按键流（如 Tab, Ctrl+C, vi 方向键，原样下发不加换行）
    Resize { cols: u32, rows: u32 }, // 终端窗口尺寸变化（同步 SSH PTY 行列数）
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SerialEvent {
    pub id: u64,
    pub port_id: String,          // 端口名称，如 "COM1" 或 "/dev/ttyUSB0"
    pub timestamp_ms: i64,        // 统一毫秒时间戳
    pub time_str: String,         // "HH:MM:SS.mmm"
    pub source: MessageSource,
    pub text: String,             // 日志正文或指令内容
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hex: Option<String>,      // 原始二进制字节块的十六进制表示（例如 "55 AA 01 02"），供二进制/HEX 模式精准高保真展示
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PortInfo {
    pub port_name: String,
    pub is_open: bool,
    pub baud_rate: u32,
    pub is_mock: bool,
    pub description: String,
    #[serde(default)]
    pub is_candidate: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ssh_host: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ssh_port: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ssh_username: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OpenPortRequest {
    pub port_name: String,
    pub baud_rate: Option<u32>,
    pub is_mock: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OpenSshRequest {
    pub name: Option<String>,
    pub host: String,
    pub port: Option<u16>,
    pub username: String,
    pub password: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SendCommandRequest {
    pub port_id: String,
    pub command: String,
    pub source: Option<MessageSource>,
    #[serde(default)]
    pub is_hex: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum WsClientMessage {
    #[serde(rename = "subscribe")]
    Subscribe { ports: Vec<String> },
    #[serde(rename = "send_cmd", alias = "send")]
    SendCommand {
        port_id: String,
        command: String,
        source: Option<MessageSource>,
        #[serde(default)]
        is_hex: bool,
    },
    #[serde(rename = "send_hex")]
    SendHex {
        port_id: String,
        hex: String,
    },
    #[serde(rename = "send_raw")]
    SendRaw {
        port_id: String,
        data: String,
    },
    #[serde(rename = "resize")]
    Resize {
        port_id: String,
        cols: u16,
        rows: u16,
    },
    #[serde(rename = "ai_diagnose")]
    AiDiagnose { port_id: Option<String> },
    #[serde(rename = "create_mock")]
    CreateMock { port_name: String },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum WsServerMessage {
    #[serde(rename = "event")]
    Event(SerialEvent),
    #[serde(rename = "batch")]
    Batch { events: Vec<SerialEvent> },
    #[serde(rename = "history")]
    History { events: Vec<SerialEvent> },
    #[serde(rename = "ports_update")]
    PortsUpdate { ports: Vec<PortInfo> },
    #[serde(rename = "system_notice")]
    SystemNotice { message: String },
    #[serde(rename = "terminal_replay")]
    TerminalReplay {
        port_id: String,
        data: String,
    },
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SavedPortConfig {
    pub port_name: String,
    pub baud_rate: u32,
    pub is_mock: bool,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SavedSshConfig {
    pub alias: Option<String>,
    pub host: String,
    pub port: u16,
    pub username: String,
    pub password: Option<String>,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QuickCommandItem {
    pub id: String,
    pub label: String,
    pub cmd: String,
    #[serde(default = "default_true", alias = "autoEnter")]
    pub auto_enter: bool,
    #[serde(default, alias = "isHex")]
    pub is_hex: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct AppConfig {
    pub auto_mock: bool,
    pub ports: Vec<SavedPortConfig>,
    pub ssh_sessions: Vec<SavedSshConfig>,
    #[serde(default)]
    pub quick_commands: Vec<QuickCommandItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AddCandidateRequest {
    pub port_name: Option<String>,
    pub baud_rate: Option<u32>,
    pub is_mock: Option<bool>,
    pub is_ssh: Option<bool>,
    pub host: Option<String>,
    pub port: Option<u16>,
    pub username: Option<String>,
    pub password: Option<String>,
}

fn default_timeout_ms() -> u64 {
    5000
}

fn default_silence_ms() -> u64 {
    300
}

/// 供外部 AI Agent / LLM 调用的同步执行指令请求
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExecCommandRequest {
    pub port_id: String,
    pub command: String,
    #[serde(default = "default_timeout_ms")]
    pub timeout_ms: u64,
    #[serde(default = "default_silence_ms")]
    pub wait_silence_ms: u64,
    pub prompt_pattern: Option<String>,
    #[serde(default = "default_true")]
    pub clean_output: bool,
    #[serde(default = "default_true")]
    pub strip_echo: bool,
    #[serde(default = "default_true")]
    pub strip_prompt: bool,
}

/// 同步执行指令返回给外部大模型的结果
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExecCommandResponse {
    pub success: bool,
    pub port_id: String,
    pub command: String,
    pub output: String,
    pub duration_ms: u64,
    pub status: String, // "completed" | "timeout" | "error"
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

