//! Windows unified entry: serve the local admin console and embed it in WebView2.
//!
//! The console ships as a separate `eltdx-console.exe` next to this binary:
//! `eltdx-console` already depends on `eltdx-tools`, so linking it here would
//! create a dependency cycle. This module therefore owns only the child process
//! lifetime and the embedded browser surface.

use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use tao::dpi::LogicalSize;
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoop};
use tao::window::WindowBuilder;
use wry::WebViewBuilder;

const CONSOLE_BINARY: &str = "eltdx-console.exe";
const DEFAULT_PORT: u16 = 8787;
const PORT_SCAN_LIMIT: u16 = 24;
const STARTUP_TIMEOUT: Duration = Duration::from_secs(25);

const MISSING_CONSOLE_HTML: &str = r#"<!doctype html>
<html lang="zh-CN"><head><meta charset="utf-8"><title>eltdx 控制台</title>
<style>
body{font-family:system-ui,-apple-system,"Segoe UI",sans-serif;background:#f5f6f8;color:#1f2329;margin:0;padding:48px}
main{max-width:640px;margin:0 auto;background:#fff;border:1px solid #e5e6eb;border-radius:12px;padding:32px}
h1{font-size:20px;margin:0 0 12px}
p{line-height:1.7;margin:8px 0;color:#4e5969}
code{background:#f2f3f5;padding:2px 6px;border-radius:4px;font-size:13px}
</style></head>
<body><main>
<h1>找不到控制台组件</h1>
<p>本程序需要在同一目录下放置 <code>eltdx-console.exe</code> 才能显示控制台界面。</p>
<p>请重新解压完整的 zip 包，不要只复制单个 exe 文件。命令行入口 <code>eltdx cli</code>、<code>eltdx http</code>、<code>eltdx mcp</code> 不依赖控制台组件。</p>
</main></body></html>"#;

const FAILED_CONSOLE_HTML: &str = r#"<!doctype html>
<html lang="zh-CN"><head><meta charset="utf-8"><title>eltdx 控制台</title>
<style>
body{font-family:system-ui,-apple-system,"Segoe UI",sans-serif;background:#f5f6f8;color:#1f2329;margin:0;padding:48px}
main{max-width:640px;margin:0 auto;background:#fff;border:1px solid #e5e6eb;border-radius:12px;padding:32px}
h1{font-size:20px;margin:0 0 12px}
p{line-height:1.7;margin:8px 0;color:#4e5969}
code{background:#f2f3f5;padding:2px 6px;border-radius:4px;font-size:13px}
</style></head>
<body><main>
<h1>控制台没有启动</h1>
<p>已找到 <code>eltdx-console.exe</code>，但它在限定时间内没有通过健康检查。</p>
<p>请关闭本窗口后重试；如果反复失败，在命令行运行 <code>eltdx-console.exe --port 8787</code> 查看具体报错。</p>
</main></body></html>"#;

/// Start the console for this session, then open a WebView2 window on it.
pub fn run() -> io::Result<()> {
    let mut server = ServerProcess::default();
    let endpoint = server.start(console_path().as_deref());

    let event_loop = EventLoop::new();
    let window = WindowBuilder::new()
        .with_title("eltdx 控制台")
        .with_inner_size(LogicalSize::new(1360.0, 900.0))
        .with_min_inner_size(LogicalSize::new(960.0, 640.0))
        .build(&event_loop)
        .map_err(|error| io::Error::other(error.to_string()))?;

    let builder = WebViewBuilder::new();
    let builder = match &endpoint {
        Ok(url) => builder.with_url(url.clone()),
        Err(ConsoleStart::MissingBinary) => builder.with_html(MISSING_CONSOLE_HTML),
        Err(ConsoleStart::Unresponsive) => builder.with_html(FAILED_CONSOLE_HTML),
    };
    let _webview = builder
        .build(&window)
        .map_err(|error| io::Error::other(error.to_string()))?;

    let mut server = Some(server);

    // Headless smoke: prove the console booted and WebView2 initialised, then exit.
    if std::env::var_os("ELTDX_GUI_SMOKE").is_some() {
        let target = match &endpoint {
            Ok(url) => url.as_str(),
            Err(ConsoleStart::MissingBinary) => "missing-binary",
            Err(ConsoleStart::Unresponsive) => "unresponsive",
        };
        println!("GUI_SMOKE_OK target={target}");
        drop(server.take());
        std::process::exit(0);
    }

    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;
        if let Event::WindowEvent {
            event: WindowEvent::CloseRequested,
            ..
        } = event
        {
            drop(server.take());
            *control_flow = ControlFlow::Exit;
        }
    });
}

#[derive(Clone, Copy)]
enum ConsoleStart {
    MissingBinary,
    Unresponsive,
}

#[derive(Default)]
struct ServerProcess {
    child: Option<Child>,
}

impl ServerProcess {
    /// Start a console for this session, or attach to one already listening.
    fn start(&mut self, console: Option<&Path>) -> Result<String, ConsoleStart> {
        let Some(console) = console else {
            if wait_for_health(DEFAULT_PORT) {
                return Ok(format!("http://127.0.0.1:{DEFAULT_PORT}/"));
            }
            return Err(ConsoleStart::MissingBinary);
        };

        let port = pick_port();
        let spawn = Command::new(console)
            .arg("--port")
            .arg(port.to_string())
            .arg("--db")
            .arg(data_dir().join("console.db"))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();

        match spawn {
            Ok(child) => self.child = Some(child),
            Err(_) => {
                if wait_for_health(DEFAULT_PORT) {
                    return Ok(format!("http://127.0.0.1:{DEFAULT_PORT}/"));
                }
                return Err(ConsoleStart::Unresponsive);
            }
        }

        if wait_for_health(port) {
            Ok(format!("http://127.0.0.1:{port}/"))
        } else {
            self.stop();
            Err(ConsoleStart::Unresponsive)
        }
    }

    fn stop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Drop for ServerProcess {
    fn drop(&mut self) {
        self.stop();
    }
}

fn console_path() -> Option<PathBuf> {
    let candidate = console_directory()?.join(CONSOLE_BINARY);
    candidate.is_file().then_some(candidate)
}

fn console_directory() -> Option<PathBuf> {
    std::env::current_exe()
        .ok()?
        .parent()
        .map(Path::to_path_buf)
}

fn data_dir() -> PathBuf {
    if let Some(appdata) = std::env::var_os("APPDATA") {
        let directory = PathBuf::from(appdata).join("eltdx");
        let _ = std::fs::create_dir_all(&directory);
        return directory;
    }
    console_directory().unwrap_or_else(|| PathBuf::from("."))
}

fn pick_port() -> u16 {
    for port in DEFAULT_PORT..DEFAULT_PORT.saturating_add(PORT_SCAN_LIMIT) {
        if TcpListener::bind((Ipv4Addr::LOCALHOST, port)).is_ok() {
            return port;
        }
    }
    TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .and_then(|listener| listener.local_addr())
        .map(|address| address.port())
        .unwrap_or(DEFAULT_PORT)
}

fn wait_for_health(port: u16) -> bool {
    let deadline = Instant::now() + STARTUP_TIMEOUT;
    while Instant::now() < deadline {
        if health_ok(port) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    false
}

fn health_ok(port: u16) -> bool {
    let address = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let Ok(mut stream) = TcpStream::connect_timeout(&address, Duration::from_millis(400)) else {
        return false;
    };
    let _ = stream.set_read_timeout(Some(Duration::from_millis(1200)));
    let request =
        format!("GET /api/health HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n");
    if stream.write_all(request.as_bytes()).is_err() {
        return false;
    }
    let mut response = String::new();
    if stream.read_to_string(&mut response).is_err() {
        return false;
    }
    response.starts_with("HTTP/1.1 200") || response.starts_with("HTTP/1.0 200")
}
