#[path = "unified/browser.rs"]
mod browser;
#[path = "unified/bundle.rs"]
mod bundle;
#[path = "unified/cache.rs"]
mod cache;
#[path = "cli/mod.rs"]
mod cli;
#[path = "unified/doctor.rs"]
mod doctor;
#[path = "unified/health_probe.rs"]
mod health_probe;
#[path = "etdx-http.rs"]
mod http_entry;
#[path = "etdx-mcp.rs"]
mod mcp_entry;
#[path = "unified/upgrade.rs"]
mod upgrade;
#[path = "unified/wails_shell.rs"]
mod wails_shell;
#[path = "unified/webview2.rs"]
mod webview2;

#[cfg(windows)]
#[path = "unified/gui.rs"]
mod gui;

use std::ffi::OsString;
use std::process::ExitCode;

const HELP: &str = "etdx 统一工具\n\n用法:\n  etdx                     启动图形界面（Windows）\n  etdx gui                 启动图形界面（Windows）\n  etdx console             启动控制台并在浏览器中打开\n  etdx cli <命令> [参数]   运行行情命令行\n  etdx http [参数]         启动 HTTP/WebSocket 服务\n  etdx mcp                 启动 MCP stdio 服务\n  etdx doctor              检查运行环境\n  etdx upgrade <命令>      查看状态或安装本地升级包\n  etdx usage               显示运行说明\n  etdx license             显示许可全文\n  etdx about               显示版本与构建信息\n  etdx <原生命令> [参数]   兼容原有 CLI 用法\n\n示例:\n  etdx quote sz000001 --depth\n  etdx cli kline sz000001 --count 100\n  etdx http --host 127.0.0.1 --port 8000\n  etdx console --port 8787\n  etdx upgrade install --file D:\\updates\\etdx.exe --sha256 <SHA256>";

fn main() -> ExitCode {
    dispatch(std::env::args_os().collect())
}

fn dispatch(argv: Vec<OsString>) -> ExitCode {
    let mode = argv.get(1).and_then(|value| value.to_str()).unwrap_or("");
    match mode {
        "" => {
            #[cfg(windows)]
            {
                run_gui()
            }
            #[cfg(not(windows))]
            {
                println!("{HELP}");
                ExitCode::SUCCESS
            }
        }
        "-h" | "--help" | "help" => {
            println!("{HELP}");
            ExitCode::SUCCESS
        }
        "-V" | "--version" => {
            println!("etdx {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        "gui" => run_gui(),
        "console" => match browser::run(&argv[2..]) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => fail(&error),
        },
        "cli" => {
            let mut cli_argv = Vec::with_capacity(argv.len());
            cli_argv.push(argv.first().cloned().unwrap_or_else(|| "etdx".into()));
            cli_argv.extend(argv.into_iter().skip(2));
            cli::main_with_args(cli_argv)
        }
        "http" => {
            let mut http_argv = vec![OsString::from("etdx-http")];
            http_argv.extend(argv.into_iter().skip(2));
            match block_on(http_entry::run_with_args(http_argv)) {
                Ok(Ok(())) => ExitCode::SUCCESS,
                Ok(Err(error)) => fail(&error),
                Err(error) => fail(&error),
            }
        }
        "mcp" => match mcp_entry::run() {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => fail(&error),
        },
        "doctor" => match doctor::run() {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => fail(&error),
        },
        "upgrade" => match upgrade::run(&argv[2..]) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => fail(&error),
        },
        "usage" | "--usage" => {
            print!("{}", bundle::usage());
            ExitCode::SUCCESS
        }
        "license" | "--license" => {
            print!("{}", bundle::LICENSE);
            ExitCode::SUCCESS
        }
        "about" | "--about" => {
            print!("{}", bundle::about());
            ExitCode::SUCCESS
        }
        _ => cli::main_with_args(argv),
    }
}

#[cfg(windows)]
fn run_gui() -> ExitCode {
    match gui::run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => fail(&error),
    }
}

#[cfg(not(windows))]
fn run_gui() -> ExitCode {
    fail("图形界面仅提供 Windows 版本；Linux/macOS 请使用 cli、http 或 mcp。")
}

fn fail(error: impl std::fmt::Display) -> ExitCode {
    eprintln!("错误: {error}");
    ExitCode::FAILURE
}

fn block_on<T>(future: impl std::future::Future<Output = T>) -> std::io::Result<T> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    Ok(runtime.block_on(future))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cli_mode_forwards_arguments() {
        let args = vec![
            OsString::from("etdx"),
            OsString::from("cli"),
            OsString::from("version"),
        ];
        assert_eq!(dispatch(args), ExitCode::SUCCESS);
    }

    #[test]
    fn bundled_info_commands_succeed() {
        for mode in ["usage", "license", "about"] {
            let args = vec![OsString::from("etdx"), OsString::from(mode)];
            assert_eq!(dispatch(args), ExitCode::SUCCESS, "mode {mode}");
        }
    }
}
