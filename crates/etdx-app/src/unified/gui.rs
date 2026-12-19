//! Windows entry: run the admin console inside this process and present it
//! in an embedded Wails v3 WebView2 window.
//!
//! Everything still ships in a single `etdx.exe`: the console server runs on a
//! background Tokio runtime, while the embedded Go shell is unpacked once and
//! started as the window process. Closing the window ends the shell, which
//! ends this process and its console server.

use std::io::{self, Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use etdx_console::{run as run_console, ConsoleConfig};

const DEFAULT_PORT: u16 = 8787;
const PORT_SCAN_LIMIT: u16 = 24;
const STARTUP_TIMEOUT: Duration = Duration::from_secs(30);
const PROBE_TIMEOUT: Duration = Duration::from_secs(45);

/// Diagnostic timing marks enabled by `ETDX_GUI_TIMING`; default output is untouched.
struct Timing {
    started: Instant,
    enabled: bool,
}

impl Timing {
    fn start() -> Self {
        Self {
            started: Instant::now(),
            enabled: std::env::var_os("ETDX_GUI_TIMING").is_some(),
        }
    }

    fn mark(&self, stage: &str) {
        if self.enabled {
            eprintln!(
                "GUI_TIMING {stage}={}ms",
                self.started.elapsed().as_millis()
            );
        }
    }
}

/// Start the console in-process, then hand the URL to the Wails shell.
pub fn run() -> io::Result<()> {
    let timing = Timing::start();
    // 统一 EXE 是控制台子系统程序，`cli`/`http`/`mcp` 需要标准输入输出；
    // 图形界面用不到这个控制台。双击启动时控制台只属于本进程，断开后窗口
    // 随之关闭；从终端启动时只断开本进程，终端窗口本身不受影响。
    let _ = consolex::detach();

    let db_path = data_dir().join("console.db");
    let smoke = std::env::var_os("ETDX_GUI_SMOKE").is_some();
    let (port, reused) = match pick_port(&db_path) {
        Startup::Start(port) => {
            start_console(port);
            (port, false)
        }
        Startup::Reuse(port) => {
            // Another process already serves this data directory. A second
            // collector would double-fetch every task, so this window just
            // attaches to the console that is already running.
            eprintln!(
                "ETDX_INSTANCE=reuse http://127.0.0.1:{port}/ 本窗口复用已在运行的实例（不重复采集）"
            );
            timing.mark("console_reused");
            (port, true)
        }
    };
    let url = format!("http://127.0.0.1:{port}/");
    let wait_for_console = !smoke && !reused;
    // Smoke must know the console is ready before spawning so the probe
    // contract stays unchanged. A normal window opens immediately and lets the
    // Wails shell show a loading page while the console warms its gateway pool
    // and binds the listener.
    let ready = if smoke && !reused {
        let ready = wait_for_health(port);
        timing.mark(if ready {
            "console_ready"
        } else {
            "console_timeout"
        });
        ready
    } else {
        true
    };

    // Prefer the runtime packed into this executable so a clean Windows install
    // needs nothing else. Falls back to the system runtime for developer builds.
    let browser_dir = match crate::webview2::installed_dir() {
        Some(dir) => {
            std::env::set_var("WEBVIEW2_BROWSER_EXECUTABLE_FOLDER", &dir);
            eprintln!("WEBVIEW2_RUNTIME={}", dir.display());
            // Reported even when the smoke probe passes: a trimmed runtime that
            // kept the renderer but dropped the CDM still has to be caught.
            eprintln!(
                "WEBVIEW2_COMPONENTS {}",
                crate::webview2::Components::of(&dir).describe()
            );
            Some(dir)
        }
        None if crate::webview2::RUNTIME_ZIP.is_some() => {
            eprintln!("WEBVIEW2_RUNTIME=unpack-failed; using the system runtime");
            None
        }
        None => {
            eprintln!("WEBVIEW2_RUNTIME=system");
            None
        }
    };
    timing.mark("webview2_runtime");

    let shell = crate::wails_shell::installed_shell()?;
    timing.mark("shell_ready");
    let user_data = data_dir().join("webview2-data");
    let _ = std::fs::create_dir_all(&user_data);
    let mut command = Command::new(&shell);
    command.arg("--url").arg(&url);
    command.env("ETDX_WEBVIEW2_USER_DATA", &user_data);
    // Keep the child attached to our stdin pipe; the Go shell exits when the
    // pipe reaches EOF, which also covers an unclean exit of this process.
    command.env("ETDX_PARENT_WATCH", "1");
    command.stdin(Stdio::piped());
    if let Some(dir) = &browser_dir {
        command.env("ETDX_WEBVIEW2_DIR", dir);
    }
    if smoke {
        command.arg("--smoke");
    }
    if wait_for_console {
        command.arg("--wait");
    }
    if !ready {
        command.arg("--error");
    }

    if smoke {
        let mut child = command.spawn()?;
        timing.mark("shell_spawned");
        let deadline = Instant::now() + PROBE_TIMEOUT;
        loop {
            if let Some(status) = child.try_wait()? {
                timing.mark("shell_exit");
                if status.success() && ready {
                    println!("GUI_SMOKE_OK target={url}");
                    return Ok(());
                }
                println!("GUI_SMOKE_FAILED status={status} console_ready={ready}");
                return Err(io::Error::other("Wails 桌面外壳冒烟失败"));
            }
            if Instant::now() >= deadline {
                let _ = child.kill();
                let _ = child.wait();
                timing.mark("shell_timeout");
                println!("GUI_SMOKE_FAILED timeout waiting for the capability probe");
                return Err(io::Error::other("Wails 桌面外壳冒烟超时"));
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    let mut child = command.spawn()?;
    // `Child::wait` closes stdin before blocking; keep the pipe write end alive
    // so the shell's parent watchdog only fires when this process really exits.
    let _stdin = child.stdin.take();
    timing.mark("shell_spawned");
    let status = child.wait()?;
    timing.mark("shell_exit");
    if status.success() {
        Ok(())
    } else {
        Err(io::Error::other(format!(
            "Wails 桌面外壳退出异常: {status}"
        )))
    }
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
            pool_size: etdx_console::DEFAULT_POOL_SIZE,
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
    if let Some(directory) = std::env::var_os("ETDX_DATA_DIR") {
        let directory = PathBuf::from(directory);
        let _ = std::fs::create_dir_all(&directory);
        return directory;
    }
    if let Some(appdata) = std::env::var_os("APPDATA") {
        let directory = PathBuf::from(appdata).join("etdx");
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
    let stored = etdx_store::Store::open_readonly(db).ok().and_then(|store| {
        store
            .get_setting(etdx_console::api_settings::CONSOLE_PORT)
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
    /// An etdx console already serves our data directory on this port.
    Reuse(u16),
}

/// Picks the console port, or finds the instance that already owns this data.
///
/// Two processes pointed at one `console.db` would both run the scheduler and
/// double-fetch every task, so the default port doubles as the single-instance
/// guard: an etdx console answering there with the same database path wins.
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

/// True when the console on `port` reports itself as etdx and names `db`.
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
