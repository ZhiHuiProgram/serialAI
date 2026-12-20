mod models;
pub mod path_utils;
mod port_manager;
mod server;
mod ssh_worker;
pub mod terminal_filter;

use port_manager::PortManager;
use server::{create_router, AppState};
use std::net::SocketAddr;
use std::sync::Arc;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    println!("====================================================");
    println!(" 🚀 Starting serialAI Engine (Rust + Web + AI)");
    println!(" 📁 Base Directory:  {}", path_utils::get_app_base_dir().display());
    println!(" ⚙️  Config Path:     {}", path_utils::get_config_path().display());
    println!("====================================================");

    let port_manager = Arc::new(PortManager::new(2000));

    // 根据持久化配置恢复串口连接与模拟串口状态（关闭模拟串口后重启不再重复出现）
    port_manager.load_saved_config_and_connect().await;

    let app_state = Arc::new(AppState {
        port_manager: port_manager.clone(),
    });

    let app = create_router(app_state);

    let port = std::env::var("PORT")
        .ok()
        .and_then(|p| p.parse::<u16>().ok())
        .unwrap_or(8080);

    let addr = SocketAddr::from(([0, 0, 0, 0], port));
    let listener = tokio::net::TcpListener::bind(addr).await?;
    println!(" ✅ Web UI Server started successfully (Listening on ALL IPs: 0.0.0.0:{})", port);
    println!(" 👉 Local URL:       http://127.0.0.1:{}", port);
    if let Some(lan_ip) = get_lan_ip() {
        println!(" 🌐 LAN Access:      http://{}:{}", lan_ip, port);
    }
    println!(" 🔌 WebSocket Stream: ws://<IP>:{}/ws", port);
    println!(" 🤖 AI HTTP Endpoint: http://<IP>:{}/api/ports/send", port);
    println!("====================================================");

    axum::serve(listener, app).await?;

    Ok(())
}

fn get_lan_ip() -> Option<String> {
    let socket = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("8.8.8.8:80").ok()?;
    Some(socket.local_addr().ok()?.ip().to_string())
}
