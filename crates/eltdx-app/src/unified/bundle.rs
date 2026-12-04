//! 内嵌的说明文本、许可与构建信息。
//!
//! 发布物只有一个可执行文件，全部文字材料都编译进二进制，
//! 通过 `eltdx usage`、`eltdx license`、`eltdx about` 查看。

/// 许可全文，编译期从仓库根目录嵌入。
pub const LICENSE: &str = include_str!("../../../../LICENSE");

/// 构建提交；由发布流水线通过环境变量注入，本地构建为空。
pub const COMMIT: Option<&str> = option_env!("ELTDX_BUILD_COMMIT");

/// 编译目标平台。
pub fn target() -> String {
    format!("{}-{}", std::env::consts::ARCH, std::env::consts::OS)
}

/// 运行说明。
pub fn usage() -> String {
    let version = env!("CARGO_PKG_VERSION");
    format!(
        "eltdx {version} 单文件版\n\
         \n\
         直接双击运行：自动打开控制台窗口，不需要账号、密码或令牌。\n\
         窗口只在本机 127.0.0.1 上监听，关掉窗口即退出。\n\
         想自己用浏览器看时，运行 eltdx.exe console；它每次启动生成\n\
         一次性访问令牌，只对本次进程有效。\n\
         数据库保存在 %APPDATA%\\eltdx\\console.db，删除该文件即重置。\n\
         \n\
         命令行：\n\
         \x20 eltdx.exe console [--port 8787] [--no-open]  仅启动控制台，用浏览器访问\n\
         \x20 eltdx.exe cli quote sz000001      查询行情\n\
         \x20 eltdx.exe cli kline sz000001      查询 K 线\n\
         \x20 eltdx.exe http --port 8000        启动 HTTP/WebSocket 网关\n\
         \x20 eltdx.exe mcp                    启动 MCP stdio 服务\n\
         \x20 eltdx.exe doctor                 检查运行环境\n\
         \x20 eltdx.exe upgrade                查看或安装本地升级包\n\
         \x20 eltdx.exe usage                  显示本说明\n\
         \x20 eltdx.exe license                显示许可全文\n\
         \x20 eltdx.exe about                  显示版本与构建信息\n\
         \n\
         本程序自带 WebView2 运行时，首次启动会解压到\n\
         %LOCALAPPDATA%\\eltdx\\webview2，之后启动不再重复。\n\
         目标机器不需要预装 WebView2 或其他运行库。\n\
         \n\
         仅限个人非商业学习与数据研究，完整条款见 eltdx.exe license。\n"
    )
}

/// 版本与构建信息，替代原来的 build-manifest.json。
pub fn about() -> String {
    let version = env!("CARGO_PKG_VERSION");
    let commit = COMMIT.unwrap_or("unknown");
    let components = "gui, cli, http-websocket, mcp-stdio, doctor, local-upgrade";
    let static_crt = if cfg!(target_feature = "crt-static") {
        "yes"
    } else {
        "no"
    };
    format!(
        "product: eltdx\n\
         version: {version}\n\
         target: {}\n\
         commit: {commit}\n\
         static_crt: {static_crt}\n\
         python_required: no\n\
         components: {components}\n\
         embedded: console-ui, usage, license, docs\n\
         webview2_runtime: {}\n",
        target(),
        crate::webview2::RUNTIME_VERSION
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_texts_are_present() {
        assert!(LICENSE.len() > 100);
        assert!(usage().contains("eltdx"));
        assert!(about().contains("version:"));
        assert!(about().contains(env!("CARGO_PKG_VERSION")));
    }
}
