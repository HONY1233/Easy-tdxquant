# etdx 文档入口

这里放的是 `etdx` 的产品和工程文档，默认面向使用者和后续开发者阅读。

## 推荐阅读顺序

| 顺序 | 文档 | 用途 |
| --- | --- | --- |
| 1 | [PRODUCT.md](PRODUCT.md) | 看这个库能查什么、适合怎么用 |
| 2 | [TDX_TQ_CAPABILITY_MAP.md](TDX_TQ_CAPABILITY_MAP.md) | 对照通达信 TQ：覆盖了什么、哪些必须用客户端 |
| 3 | [CONSOLE.md](CONSOLE.md) | 本地控制台：采集、F10 个股投影/原始行、板块中心、API、导出与前端面板 |
| 4 | [DECISION_CONSOLE.md](DECISION_CONSOLE.md) | 交易决策台：规则、研判、回放、简报、问答与个股只读联动 |
| 5 | [CNINFO.md](CNINFO.md) | 巨潮资讯：公告/PDF、互动易、公司资料、数据中心与独立限流 |
| 6 | [SECTOR_CENTER.md](SECTOR_CENTER.md) | 板块中心：目录/成员、快照、资金流、观察/别名、独立限流、API 与限制 |
| 7 | [releases/v3.1.7.md](releases/v3.1.7.md) | 修正深交所创业板代码段识别 |
| 8 | [releases/v3.1.2.md](releases/v3.1.2.md) | 看集合竞价、资金流向专用主站池和启动测速更新 |
| 9 | [releases/v3.1.1.md](releases/v3.1.1.md) | 看资金流向主站池和测试基线更新 |
| 10 | [releases/v3.0.9.md](releases/v3.0.9.md) | 看成交明细批量查询更新 |
| 11 | [releases/v3.0.7.md](releases/v3.0.7.md) | 看跨语言网关的 Python 3.10 兼容修复 |
| 12 | [releases/v3.0.6.md](releases/v3.0.6.md) | 看 HTTP / WebSocket 网关和跨语言调用 |
| 13 | [releases/v3.0.5.md](releases/v3.0.5.md) | 看股本变迁、复权系数和 MCP 批量能力 |
| 14 | [releases/v3.0.4.md](releases/v3.0.4.md) | 看成交分页顺序修复和发布说明 |
| 15 | [releases/v3.0.3.md](releases/v3.0.3.md) | 看 A 股常用接口、实时榜单和短线字段补齐 |
| 16 | [releases/v3.0.2.md](releases/v3.0.2.md) | 看成交明细真实成交视图和返回样本文档 |
| 17 | [releases/v3.0.1.md](releases/v3.0.1.md) | 看历史集合竞价过程、聚合口径和升级说明 |
| 18 | [releases/v3.0.0.md](releases/v3.0.0.md) | 看 3.0 Rust 重写、平台 wheel、兼容和迁移边界 |
| 19 | [MIGRATION_FROM_OLD.md](MIGRATION_FROM_OLD.md) | 从 1.x 迁移到当前模块化 API |
| 20 | [helpers/README.md](helpers/README.md) | 按常用问题进入调用说明 |
| 21 | [METHOD_REFERENCE.md](METHOD_REFERENCE.md) | 按调用方法看参数、底层接口和解析字段 |
| 22 | [methods/README.md](methods/README.md) | 按单个调用方法看独立说明页 |
| 23 | [API_REFERENCE.md](API_REFERENCE.md) | 看 `TdxClient` 应该怎么调用 |
| 24 | [EXAMPLES.md](EXAMPLES.md) | 直接复制常见调用示例 |
| 25 | [FIELD_REFERENCE.md](FIELD_REFERENCE.md) | 看返回模型字段总表 |
| 26 | [F10_7615.md](F10_7615.md) | 看 F10 / 资料 / 题材 / 公告怎么查 |
| 27 | [MCP.md](MCP.md) | 看 MCP 工具怎么启动、有哪些工具 |
| 28 | [HTTP_GATEWAY.md](HTTP_GATEWAY.md) | 从 Java、Go、C#、Node.js 等语言调用 HTTP / WebSocket 网关 |
| 29 | [DEBUG_GUIDE.md](DEBUG_GUIDE.md) | 连接失败、主站慢、字段排查 |
| 30 | [COMMANDS_7709.md](COMMANDS_7709.md) | 看每个业务 API 对应哪个 `7709` 命令 |
| 31 | [ARCHITECTURE.md](ARCHITECTURE.md) | 看项目分层和实现结构 |
| 32 | [FIELD_MIGRATION.md](FIELD_MIGRATION.md) | 看历史字段和当前字段怎么对应 |
| 33 | [UPDATE_FROM_0_5_1.md](UPDATE_FROM_0_5_1.md) | 历史归档：从 `v0.5.1` 到 `v1.0.0` 的更新说明 |
| 34 | [ROADMAP.md](ROADMAP.md) | 历史归档：1.0 实现记录 |

## 文档说明

`docs/` 目录说明 Python API 怎么用，以及 3.0 Rust native backend 怎么安装、排错、开发和发布。根 `docs/` 是唯一人工编辑源；构建前会生成 byte-identical 的包内 `etdx/docs` 镜像。

普通受支持平台通过 `cp310-abi3` wheel 安装，不需要 Rust；没有匹配 wheel 时从 sdist 构建需要 Rust 1.89。3.0 不提供纯 Python 7709 fallback，详见 [架构](ARCHITECTURE.md) 和 [排错指南](DEBUG_GUIDE.md)。

底层协议字段、payload 结构、原始报文样本和字段中文对照，以仓库内协议文档为准。

`7615` 的 F10 / HTTP 接口已经作为 `etdx.f10` 接入；使用者可以从 `TdxClient.f10` 或 `F10Client` 调用。

MCP 工具服务通过 `etdx-mcp` 启动，具体工具列表见 [MCP.md](MCP.md)。

跨语言调用通过可选的 `etdx-http` 网关提供，具体用法见 [HTTP_GATEWAY.md](HTTP_GATEWAY.md)。

常用问题入口见 [helpers/README.md](helpers/README.md)。
