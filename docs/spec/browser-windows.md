# 浏览器窗口功能规范

## 概述

CCDuo 的「浏览器窗口」模块将每个隔离浏览器环境（Profile 目录、代理出口、指纹参数与启动网页）抽象为独立的 `BrowserWindow` 实体，既支持独立创建与维护，也支持与 Claude 账号一对一绑定及双向同步。

## 数据模型与兼容迁移

- **核心实体**（`src-tauri/src/model.rs` / `src/lib/types.ts`）：
  - `AppSnapshot.windows: BrowserWindow[]`（`#[serde(default)]` 兼容历史 `state.json`）。
  - `BrowserWindow` 包含 `id`、`code`（`ENV-01` 等递增编号）、`group`（默认 `默认分组`）、`accountId`（可选关联账号）、`profileKey`、`proxy`、`profile`、`lastCheck`（最近实测出口结果）、`createdAt`、`lastLaunchedAt`。
  - `WindowRuntimeState` 描述实时进程状态（`running` / `stopped` / `pid`）、Profile 磁盘目录、大小及本地 Chrome / Firefox 安装状态。
- **自动迁移规则**（`Store::load` → `normalize_and_migrate`）：
  - 读取不含 `windows` 的历史 `state.json` 时，自动为每个带有 `account.browser` 的账号生成对应 `BrowserWindow`。
  - 迁移生成窗口的 `profileKey` 严格沿用原 `account.id`，保证 `<app_data_dir>/profiles/<account.id>` 中的已有浏览器登录态与 Cookie 零丢失。
- **本机私有默认种子**（`Store::load_with_seed`）：
  - 当 `state.json` 缺失（首次初始化/清数据）或损坏回退空状态时，桌面端自动检测 `$CCDUO_SEED_PATH` 或 `~/.config/ccduo/default-seed.json`（权限 `0600`，严禁入库）；
  - 若存在则经 `validate_window` 校验后导入默认窗口/代理并落盘 `state.json`；用户后续主动删除窗口后重启不会重复复活，单元测试默认传入 `seed_path: None` 保持隔离。
- **账号与窗口双向同步**：
  - 在「账号管理 / 添加账号」中关联窗口时，支持 **选择已有浏览器窗口**（通过 `AccountInput.existingWindowId` 直接绑定未关联账号的已有窗口，完整保留其 `profileKey`、磁盘登录态/Cookie、代理配置与 `lastCheck`，并拦截绑定已被其他账号占用的窗口）或 **新建浏览器窗口**；
  - 新建或修改带窗口配置的账号会自动创建或同步更新对应 `BrowserWindow`（代理发生变更时清空过期 `lastCheck`）。
  - 在「浏览器窗口」中创建、改绑、解绑或删除窗口，会同步更新对应账号的 `browser` 与 `proxy`；删除窗口时仅解绑账号的 `browser`，绝不删除账号或 `CLAUDE_CONFIG_DIR` 运行时目录。
  - 删除窗口默认保留磁盘 Profile 数据，仅当用户显式开启「同时删除本机浏览器 Profile 数据」且窗口处于停止状态时才安全清理 `<app_data_dir>/profiles/<profile_key>`（带路径穿越防护）。

## 进程托管与出口检测

- **真实进程托管**（`src-tauri/src/browser.rs` `BrowserManager`）：
  - 维护按 `profileKey` 索引的活跃进程表，结合平台原生 Profile 锁文件（macOS/Linux：`SingletonLock` / `lock` + `ps` 命令行核验）判断真实运行状态，支持置前聚焦（`launch_or_focus`）与优雅停止（`TERM` / `taskkill` 后限时等待并兜底回收）。
  - 当指纹策略 `timezone == "ip"` 或 `language / uiLanguage == "ip"` 时，启动前若缺少有效出口检测结果会自动通过代理补齐实测；`IP2Location` 返回的偏移量（如 `-10:00`）会自动归一为标准 IANA 时区（如 `Pacific/Honolulu`）注入子进程 `TZ`，并按出口国家同步写入 Chrome `--lang` / `--accept-lang` / `Default/Preferences`（`intl.accept_languages`）与 Firefox `user.js`（`intl.accept_languages` / `intl.locale.requested`）。
  - WebRTC 防泄露默认强制启用：Chrome 启动附带 `--force-webrtc-ip-handling-policy=disable_non_proxied_udp` 并合并写入 `Default/Preferences`（`webrtc.ip_handling_policy`、`nonproxied_udp_enabled = false`、`multiple_routes_enabled = false`）；Firefox 写入 `media.peerconnection.enabled = false` 及 ICE 代理约束。
  - **CCDuo 专属浏览器图标**（`src-tauri/src/browser.rs` + `src-tauri/icons/browser-icon.icns`）：
    - macOS 下通过 APFS Copy-on-Write（`cp -cR`）在 `<app_data_dir>/runtime/` 维护托管副本（`CCDuo Chrome.app` / `CCDuo Firefox.app`，保持原厂签名完整、零额外磁盘占用，随源浏览器版本变更自动刷新），并通过 macOS AppKit `NSWorkspace.setIcon` 绑定 CCDuo 品牌配色浏览器图标（深炭底板 `#17181C` + 琥珀金 `#F2A541` + 暖白 `#F4EFE6`），使 Dock 与 `⌘+Tab` 中与系统日常浏览器一眼区分（CCDuo 直接启动与 Claude CLI `BROWSER` 启动均统一复用）；浏览器窗口内部保持原生默认主题。
  - **严格禁用 IPv6**（`BrowserProfile.disableIpv6`，默认 `true`）与 **真实内核 TLS/UA 一致性**：
    - SS 代理处于 IPv4 模式时，本地桥接强制 `ipv6_first = false` 且出站绑定 `0.0.0.0`（内核层禁用 IPv6 建连），`tcp_reachable` 仅过滤 IPv4 地址；
    - Firefox 写入 `network.dns.disableIPv6 = true` 与 `network.http.http3.enable = false`；Chrome 附加 `--disable-quic`、依靠 SOCKS5 原生远端域名解析（避免使用会触发 Chrome 不受支持标记横幅的 `--host-resolver-rules`），并在 `Local State` / `Default/Preferences` 关闭 `dns_over_https`、`async_dns` 与网络预解析；
    - 新建窗口默认 `userAgent = ""`，让已安装 Chrome/Firefox 原生发出与真实 TLS JA3/JA4、`Sec-CH-UA` 版本完全一致的 UA（Shadowsocks 为 L4 透明加密隧道，不终止目标站点 TLS 握手）。
- **出口实测与三项环境安全体检**（`src-tauri/src/network.rs` + `src-tauri/src/browser.rs` `audit_window_environment`）：
  - `check_window` 通过窗口配置的代理（或系统网络）访问已选 IP 检测服务（IPinfo / ip-api / IP2Location）解析 `exitIp`、`country`、`region`、`city`、`timezone` 与延迟，同时经同一代理通道执行 IPv6-only 出口探测（`exitIpv6` / `ipv6Checked`）并持久化到 `window.lastCheck`。
  - 「09 · 环境检测」页面实时展示三项「隐私与一致性检查」结果（`WindowRuntimeState.audit`）：**时区与语言**（出口地区时区/语言 vs 窗口匹配策略及磁盘配置）、**真实 IP 保护**（核验 Chrome `Preferences` / Firefox `user.js` 与启动参数）、**IPv6 与出口纯净度**（结合实测 IPv6 出口探测结果、关闭 IPv6 策略与磁盘防泄露配置给出通过/注意/异常判定）。
  - 界面文案原则：面向用户的 UI 标签、状态摘要与说明统一用通俗结果导向表述，不直接暴露底层参数名、配置文件名或协议黑话。
  - 打开或停止浏览器窗口绝不切换 `currentAccountId`，也不伪造账号登录态。

## 页面与路由

沿用 `docs/design-system.md` 深色令牌与共享组件（`WindowProxyPanel` / `BasicSettingsPanel` / `Dialog` / `Badge` / `Toggle`）：

| 模块 | 路由 | 核心能力 |
| --- | --- | --- |
| `07 · 浏览器窗口首页` | `#/windows` | 实时运行统计、分组筛选与关键词搜索、5 列窗口表、启停/置前、直达检测与设置 |
| `15 · 新建环境` | `#/windows/new` | 分组输入与已有分组建议校验、账号冲突提示、代理与指纹配置、创建并检测 |
| `08 · 环境设置` | `#/windows/:id/settings` | 归属分组与账号改绑、Profile 目录查看与打开、代理/指纹编辑、受保护删除弹窗 |
| `09 · 浏览器窗口检测` | `#/windows/:id/check` | 自动/手动实测出口 IP/地域/时区/延迟、内核安装与进程诊断、Profile 摘要与启停 |

## 代理协议与 Shadowsocks (SS) 本地桥接

- **支持协议**：`SOCKS5`、`HTTP`、`HTTPS`、`SS (Shadowsocks)`；前端智能识别支持常规格式及 `ss://` URI（SIP002 Base64URL / 明文 userinfo 与 Legacy Base64，显式拒绝 `?plugin=...` 与不安全的旧流加密算法）。
- **加密算法白名单（AEAD + SS-2022）**：`aes-128-gcm`、`aes-256-gcm`、`chacha20-ietf-poly1305`、`2022-blake3-aes-128-gcm`、`2022-blake3-aes-256-gcm`、`2022-blake3-chacha20-poly1305`（`2022-blake3-aes-128/256-gcm` 支持 `:` 分隔多用户身份链，`2022-blake3-chacha20-poly1305` 仅支持单个 32B PSK）。
- **内置混合桥接**（`src-tauri/src/ss_bridge.rs`）：
  - 基于 `shadowsocks-service`（`local` + `local-http-rustls` + `aead-cipher` + `aead-cipher-2022`）在 `127.0.0.1:<随机空闲端口>` 启动单端口混合监听，仅本机进程可达。
  - **浏览器与出口检测**通过 `socks5://127.0.0.1:<port>` 出站（远程 DNS）；**Claude Code CLI** 通过同端口 HTTP CONNECT（`http://127.0.0.1:<port>`，同时设置 `HTTP_PROXY`/`HTTPS_PROXY`/`ALL_PROXY`、POSIX 小写变量以及 `NO_PROXY`/`no_proxy=localhost,127.0.0.1,::1` 保持本地开发服与 OAuth 回调直连）出站，规避 Claude CLI 不支持 SOCKS 代理环境变量的问题。
  - **复用与生命周期**：按完整节点指纹（含 SS-2022 完整身份链与顺序）复用同一本地端口；临时检测使用 RAII 租约用完即关；已交付给 CLI 命令的桥接在本次 CCDuo 会话期间常驻；纯浏览器持有的桥接随窗口停止/退出自动回收；运行中窗口修改代理配置后保留原进程旧桥，界面提示“需重启窗口生效”。

## Claude CLI 绑定专用浏览器

- `ProviderRuntime.injectBrowserEnv`（默认开启）会在生成 CLI 启动命令（`get_runtime_launch_info`）时，沿用账号关联窗口的 `profileKey`、浏览器内核、隔离 Profile、代理出口与时区，为该账号生成专用非阻塞启动器并注入 `BROWSER`（macOS/Linux 生成 `0700` `.sh` 脚本；Windows 通过 `CCDUO_BROWSER_LAUNCH_FILE` 由 `ccduo.exe` 入口拦截，规避 `cmd.exe` 对 OAuth URL 中 `&` 的破坏）。
- 启动器仅放行 `http://` / `https://` 链接，脱离前台启动浏览器后立即返回退出码 `0`；Firefox 启动不再加 `-no-remote`，并显式清理冲突的旧代理首选项，确保 CLI 触发 `/login` 或打开链接时直接在已绑定的专用浏览器中开新标签页而非跳回系统默认浏览器。
- 卡片同步只读检测 `settings.json` 中是否显式配置了 `"browser"`（其优先级高于环境变量 `BROWSER`）并给出冲突提示。

## 验收检查

- `pnpm typecheck`
- `pnpm test`
- `pnpm build`
- `(cd src-tauri && cargo test && cargo check)`
- `pnpx modern-web-guidance@latest legacy-scan src --json`
- `git diff --check`
