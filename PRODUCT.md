# Product

<!-- impeccable:product-schema 1 -->

## Platform

web

## Users

拥有多个 Claude / Claude Code 账号的个人开发者，需要在工作、个人、备用等多个账号之间切换或并行使用，日常搭配 Claude CLI 与 T3 Code 客户端协同开发。

## Product Purpose

作为 Claude Code 的外置桌面伴侣工具，将「账号身份」「独立浏览器窗口 Profile」「独立代理网络环境」与「Claude Provider 运行时实例（`CLAUDE_CONFIG_DIR`、默认模型与推理参数、CLI 代理环境变量注入）」统一绑定管理，并在切换或并行多个账号的同时，跨身份持续保留本机 `~/.claude` 工作区资产（Skills、Commands、Plugins、Projects、Settings）。

## Positioning

融合「防关联浏览器窗口 + 代理出口隔离」与「T3 Code 风格 Provider 多实例运行时」：每个账号各自隔离凭据目录与网络/浏览器上下文，避免账号凭据互串，同时通过跨平台安全链接复用同一份 `~/.claude` 个人工作区资产，并可直接从本机 T3 Code 客户端发现并导入已配置的 Claude 实例。

## Operating Context

- 桌面客户端以 Tauri 2 + React 构建，运行于 macOS 与 Windows。
- 协同对象：本机 Google Chrome / Firefox（按账号创建独立配置目录并应用代理与启动页）、Claude Code CLI（`claude` / `claude.cmd`）、本机 `~/.claude` 工作区，以及本机 T3 Code 客户端目录（macOS/Windows 默认 `~/.t3`，Windows 兜底 `%APPDATA%\T3 Code` 与 `%LOCALAPPDATA%\T3 Code`）。

## Capabilities and Constraints

- **已实现核心能力**：
  - 多账号本地持久化（`state.json`，兼容历史数据自动升级并迁移 `BrowserWindow`）；
  - 独立浏览器窗口全生命周期管理（首页概览与分组筛选、新建环境与分组校验、环境设置、出口 IP/地域/时区实测诊断、跨平台浏览器进程托管/置前/优雅停止、受保护删除与可选 Profile 清理），并支持与账号一对一双向同步，兼容代理池管理与出口 IP 连通性检测 / 动态 IP 刷新；
  - 独立 `CLAUDE_CONFIG_DIR` 实例目录初始化（macOS/Linux 使用软链接，Windows 无需管理员权限采用 NTFS Junction + 单文件三级降级），绝不共享 `.credentials.json` / `.claude.json` 以防串号，且绝不覆盖已有真实文件；
  - 生成适配 POSIX、PowerShell 与 Windows CMD 的多 Shell CLI 启动命令，并支持一键注入账号代理环境变量；
  - 本机 `~/.claude` 工作区只读统计与路径安全打开；
  - 本机 T3 Code `claudeAgent` 实例只读探测、扫描展示与幂等导入；
  - 桌面端启动时只读同步本机 T3 Code 客户端 `client-settings.json` 中的字体排版设置。
- **产品边界**：
  - 专注外置「身份 + 浏览器代理 + 运行时」伴侣工具，**不内置聊天对话界面**；
  - 当前阶段对 T3 Code 配置文件严格只读不写；**T3 Code 双向同步（将 CCDuo 新建账号写回 T3 Code `providerInstances`）列为后续可扩展的待定方向**。
- **隐私与安全约束**：
  - 所有账号与代理配置仅保存在本机应用数据目录，不联网上传业务数据；
  - 绝不要求用户在 CCDuo 中填写或明文保存 Claude 密码；
  - 扫描 T3 Code 时严格只读白名单非敏感字段，绝不读取或暴露 `secrets`、`auth`、`token`、`cookie` 等凭据。
- **明确未决定项**：
  - 是否扩展英文等多语言界面（现阶段仅维护简体中文）；
  - 侧栏占位模块（代理池管理、网络环境、系统环境、使用说明）的完整功能范围待后续逐步细化。

## Brand Commitments

- **产品名称**：`CCDuo`（副标题：`CLAUDE CODE COMPANION`），标志为 Duo Cards。
- **字体排版承诺**：应用界面与代码字体排版需与本机 T3 Code 客户端默认及用户自定义设置保持同步（桌面端只读同步 `client-settings.json` 的字体家族、字号与抗锯齿配置）。

## Evidence on Hand

- 产品说明与现状文档：[README.md](README.md)
- 现有视觉规范与活体组件样张：[docs/design-system.md](docs/design-system.md)、[DesignSystemPage.tsx](src/features/design-system/DesignSystemPage.tsx)（`#/design`）
- 演示数据边界：浏览器预览模式（`pnpm dev`）使用 [src/lib/mock.ts](src/lib/mock.ts) 内置演示数据，并在顶栏（`预览环境`）与页脚显式标注；目前不存在外部客户案例、用户证言或公开基准评测数据，后续迭代严禁虚构。

## Product Principles

1. **凭据隔离、工作区共享**：多身份之间严防 OAuth/登录态互串，同时确保 Skills、Plugins、Settings 与项目历史跨账号持续保留。
2. **本机优先、最小侵入**：所有数据纯本机留存，对用户既有 `~/.claude` 真实文件与 T3 Code 原配置只读复用或安全链接，绝不静默覆盖或破坏。
3. **macOS 与 Windows 同等可靠**：跨平台链接、路径规范化、CLI 探测与多 Shell 启动命令均原生兼容双端无特权环境。
4. **守住外置伴侣边界**：聚焦多身份、代理网络、独立窗口与运行时实例编排，避免膨胀成重型聊天客户端。
