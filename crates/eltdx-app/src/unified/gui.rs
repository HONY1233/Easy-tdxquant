//! Windows entry: run the admin console inside this process and embed it in WebView2.
//!
//! Everything ships in a single `eltdx.exe`: the console server runs on a
//! background Tokio runtime, and the foreground thread owns a tao window with a
//! WebView2 surface pointed at it. Closing the window ends the process.

use std::io::{self, Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use eltdx_console::{run as run_console, ConsoleConfig};
use tao::dpi::LogicalSize;
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoop};
use tao::window::WindowBuilder;
use wry::WebViewBuilder;

const DEFAULT_PORT: u16 = 8787;
const PORT_SCAN_LIMIT: u16 = 24;
const STARTUP_TIMEOUT: Duration = Duration::from_secs(30);
const PROBE_TIMEOUT: Duration = Duration::from_secs(45);

/// Smoke-only probe: report whether this runtime can render PDFs and play
/// Widevine-protected media, then hand the answer back over web messaging.
///
/// `navigator.pdfViewerEnabled` is false when the PDF payload is missing from a
/// trimmed runtime; requesting the `com.widevine.alpha` key system fails unless
/// the CDM is present. The result travels over WebView2's native channel so the
/// check exercises the real engine instead of the files on disk.
const PROBE_SCRIPT: &str = r#"(function () {
  var settled = false;
  function send(text) {
    try { window.chrome.webview.postMessage(text); return; } catch (e) {}
    try { window.ipc.postMessage(text); } catch (e) {}
  }
  function finish(widevine) {
    if (settled) { return; }
    settled = true;
    send('pdf=' + (navigator.pdfViewerEnabled ? 1 : 0) + ' widevine=' + widevine);
  }
  setTimeout(function () { finish(0); }, 8000);
  try {
    navigator.requestMediaKeySystemAccess('com.widevine.alpha', [{
      initDataTypes: ['cenc'],
      audioCapabilities: [{ contentType: 'audio/mp4; codecs="mp4a.40.2"' }],
      videoCapabilities: [{ contentType: 'video/mp4; codecs="avc1.42E01E"' }]
    }]).then(function () { finish(1); }, function () { finish(0); });
  } catch (e) { finish(0); }
})();"#;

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
<p>本地服务在限定时间内没有通过健康检查，通常是端口被占用或数据库目录不可写。</p>
<p>请关闭本窗口后重试；也可以先用 <code>eltdx doctor</code> 查看环境。</p>
</main></body></html>"#;

/// Start the console in-process, then open a WebView2 window on it.
pub fn run() -> io::Result<()> {
    // 统一 EXE 是控制台子系统程序，`cli`/`http`/`mcp` 需要标准输入输出；
    // 图形界面用不到这个控制台。双击启动时控制台只属于本进程，断开后窗口
    // 随之关闭；从终端启动时只断开本进程，终端窗口本身不受影响。
    let _ = consolex::detach();

    let db_path = data_dir().join("console.db");
    let (port, ready) = match pick_port(&db_path) {
        Startup::Start(port) => {
            start_console(port);
            (port, wait_for_health(port))
        }
        Startup::Reuse(port) => {
            // Another process already serves this data directory. A second
            // collector would double-fetch every task, so this window just
            // attaches to the console that is already running.
            eprintln!(
                "ELTDX_INSTANCE=reuse http://127.0.0.1:{port}/ 本窗口复用已在运行的实例（不重复采集）"
            );
            (port, true)
        }
    };
    let url = format!("http://127.0.0.1:{port}/");
    let smoke = std::env::var_os("ELTDX_GUI_SMOKE").is_some();

    // Prefer the runtime packed into this executable so a clean Windows install
    // needs nothing else. Falls back to the system runtime for developer builds.
    match crate::webview2::installed_dir() {
        Some(dir) => {
            std::env::set_var("WEBVIEW2_BROWSER_EXECUTABLE_FOLDER", &dir);
            eprintln!("WEBVIEW2_RUNTIME={}", dir.display());
            // Reported even when the smoke probe passes: a trimmed runtime that
            // kept the renderer but dropped the CDM still has to be caught.
            eprintln!(
                "WEBVIEW2_COMPONENTS {}",
                crate::webview2::Components::of(&dir).describe()
            );
        }
        None if crate::webview2::RUNTIME_ZIP.is_some() => {
            eprintln!("WEBVIEW2_RUNTIME=unpack-failed; using the system runtime");
        }
        None => eprintln!("WEBVIEW2_RUNTIME=system"),
    }

    let event_loop = EventLoop::new();
    let window = WindowBuilder::new()
        .with_title("eltdx 控制台")
        .with_inner_size(LogicalSize::new(1360.0, 900.0))
        .with_min_inner_size(LogicalSize::new(960.0, 640.0))
        .build(&event_loop)
        .map_err(|error| io::Error::other(error.to_string()))?;

    let builder = if smoke {
        let probe_url = url.clone();
        WebViewBuilder::new()
            .with_initialization_script(PROBE_SCRIPT)
            .with_ipc_handler(move |request: wry::http::Request<String>| {
                let caps = request.body().clone();
                println!("WEBVIEW2_CAPS {caps}");
                if ready && caps.contains("pdf=1") && caps.contains("widevine=1") {
                    println!("GUI_SMOKE_OK target={probe_url}");
                    std::process::exit(0);
                }
                println!("GUI_SMOKE_FAILED caps={caps} console_ready={ready}");
                std::process::exit(1);
            })
    } else {
        WebViewBuilder::new()
    };
    let builder = if ready {
        builder.with_url(url.clone())
    } else {
        builder.with_html(FAILED_CONSOLE_HTML)
    };
    let _webview = builder
        .build(&window)
        .map_err(|error| io::Error::other(error.to_string()))?;

    // The probe reports from inside the page; if it never does, fail the smoke
    // run instead of hanging the pipeline.
    let deadline = Instant::now() + PROBE_TIMEOUT;
    event_loop.run(move |event, _, control_flow| {
        if smoke {
            if Instant::now() >= deadline {
                println!("GUI_SMOKE_FAILED timeout waiting for the capability probe");
                std::process::exit(1);
            }
            *control_flow = ControlFlow::WaitUntil(deadline);
        } else {
            *control_flow = ControlFlow::Wait;
        }
        if let Event::WindowEvent {
            event: WindowEvent::CloseRequested,
            ..
        } = event
        {
            *control_flow = ControlFlow::Exit;
        }
    });
}

fn start_console(port: u16) {
    std::thread::spawn(move || {
        let Ok(runtime) = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
        else {
            return;
        };
        let config = ConsoleConfig {
            bind: IpAddr::V4(Ipv4Addr::LOCALHOST),
            port,
            db_path: data_dir().join("console.db"),
            pool_size: eltdx_console::DEFAULT_POOL_SIZE,
            // Two connection groups (200 securities) are reserved for live
            // quotes. Leaving this at 0 would not just save throughput: it
            // would leave /api/stream unmounted, so the quotes page - which
            // ships in this same window - could never work in the desktop
            // build. The window exists to be looked at; a live panel that
            // cannot connect is the one thing it must not ship.
            //
            // 2 of the 8 gateway connections leaves 6 for collection.
            stream_conns: 2,
            token: None,
            restartable: false,
        };
        let _ = runtime.block_on(run_console(config));
    });
}

fn data_dir() -> PathBuf {
    // Portable mode wins: a copied directory keeps its database instead of
    // silently falling back to the machine-wide `%APPDATA%` location.
    if let Some(directory) = std::env::var_os("ELTDX_DATA_DIR") {
        let directory = PathBuf::from(directory);
        let _ = std::fs::create_dir_all(&directory);
        return directory;
    }
    if let Some(appdata) = std::env::var_os("APPDATA") {
        let directory = PathBuf::from(appdata).join("eltdx");
        let _ = std::fs::create_dir_all(&directory);
        return directory;
    }
    std::env::current_exe()
        .ok()
        .and_then(|path| path.parent().map(std::path::Path::to_path_buf))
        .unwrap_or_else(|| PathBuf::from("."))
}

/// Port stored through the settings API, or the built-in default.
///
/// Read-only and best-effort: a missing or unreadable database must not stop
/// the window from opening, and an out-of-range value is ignored rather than
/// trusted. The stored value is a preference, not a guarantee — if it is busy,
/// `pick_port` still falls through to the next free port.
fn preferred_port(db: &Path) -> u16 {
    let stored = eltdx_store::Store::open_readonly(db)
        .ok()
        .and_then(|store| {
            store
                .get_setting(eltdx_console::api_settings::CONSOLE_PORT)
                .ok()
                .flatten()
        });
    stored
        .and_then(|value| value.trim().parse::<u16>().ok())
        .filter(|port| *port >= 1024)
        .unwrap_or(DEFAULT_PORT)
}

/// What a launch should do with a port.
enum Startup {
    /// Nothing owns this port: start the console here.
    Start(u16),
    /// An eltdx console already serves our data directory on this port.
    Reuse(u16),
}

/// Picks the console port, or finds the instance that already owns this data.
///
/// Two processes pointed at one `console.db` would both run the scheduler and
/// double-fetch every task, so the default port doubles as the single-instance
/// guard: an eltdx console answering there with the same database path wins.
/// A port held by unrelated software is skipped rather than reported as ours.
fn pick_port(db: &Path) -> Startup {
    let preferred = preferred_port(db);
    for port in preferred..preferred.saturating_add(PORT_SCAN_LIMIT) {
        if TcpListener::bind((Ipv4Addr::LOCALHOST, port)).is_ok() {
            return Startup::Start(port);
        }
        if serves_database(port, db) {
            return Startup::Reuse(port);
        }
    }
    // Every candidate is taken; take whatever the OS gives us. The store is
    // still protected from double collectors by the check above on the common
    // path, and this branch keeps the app usable when the range is crowded.
    TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .and_then(|listener| listener.local_addr())
        .map_or(Startup::Start(DEFAULT_PORT), |address| {
            Startup::Start(address.port())
        })
}

/// True when the console on `port` reports itself as eltdx and names `db`.
fn serves_database(port: u16, db: &Path) -> bool {
    health_body(port).is_some_and(|response| crate::health_probe::owns_database(&response, db))
}

fn wait_for_health(port: u16) -> bool {
    let deadline = Instant::now() + STARTUP_TIMEOUT;
    while Instant::now() < deadline {
        if health_body(port).is_some() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    false
}

/// Reads `/api/health`, returning the raw response only on HTTP 200.
fn health_body(port: u16) -> Option<String> {
    let address = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let mut stream = TcpStream::connect_timeout(&address, Duration::from_millis(400)).ok()?;
    stream
        .set_read_timeout(Some(Duration::from_millis(1200)))
        .ok()?;
    let request =
        format!("GET /api/health HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n");
    stream.write_all(request.as_bytes()).ok()?;
    let mut response = String::new();
    stream.read_to_string(&mut response).ok()?;
    (response.starts_with("HTTP/1.1 200") || response.starts_with("HTTP/1.0 200"))
        .then_some(response)
}
