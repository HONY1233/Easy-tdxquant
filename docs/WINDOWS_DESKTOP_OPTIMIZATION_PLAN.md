# etdx Windows 桌面（Wails v3）优化落地计划

> 状态：实施中（W0、W1、W2、W3.1、W3.2、W4、W5.1、W5.2、W5.3、W5.5、W6.1–W6.5 已完成并验证；W5.4 签名流水线完成、真实受信任证书 secrets 待配置）
> 日期：2026-12-19
> 2026-12-26 方向变更：不再构建或发布 Windows 单文件 EXE，相关 workflow 与发布脚本已移除；本文仅作为历史实现记录保留。
> 基线：分支 `feat/easy-tdxquant-3.3.8`，提交 `498bd03`
> 范围：Windows 单文件 EXE、Wails v3 Go 外壳、内嵌 WebView2 运行时、启动与进程生命周期、缓存与安全、Windows CI/发布工程
> 约束：保持“Rust 核心服务 + 内嵌 Wails 外壳”的混合架构；默认继续内嵌 WebView2 运行时；不进行纯 Go 重写

## 实施进度

- 2026-12-19：W0 Windows CI 已完成：推送分支 `feat/easy-tdxquant-3.3.8` 后触发 `windows-unified-exe.yml` run `50444418768`（11m13s，success），以及 `publish.yml` dry-run run `50445558664`（success；release/crates.io/PyPI jobs skipped）。前者记录 `WEBVIEW2_CAPS pdf=1 widevine=1`、`GUI_SMOKE_OK target=http://127.0.0.1:8787/`；后者记录内嵌运行时 `WEBVIEW2_RUNTIME=C:\Users\runneradmin\AppData\Local\etdx\webview2\158.0.4370.61-full`、`WEBVIEW2_COMPONENTS pdf=ok widevine=ok`、`WEBVIEW2_CAPS pdf=1 widevine=1`、`GUI_SMOKE_OK`，单文件 EXE 461,149,696 字节，console UI 501.4 KB。最新提交 `a55d44a` 的同一组工作流 run `50447111613` / `50447114954` 也均为 success，并在冒烟后增加 `Get-Process -Name etdx-wails-shell` 残留检查。
- 2026-12-19：W1（外壳 SHA-256 校验与测试）、W2（旧版本缓存清理、stdin 管道父子看护与测试）、W3.1（`ETDX_GUI_TIMING` 分段计时）、W5.1（Go 外壳单元测试并纳入 Windows CI）已完成本地实现；Rust、Go、Python 打包检查和文档检查通过。
- 2026-12-19：W3.2 早显示窗口已实施并验证（提交 `398ca52`、`d015068`、`70266b1`）：Rust 在控制台预热期间立即启动 Wails 外壳，外壳先显示加载页并轮询 `/api/health`，健康后导航到控制台；Windows run `50451737016` success，CI 实测 `shell_window_show=685ms`、`shell_console_ready=8722ms`、`shell_navigated=8722ms`，窗口可见时间比控制台就绪提前约 8 秒。同一流程验证了父进程被强杀后 Go 外壳退出（无残留）。
- 2026-12-19：新增冒烟观察点：冷启动 WebView2 环境创建耗时可达约 11 秒，Go 冒烟探针超时从 12 秒调整为 25 秒（Rust 探针上限仍为 45 秒）；W2.2 stdin 管道在 Rust `Child::wait` 前保持打开的回归修复见 `70266b1`。最新 `publish.yml` dry-run run `50452856371` success，内嵌运行时 `158.0.4370.61-full` 冒烟仍通过，单文件 EXE 462,608,896 字节（比此前 +1.46 MB，主要追溯到 Wails 事件监听/窗口事件引用；Go 外壳当前 11,975,168 字节，console UI 501.4 KB）。
- 2026-12-19：W5.2 增加 Go 外壳构建/测试命令一致性测试约束；W6.1/W6.2/W6.5 基线完成：完整 EXE `462,608,896` 字节、非内嵌 WebView2 版本 `39,311,872` 字节、WebView2 payload `787.0 MB` raw -> `376.4 MB` zip（`394,714,829` 字节，61 entries，deflate level 6）、Wails 外壳 `11,975,168` 字节、console UI `501.4 KB`；启动实测窗口显示 `685ms` vs 控制台就绪 `8722ms`。压缩试验：deflate level 9 为 `393,594,558` 字节（仅省 1.1 MB，耗时 54.6s），决定保留 level 6。
- 2026-12-19：W5.5 完成：本地打包脚本在嵌入前校验 payload zip CRC 与条目数并输出 `payload sha256=...`，`publish.yml` 同步输出 PowerShell `Get-FileHash` SHA-256；评估决定保留官方 Action major tag（避免无自动化更新的长期过期风险，采购/审计约束变化时再统一固定 SHA）。`publish.yml` dry-run run `50455388659`（提交 `3e2bafd`）success：记录 `staged 158.0.4370.61: 818.2 MB raw -> 403.6 MB zip`、`payload sha256=86591256ff9f431e220ebb16a34ab5d10afd2b7ce58d9ebaa385d63d45eb7062`、`WEBVIEW2_CAPS pdf=1 widevine=1`、`GUI_SMOKE_OK`，产物 `462,608,896` 字节；release/registry jobs skipped。
- 2026-12-19：W4 单实例窗口激活完成（提交 `2f70b5f`）：采用 Wails v3 内置 `SingleInstance`（按数据目录哈希隔离 `UniqueID`，第二实例通知后退出，首实例 `Show`/`Restore`/`Focus` 已有窗口；`--smoke` 不参与锁）。`windows-unified-exe.yml` run `50458537913` success，新增双开检查记录 `single-instance: GUI_TIMING shell_activated=9671ms`，第二次启动退出码 0，且 `etdx-wails-shell` 始终只有 1 个。
- 2026-12-19：W5.3 缓存完成（提交 `c7a223a`）：`setup-go` 显式启用缓存、Windows 工作流加入 `Swatinem/rust-cache@v2`；run `50461392497` 首次无缓存总耗时约 `702s`，run `50462503660` 命中缓存后约 `368s`（减少 `47.6%`，`Build single static EXE` `313s -> 125s`）。
- 2026-12-19：W5.4 签名流水线完成（提交 `c7a223a`）：外壳先签名再嵌入、EXE 构建后签名并校验 Authenticode/SHA-256，tag 发布会强制要求证书；`publish.yml` dry-run `50461395395` 与 Windows run `50461392497`/`50462503660` 全部通过，临时自签名证书测试记录 `SIGNED sign-target.exe ... signer=CN=etdx CI signing test`。真实受信任证书 secrets 尚未配置，发布时需提供 `ETDX_WINDOWS_CERTIFICATE_BASE64` 与 `ETDX_WINDOWS_CERTIFICATE_PASSWORD`（可选 `ETDX_WINDOWS_CERT_THUMBPRINT`）。
- 2026-12-19：W6.3/W6.4 完成（提交 `85f2843`）：W6.3 实测并回退 thin LTO profile 实验 `40f1007`；W6.4 由 `publish.yml` 同时发布完整版与 Lite 版。`publish.yml` dry-run run `50468012003` success：完整版 `462,612,992` 字节、Lite `39,315,968` 字节（`WEBVIEW2_RUNTIME=system`、`WEBVIEW2_CAPS pdf=1 widevine=1`，独立 `SHA256SUMS-windows-exe-lite.txt`）；`windows-unified-exe.yml` run `50468014683` success。
- 尚未执行：W5.4 真实受信任证书 secrets 配置，以及 tag/Release/Registry 发布（均需外部凭据或显式授权）。

## 1. 背景与现状

当前 Windows 图形界面已完成从 Rust `tao`/`wry` 到 Wails v3 的窗口层迁移：

- `etdx.exe` 仍为单一可执行文件，内置 Rust 控制台 HTTP/WebSocket 服务。
- `crates/etdx-app/wails` 是 Go Wails v3.1.0 桌面外壳；`build.rs` 通过 `ETDX_WAILS_SHELL_EXE` 把外壳嵌入 `etdx.exe`。
- 首次启动时把外壳解压到 `%LOCALAPPDATA%\etdx\shell\<version>\etdx-wails-shell.exe`，通过 `ETDX_WEBVIEW2_DIR` / `WebviewBrowserPath` 使用内嵌 WebView2 运行时。
- 保留 `WEBVIEW2_RUNTIME`、`WEBVIEW2_COMPONENTS`、`WEBVIEW2_CAPS`、`GUI_SMOKE_OK` 等冒烟输出契约。
- 本机已通过 Rust `fmt`/`clippy`/测试、Go 格式/Windows 交叉构建/vet、完整 Python 回归、文档与发布元数据检查。

### 1.1 当前主要缺口

| 编号 | 问题 | 当前实现/影响 | 对应工作包 |
| --- | --- | --- | --- |
| G1 | Windows 端尚未实机/CI 验证 | 本机未安装 `x86_64-pc-windows-msvc` Rust 目标，Windows 编译、外壳嵌入、Wails/WebView2 冒烟未实际运行 | W0 |
| G2 | 解压外壳只按文件长度判断是否可信 | `wails_shell.rs` 的 `extract_exe` 遇到同长度篡改文件不会重写；用户可写目录存在被替换风险 | W1 |
| G3 | 旧版本目录可能堆积 | 每次升级留下 `shell/<version>` 与 `webview2/<version>` 目录，长期占用磁盘 | W2 |
| G4 | 父进程异常退出可能留下孤儿窗口 | Rust 启动 Go 外壳后通过 `wait` 等待；Rust 崩溃时 Go 外壳不一定随之退出 | W2 |
| G5 | 窗口要等控制台健康检查后才出现 | `gui.rs` 先 `wait_for_health` 再启动 Wails 外壳，首启建库/迁移慢时体感无响应 | W3（先测量） |
| G6 | 第二实例会多开一个 Wails 窗口 | 已有实例时当前仅复用控制台服务，新进程仍创建新的外壳/窗口 | W4（可选） |
| G7 | Go 外壳缺少单元测试 | `crates/etdx-app/wails` 只有构建与冒烟检查 | W5 |
| G8 | Windows 发布无 Authenticode 签名 | SmartScreen 可能提示未知发布者；内嵌外壳本身也需决定签名策略 | W5（需外部证书/授权） |
| G9 | `--no-embed` 小体积版本未作为正式发行物 | 脚本支持使用系统 WebView2，但发布工作流只产出完整内嵌版 | W6（产品决策） |
| G10 | 运行时体积与启动耗时未建立基线 | 未系统记录各阶段耗时与各产物大小，容易凭感觉优化 | W3/W6 |

### 1.2 沿用约束

- 不擅自 `commit`、`push`、合并或发布；需要远程操作或新增依赖前先取得明确授权。
- Windows 端以 Windows CI/实机结果为准，WSL 静态检查不能替代 Windows 冒烟。
- 修改后必须跑对应质量门禁；失败即停止并报告，不跳过、不静默降级。
- 不改变现有 CLI/HTTP/MCP、公开 API 和 Python/Rust SDK 行为；需要行为变更时单独评审。

## 2. 目标与非目标

### 2.1 可验收目标

1. `windows-unified-exe` 与 `publish.yml` 的 Windows 构建在真实 Windows runner 上完整通过，包含嵌入外壳、内嵌 WebView2 运行时、PDF/Widevine 冒烟与窗口正常打开/退出。
2. 外壳解压具备完整性校验；同长度篡改、损坏文件和并发解压都能被正确处理或明确报错。
3. 升级后只保留必要版本目录；重复启动不会无限累积旧外壳/旧 WebView2 运行时目录。
4. Rust 异常退出或启动失败时不会长期留下孤立的 Wails 窗口进程；正常关闭窗口时父子进程都能退出。
5. 增加可观测的启动耗时分段；在测量证明有必要时，实现“先显示窗口、后等待控制台”的启动体验。
6. 壳层新增关键单元测试；Windows 冒烟覆盖单实例、便携模式、升级和异常路径。
7. 明确并落地发布工程项：Go 外壳 CI 复用/缓存、可选的 EXE/外壳签名方案、可选的 Lite 发行版与体积基线。
8. 所有改动均通过 Rust、Go、Python、文档和发布检查，且形成可回滚的小提交。

### 2.2 非目标

- 不把 Rust 控制台、采集调度、SQLite、行情协议、MCP/CLI 重写为 Go。
- 不默认移除内嵌 WebView2 运行时，不把正式版改成必须依赖系统 WebView2。
- 不重构控制台前端 UI，不引入遥测/云服务，不改公开 API 语义。
- 不为了追求压缩率牺牲 PDF/Widevine 兼容性或冒烟可验证性。
- 不在没有测量数据时做内存/浏览器启动参数微调。

## 3. 实施原则

- **先验证后优化**：W0 未通过前不把后续优化当作已完成功能；所有体积/启动收益先有基线。
- **最小改动**：每个工作包只动必要文件，保持现有单文件 EXE、便携模式和冒烟输出不变。
- **可回退**：每个工作包独立提交（待人工审阅 diff 后），保留回退开关或可单独 revert。
- **安全默认值**：用户可写目录中的可执行文件必须校验完整性；删除缓存只做 best-effort，绝不删除当前版本或正在使用文件。
- **真实 Windows 验证**：涉及进程、文件锁、WebView2 的行为必须在 Windows CI 验证后再标记完成。

## 4. 工作包

### W0：Windows CI 基线验证（P0，前置门禁）

**目标**：确认当前 Wails v3 混合方案在真实 Windows 环境可运行，并建立后续优化的可信基线。

任务：

- [x] W0.1 在本地重新执行基线检查，确认分支和工作区状态；保留当前 Linux/Go 检查结果。
- [x] W0.2 取得用户授权后 push `feat/easy-tdxquant-3.3.8`，触发 `windows-unified-exe.yml`。
- [x] W0.3 收集并归档 Windows CI 日志关键行：
  - `WEBVIEW2_RUNTIME=<path>`
  - `WEBVIEW2_COMPONENTS pdf=ok widevine=ok`
  - `WEBVIEW2_CAPS pdf=1 widevine=1`
  - `GUI_SMOKE_OK target=http://...`
  - 便携模式、备份/恢复、CLI/MCP/HTTP/GUI 启动冒烟结果。
- [x] W0.4 如 Windows 构建失败，优先修复编译/运行阻塞问题，不以跳过冒烟或改回 `tao`/`wry` 规避。
- [x] W0.5 增加或核对发布产物校验：EXE 版本、SHA-256、单文件大小、无额外必须分发文件。

验收：

- Windows workflow 全绿；关键冒烟日志齐全；窗口进程退出后无残留 `etdx-wails-shell.exe`；记录首次构建耗时与产物大小。
- 依赖：需要用户明确批准 push/触发 CI。

回滚：仅涉及测试/CI 调整时可直接 revert；若发现架构级问题，回到提交 `498bd03` 评估，不删除旧方案记录。

### W1：外壳解压完整性校验与安全发布（P1）

**目标**：解压到用户目录的外壳文件必须与内嵌字节一致，而不是只比较长度。

建议实现：

- 在 `crates/etdx-app/src/unified/wails_shell.rs` 使用已有依赖 `sha2`：
  - 计算内嵌 `SHELL_EXE` 的 SHA-256；
  - 快速路径同时检查文件长度和文件 SHA-256；
  - 不一致时删除并在同目录 staging 文件写完、校验后再原子 rename；
  - rename 失败时重新检查目标文件是否已由其他并发实例发布为相同哈希；
  - 校验/写入失败返回包含路径与原因的错误，供 GUI 提示。
- 保留现有 staging 命名与清理逻辑；必要时增加 `extract_exe` 单元测试：
  - 首次解压；
  - 同长度但内容不同的文件被替换；
  - 已存在正确文件时不重复写入；
  - 并发/目标目录不存在等错误路径。
- 评估解压后文件权限/ACL 是否需要收紧（只当前用户可写）；若需 Windows API，先确认是否已有安全依赖方案，不擅自新增 crate。

验收：

- 单元测试覆盖同长度篡改和正常重试；
- Windows CI 模拟篡改 `%LOCALAPPDATA%\etdx\shell\<version>\etdx-wails-shell.exe` 后再次启动，能自动重解压并通过冒烟；
- 不改变正常启动耗时基线超过可接受范围（10 MB 级文件哈希开销需记录）。

### W2：缓存清理与父子进程生命周期（P1）

**目标**：升级/异常退出后不留下大量旧目录或孤儿窗口。

#### W2.1 旧版本目录清理

- 启动成功后对 `%LOCALAPPDATA%\etdx\shell` 与 `%LOCALAPPDATA%\etdx\webview2` 做 best-effort 清理：
  - 保留当前版本目录；
  - 删除其他版本目录时忽略“文件正在使用/拒绝访问”等错误；
  - 不清理 1 小时内的 `.partial-*` 暂存目录（沿用现有旧暂存判断）；
  - 可提供环境变量关闭清理，便于排错。
- 单元测试覆盖临时目录树；Windows CI 验证升级后目录数量和冒烟；确保清理不阻塞窗口启动（可异步执行）。

#### W2.2 父子进程看护

- 不新增 Windows API crate 的前提下，优先使用标准输入管道 EOF 方案：
  - Rust 启动 Wails 外壳时设置 `stdin(Stdio::piped())` 并保持写端存活；
  - Go 外壳通过环境变量开启父进程看护，后台读取 stdin，遇到 EOF 后退出应用；
  - Rust 正常等待子进程结束；启动失败/超时路径杀子进程并回收。
- 若 stdin 方案在 Wails 事件循环或 `windowsgui` 下存在兼容问题，再评估 Job Object 方案（需依赖/FFI 方案评审）。

验收：

- 正常关闭窗口：Rust 和 Go 外壳均在约定时间内退出，无挂起；
- 强制结束 Rust 进程后，Go 外壳在可接受时间内自动退出，不残留 WebView2 窗口；
- 冒烟模式仍输出 `WEBVIEW2_CAPS` / `GUI_SMOKE_OK`，超时路径仍能失败退出；
- Windows CI 增加进程残留检查。

### W3：启动体验与可观测性（P1/P2，测量驱动）

**目标**：先量化启动耗时，再决定是否把窗口显示提前到控制台健康检查之前。

#### W3.1 建立启动耗时基线

- 在 Rust `gui.rs` 增加仅由环境变量开启的计时日志（默认不影响用户输出），记录：
  - 进程启动到端口选择完成；
  - 端口选择到 `/api/health` 通过；
  - 到 Wails 外壳启动；
  - 到外壳窗口首帧/探针完成（必要时由 Go 外壳输出）。
- 在本地 WSL/Windows runner 记录正常启动、首次建库启动和复用的耗时，并记录为基线。

#### W3.2 早显示窗口（条件项）

仅当测量显示健康检查等待明显影响体感（例如首启/磁盘慢场景）时实施：

- 增加 Wails 外壳等待模式：先加载本地“正在启动控制台”页面，Rust 把控制台 URL 和超时传给外壳，由外壳轮询健康检查或接收 Rust 通知；
- 健康检查通过后导航到实际控制台 URL；超时后显示现有失败提示页；
- `--smoke` 行为保持原样，避免影响 CI 契约。

验收：

- 记录优化前后的窗口可见时间与总启动时间；不能以隐藏控制台等待时间代替真实测量；
- 控制台启动失败时仍显示明确失败页且进程正常退出；
- 若测量显示收益不足，保留 W3.1 日志并记录“不实施 W3.2”的决策，不强行增加复杂度。

### W4：单实例窗口激活（P2，可选）

**目标**：已有控制台实例时，第二次启动不新建 WebView2 窗口，而是把已有窗口置前。

**实施**：使用 Wails v3 内置 `SingleInstance`（Windows 互斥体 + 隐藏消息窗口 `WM_COPYDATA`），不新增命名管道或第三方依赖：

- Go 外壳以 WebView2 用户数据目录（`ETDX_DATA_DIR` 对应的 `webview2-data`）路径的 SHA-256 前 128 位作为 `UniqueID`，不同数据目录互不冲突，路径不会暴露在 Win32 对象名中；
- 第二实例在 `application.New` 阶段检测到已有实例后发送通知并立即退出，不创建 WebView2 窗口；首实例收到回调后 `Show`/`Restore`/`Focus` 已有窗口；
- `--smoke` 探针不参与单实例锁，避免已有实例导致能力探针被误跳过；若没有已有外壳（例如仅运行 `etdx console`），继续按原行为启动外壳附着到已有控制台；
- 新增 `GUI_TIMING shell_activated=...` 计时日志，并在 `windows-unified-exe.yml` 增加“两次启动、仅一个 Wails 外壳、第二实例退出码 0、首实例收到激活”的检查。

验收：

- CI 增加“启动两次，只有一组 Wails/WebView2 窗口进程，第二次窗口被激活”的检查；
- 若命名管道方案实现成本过高，可在评审后降级为“记录为后续项”，不阻塞 W0–W2、W5（本次采用更简单的 Wails 内置单实例机制）。

### W5：CI/发布工程、测试与签名（P1/P2）

**目标**：降低发布风险，补齐长期维护保障。

- [x] W5.1 为 `crates/etdx-app/wails` 增加 Go 单元测试（覆盖参数解析、用户数据目录回退、探针 HTML/能力字符串、错误模式、看护退出逻辑等）；在本地以 `GOOS=windows` 构建与 Linux `purego` 方式运行测试。
- [x] W5.2 抽取 Windows 工作流中重复的 Go 外壳构建步骤（`windows-unified-exe.yml` 与 `publish.yml`），或增加测试约束两处命令/参数一致，避免后续漂移。
- [x] W5.3 评估并实施 Rust/Go 依赖缓存或构建缓存；记录缓存命中后的耗时变化，避免缓存失效策略引入错误产物。
  - 实施：`actions/setup-go@v5` 显式 `cache: true`；Windows 工作流新增 `Swatinem/rust-cache@v2`，分别使用 `etdx-windows` / `etdx-windows-publish` shared-key，缓存 `~/.cargo` 与 `target`。
  - 实测（`windows-unified-exe.yml`，提交 `c7a223a`）：首次 run `50461392497` 无缓存，总耗时约 `702s`（`Build single static EXE` `313s`，Rust 缓存保存约 `14s`）；第二次 run `50462503660` 命中 Rust 缓存（约 `433 MB`，restore `15s`）与 Go 缓存（约 `92 MB`），总耗时约 `368s`（减少约 `334s` / `47.6%`），`Build single static EXE` `125s`（减少约 `188s` / `60.0%`），签名与全部冒烟仍通过。
- [x] W5.4 Windows EXE 代码签名流水线（真实受信任证书 secrets 待配置）：
  - [x] 决定同时签名 `etdx-wails-shell.exe`：先签名外壳再嵌入 `etdx.exe`，两个可执行文件都有发布者身份；
  - [x] 签名步骤放在产物校验前，签名后校验 Authenticode 状态与 SHA-256，再执行冒烟/打包；
  - [x] 新增 `scripts/release/sign_windows.ps1`：支持 `ETDX_WINDOWS_CERTIFICATE_BASE64`、`ETDX_WINDOWS_CERTIFICATE_PASSWORD`、可选 `vars.ETDX_WINDOWS_CERT_THUMBPRINT`、`ETDX_WINDOWS_TIMESTAMP_URL`（默认 DigiCert 时间戳），tag 发布设置 `ETDX_REQUIRE_WINDOWS_SIGNING=true` 强制签名；dry-run/开发缺省跳过并输出 `UNSIGNED`；
  - [x] CI 使用临时自签名证书验证签名调用链与指纹校验（证书仅运行时生成、不提交），不提交自签名/测试证书；`windows-unified-exe.yml` run `50461392497`/`50462503660` 与 `publish.yml` dry-run `50461395395` 均 success，真实证书路径强制要求 `Valid`；
  - [ ] 配置真实受信任证书 secrets 后生成可信签名发布物（外部依赖；无证书时不能伪称产物已受信任）。
- [x] W5.5 评估是否将第三方 GitHub Actions 固定到 commit SHA，并补充内嵌 WebView2 payload 的校验和验证。（保留官方 Action major tag；已补充 zip CRC/条目校验与 payload SHA-256 输出。）

验收：

- Go `go test` 纳入检查清单并在本地/CI 通过；
- CI 步骤去重后 Windows 冒烟和发布校验结果不变；
- 若实施签名，Windows 产物带有效签名，且隐藏系统 WebView2 的完整冒烟仍通过。

### W6：体积与性能优化（P2/P3，测量驱动）

**目标**：在 W0 建立基线后，只做收益明确且不破坏兼容性的优化。

- [x] W6.1 记录并输出基线：
  - `etdx.exe` 完整版 / `--no-embed` 版大小；
  - `webview2-*.zip` 原始大小与压缩后大小、条目数；
  - `etdx-wails-shell.exe` 大小；
  - 首次启动（解压 + 建库）与二次启动耗时。
- [x] W6.2 评估压缩策略：仅在体积收益显著且解压耗时回退可接受时调整，保留 zip 兼容；任何运行时裁剪必须继续通过 PDF/Widevine 组件与能力冒烟。
- [x] W6.3 评估 Rust 发布 profile（如 `lto = "thin"`、`strip`、`codegen-units`）对 `--no-embed` 小版本的影响；完整版以收益/构建时间权衡决定。
  - 实测（`windows-unified-exe.yml`）：非内嵌 EXE 基线 `39,315,968` 字节 / artifact zip `15,025,348` 字节；启用 `lto = "thin"`、`codegen-units = 1`、`strip = "symbols"` 后为 `36,990,976` 字节（`-5.91%`）/ zip `14,478,753` 字节（`-3.64%`）。
  - 代价：冷构建 `Build single static EXE` `313s -> 372s`；缓存命中状态 `125s -> 329s`（`+204s`，且 profile 变化导致现有缓存目标无法复用）；完整版仅节省约 2.3 MB / 462.6 MB（`<0.6%`）。决定不启用该 profile，回退实验提交 `40f1007`，保持默认 profile。
- [x] W6.4 提供官方 Lite 发行物：复用 `--no-embed` 系统 WebView2 构建，不替代默认完整版。
  - `publish.yml` 在同一 Windows job 先打包完整版 `etdx-<version>-windows-x86_64.exe`，再移除 `ETDX_WEBVIEW2_ZIP`/`ETDX_WEBVIEW2_VERSION` 构建 Lite `etdx-<version>-windows-x86_64-lite.exe`；Lite 单独生成 `SHA256SUMS-windows-exe-lite.txt`，要求 `WEBVIEW2_RUNTIME=system` 冒烟通过，并复用同一签名/校验步骤；发布说明标注需系统 WebView2。
- [x] W6.5 不进行无测量的 WebView2 启动参数/内存魔法调优；如必须调整，先写清风险与回退。

验收：

- 产出优化前后数字对比和可复现记录；
- 没有为优化体积牺牲默认离线自包含能力；
- 若某项收益不足，记录放弃原因而不是强行上线。

## 5. 里程碑与建议顺序

| 里程碑 | 包含工作包 | 退出条件 |
| --- | --- | --- |
| M5 Windows 基线 | W0 | Windows CI 完整通过并归档冒烟证据 |
| M6 可靠性与安全 | W1、W2、W5.1 | 完整性/清理/生命周期测试通过；无孤儿窗口；Go 测试纳入门禁 |
| M7 启动与体验 | W3（含测量）、W4（可选） | 有启动基线；按测量结果实施或记录不实施；单实例按决策落地 |
| M8 发布与体积 | W5.2–W5.5、W6 | 发布流程稳定；签名/Lite/压缩有明确决策与验证记录 |

建议执行顺序：**W0 → W1 + W2 → W3 测量 → W5.1 → 按决策 W4/W5/W6**。

## 6. 预计涉及文件

| 工作包 | 主要文件 |
| --- | --- |
| W0 | `.github/workflows/windows-unified-exe.yml`、`.github/workflows/publish.yml`、`scripts/release/build_windows_exe.py`、`crates/etdx-app/src/unified/gui.rs`、`crates/etdx-app/wails/main.go` |
| W1 | `crates/etdx-app/src/unified/wails_shell.rs`、`crates/etdx-app/wails/main.go`（如错误输出需配合）、相关测试 |
| W2 | `crates/etdx-app/src/unified/gui.rs`、`wails_shell.rs`、`crates/etdx-app/wails/main.go`、测试 |
| W3 | `crates/etdx-app/src/unified/gui.rs`、`crates/etdx-app/wails/main.go`、测试/工作流 |
| W4 | `crates/etdx-app/src/unified/gui.rs`、`crates/etdx-app/wails/main.go`、测试/工作流 |
| W5 | `crates/etdx-app/wails/*`、`.github/workflows/*`、`scripts/release/build_windows_exe.py`、测试 |
| W6 | `scripts/release/build_windows_exe.py`、`Cargo.toml`、`.github/workflows/*`、文档 |

## 7. 验证矩阵

每个实施阶段至少执行与改动相关的以下检查：

```bash
# Rust 质量门禁
cargo +1.89.0 fmt --all -- --check
cargo +1.89.0 clippy --locked --workspace --all-targets -- -D warnings
cargo +1.89.0 test --locked -p etdx-app

# Go 外壳（Windows 交叉构建/静态检查；Linux 可用 purego 跑测试）
cd crates/etdx-app/wails
gofmt -l .
GOOS=windows GOARCH=amd64 CGO_ENABLED=0 go vet -tags production ./...
GOOS=windows GOARCH=amd64 CGO_ENABLED=0 go build -tags production -trimpath -buildvcs=false -ldflags='-s -w -H windowsgui' -o /tmp/etdx-wails-shell.exe .
GOOS=linux CGO_ENABLED=0 go test -tags purego ./...
cd ../../..

# Python 回归与打包/发布契约
.venv/bin/python scripts/verification/run_python_test_group.py round4-local
.venv/bin/python -m pytest tests/packaging -q

# 文档门禁
.venv/bin/python scripts/package/sync_docs.py --check
.venv/bin/python -m mkdocs build --strict
.venv/bin/python scripts/verification/check_pages_links.py site
.venv/bin/python scripts/verification/check_release_metadata.py
.venv/bin/python scripts/verification/check_release_text.py
git diff --check
```

Windows CI 必须同时核验：

- 完整版与 `--no-embed` 构建结果（如 W6 产出 Lite 则分别核验）；
- 隐藏系统 WebView2 后的完整冒烟；
- `WEBVIEW2_RUNTIME`、`WEBVIEW2_COMPONENTS`、`WEBVIEW2_CAPS`、`GUI_SMOKE_OK`；
- 关闭窗口后无残留 `etdx-wails-shell.exe` / WebView2 子进程；
- 便携目录、备份恢复、单实例、升级路径（按实现阶段启用）。

## 8. 风险、缓解与回退

| 风险 | 缓解 | 回退 |
| --- | --- | --- |
| Windows hosted runner 无法稳定拉起 WebView2 窗口 | W0 最先验证；保留现有控制台/CLI 冒烟；定位是否是桌面会话或运行时裁剪问题 | 不合并后续改动，保留 `498bd03` 基线并单独排查 |
| 外壳哈希校验增加启动耗时 | 记录校验耗时；只对 10 MB 级文件做一次哈希，必要时缓存校验结果到同目录元数据并带版本 | 保留长度快速路径 + 关闭校验环境变量，而非直接删除测试 |
| 旧目录清理误删正在使用文件 | 只删除非当前版本目录，忽略共享冲突；仅启动成功后异步执行；单元测试覆盖 | 提供 `ETDX_DISABLE_CACHE_CLEANUP` 关闭开关 |
| 父进程看护在 Windows GUI 子系统下不兼容 | 先用标准输入管道方案并写 Windows 冒烟；不行再评审 Job Object 依赖方案 | 保留现有 wait 行为，记录问题，不引入未经验证的 unsafe |
| 早显示窗口改动影响冒烟/失败提示 | 保留 `--smoke` 快速路径；失败页超时逻辑复用现有提示 | 以环境变量或构建开关默认关闭，仅测量后启用 |
| 签名证书/服务不可得 | 先完成其余 P0/P1；签名作为独立外部依赖项 | 不签名的产物继续内部分发/测试，不能伪称已签名 |
| Wails v3 版本升级引入 API 改动 | `go.mod` 固定 `v3.1.0`；升级单独任务并跑 Windows 冒烟 | 回退 `go.mod`/`go.sum` 和 `main.go` 变更 |

## 9. 待用户确认的决策点

1. push 分支并在 GitHub 触发 Windows CI 的授权（W0 前置）。
2. 是否投入时间实现 W4 单实例窗口激活，还是接受“复用控制台但允许新窗口”。
3. 是否提供 Windows 代码签名证书/签名服务；没有证书时是否接受暂不签名。
4. 是否发布官方 Lite（系统 WebView2）版本，以及命名/支持策略。
5. W3.2 已按测量结果默认启用（加载页 -> 控制台就绪后导航）；后续如需增加“关闭早显示”开关可在评审后补充。
6. 任何新增依赖、公开接口变更、tag、Release、registry 发布都需要单独授权。

## 10. 完成定义（DoD）

- W0 的 Windows CI 与冒烟证据完整且通过；
- W1/W2 的完整性、缓存清理、生命周期测试和 Windows 集成冒烟通过；
- Go 单元测试、Rust 质量门禁、Python 全量回归、文档/发布检查全部通过；
- 新增行为均有回退方式，默认行为不破坏单文件离线自包含；
- 所有改动形成可审阅的本地提交，按约定不自动 push、打 tag、合并或发布；
- 未实施的决策项在文档/交付说明中明确记录，不把“计划”写成“已完成”。
