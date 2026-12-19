# Rust SDK 与原生工具

本指南适用于 `v3.3.8`。Rust SDK 提供同步 API，可从当前源码构建；`etdx` 注册表包尚未发布。原生 CLI、HTTP/WebSocket 网关和 MCP 服务可从本版本源码构建，运行时无需 Python。[发布说明](../releases/v3.3.8.md)

## 安装 SDK

使用 Rust 1.89 或更新版本。在应用的 `Cargo.toml` 中添加以下依赖。

```toml
[dependencies]
etdx = "=3.3.8"
```

> 注册表发布前，在仓库内使用路径依赖：`etdx = { path = "crates/etdx" }`。

默认支持 7709 行情，包括证券目录、快照、K 线、分时、成交、竞价和订阅。需要其他数据时，在依赖声明中添加相应的 Cargo feature。

| Feature | 能力 |
| --- | --- |
| `f10` | 7615 公司资料、财务、资讯和历史资金流 |
| `offline` | 本地行情文件、股本和专业财报 |
| `ex` | EX 扩展行情 |
| `mac` | MAC 与 MAC-EX，包含 `ex` |
| `serde` | 支持 Serde 的数据类型 |
| `full` | 启用以上全部 feature |

## 查询行情快照

```rust
use std::time::Duration;

use etdx::{OperationOptions, Result, SecurityId, TdxClient};

fn main() -> Result<()> {
    let id: SecurityId = "sh600000".parse()?;
    let client = TdxClient::builder().build()?;
    let options = OperationOptions::default().with_timeout(Duration::from_secs(8));

    let result = client.quotes().snapshots(&[id], &options);
    let closed = client.close();

    for item in result?.items() {
        println!("{} {:?}", item.security(), item.state());
    }
    closed
}
```

`build()` 创建客户端配置，行情查询时才建立所需连接。`snapshots()` 按输入返回批量结果，使用 `state()` 检查每项状态。需要在部分证券无数据时仍取得其他结果，可调用 `snapshots_with_policy()`。[行情接口](https://hony1233.github.io/Easy-tdxquant/rust-api/3.3.8/etdx/services/struct.QuoteService.html)

## API 参考

- 读取本地日线、分钟线、板块、股本权息或专业财报。[本地行情文件和专业财报](local-files-and-reports.md)

- 按功能或协议搜索 Rust 方法、参数和返回类型。[Rust 接口目录](../index.md?lang=rust)
- 查看服务入口、类型、方法签名和 Cargo feature。[完整 Rust API 参考](https://hony1233.github.io/Easy-tdxquant/rust-api/3.3.8/etdx/)
- 查看客户端配置、服务入口和会话生命周期。[`TdxClient`](https://hony1233.github.io/Easy-tdxquant/rust-api/3.3.8/etdx/struct.TdxClient.html)
- 查看 HQ、F10、EX、MAC 和离线读取的逐服务示例。[Rust 使用指南与示例](service-examples.md)

## 构建原生工具

```sh
git clone --branch v3.3.8 https://github.com/HONY1233/Easy-tdxquant.git
cd etdx
cargo build --locked --release -p etdx-app --bins
```

Windows 桌面图形界面由 Wails v3 Go 外壳承载；从源码构建完整 Windows 单文件版还需 Go 1.26+，发布脚本 `scripts/release/build_windows_exe.py` 与 Windows CI 会自动构建并内嵌该外壳。在 Windows 上直接运行 `cargo build` 时，需先构建 `crates/etdx-app/wails` 并设置 `ETDX_WAILS_SHELL_EXE` 指向产物，否则图形入口会提示未内嵌外壳（CLI/HTTP/MCP 不受影响）。

| 工具 | 用法 |
| --- | --- |
| CLI | 运行 `./target/release/etdx --help` 查看子命令。 |
| HTTP/WebSocket | 运行 `./target/release/etdx-http --host 127.0.0.1 --port 8000`，打开 `/docs` 查看 HTTP 接口，连接 `/ws` 后调用 `quotes.subscribe` 订阅行情。 |
| MCP | 在 MCP 客户端中配置 `target/release/etdx-mcp` 的绝对路径，通过 stdio 启动。 |

Windows 的可执行文件带 `.exe` 后缀。Rust 网关的部分原始响应字段与 Python 网关有差异。MAC-EX、联网场外基金和 MCP 宏观工具需设置 `ETDX_MAC_EX_LOGIN_RULES`。[登录规则配置说明](https://github.com/HONY1233/Easy-tdxquant/tree/v3.3.8#从源码构建-rust-工具)
