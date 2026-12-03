//! `eltdx-console` binary: the loopback admin console for Easy-tdxquant.

use std::net::{IpAddr, Ipv4Addr};
use std::path::PathBuf;
use std::process::ExitCode;

use eltdx_console::{run, ConsoleConfig, DEFAULT_POOL_SIZE, MAX_POOL_SIZE};

const USAGE: &str = "\
eltdx-console — 本地管理控制台

用法:
  eltdx-console [选项]

选项:
  --bind <ADDR>                 监听地址，默认 127.0.0.1
  --port <PORT>                 监听端口，默认 8787
  --db <PATH>                   SQLite 数据库文件，默认 data/console.db
  --pool-size <N>               网关连接数，默认 8，上限 32
  --stream-conns <N>            划给实时行情的连接数，默认 0（不启用）
  -h, --help                    显示本帮助

`--pool-size` 决定采集的真实吞吐上限：单条连接会把所有请求串行化，
并发设得比连接数高只会让分片互相排队直到超时。任务的「并发」不应超过此值。

`--stream-conns` 为 WebSocket 实时行情预留连接，采集只能用剩下的
`pool-size - stream-conns` 条。订阅按每 100 只证券占用一条连接，占用是
长期的，所以这里必须静态扣减，不能事后再算。设为 0 时不挂载该端点。

控制台没有登录体系，只允许绑定本机回环地址（127.0.0.1 / ::1）。
";

struct Args {
    bind: IpAddr,
    port: u16,
    db: PathBuf,
    pool_size: usize,
    stream_conns: usize,
}

enum Parsed {
    Help,
    Run(Args),
}

fn main() -> ExitCode {
    let parsed = match parse(std::env::args().skip(1)) {
        Ok(parsed) => parsed,
        Err(message) => {
            eprintln!("参数错误: {message}\n\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    let args = match parsed {
        Parsed::Help => {
            println!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        Parsed::Run(args) => args,
    };

    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("无法创建运行时: {error}");
            return ExitCode::FAILURE;
        }
    };
    if !args.bind.is_loopback() {
        eprintln!(
            "拒绝启动: 控制台没有登录体系，只允许绑定回环地址（当前 {}）",
            args.bind
        );
        return ExitCode::from(2);
    }
    let config = ConsoleConfig {
        bind: args.bind,
        port: args.port,
        db_path: args.db.clone(),
        pool_size: args.pool_size,
        stream_conns: args.stream_conns,
        // The standalone binary is a loopback developer tool; browser mode in
        // the unified EXE is what turns on the token gate and restart loop.
        token: None,
        restartable: false,
    };
    let collect_conns = args.pool_size - args.stream_conns;
    println!(
        "eltdx 控制台启动: http://{}:{}/  (db: {}, 网关连接: {}，其中采集 {} / 行情 {})",
        args.bind,
        args.port,
        args.db.display(),
        args.pool_size,
        collect_conns,
        args.stream_conns
    );
    let served = runtime.block_on(run(config));
    runtime.shutdown_timeout(std::time::Duration::from_secs(5));
    match served {
        Ok(_) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("控制台退出: {error}");
            ExitCode::FAILURE
        }
    }
}

fn parse<I>(mut args: I) -> Result<Parsed, String>
where
    I: Iterator<Item = String>,
{
    let mut parsed = Args {
        bind: IpAddr::V4(Ipv4Addr::LOCALHOST),
        port: 8787,
        db: PathBuf::from("data/console.db"),
        pool_size: DEFAULT_POOL_SIZE,
        stream_conns: 0,
    };
    while let Some(arg) = args.next() {
        let (flag, inline) = match arg.split_once('=') {
            Some((flag, value)) => (flag.to_owned(), Some(value.to_owned())),
            None => (arg.clone(), None),
        };
        let mut value = |name: &str| -> Result<String, String> {
            match inline.clone() {
                Some(value) => Ok(value),
                None => args.next().ok_or_else(|| format!("{name} 缺少取值")),
            }
        };
        match flag.as_str() {
            "-h" | "--help" => return Ok(Parsed::Help),
            "--bind" => {
                let raw = value("--bind")?;
                parsed.bind = raw
                    .parse()
                    .map_err(|_| format!("无法解析监听地址: {raw}"))?;
            }
            "--port" => {
                let raw = value("--port")?;
                parsed.port = raw.parse().map_err(|_| format!("无法解析端口: {raw}"))?;
            }
            "--db" => parsed.db = PathBuf::from(value("--db")?),
            "--pool-size" => {
                let raw = value("--pool-size")?;
                let parsed_size = raw
                    .parse::<usize>()
                    .map_err(|_| format!("无法解析连接数: {raw}"))?;
                if parsed_size == 0 || parsed_size > MAX_POOL_SIZE {
                    return Err(format!("连接数必须在 1 到 {MAX_POOL_SIZE} 之间"));
                }
                parsed.pool_size = parsed_size;
            }
            "--stream-conns" => {
                let raw = value("--stream-conns")?;
                parsed.stream_conns = raw
                    .parse::<usize>()
                    .map_err(|_| format!("无法解析行情连接数: {raw}"))?;
            }
            other => return Err(format!("未知选项: {other}")),
        }
    }
    // Checked after the loop: the two flags may appear in either order, so
    // validating during parsing would reject `--stream-conns 2 --pool-size 4`.
    if parsed.stream_conns >= parsed.pool_size {
        return Err(format!(
            "行情连接数 ({}) 必须小于网关连接数 ({})，至少要留一条给采集",
            parsed.stream_conns, parsed.pool_size
        ));
    }
    Ok(Parsed::Run(parsed))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_ok(values: &[&str]) -> Args {
        match parse(values.iter().map(|value| (*value).to_owned())) {
            Ok(Parsed::Run(args)) => args,
            Ok(Parsed::Help) => panic!("unexpected help"),
            Err(message) => panic!("parse failed: {message}"),
        }
    }

    #[test]
    fn pool_size_defaults_to_the_task_concurrency_ceiling() {
        assert_eq!(parse_ok(&[]).pool_size, DEFAULT_POOL_SIZE);
        assert_eq!(DEFAULT_POOL_SIZE, 8);
    }

    #[test]
    fn pool_size_accepts_both_flag_forms() {
        assert_eq!(parse_ok(&["--pool-size", "4"]).pool_size, 4);
        assert_eq!(parse_ok(&["--pool-size=4"]).pool_size, 4);
        assert_eq!(
            parse_ok(&["--port", "9000", "--pool-size", "2"]).pool_size,
            2
        );
    }

    #[test]
    fn pool_size_outside_the_range_is_rejected() {
        // Zero would make the client builder fail deep inside `run`; the cap
        // keeps a typo from opening dozens of upstream logins.
        for raw in ["0", "33", "1000", "abc", ""] {
            let error = parse(["--pool-size".to_owned(), raw.to_owned()].into_iter());
            assert!(error.is_err(), "{raw} must be rejected");
        }
    }

    #[test]
    fn stream_is_off_unless_asked_for() {
        // Opt-in, not opt-out: enabling push changes what the process does with
        // the gateway continuously, so an upgrade must not switch it on.
        assert_eq!(parse_ok(&[]).stream_conns, 0);
    }

    #[test]
    fn stream_conns_must_leave_a_socket_for_collection() {
        // Equal is rejected too: `ThrottledRpc` would have nothing to hand out.
        for raw in ["8", "9"] {
            let error = parse(["--stream-conns".to_owned(), raw.to_owned()].into_iter());
            assert!(
                error.is_err(),
                "{raw} must be rejected against the default pool"
            );
        }
        assert_eq!(parse_ok(&["--stream-conns", "2"]).stream_conns, 2);
    }

    #[test]
    fn stream_conns_is_validated_after_both_flags_are_read() {
        // Order must not matter, so the check cannot live inside either branch.
        let args = parse_ok(&["--stream-conns", "2", "--pool-size", "4"]);
        assert_eq!((args.stream_conns, args.pool_size), (2, 4));
        let args = parse_ok(&["--pool-size", "4", "--stream-conns", "2"]);
        assert_eq!((args.stream_conns, args.pool_size), (2, 4));
    }
}
