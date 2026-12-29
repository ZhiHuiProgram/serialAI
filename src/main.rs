#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod models;
pub mod path_utils;
mod port_manager;
mod server;
mod ssh_worker;
pub mod terminal_filter;

use port_manager::PortManager;
use server::{create_router, AppState};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;
use tao::{
    dpi::LogicalSize,
    event::{Event, WindowEvent},
    event_loop::{ControlFlow, EventLoop},
    window::{Icon, Theme, WindowBuilder},
};
use tokio::net::TcpListener;
use tokio::sync::Notify;
use wry::{WebContext, WebViewBuilder};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().collect();
    let headless = args.iter().any(|a| a == "--headless" || a == "--no-gui");
    let local_only = args.iter().any(|a| a == "--local-only")
        || std::env::var("BIND_HOST")
            .map(|v| v == "127.0.0.1")
            .unwrap_or(false);

    // GUI 模式下启用单实例保护，避免误开多个窗口互抢同一 COM 口
    #[cfg(target_os = "windows")]
    let _instance_guard = if !headless {
        match single_instance::acquire_or_focus_existing() {
            Some(g) => Some(g),
            None => return Ok(()),
        }
    } else {
        None
    };

    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;

    let port_manager = Arc::new(PortManager::new(2000));
    let shutdown_notify = Arc::new(Notify::new());

    let bind_ip = if local_only {
        IpAddr::V4(Ipv4Addr::LOCALHOST)
    } else {
        IpAddr::V4(Ipv4Addr::UNSPECIFIED)
    };

    let explicit_port = std::env::var("PORT")
        .ok()
        .and_then(|p| p.parse::<u16>().ok());

    let (listener, bound_port) = rt.block_on(bind_listener(bind_ip, explicit_port))?;

    println!("====================================================");
    println!(" 🚀 Starting serialAI Engine (Rust + Web + AI)");
    println!(" 📁 Base Directory:  {}", path_utils::get_app_base_dir().display());
    println!(" ⚙️  Config Path:     {}", path_utils::get_config_path().display());
    println!(" ✅ Server Listening: http://{}:{}", bind_ip, bound_port);
    if !local_only {
        if let Some(lan_ip) = get_lan_ip() {
            println!(" 🌐 LAN Access:      http://{}:{}", lan_ip, bound_port);
        }
    }
    println!(" 🔌 WebSocket Stream: ws://127.0.0.1:{}/ws", bound_port);
    println!(" 🤖 AI HTTP Endpoint: http://127.0.0.1:{}/api/ports/send", bound_port);
    println!("====================================================");

    let app_state = Arc::new(AppState {
        port_manager: port_manager.clone(),
    });
    let app = create_router(app_state);

    // 后台启动 HTTP/WebSocket 服务
    let shutdown_rx = shutdown_notify.clone();
    let server_handle = rt.spawn(async move {
        let serve = axum::serve(listener, app).with_graceful_shutdown(async move {
            shutdown_rx.notified().await;
        });
        if let Err(e) = serve.await {
            eprintln!("[Server] 服务异常退出: {}", e);
        }
    });

    // 后台异步恢复已保存的串口与 SSH 连接，绝不阻塞桌面窗口首屏启动
    let pm_restore = port_manager.clone();
    rt.spawn(async move {
        pm_restore.load_saved_config_and_connect().await;
    });

    if headless {
        println!(" 🖥️  Headless mode enabled (press Ctrl+C to stop)...");
        rt.block_on(async {
            let _ = tokio::signal::ctrl_c().await;
            shutdown_notify.notify_waiters();
            port_manager.shutdown_all_ports().await;
        });
        let _ = rt.block_on(server_handle);
        return Ok(());
    }

    // 启动原生桌面窗口 (tao + wry WebView2)
    let event_loop = EventLoop::new();
    let window = WindowBuilder::new()
        .with_title(format!("serialAI — :{}", bound_port))
        .with_theme(Some(Theme::Dark))
        .with_window_icon(create_app_icon())
        .with_inner_size(LogicalSize::new(1360.0, 860.0))
        .with_min_inner_size(LogicalSize::new(900.0, 600.0))
        .build(&event_loop)?;

    let webview_data_dir = resolve_webview_data_dir();
    let _ = std::fs::create_dir_all(&webview_data_dir);
    let mut web_context = WebContext::new(Some(webview_data_dir));

    let url = format!("http://127.0.0.1:{}", bound_port);
    let _webview = WebViewBuilder::new_with_web_context(&mut web_context)
        .with_url(&url)
        .with_background_color((12, 13, 16, 255))
        .with_devtools(cfg!(debug_assertions))
        .with_clipboard(true)
        .build(&window)?;

    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;
        let _ = &_webview;

        if let Event::WindowEvent {
            event: WindowEvent::CloseRequested,
            ..
        } = event
        {
            shutdown_notify.notify_waiters();
            rt.block_on(port_manager.shutdown_all_ports());
            *control_flow = ControlFlow::Exit;
        }
    });
}

async fn bind_listener(
    bind_ip: IpAddr,
    explicit_port: Option<u16>,
) -> Result<(TcpListener, u16), Box<dyn std::error::Error>> {
    if let Some(port) = explicit_port {
        let addr = SocketAddr::new(bind_ip, port);
        let listener = TcpListener::bind(addr).await?;
        return Ok((listener, port));
    }

    let mut last_err = None;
    for port in 8080..=8090 {
        let addr = SocketAddr::new(bind_ip, port);
        match TcpListener::bind(addr).await {
            Ok(listener) => return Ok((listener, port)),
            Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => {
                last_err = Some(e);
            }
            Err(e) => return Err(Box::new(e)),
        }
    }

    Err(Box::new(last_err.unwrap_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::AddrInUse, "No available port in 8080..=8090")
    })))
}

fn resolve_webview_data_dir() -> PathBuf {
    if let Some(local_app_data) = std::env::var_os("LOCALAPPDATA") {
        PathBuf::from(local_app_data).join("serialAI").join("webview")
    } else {
        path_utils::get_app_base_dir().join(".webview_data")
    }
}

fn get_lan_ip() -> Option<String> {
    let socket = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("8.8.8.8:80").ok()?;
    Some(socket.local_addr().ok()?.ip().to_string())
}

/// 纯 Rust 生成 64×64 圆角深色极简终端图标（`>_`）
fn create_app_icon() -> Option<Icon> {
    const SIZE: usize = 64;
    let mut rgba = vec![0u8; SIZE * SIZE * 4];

    let half = (SIZE as f32) / 2.0;
    let rect_half = 28.0_f32;
    let corner_r = 12.0_f32;

    let dist_to_segment = |px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32| -> f32 {
        let vx = bx - ax;
        let vy = by - ay;
        let wx = px - ax;
        let wy = py - ay;
        let len_sq = vx * vx + vy * vy;
        let t = if len_sq > 0.0 {
            ((wx * vx + wy * vy) / len_sq).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let dx = px - (ax + t * vx);
        let dy = py - (ay + t * vy);
        (dx * dx + dy * dy).sqrt()
    };

    for y in 0..SIZE {
        for x in 0..SIZE {
            let px = x as f32 + 0.5;
            let py = y as f32 + 0.5;
            let qx = (px - half).abs() - (rect_half - corner_r);
            let qy = (py - half).abs() - (rect_half - corner_r);
            let outside = ((qx.max(0.0)).powi(2) + (qy.max(0.0)).powi(2)).sqrt();
            let sdf = outside + qx.max(qy).min(0.0) - corner_r;

            let alpha_bg = (0.5 - sdf).clamp(0.0, 1.0);
            if alpha_bg <= 0.0 {
                continue;
            }

            // 背景填充 (#12151c) 与微渐变
            let t_grad = py / (SIZE as f32);
            let mut r = 16.0 + 6.0 * t_grad;
            let mut g = 19.0 + 8.0 * t_grad;
            let mut b = 26.0 + 12.0 * t_grad;

            // 外边框细亮线 (#38bdf8, 低透明)
            let rim = (1.0 - (sdf + 1.0).abs() / 1.3).clamp(0.0, 1.0) * 0.65;
            r = r * (1.0 - rim) + 56.0 * rim;
            g = g * (1.0 - rim) + 189.0 * rim;
            b = b * (1.0 - rim) + 248.0 * rim;

            // 几何 `>` 符号 (#38bdf8)
            let d1 = dist_to_segment(px, py, 19.0, 22.0, 29.5, 32.0);
            let d2 = dist_to_segment(px, py, 29.5, 32.0, 19.0, 42.0);
            let a_chevron = (2.8 - d1.min(d2)).clamp(0.0, 1.0);
            r = r * (1.0 - a_chevron) + 56.0 * a_chevron;
            g = g * (1.0 - a_chevron) + 189.0 * a_chevron;
            b = b * (1.0 - a_chevron) + 248.0 * a_chevron;

            // 几何 `_` 光标横线 (#e6e9ef)
            let d3 = dist_to_segment(px, py, 33.5, 41.5, 45.5, 41.5);
            let a_bar = (2.4 - d3).clamp(0.0, 1.0);
            r = r * (1.0 - a_bar) + 230.0 * a_bar;
            g = g * (1.0 - a_bar) + 233.0 * a_bar;
            b = b * (1.0 - a_bar) + 239.0 * a_bar;

            let idx = (y * SIZE + x) * 4;
            rgba[idx] = r.round().clamp(0.0, 255.0) as u8;
            rgba[idx + 1] = g.round().clamp(0.0, 255.0) as u8;
            rgba[idx + 2] = b.round().clamp(0.0, 255.0) as u8;
            rgba[idx + 3] = (alpha_bg * 255.0).round().clamp(0.0, 255.0) as u8;
        }
    }

    Icon::from_rgba(rgba, SIZE as u32, SIZE as u32).ok()
}

#[cfg(target_os = "windows")]
mod single_instance {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;

    const ERROR_ALREADY_EXISTS: u32 = 183;
    const SW_RESTORE: i32 = 9;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateMutexW(lp_mutex_attributes: *const core::ffi::c_void, b_initial_owner: i32, lp_name: *const u16) -> isize;
        fn GetLastError() -> u32;
        fn CloseHandle(h_object: isize) -> i32;
    }

    #[link(name = "user32")]
    unsafe extern "system" {
        fn EnumWindows(lp_enum_func: extern "system" fn(isize, isize) -> i32, l_param: isize) -> i32;
        fn IsWindowVisible(hwnd: isize) -> i32;
        fn GetWindowTextW(hwnd: isize, lp_string: *mut u16, n_max_count: i32) -> i32;
        fn ShowWindow(hwnd: isize, n_cmd_show: i32) -> i32;
        fn SetForegroundWindow(hwnd: isize) -> i32;
    }

    pub struct SingleInstanceGuard(isize);

    impl Drop for SingleInstanceGuard {
        fn drop(&mut self) {
            if self.0 != 0 {
                unsafe {
                    CloseHandle(self.0);
                }
            }
        }
    }

    extern "system" fn enum_find_serial_ai(hwnd: isize, l_param: isize) -> i32 {
        unsafe {
            if IsWindowVisible(hwnd) == 0 {
                return 1;
            }
            let mut buf = [0u16; 256];
            let len = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
            if len > 0 {
                let title = String::from_utf16_lossy(&buf[..len as usize]);
                if title.starts_with("serialAI") {
                    let target = l_param as *mut isize;
                    *target = hwnd;
                    return 0;
                }
            }
            1
        }
    }

    pub fn acquire_or_focus_existing() -> Option<SingleInstanceGuard> {
        let name: Vec<u16> = OsStr::new("Local\\serialAI_SingleInstance_Mutex")
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        unsafe {
            let handle = CreateMutexW(core::ptr::null(), 0, name.as_ptr());
            if handle == 0 {
                return Some(SingleInstanceGuard(0));
            }
            if GetLastError() == ERROR_ALREADY_EXISTS {
                let mut found: isize = 0;
                EnumWindows(enum_find_serial_ai, (&mut found as *mut isize) as isize);
                if found != 0 {
                    ShowWindow(found, SW_RESTORE);
                    SetForegroundWindow(found);
                }
                CloseHandle(handle);
                return None;
            }
            Some(SingleInstanceGuard(handle))
        }
    }
}
