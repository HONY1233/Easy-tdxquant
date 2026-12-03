//! Browser mode: run the console inside this process and open the default
//! browser on it.
//!
//! The desktop window is implicitly trusted — only this process can reach it.
//! A browser tab is not, so this mode mints a per-process token and puts it in
//! the launch URL. The first navigation exchanges it for an HttpOnly cookie
//! (`eltdx_console::auth`), which keeps the token out of the address bar and
//! out of browser history.

use std::ffi::OsString;
use std::io::{self, Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use eltdx_console::server::Served;
use eltdx_console::{auth, run as run_console, ConsoleConfig, DEFAULT_POOL_SIZE};

const DEFAULT_PORT: u16 = 8787;
const PORT_SCAN_LIMIT: u16 = 24;
const STARTUP_TIMEOUT: Duration = Duration::from_secs(30);

const USAGE: &str = "\
eltdx console — 在浏览器里打开控制台

用法:
  eltdx console [选项]

选项:
  --port <PORT>   指定端口（默认读取设置，其次 8787）
  --no-open       只启动服务，不自动打开浏览器
  -h, --help      显示本帮助

每次启动都会生成一个临时访问令牌，并只对本次进程有效。
";

pub fn run(args: &[OsString]) -> io::Result<()> {
    let mut requested_port = None;
    let mut open_browser = true;
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        match arg.to_str() {
            Some("--port") => requested_port = Some(parse_port(iter.next())?),
            Some("--no-open") => open_browser = false,
            Some("-h") | Some("--help") => {
                println!("{USAGE}");
                return Ok(());
            }
            Some(other) if other.starts_with('-') => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("未知参数 {other}"),
                ));
            }
            _ => {}
        }
    }

    let db = data_dir().join("console.db");
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(|error| io::Error::other(error.to_string()))?;

    // `--port` only seeds the first launch. After a restart the settings page
    // is authoritative, otherwise a changed port would never take effect.
    let mut first_pass = true;
    // The loopback token survives restarts: cookies are host-scoped, not
    // port-scoped, so keeping it lets the open tab follow a new port without
    // asking the user to re-paste a token from the terminal.
    let mut session_plain: Option<String> = None;
    loop {
        // Re-read on every pass: a restart is how a port or LAN change from
        // the settings page takes effect.
        let (remote, stored_hash) = stored_security(&db);
        let bind = if remote {
            IpAddr::V4(Ipv4Addr::UNSPECIFIED)
        } else {
            IpAddr::V4(Ipv4Addr::LOCALHOST)
        };
        let preferred = if first_pass {
            requested_port.unwrap_or_else(|| stored_port(&db))
        } else {
            stored_port(&db)
        };
        first_pass = false;
        let port = match choose_port(bind, preferred, &db) {
            Startup::Start(port) => port,
            Startup::Reuse(port) => {
                println!("已有控制台在使用这个数据库: http://127.0.0.1:{port}/");
                println!("请用该实例启动时显示的令牌打开，或先关闭它再运行本命令。");
                break;
            }
        };

        // Loopback browser mode mints a throwaway token and can auto-open. LAN
        // mode can only use the persisted hash: the plaintext was shown once
        // when it was created and is deliberately not recoverable.
        let (token, launch_token, fresh_token) = if remote {
            match stored_hash.filter(|hash| !hash.trim().is_empty()) {
                Some(hash) => (auth::Token::hashed(hash), None, false),
                None => {
                    runtime.shutdown_timeout(Duration::from_secs(5));
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "已开启局域网访问但没有访问令牌：先关闭局域网，或重新生成令牌",
                    ));
                }
            }
        } else {
            let fresh = session_plain.is_none();
            let plain = session_plain.get_or_insert_with(auth::random_token).clone();
            (auth::Token::plain(plain.clone()), Some(plain), fresh)
        };

        if let Some(plain) = &launch_token {
            let url = format!("http://127.0.0.1:{port}/?token={plain}");
            println!("eltdx console: {url}");
            if fresh_token {
                println!("访问令牌: {plain}（只在本进程有效）");
                if open_browser {
                    let target = url.clone();
                    std::thread::spawn(move || {
                        if wait_for_health(port) {
                            open_in_browser(&target);
                        }
                    });
                }
            }
        } else {
            let host = local_ip().map_or_else(|| "<本机局域网 IP>".to_owned(), |ip| ip.to_string());
            println!("局域网模式已开启: http://{host}:{port}/");
            println!("首次访问请带上已保存的令牌: http://{host}:{port}/?token=<令牌>");
            println!("令牌只在创建或重置时显示一次，本程序不再保存明文。");
        }

        let config = ConsoleConfig {
            bind,
            port,
            db_path: db.clone(),
            pool_size: DEFAULT_POOL_SIZE,
            // Same reservation as the desktop window: the quotes panel ships in
            // the same UI, and an unmounted stream would leave it dead.
            stream_conns: 2,
            token: Some(token),
            restartable: true,
        };
        match runtime.block_on(run_console(config)) {
            Ok(Served::Restarted) => {
                println!("设置已保存，正在按新端口重启控制台…");
            }
            Ok(Served::Stopped) => break,
            Err(error) => {
                runtime.shutdown_timeout(Duration::from_secs(5));
                return Err(io::Error::other(error.to_string()));
            }
        }
    }

    runtime.shutdown_timeout(Duration::from_secs(5));
    Ok(())
}

fn parse_port(value: Option<&OsString>) -> io::Result<u16> {
    let raw = value.and_then(|value| value.to_str()).unwrap_or_default();
    match raw.trim().parse::<u16>() {
        Ok(port) if port >= 1024 => Ok(port),
        _ => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "--port 需要 1024–65535",
        )),
    }
}

fn stored_port(db: &Path) -> u16 {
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

fn stored_security(db: &Path) -> (bool, Option<String>) {
    let Ok(store) = eltdx_store::Store::open_readonly(db) else {
        return (false, None);
    };
    let remote = store
        .get_setting("security.remote_bind")
        .ok()
        .flatten()
        .is_some_and(|value| value == "true");
    let hash = store.get_setting("security.token_hash").ok().flatten();
    (remote, hash)
}

fn local_ip() -> Option<IpAddr> {
    // A UDP connect performs no traffic; it only asks the routing table which
    // local address would be used, which is exactly the LAN address a phone
    // or another computer needs.
    let socket = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("8.8.8.8:80").ok()?;
    Some(socket.local_addr().ok()?.ip())
}

enum Startup {
    Start(u16),
    Reuse(u16),
}

/// Picks a free port near the preference, but never starts a second collector
/// against the same database — that would double-fetch every task.
fn choose_port(bind: IpAddr, preferred: u16, db: &Path) -> Startup {
    for offset in 0..PORT_SCAN_LIMIT {
        let port = preferred.saturating_add(offset);
        if TcpListener::bind(SocketAddr::new(bind, port)).is_ok() {
            return Startup::Start(port);
        }
        if serves_database(port, db) {
            return Startup::Reuse(port);
        }
    }
    TcpListener::bind(SocketAddr::new(bind, 0))
        .ok()
        .and_then(|listener| listener.local_addr().ok())
        .map_or(Startup::Start(DEFAULT_PORT), |address| {
            Startup::Start(address.port())
        })
}

fn data_dir() -> PathBuf {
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
        .and_then(|path| path.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| PathBuf::from("."))
}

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

fn health_body(port: u16) -> Option<String> {
    let address = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let mut stream = TcpStream::connect_timeout(&address, Duration::from_millis(300)).ok()?;
    stream.set_read_timeout(Some(Duration::from_secs(1))).ok()?;
    let request =
        format!("GET /api/health HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n");
    stream.write_all(request.as_bytes()).ok()?;
    let mut body = String::new();
    stream.read_to_string(&mut body).ok()?;
    Some(body)
}

fn open_in_browser(url: &str) {
    #[cfg(target_os = "windows")]
    {
        // `start` treats the first quoted argument as a window title.
        let _ = std::process::Command::new("cmd")
            .args(["/C", "start", "", url])
            .spawn();
    }
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("open").arg(url).spawn();
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let _ = std::process::Command::new("xdg-open").arg(url).spawn();
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos", unix)))]
    {
        let _ = url;
    }
}
