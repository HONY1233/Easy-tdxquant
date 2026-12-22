# Android 原生 APK（方案 C：内嵌 Rust 核心）

本仓库在 3.3.8 衍生分支中新增了独立的 Android 原生 APK。它把 Rust 行情核心通过 JNI 内嵌到 APK 中，由手机直接连接通达信 `7709` / `7615` 主站，不依赖服务器、桌面端或 WebView。首版定位为**自用 / 内测 APK**，不是应用商店上架合规版本。

> 范围约束：只做在线分页查询，不做批量下载、离线数据仓库、采集任务、控制台运维或后台推送。本地只保存连接设置和自选股列表。

## 架构

```text
Kotlin + Jetpack Compose APK
        │ JNI / JSON
        ▼
crates/etdx-android (cdylib, libetdx_android.so)
        │ etdx_tools::rpc::call_with_cache
        ▼
etdx::TdxClient  ──直连──▶ 通达信 7709 / 7615
```

- **核心复用**：没有在 Kotlin 中重写 TDX 协议，全部 7709 查询和 F10/资讯复用 `etdx` 与 `etdx-tools` 的 JSON RPC 分发和集合缓存。
- **薄桥接**：JNI 层只提供 JSON 入/JSON 出接口，Kotlin 不需要声明 Rust DTO。
- **F10 DNS**：Android 没有 hickory 依赖的 `/etc/resolv.conf`，App 通过 `ConnectivityManager` 读取当前网络的系统 DNS 地址，经 `nativeOpen` 的 `dnsServers` 传给 Rust，以 `ResolverPolicy::Nameservers` 配置 F10 HTTP 客户端。
- **F10 HTTPS 根证书**：App 从 Android 系统 CA 库（`KeyStore.getInstance("AndroidCAStore")`，只读取 `system:` 证书）导出 DER，以小写十六进制数组经 `nativeOpen` 的 `caCertificates` 传给 Rust；非空时 F10 HTTP 客户端使用 `TlsPolicy::CustomRoots`，空时保持系统根默认。不会信任用户手动安装的 CA；使用私有/自建 CA 时需另行配置系统信任或扩展桥接。
- **线程模型**：原生调用同步阻塞，App 在协程 `Dispatchers.IO` 中调用，不阻塞 Compose 主线程。
- **单 crate 例外**：JNI 导出需要 `#[no_mangle]`，因此只有 `crates/etdx-android` 设置 `unsafe_code = "allow"`；`etdx`、`etdx-protocol`、`etdx-runtime` 继续保持 `forbid(unsafe_code)`。
- **依赖**：新增 `jni = "=0.21.1"`（及 `Cargo.lock` 同步）用于 JNI 桥接；Android 工程使用 Kotlin、Coroutines、kotlinx-serialization、DataStore、Lifecycle/ViewModel 和 Jetpack Compose/Material3。未引入 OkHttp/Retrofit 或图表库，行情与图表分别走 Rust 和 Compose Canvas。

## 功能范围

已实现页面与查询：

- 首页 / 自选股：每 5 秒刷新快照、点击进入详情、移除自选。
- 搜索：6 位代码或带 `sh`/`sz`/`bj` 前缀代码查询；深市/沪市/北交所分页列表。
- 行情详情：
  - 实时快照与五档盘口；
  - 日/周/月及 1/5/15/30/60 分钟 K 线，支持不复权/前复权/后复权；
  - 当日 / 历史 / 近期分时；
  - 当日 / 历史逐笔分页；
  - 集合竞价；
  - 公司资料（`company_info.category` / `content`）；
  - F10 公司概况、公司新闻、市场资讯（HTTP 直连，使用 Android 系统 DNS）。
- 设置：主站地址（每行一个 `host:port`，留空使用内置主站）、超时、连接池、心跳、测试连接、保存并重连、关闭连接、清空自选。

本地持久化仅包含连接设置和自选列表（DataStore Preferences），不保存行情数据文件。

### 明确禁用

Android 桥接主动拒绝以下 RPC 方法，返回 `GatewayMethodError`：

- 本地/服务器文件与下载：`resources.read`、`resources.block_meta`、`resources.download_file`、`resources.read_stats`；
- 推送/订阅：`quotes.subscribe`、`quotes.subscribe_hq`、`quotes.poll_push`、`quotes.drain_pushes`。

## JNI / JSON 接口

`crates/etdx-android` 导出四个由 `com.hony.easytdx.NativeBridge` 调用的函数：

| Kotlin external | 说明 | 成功返回 |
| --- | --- | --- |
| `nativeVersion(): String` | 返回 Rust crate 版本（`3.3.8`） | 纯字符串 |
| `nativeOpen(configJson): String` | 创建并可选连接客户端 | `{"ok":true,"result":{"handle":1}}` |
| `nativeCall(handle, method, paramsJson): String` | 调用查询类 RPC | `{"ok":true,"result":...}` |
| `nativeClose(handle): String` | 关闭并移除句柄 | `{"ok":true,"result":null}` |

错误统一为 `{"ok":false,"error":{"type":"...","message":"..."}}`；JNI 边界使用 `catch_unwind`，Rust panic 转为 `RuntimeError` 错误信封而不是 abort 进程。

`nativeOpen` 配置使用 camelCase：`endpoints`、`timeoutMs`、`poolSize`、`closeTimeoutMs`、`cleanupTimeoutMs`、`heartbeatIntervalMs`、`connect`、`dnsServers`、`caCertificates`。默认超时 8000 ms、连接池 2（上限 8）、关闭/清理超时 1000 ms、心跳 30000 ms、`connect=true`、`dnsServers=[]`、`caCertificates=[]`；非法的超时/连接池/`dnsServers`/`caCertificates` 值会被拒绝。`dnsServers` 接受 IP（默认端口 53）或 `ip:port`，最多 8 个唯一解析器；留空时 Rust 仍使用 hickory 的系统配置路径（桌面端可用）。`caCertificates` 接受 DER 的十六进制字符串（大小写均可，最多 256 张去重证书、单张 ≤64 KiB、总计 ≤1 MiB），非空时 F10 TLS 使用 `TlsPolicy::CustomRoots`，否则保持系统根默认。

## 目录与文件

```text
crates/etdx-android/
  Cargo.toml                 # cdylib，唯一允许 JNI unsafe 的 crate
  src/lib.rs                 # JNI 导出、配置解析、句柄注册表、RPC 调用
android/
  build.gradle.kts           # AGP 8.11.1 / Kotlin 2.2.10 / Compose 2.2.10
  app/build.gradle.kts       # minSdk 26、compile/targetSdk 35、ABI 筛选与签名
  app/src/main/java/com/hony/easytdx/
    NativeBridge.kt          # JNI 声明
    Engine.kt                # 客户端生命周期与 RPC 调用封装
    Models.kt                # JSON 编解码与 DTO
    HomeScreen.kt / SearchScreen.kt / DetailScreen.kt / SettingsScreen.kt
    Charts.kt / Format.kt / Theme.kt / SettingsStore.kt / MainActivity.kt
  app/src/test/              # JVM 单元测试（格式、RPC 信封）
  app/src/androidTest/       # 模拟器仪器测试（原生桥接、实时行情、UI 流程）
  keystore.properties.example
scripts/android/
  build_native.sh            # NDK clang 交叉编译并复制到 jniLibs
  build_apk.sh               # 构建 debug/release APK
```

## 前置环境

已验证的组合：

- JDK 17+（本机使用 JDK 21.0.2）；
- Android SDK Platform 35、Build-Tools 35.0.0；
- Android NDK `28.2.13676358`（r28c）；
- Rust `1.89.0`，已安装 `aarch64-linux-android` 与 `x86_64-linux-android` target；
- Gradle wrapper 8.13（仓库自带 `android/gradlew`）。

首次准备 Rust Android target（如尚未安装）：

```bash
export RUSTUP_HOME="$HOME/.agent/tools/rustup"
export CARGO_HOME="$HOME/.agent/tools/cargo"
export PATH="$CARGO_HOME/bin:$PATH"
rustup +1.89.0 target add aarch64-linux-android x86_64-linux-android
```

`scripts/android/build_native.sh` 会自动查找 NDK：优先 `ANDROID_NDK_HOME`，其次 `ANDROID_HOME/ndk/*` 与 `~/Zcode/.tooling/android-sdk/ndk/*`。

## 构建 APK

在仓库根目录执行：

```bash
# 1) 编译两个 ABI 的 Rust 动态库（release，自动 strip）并复制到 jniLibs
./scripts/android/build_native.sh release

# 2) Debug APK：默认只包含 x86_64，便于本地 x86_64 模拟器
./scripts/android/build_apk.sh debug

# 3) Release APK：默认只包含 arm64-v8a，供物理手机使用
./scripts/android/build_apk.sh release
```

输出：

- Debug：`android/app/build/outputs/apk/debug/app-debug.apk`（debug 签名，默认 `x86_64`，大小随依赖版本浮动）。
- Release：`android/app/build/outputs/apk/release/app-release.apk`（默认 `arm64-v8a`，需本地签名）。

可覆盖 ABI：

```bash
# 构建 arm64 debug（真机调试）
ETDX_ANDROID_ABIS=arm64-v8a ETDX_DEBUG_ABI=arm64-v8a ./scripts/android/build_apk.sh debug

# 构建 x86_64 release（仅限模拟器/冒烟验证）
ETDX_RELEASE_ABI=x86_64 ./scripts/android/build_apk.sh release

# 只编译指定 ABI 的原生库
ETDX_ANDROID_ABIS=x86_64 ./scripts/android/build_native.sh release
```

### 本地 Release 签名

`android/keystore.properties` 与 `android/*.jks` / `android/*.keystore` 已加入 `.gitignore`，不要提交。复制示例并生成自用密钥：

```bash
cp android/keystore.properties.example android/keystore.properties
keytool -genkeypair -v \
  -keystore android/etdx-release.jks \
  -storepass <password> -keypass <password> \
  -alias etdx -keyalg RSA -keysize 4096 -validity 10000 \
  -dname "CN=etdx local self-use, OU=etdx, O=etdx, L=Local, ST=Local, C=CN"
```

然后编辑 `android/keystore.properties`：

```properties
storeFile=etdx-release.jks
storePassword=<password>
keyAlias=etdx
keyPassword=<password>
```

也可以用环境变量提供签名信息：`ETDX_RELEASE_STORE_FILE`、`ETDX_RELEASE_STORE_PASSWORD`、`ETDX_RELEASE_KEY_ALIAS`、`ETDX_RELEASE_KEY_PASSWORD`。未提供签名配置时 release APK 可构建但不签名。

签名验证：

```bash
export JAVA_HOME=/path/to/jdk
$ANDROID_HOME/build-tools/35.0.0/apksigner verify --verbose --print-certs \
  android/app/build/outputs/apk/release/app-release.apk
```

## 测试与验证

### Rust 桥接（宿主机）

```bash
export RUSTUP_HOME="$HOME/.agent/tools/rustup"
export CARGO_HOME="$HOME/.agent/tools/cargo"
export PATH="$CARGO_HOME/bin:$PATH"
cargo +1.89.0 test -p etdx-android
cargo +1.89.0 clippy -p etdx-android --all-targets --locked -- -D warnings
# 交叉检查需要 NDK clang/linker 环境；build_native.sh release 已自动完成该编译。
# 若手动单跑 --target check，请先按脚本设置 CC_<target>、CXX_<target>、AR_<target>
# 与 CARGO_TARGET_<TARGET>_LINKER，否则 ring/cc-rs 找不到 clang。
./scripts/android/build_native.sh release
```

### Android JVM 测试、Lint 与 APK

```bash
cd android
./gradlew --no-daemon testDebugUnitTest
./gradlew --no-daemon lintDebug
./gradlew --no-daemon assembleDebug
```

Debug lint 是当前门禁；`app/build.gradle.kts` 中关闭了 release 的 `lintVital`（在本机曾出现极慢），release 构建仍有签名验证与设备冒烟测试。

### 模拟器端到端

模拟器需要处于唤醒解锁状态；仪器测试会通过 `UiAutomation` 唤醒屏幕并驱动界面。

```bash
# 启动现有 API 35 x86_64 AVD（示例）
$ANDROID_HOME/emulator/emulator -avd zcode_test -no-window -no-audio -no-boot-anim \
  -no-snapshot -gpu swiftshader_indirect &

# 运行 debug 仪器测试（6 项）
cd android
./gradlew --no-daemon connectedDebugAndroidTest

# 用 x86_64 release 包运行同一组冒烟（先按上面的 release x86_64 命令构建）
./gradlew --no-daemon connectedAndroidTest \
  -PetdxTestBuildType=release -PetdxReleaseAbi=x86_64
```

仪器测试覆盖：

1. `NativeBridge.nativeVersion()` 与版本一致；
2. 通过 JNI 直连真实 7709 主站：`session.ping`、`codes.count`、`quotes.get_snapshots`、`bars.get`、`minutes.today`、`trades.today`、`auctions.series`、`company_info.category/content`；
3. 错误路径：禁用方法、非法参数、未知方法、关闭后调用、不可达主站、非法配置；
4. F10 实测：`f10.company_profile`（原生桥接 + Engine 两条路径）、`f10.company_news`、`f10.market_news` 使用 Android 系统 DNS 拉取并校验响应/DTO；
5. Compose UI 流程：首页 → 搜索证券并查询真实行情 → 详情页检查行情/日K/分时/资料页签与 F10 概况 → 返回后加自选 → 首页显示自选 → 设置页测试连接；
6. 上述原生结果同时用 Kotlin DTO 反序列化校验（快照、K 线、分时、逐笔、竞价、公司资料内容、F10）。

### 16 KB 页对齐

Android 15+ 设备要求原生库按 16 KB 页对齐。`.cargo/config.toml` 为两个 Android target 添加了：

```text
-C link-arg=-Wl,-z,max-page-size=16384
```

可解包 APK 检查 `LOAD` 段对齐值应为 `0x4000`：

```bash
unzip -p android/app/build/outputs/apk/release/app-release.apk lib/arm64-v8a/libetdx_android.so > /tmp/libetdx_android.so
$ANDROID_NDK_HOME/toolchains/llvm/prebuilt/linux-x86_64/bin/llvm-readelf -lW /tmp/libetdx_android.so | grep LOAD
```

## 已知限制与后续

- **F10 / 资讯**：默认三个 F10 端点（`static.tdx.com.cn`、`hot.icfqs.com`、`page2.tdx.com.cn` 的 7615 HTTP）已通过 Android 系统 DNS 正常访问，公司概况/公司新闻/市场资讯均已在模拟器实测。若运行中切换 Wi-Fi/蜂窝网络，DNS 列表变化后请在设置页重新保存并重连以重新采集系统 DNS 与系统根证书。HTTPS F10 镜像已具备系统根证书桥接（`AndroidCAStore` 的 `system:` 证书 → `caCertificates` → `TlsPolicy::CustomRoots`）；用户手动安装的 CA 不在此范围，`network_security_config.xml` 目前只为 `*.tdx.com.cn`、`*.icfqs.com` 放行明文 HTTP。
- **运营商限制**：部分移动网络可能限制到 `7709` 的直连；可在设置页填写可用主站 `host:port` 并测试连接。
- **不做离线**：没有批量下载、本地行情文件导入或后台任务；所有数据按页在线查询。
- **ABI**：release 默认 `arm64-v8a`；debug 默认 `x86_64`，均可在构建时覆盖。APK 未做多 ABI fat 包。
- **签名**：本地自签名仅适用于自用/内测；后续上架需要独立合规、隐私与签名方案。
- **CI**：`.github/workflows/android.yml` 在 `ubuntu-24.04` 上安装 JDK 21、Android SDK 35 / Build-Tools 35.0.0 / NDK 28.2.13676358 与 Rust Android targets，运行 `etdx-android` 宿主机测试、`scripts/android/build_native.sh debug`、Kotlin JVM 测试、`lintDebug`、instrumented test 编译与 debug APK 组装；模拟器/真机仪器测试仍需本地运行。
