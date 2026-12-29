use crate::models::{
    AddCandidateRequest, ExecCommandRequest, ExecCommandResponse, MessageSource, OpenPortRequest,
    OpenSshRequest, PortInfo, SendCommandRequest, SerialEvent, WsClientMessage, WsServerMessage,
};
use crate::port_manager::PortManager;
use futures_util::{SinkExt, StreamExt};
use axum::{
    extract::{
        ws::{Message, WebSocket},
        Query, State, WebSocketUpgrade,
    },
    http::{header, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use rust_embed::RustEmbed;
use serde::Deserialize;
use std::collections::HashSet;
use std::sync::Arc;
use tokio::sync::RwLock;
use tower_http::cors::CorsLayer;

#[derive(RustEmbed)]
#[folder = "web/"]
pub struct WebAssets;

pub struct AppState {
    pub port_manager: Arc<PortManager>,
}

#[derive(Deserialize)]
pub struct HistoryQuery {
    pub ports: Option<String>,
    pub tail: Option<usize>,
}

#[derive(Deserialize)]
pub struct ClosePortRequest {
    pub port_name: String,
}

#[derive(Deserialize)]
pub struct AiDiagnoseRequest {
    pub port_id: Option<String>,
}

#[derive(Deserialize)]
pub struct BacklogQuery {
    pub port: Option<String>,
}

pub fn create_router(state: Arc<AppState>) -> Router {
    Router::new()
        .route("/api/ports", get(list_ports_handler))
        .route("/api/ports/add_candidate", post(add_candidate_handler))
        .route("/api/ports/open", post(open_port_handler))
        .route("/api/ports/close", post(close_port_handler))
        .route("/api/ports/reopen", post(reopen_port_handler))
        .route("/api/ports/remove", post(remove_port_handler))
        .route("/api/ssh/open", post(open_ssh_handler))
        .route("/api/ports/send", post(send_command_handler))
        .route("/api/ports/exec", post(exec_command_handler))
        .route("/api/config/quick_commands", get(get_quick_commands_handler).post(save_quick_commands_handler))
        .route("/api/history", get(get_history_handler))
        .route("/api/ports/backlog", get(get_backlog_handler))
        .route("/api/ports/backlog/clear", post(clear_backlog_handler))
        .route("/api/ai/diagnose", post(ai_diagnose_handler))
        .route("/api/help", get(get_help_schema_handler))
        .route("/api/schema", get(get_help_schema_handler))
        .route("/ws", get(ws_handler))
        .fallback(static_asset_handler)
        .layer(CorsLayer::permissive())
        .with_state(state)
}

// 静态文件服务：优先从工作区 local web/ 目录读取 (实时热更新)，不存在则回退到内嵌 WebAssets
async fn static_asset_handler(uri: axum::http::Uri) -> Response {
    let mut path = uri.path().trim_start_matches('/').to_string();
    if path.is_empty() {
        path = "index.html".to_string();
    }

    // 防止路径穿越攻击 (Path Traversal)
    if path.contains("..") || path.contains('\\') || path.contains('\0') {
        return (StatusCode::NOT_FOUND, "File Not Found").into_response();
    }

    // 1. 优先读取磁盘本地 web/ 目录 (支持工作区与独立运行时的路径归一)
    let web_dir = crate::path_utils::get_web_dir();
    if let (Ok(canonical_web_dir), Ok(canonical_file)) = (
        std::fs::canonicalize(&web_dir),
        std::fs::canonicalize(web_dir.join(&path)),
    ) {
        if canonical_file.starts_with(&canonical_web_dir) && canonical_file.is_file() {
            if let Ok(bytes) = tokio::fs::read(&canonical_file).await {
                let mime_type = mime_guess::from_path(&path).first_or_octet_stream();
                let content_type = HeaderValue::from_str(mime_type.as_ref())
                    .unwrap_or_else(|_| HeaderValue::from_static("application/octet-stream"));
                return (
                    [
                        (header::CONTENT_TYPE, content_type),
                        (header::CACHE_CONTROL, HeaderValue::from_static("no-cache, no-store, must-revalidate")),
                    ],
                    bytes,
                )
                    .into_response();
            }
        }
    }

    // 2. 回退到内嵌 WebAssets
    match WebAssets::get(&path) {
        Some(content) => {
            let mime_type = mime_guess::from_path(&path).first_or_octet_stream();
            let content_type = HeaderValue::from_str(mime_type.as_ref())
                .unwrap_or_else(|_| HeaderValue::from_static("application/octet-stream"));
            (
                [
                    (header::CONTENT_TYPE, content_type),
                    (header::CACHE_CONTROL, HeaderValue::from_static("no-cache, no-store, must-revalidate")),
                ],
                content.data,
            )
                .into_response()
        }
        None => {
            // SPA fallback: 若未匹配到且无后缀，回退到 index.html
            if !path.contains('.') {
                let local_index = web_dir.join("index.html");
                if let (Ok(canonical_web_dir), Ok(canonical_index)) = (
                    std::fs::canonicalize(&web_dir),
                    std::fs::canonicalize(&local_index),
                ) {
                    if canonical_index.starts_with(&canonical_web_dir) && canonical_index.is_file() {
                        if let Ok(bytes) = tokio::fs::read(&canonical_index).await {
                            return (
                                [(header::CONTENT_TYPE, HeaderValue::from_static("text/html; charset=utf-8"))],
                                bytes,
                            )
                                .into_response();
                        }
                    }
                }
                if let Some(content) = WebAssets::get("index.html") {
                    return (
                        [(header::CONTENT_TYPE, HeaderValue::from_static("text/html; charset=utf-8"))],
                        content.data,
                    )
                        .into_response();
                }
            }
            (StatusCode::NOT_FOUND, "File Not Found").into_response()
        }
    }
}

// API: 获取端口列表
async fn list_ports_handler(State(state): State<Arc<AppState>>) -> Json<Vec<PortInfo>> {
    let ports = state.port_manager.list_ports().await;
    Json(ports)
}

// API: 打开端口
async fn open_port_handler(
    State(state): State<Arc<AppState>>,
    Json(req): Json<OpenPortRequest>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    let baud = req.baud_rate.unwrap_or(115200);
    let is_mock = req.is_mock.unwrap_or(false);

    state
        .port_manager
        .open_port(req.port_name.clone(), baud, is_mock)
        .await
        .map_err(|e| {
            (
                StatusCode::BAD_REQUEST,
                Json(serde_json::json!({
                    "success": false,
                    "message": e
                })),
            )
        })?;

    Ok(Json(serde_json::json!({
        "success": true,
        "message": format!("端口 {} 已成功打开", req.port_name)
    })))
}

// API: 打开 SSH 连接
async fn open_ssh_handler(
    State(state): State<Arc<AppState>>,
    Json(req): Json<OpenSshRequest>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    let port = req.port.unwrap_or(22);
    let port_name = state
        .port_manager
        .open_ssh_port(req.name, req.host, port, req.username, req.password)
        .await
        .map_err(|e| {
            (
                StatusCode::BAD_REQUEST,
                Json(serde_json::json!({
                    "success": false,
                    "message": e
                })),
            )
        })?;

    Ok(Json(serde_json::json!({
        "success": true,
        "port_name": port_name,
        "message": format!("SSH 连接 {} 已成功建立", port_name)
    })))
}

// API: 关闭端口
async fn close_port_handler(
    State(state): State<Arc<AppState>>,
    Json(req): Json<ClosePortRequest>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    state
        .port_manager
        .close_port(&req.port_name)
        .await
        .map_err(|e| (StatusCode::BAD_REQUEST, e))?;

    Ok(Json(serde_json::json!({
        "success": true,
        "message": format!("端口 {} 已成功关闭", req.port_name)
    })))
}

// API: 一键重连串口或 SSH 会话
async fn reopen_port_handler(
    State(state): State<Arc<AppState>>,
    Json(req): Json<ClosePortRequest>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    state
        .port_manager
        .reopen_port(&req.port_name)
        .await
        .map_err(|e| {
            (
                StatusCode::BAD_REQUEST,
                Json(serde_json::json!({
                    "success": false,
                    "message": e
                })),
            )
        })?;

    Ok(Json(serde_json::json!({
        "success": true,
        "message": format!("端口 {} 已重新连接", req.port_name)
    })))
}

// API: 添加候选设备到会话池
async fn add_candidate_handler(
    State(state): State<Arc<AppState>>,
    Json(req): Json<AddCandidateRequest>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    let name_hint = req.port_name.clone().or_else(|| req.host.clone()).unwrap_or_else(|| "未知设备".to_string());
    state
        .port_manager
        .add_candidate(req)
        .await
        .map_err(|e| {
            (
                StatusCode::BAD_REQUEST,
                Json(serde_json::json!({
                    "success": false,
                    "message": e
                })),
            )
        })?;

    Ok(Json(serde_json::json!({
        "success": true,
        "message": format!("已成功添加到候选会话池: {}", name_hint)
    })))
}

// API: 移除候选设备 (从配置池彻底删除)
async fn remove_port_handler(
    State(state): State<Arc<AppState>>,
    Json(req): Json<ClosePortRequest>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    state
        .port_manager
        .remove_candidate(&req.port_name)
        .await
        .map_err(|e| (StatusCode::BAD_REQUEST, e))?;

    Ok(Json(serde_json::json!({
        "success": true,
        "message": format!("设备 {} 已成功从候选池中移除", req.port_name)
    })))
}

// API: 发送指令（供人或外部 AI/脚本 直接通过 HTTP 发送）
async fn send_command_handler(
    State(state): State<Arc<AppState>>,
    Json(req): Json<SendCommandRequest>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    let source = req.source.unwrap_or(MessageSource::HumanTx);
    state
        .port_manager
        .send_command_ext(&req.port_id, req.command, source, req.is_hex)
        .await
        .map_err(|e| (StatusCode::BAD_REQUEST, e))?;

    Ok(Json(serde_json::json!({
        "success": true
    })))
}

// API: 同步执行指令 (专为外部 AI Agent / LLM Function Calling 设计，极速获取标准输出并节约 Token)
async fn exec_command_handler(
    State(state): State<Arc<AppState>>,
    Json(req): Json<ExecCommandRequest>,
) -> Result<Json<ExecCommandResponse>, (StatusCode, Json<serde_json::Value>)> {
    state
        .port_manager
        .exec_command(req)
        .await
        .map(Json)
        .map_err(|e| {
            (
                StatusCode::BAD_REQUEST,
                Json(serde_json::json!({
                    "success": false,
                    "message": e
                })),
            )
        })
}

// API: 历史记录查询
async fn get_history_handler(
    State(state): State<Arc<AppState>>,
    Query(query): Query<HistoryQuery>,
) -> Json<Vec<SerialEvent>> {
    let ports_filter = query.ports.map(|p| {
        p.split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect()
    });
    let tail = query.tail.unwrap_or(100);
    let events = state.port_manager.get_history(ports_filter, tail).await;
    Json(events)
}

// API: 终端原始屏幕回放数据查询 (ANSI Stream)
async fn get_backlog_handler(
    State(state): State<Arc<AppState>>,
    Query(query): Query<BacklogQuery>,
) -> Json<serde_json::Value> {
    if let Some(port_id) = query.port {
        let data = state.port_manager.get_terminal_backlog(&port_id).await.unwrap_or_default();
        Json(serde_json::json!({ "port_id": port_id, "data": data }))
    } else {
        let all = state.port_manager.get_all_terminal_backlogs().await;
        Json(serde_json::json!(all))
    }
}

// API: 清空终端回放缓存
async fn clear_backlog_handler(
    State(state): State<Arc<AppState>>,
    Query(query): Query<BacklogQuery>,
) -> Json<serde_json::Value> {
    let port_id = query.port.unwrap_or_else(|| "ALL".to_string());
    state.port_manager.clear_terminal_backlog(&port_id).await;
    Json(serde_json::json!({ "success": true, "cleared": port_id }))
}

// API: 读取 config.json 中的快捷指令列表
async fn get_quick_commands_handler(
    State(state): State<Arc<AppState>>,
) -> Json<Vec<crate::models::QuickCommandItem>> {
    let cmds = state.port_manager.get_quick_commands().await;
    Json(cmds)
}

// API: 持久化快捷指令到本地 config.json
async fn save_quick_commands_handler(
    State(state): State<Arc<AppState>>,
    Json(payload): Json<Vec<crate::models::QuickCommandItem>>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    state
        .port_manager
        .save_quick_commands(payload)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?;
    Ok(Json(serde_json::json!({ "success": true })))
}

// API: 呼叫 AI 诊断
async fn ai_diagnose_handler(
    State(state): State<Arc<AppState>>,
    Json(req): Json<AiDiagnoseRequest>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    let analysis = state
        .port_manager
        .ai_diagnose(req.port_id)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?;

    Ok(Json(serde_json::json!({
        "success": true,
        "report": analysis
    })))
}

// API: 面向 AI Agent 的一键自描述工具字典与元数据规范 (Function Calling Schema)
async fn get_help_schema_handler() -> Json<serde_json::Value> {
    Json(serde_json::json!({
        "service": "serialAI",
        "description": "serialAI 智能串口与嵌入式设备协同中枢 - 面向 AI Agent 的自描述工具字典",
        "version": "0.1.0",
        "base_url": "http://127.0.0.1:8080",
        "ws_url": "ws://127.0.0.1:8080/ws",
        "tools": [
            {
                "name": "exec_command",
                "description": "【大模型专属核心工具】向指定串口或 SSH 设备发送指令并同步阻塞获取标准输出文本。自动感知 BusyBox/Shell 提示符与静默窗口，自动剥离 ANSI 颜色码、命令回显与提示符，直接获得高信噪比 stdout 并极大节省 Token",
                "method": "POST",
                "endpoint": "/api/ports/exec",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "port_id": { "type": "string", "description": "目标端口名称，例如 'COM5' 或 'SSH:192.168.1.100'" },
                        "command": { "type": "string", "description": "要下发的 Shell 指令，例如 'ls -la'、'cat /etc/issue'、'ifconfig'" },
                        "timeout_ms": { "type": "integer", "description": "最大硬超时毫秒数，默认 5000" },
                        "wait_silence_ms": { "type": "integer", "description": "数据静默截断窗口毫秒数，默认 300" },
                        "prompt_pattern": { "type": "string", "description": "可选：自定义识别的结束提示符，如 '#', '$', '>'" },
                        "clean_output": { "type": "boolean", "description": "是否自动清洗 ANSI 颜色码与回显提示符（默认 true，省 Token 必备）" }
                    },
                    "required": ["port_id", "command"]
                }
            },
            {
                "name": "list_ports",
                "description": "查询系统感知的所有串口、SSH 会话与测试桩，包括连接状态(is_open)与候选池标记(is_candidate)",
                "method": "GET",
                "endpoint": "/api/ports",
                "parameters": {}
            },
            {
                "name": "add_candidate",
                "description": "将真实串口或远程 SSH 设备添加到会话候选池（默认就绪待连接状态）",
                "method": "POST",
                "endpoint": "/api/ports/add_candidate",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "port_name": { "type": "string", "description": "串口路径(如 COM3, /dev/ttyUSB0) 或 SSH 别名" },
                        "baud_rate": { "type": "integer", "description": "波特率，默认 115200" },
                        "is_mock": { "type": "boolean", "description": "是否为虚拟测试桩，默认 false" },
                        "is_ssh": { "type": "boolean", "description": "是否为远程 SSH 会话" },
                        "host": { "type": "string", "description": "SSH 主机 IP 或域名" },
                        "port": { "type": "integer", "description": "SSH 端口，默认 22" },
                        "username": { "type": "string", "description": "SSH 登录用户名，默认 root" },
                        "password": { "type": "string", "description": "SSH 登录密码" }
                    }
                }
            },
            {
                "name": "open_port",
                "description": "打开/建立指定的物理串口或虚拟模拟串口连接",
                "method": "POST",
                "endpoint": "/api/ports/open",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "port_name": { "type": "string", "description": "串口名称，如 COM3 或 /dev/ttyUSB0" },
                        "baud_rate": { "type": "integer", "description": "波特率，默认 115200" },
                        "is_mock": { "type": "boolean", "description": "是否为模拟端口，默认 false" }
                    },
                    "required": ["port_name"]
                }
            },
            {
                "name": "close_port",
                "description": "断开指定的串口或 SSH 连接（释放操作系统句柄，但设备保留在候选池中）",
                "method": "POST",
                "endpoint": "/api/ports/close",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "port_name": { "type": "string", "description": "需要断开连接的端口或会话名称" }
                    },
                    "required": ["port_name"]
                }
            },
            {
                "name": "remove_candidate",
                "description": "从会话管理池中彻底删除指定设备并清理持久化配置",
                "method": "POST",
                "endpoint": "/api/ports/remove",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "port_name": { "type": "string", "description": "要彻底删除的端口名称" }
                    },
                    "required": ["port_name"]
                }
            },
            {
                "name": "open_ssh",
                "description": "建立远程 SSH 终端交互通道（支持密码自动从已存配置召回）",
                "method": "POST",
                "endpoint": "/api/ssh/open",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "host": { "type": "string", "description": "SSH 目标 IP 地址" },
                        "port": { "type": "integer", "description": "SSH 端口，默认 22" },
                        "username": { "type": "string", "description": "用户名，默认 root" },
                        "password": { "type": "string", "description": "登录密码（如果之前配置过可省略）" },
                        "name": { "type": "string", "description": "会话别名，如 SOC_SSH" }
                    },
                    "required": ["host"]
                }
            },
            {
                "name": "send_command",
                "description": "向指定串口或 SSH 终端下发控制命令或排障指令",
                "method": "POST",
                "endpoint": "/api/ports/send",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "port_id": { "type": "string", "description": "目标端口标识，如 COM3 或 COM1_SOC" },
                        "command": { "type": "string", "description": "下发的命令字符串，如 dmesg, reboot, help" },
                        "source": { "type": "string", "enum": ["ai_tx", "human_tx"], "description": "指令来源，AI下发请传 ai_tx" }
                    },
                    "required": ["port_id", "command"]
                }
            },
            {
                "name": "get_history",
                "description": "查询多端口统一时间线上的历史时序日志",
                "method": "GET",
                "endpoint": "/api/history",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "ports": { "type": "string", "description": "逗号分隔的端口列表，如 COM1_SOC,COM3，缺省查全部" },
                        "tail": { "type": "integer", "description": "截取最近条数，默认 100" }
                    }
                }
            },
            {
                "name": "get_backlog",
                "description": "获取指定串口完整的原始 ANSI 屏幕流（回放最新屏幕内容，适合排查崩溃或交互界面）",
                "method": "GET",
                "endpoint": "/api/ports/backlog",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "port": { "type": "string", "description": "端口名称" }
                    }
                }
            },
            {
                "name": "clear_backlog",
                "description": "清空指定串口在后端的原始 ANSI 终端屏幕回放缓存",
                "method": "POST",
                "endpoint": "/api/ports/backlog/clear",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "port": { "type": "string", "description": "端口名称" }
                    },
                    "required": ["port"]
                }
            },
            {
                "name": "ai_diagnose",
                "description": "呼叫 serialAI 内置智能分析模块，对指定端口或全局日志进行健康评估与故障排查",
                "method": "POST",
                "endpoint": "/api/ai/diagnose",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "port_id": { "type": "string", "description": "指定分析的端口名称，传 null 分析全局" }
                    }
                }
            }
        ],
        "data_dictionary": {
            "source_enum": {
                "device_rx": "硬件串口或设备输出的普通文本日志",
                "device_raw": "未断行的底层 ANSI 原始控制流，供虚拟终端解析",
                "human_tx": "人类工程师在界面下发的控制指令",
                "ai_tx": "外部 AI Agent 或自动化脚本下发的排障指令",
                "system": "系统层事件（如连接成功、物理断开等）",
                "ai_insight": "AI 诊断模块输出的告警或建议"
            },
            "serial_event_structure": {
                "id": "u64 全局自增序号",
                "port_id": "String 端口名",
                "timestamp_ms": "i64 统一毫秒时间戳",
                "time_str": "String 易读时间 HH:MM:SS.mmm",
                "source": "String 来源枚举",
                "text": "String 日志内容",
                "hex": "Option<String> 原始二进制十六进制字符串 (如 55 AA 01 02)，供高保真 HEX 视图解析"
            }
        }
    }))
}

// WebSocket 握手 (支持单次下发最大 64MB 历史回放包)
async fn ws_handler(
    ws: WebSocketUpgrade,
    State(state): State<Arc<AppState>>,
) -> impl IntoResponse {
    ws.max_message_size(64 * 1024 * 1024)
        .max_frame_size(64 * 1024 * 1024)
        .on_upgrade(move |socket| handle_ws_connection(socket, state))
}

// 处理 WebSocket 连接双向通信
async fn handle_ws_connection(socket: WebSocket, state: Arc<AppState>) {
    let (mut ws_sender, mut ws_receiver) = socket.split();

    // 客户端独立关注的端口集合（默认 None 表示全订阅）
    let subscribed_ports: Arc<RwLock<Option<HashSet<String>>>> = Arc::new(RwLock::new(None));

    // 1. 发送初始状态：端口列表和历史日志
    let initial_ports = state.port_manager.list_ports().await;
    let ports_msg = WsServerMessage::PortsUpdate {
        ports: initial_ports,
    };
    if let Ok(json) = serde_json::to_string(&ports_msg) {
        let _ = ws_sender.send(Message::Text(json.into())).await;
    }

    let history_events = state.port_manager.get_history(None, 200).await;
    let hist_msg = WsServerMessage::History {
        events: history_events,
    };
    if let Ok(json) = serde_json::to_string(&hist_msg) {
        let _ = ws_sender.send(Message::Text(json.into())).await;
    }

    // 2. 补发所有已开启端口的终端屏幕历史回放流 (每端口仅推最近 512KB，防止 WebView 卡死)
    let replays = state
        .port_manager
        .get_all_terminal_backlogs_tail(512 * 1024)
        .await;
    for (port_id, data) in replays {
        let replay_msg = WsServerMessage::TerminalReplay { port_id, data };
        if let Ok(json) = serde_json::to_string(&replay_msg) {
            let _ = ws_sender.send(Message::Text(json.into())).await;
        }
    }

    // 2. 协程 A：将 Rust 后端的广播流与端口状态变更推送到 WebSocket
    let mut broadcast_rx = state.port_manager.subscribe();
    let mut ports_changed_rx = state.port_manager.subscribe_ports_changed();
    let pm_for_send = state.port_manager.clone();
    let sub_ports_clone = subscribed_ports.clone();

    let mut send_task = tokio::spawn(async move {
        loop {
            // 1. 同时监听端口状态变化与事件广播，并容错处理 Lagged
            let first_event = tokio::select! {
                changed = ports_changed_rx.changed() => {
                    if changed.is_err() {
                        break;
                    }
                    let ports = pm_for_send.list_ports().await;
                    let ports_msg = WsServerMessage::PortsUpdate { ports };
                    if let Ok(json) = serde_json::to_string(&ports_msg) {
                        if ws_sender.send(Message::Text(json.into())).await.is_err() {
                            break;
                        }
                    }
                    continue;
                }
                recv_res = broadcast_rx.recv() => {
                    match recv_res {
                        Ok(ev) => ev,
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(missed)) => {
                            eprintln!("[WS] 广播通道积压，自动跳过 {} 条消息以追赶最新实时数据", missed);
                            continue;
                        }
                        Err(tokio::sync::broadcast::error::RecvError::Closed) => {
                            break;
                        }
                    }
                }
            };

            // 2. 收集当前已就绪的连续事件进行微批合并（最多 64 条），避免单条逐帧高频刷爆 TCP 和前端
            let mut batch = Vec::with_capacity(32);
            {
                let lock = sub_ports_clone.read().await;
                let is_interested = |ev: &SerialEvent| -> bool {
                    match &*lock {
                        Some(set) => set.contains(&ev.port_id) || ev.source == MessageSource::System || ev.source == MessageSource::AiInsight,
                        None => true,
                    }
                };

                if is_interested(&first_event) {
                    batch.push(first_event);
                }

                while batch.len() < 64 {
                    match broadcast_rx.try_recv() {
                        Ok(ev) => {
                            if is_interested(&ev) {
                                batch.push(ev);
                            }
                        }
                        Err(tokio::sync::broadcast::error::TryRecvError::Lagged(missed)) => {
                            eprintln!("[WS] 广播通道积压，跳过 {} 条消息", missed);
                            continue;
                        }
                        Err(tokio::sync::broadcast::error::TryRecvError::Empty)
                        | Err(tokio::sync::broadcast::error::TryRecvError::Closed) => {
                            break;
                        }
                    }
                }
            }

            if batch.is_empty() {
                continue;
            }

            // 3. 单条直接发 Event，多条打包为 Batch 一次性发送
            let msg = if batch.len() == 1 {
                WsServerMessage::Event(batch.pop().unwrap())
            } else {
                WsServerMessage::Batch { events: batch }
            };

            if let Ok(json) = serde_json::to_string(&msg) {
                if ws_sender.send(Message::Text(json.into())).await.is_err() {
                    break;
                }
            }
        }
    });

    // 3. 协程 B：接收前端的控制消息（订阅变更、发送指令、呼叫 AI、创建测试串口）
    let pm = state.port_manager.clone();
    let sub_ports_write = subscribed_ports.clone();

    let mut recv_task = tokio::spawn(async move {
        while let Some(Ok(msg)) = ws_receiver.next().await {
            if let Message::Text(text) = msg {
                if let Ok(client_msg) = serde_json::from_str::<WsClientMessage>(&text) {
                    match client_msg {
                        WsClientMessage::Subscribe { ports } => {
                            let mut lock = sub_ports_write.write().await;
                            *lock = Some(ports.into_iter().collect());
                        }
                        WsClientMessage::SendCommand {
                            port_id,
                            command,
                            source,
                            is_hex,
                        } => {
                            let src = source.unwrap_or(MessageSource::HumanTx);
                            let _ = pm.send_command_ext(&port_id, command, src, is_hex).await;
                        }
                        WsClientMessage::SendHex { port_id, hex } => {
                            let _ = pm.send_command_ext(&port_id, hex, MessageSource::HumanTx, true).await;
                        }
                        WsClientMessage::SendRaw { port_id, data } => {
                            let _ = pm.send_raw(&port_id, data.into_bytes()).await;
                        }
                        WsClientMessage::Resize { port_id, cols, rows } => {
                            let _ = pm.resize_port(&port_id, cols as u32, rows as u32).await;
                        }
                        WsClientMessage::AiDiagnose { port_id } => {
                            let _ = pm.ai_diagnose(port_id).await;
                        }
                        WsClientMessage::CreateMock { port_name } => {
                            let _ = pm.open_port(port_name, 115200, true).await;
                        }
                    }
                }
            }
        }
    });

    // 任一协程退出，则关闭连接
    tokio::select! {
        _ = (&mut send_task) => recv_task.abort(),
        _ = (&mut recv_task) => send_task.abort(),
    }
}
