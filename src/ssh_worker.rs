use crate::models::{MessageSource, PortCommand, SerialEvent};
use crate::port_manager::PortManager;
use russh::keys::PublicKeyOrCertificate;
use std::collections::VecDeque;
use std::sync::atomic::AtomicU64;
use std::sync::Arc;
use tokio::sync::{broadcast, mpsc, watch, RwLock};

struct ClientHandler;

impl russh::client::Handler for ClientHandler {
    type Error = russh::Error;

    async fn check_server_key(
        &mut self,
        _server_public_key: &PublicKeyOrCertificate,
    ) -> Result<bool, Self::Error> {
        // 接受对端主机公钥
        Ok(true)
    }
}

pub async fn spawn_ssh_worker(
    port_name: String,
    host: String,
    port: u16,
    username: String,
    password: Option<String>,
    mut tx_rx: mpsc::Receiver<PortCommand>,
    cancel_tx: Arc<watch::Sender<bool>>,
    mut cancel_rx: watch::Receiver<bool>,
    ports: Arc<RwLock<std::collections::HashMap<String, crate::port_manager::PortHandle>>>,
    ports_version_tx: watch::Sender<u64>,
    counter: Arc<AtomicU64>,
    ring_buffer: Arc<RwLock<VecDeque<SerialEvent>>>,
    broadcast_tx: broadcast::Sender<SerialEvent>,
    max_history: usize,
    terminal_backlogs: Arc<RwLock<std::collections::HashMap<String, crate::port_manager::PortBacklog>>>,
) -> Result<(), String> {
    let config = Arc::new(russh::client::Config::default());
    let addr = (host.as_str(), port);

    // 1. 建立 TCP/SSH 连接
    let mut session = russh::client::connect(config, addr, ClientHandler)
        .await
        .map_err(|e| format!("连接 SSH 主机 {}:{} 失败: {}", host, port, e))?;

    // 2. 身份认证
    let has_pwd = password.as_deref().map(|s| !s.is_empty()).unwrap_or(false);
    let auth_res = if has_pwd {
        let pwd = password.as_deref().unwrap();
        session
            .authenticate_password(&username, pwd)
            .await
            .map_err(|e| format!("SSH 密码认证通道错误: {}", e))?
    } else {
        session
            .authenticate_none(&username)
            .await
            .map_err(|e| format!("SSH 免密认证通道错误: {}", e))?
    };

    if !auth_res.success() {
        let hint = if !has_pwd {
            format!("用户 '{}' 无法免密登录，远程主机需要密码认证。请在表单填写密码后重试", username)
        } else {
            format!("用户 '{}' 认证失败，密码错误或该用户被禁止 SSH 远程登录", username)
        };
        return Err(hint);
    }

    // 3. 打开 session 并在远程申请 PTY 和 Shell
    let mut channel = session
        .channel_open_session()
        .await
        .map_err(|e| format!("打开 SSH 会话通道失败: {}", e))?;

    channel
        .request_pty(false, "xterm-256color", 100, 30, 0, 0, &[])
        .await
        .map_err(|e| format!("申请 SSH PTY 失败: {}", e))?;

    channel
        .request_shell(true)
        .await
        .map_err(|e| format!("启动 SSH 远程 Shell 失败: {}", e))?;

    // 4. 发送系统通知
    PortManager::push_event(
        &counter,
        &ring_buffer,
        &broadcast_tx,
        max_history,
        &terminal_backlogs,
        &port_name,
        MessageSource::System,
        format!("✅ SSH 会话已建立 ({}@{}:{})", username, host, port),
    )
    .await;

    // 5. 后台协程：负责数据读写与时序切分
    tokio::spawn(async move {
        let mut stream_proc = crate::terminal_filter::TerminalStreamProcessor::new();
        let mut flush_timer = tokio::time::interval(tokio::time::Duration::from_millis(50));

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
                msg = channel.wait() => {
                    match msg {
                        Some(russh::ChannelMsg::Data { ref data }) => {
                            handle_incoming_ssh_bytes(
                                data,
                                &port_name,
                                &mut stream_proc,
                                &counter,
                                &ring_buffer,
                                &broadcast_tx,
                                max_history,
                                &terminal_backlogs,
                            ).await;
                        }
                        Some(russh::ChannelMsg::ExtendedData { ref data, .. }) => {
                            handle_incoming_ssh_bytes(
                                data,
                                &port_name,
                                &mut stream_proc,
                                &counter,
                                &ring_buffer,
                                &broadcast_tx,
                                max_history,
                                &terminal_backlogs,
                            ).await;
                        }
                        Some(russh::ChannelMsg::Eof) | None => {
                            break;
                        }
                        _ => {}
                    }
                }
                _ = flush_timer.tick() => {
                    if let Some(flushed_line) = stream_proc.check_flush_timeout() {
                        PortManager::push_event(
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
                            let payload = format!("{}\n", c);
                            if let Err(e) = channel.data(payload.as_bytes()).await {
                                eprintln!("[SSH] 写入行指令错误: {}", e);
                            }
                        }
                        Some(PortCommand::Raw(b)) => {
                            if let Err(e) = channel.data(&b[..]).await {
                                eprintln!("[SSH] 写入按键流错误: {}", e);
                            }
                        }
                        Some(PortCommand::Resize { cols, rows }) => {
                            if cols > 0 && rows > 0 {
                                if let Err(e) = channel.window_change(cols, rows, 0, 0).await {
                                    eprintln!("[SSH] 同步 PTY 尺寸 ({}x{}) 错误: {}", cols, rows, e);
                                }
                            }
                        }
                        None => break,
                    }
                }
            }
        }

        // 会话断开处理：仅当当前注册项仍对应本协程的 cancel 令牌时自动从活跃表移除并通知前端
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
            PortManager::notify_ports_changed_tx(&ports_version_tx);
        }
        let _ = channel.close().await;
        PortManager::push_event(
            &counter,
            &ring_buffer,
            &broadcast_tx,
            max_history,
            &terminal_backlogs,
            &port_name,
            MessageSource::System,
            format!("🔌 SSH 会话已关闭 ({})", port_name),
        ).await;
    });

    Ok(())
}

async fn handle_incoming_ssh_bytes(
    chunk: &[u8],
    port_name: &str,
    stream_proc: &mut crate::terminal_filter::TerminalStreamProcessor,
    counter: &AtomicU64,
    ring_buffer: &RwLock<VecDeque<SerialEvent>>,
    broadcast_tx: &broadcast::Sender<SerialEvent>,
    max_history: usize,
    terminal_backlogs: &RwLock<std::collections::HashMap<String, crate::port_manager::PortBacklog>>,
) {
    // 1. 广播原始字节块给 xterm.js 交互终端 (VT100 终端模拟，保持原生字符与色彩，附带 HEX)
    let hex_str = PortManager::bytes_to_hex(chunk);
    let raw_text = String::from_utf8_lossy(chunk).to_string();
    PortManager::push_event_with_hex(
        counter,
        ring_buffer,
        broadcast_tx,
        max_history,
        terminal_backlogs,
        port_name,
        MessageSource::DeviceRaw,
        raw_text,
        Some(hex_str),
    )
    .await;

    // 2. 经过智能终端流处理器（聚合输入字符、过滤全屏 TUI 重绘与噪音行）
    let (status_notice, lines_batch) = stream_proc.process_chunk(chunk);

    if let Some(notice) = status_notice {
        PortManager::push_event(
            counter,
            ring_buffer,
            broadcast_tx,
            max_history,
            terminal_backlogs,
            port_name,
            MessageSource::System,
            notice,
        )
        .await;
    }

    if !lines_batch.is_empty() {
        PortManager::push_events_batch(
            counter,
            ring_buffer,
            broadcast_tx,
            max_history,
            port_name,
            MessageSource::DeviceRx,
            lines_batch,
        )
        .await;
    }
}

