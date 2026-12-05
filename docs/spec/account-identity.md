# Claude Code CLI 账号身份探测与同步规范

## 1. 目标与边界

CCDuo 通过只读方式将每个账号绑定的 Claude Code 运行时目录（`CLAUDE_CONFIG_DIR` 或宿主默认 `~/.claude`）与本机真实 CLI 登录态对齐，避免本机已登录 Claude Code CLI 时「账号管理」仍长期显示「空身份 / 等待登录」。

- **严格只读与零凭据接触**：
  - 仅通过 `claude auth status --json`（附加 `CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC=1` 与 `NO_COLOR=1`）读取非敏感元字段：`loggedIn`、`email`、`orgName`、`subscriptionType`、`planTier`、`authMethod`。
  - **绝不打开或读取 `.credentials.json`**：当 CLI 不可用、超时或未返回合法 JSON 时，直接判定为 `Unavailable` 并保留现有状态，绝不将凭据文件读入应用内存。
  - 检查独立实例共享 `settings.json` 是否包含认证配置时，仅以 `serde::de::IgnoredAny` 解析键名存在性（`apiKeyHelper`、`awsAuthRefresh`、`gcpAuthRefresh` 与 `env` 认证键名），绝不保留或输出任何密钥值。

## 2. 配置目录绑定模式（`ConfigBindMode`）与防串号规则

1. **`AutoHostDefault`（内置 `default` 账号）**：
   - 未指定非默认目录时，按 3×3 容错矩阵依次探测默认槽与显式 `~/.claude` 槽。
2. **`DefaultUnset`（T3 主实例 `claudeAgent` 且未显式配置目录）**：
   - 仅以**未设置 `CLAUDE_CONFIG_DIR`** 探测默认槽，并仅读取 `~/.claude.json`；生成启动命令时主动清理终端继承的 `CLAUDE_CONFIG_DIR`。
3. **`ExplicitPath`（显式配置路径及全部多账号独立实例）**：
   - 仅以 `CLAUDE_CONFIG_DIR=<config_dir>` 探测指定目录（即使路径为 `~/.claude` 也绝不回退或被未设变量的默认槽抢占），并仅读取 `<config_dir>/.claude.json`。
   - 独立实例目录若不存在且自身 `extra_env` 未配置认证变量，0ms 短路为 `NotLoggedIn`。
   - 若独立实例将宿主 `~/.claude/settings.json` 软链接/硬链接共享到实例目录，且该文件定义了 `apiKeyHelper` 或认证 `env`，则非 OAuth 无邮箱认证不视作该独立账号自身登录态。
4. **`UnverifiedExternal`（未声明目录的非默认 T3 实例或包含未导入外部认证键的 T3 实例）**：
   - 解析 `src-tauri/src/t3.rs` 时优先读取 `config.homePath` / `config.configDir` / `config.claudeConfigDir` / 顶层 `configDir` / `env.CLAUDE_CONFIG_DIR` / `runtimePaths.shadowHomePath` 并展开 `~`。
   - 同时仅以存在性与非空判断检测实例下是否存在未导入的外部认证键（`env`/`config.env` 认证键与 `apiKey`/`authToken`/`oauthToken`/`apiKeyHelper`/`awsAuthRefresh`/`gcpAuthRefresh`），绝不复制任何密钥值；含外部认证键的实例同样归入 `UnverifiedExternal`。
   - 导入 T3 实例时统一初始化 `identity = None` 与 `status = Empty`（不再依据缓存 `status == "ready"` 预填伪身份）；对仍不可核验的 `UnverifiedExternal` 实例，身份探测返回 `Unavailable` 保留「外部实例 · 无法自动验证」，生成 CLI 命令时阻断并提示完善配置。

## 3. 宿主 `AutoHostDefault` 双槽位探测顺序与 3×3 容错矩阵

Claude Code CLI 在**未设置** `CLAUDE_CONFIG_DIR` 时使用默认钥匙串槽位与 `~/.claude.json`；显式设置 `CLAUDE_CONFIG_DIR=~/.claude` 时使用哈希槽位与 `~/.claude/.claude.json`。

| Slot 1（未设变量） | Slot 2（显式 `~/.claude`） | 最终判定 | 记录槽位标志 |
| --- | --- | --- | --- |
| `LoggedIn` | 不再探测 | `LoggedIn` | `explicit_default_slot = false` |
| `NotLoggedIn` | `LoggedIn` | `LoggedIn` | `explicit_default_slot = true` |
| `Err`（失败/超时） | `LoggedIn` | `LoggedIn` | `explicit_default_slot = true` |
| `NotLoggedIn` | `NotLoggedIn` | `NotLoggedIn` | — |
| `NotLoggedIn` / `Err` | `Err` | `Unavailable` | 保留原状态 |
| `Err` | `NotLoggedIn` | `Unavailable` | 保留原状态 |

生成 CLI 启动命令时（`get_runtime_launch_info`）：
- `DefaultUnset` 与 `explicit_default_slot = false` 的 `AutoHostDefault` 均**省略 `CLAUDE_CONFIG_DIR` 并忽略 `extra_env` 中的同名覆盖**；同时针对目标账号未显式配置的全部 Claude 认证环境变量（如 `ANTHROPIC_API_KEY`、`ANTHROPIC_AUTH_TOKEN`、`CLAUDE_CODE_USE_FOUNDRY`、`ANTHROPIC_PROFILE` 等）在三条 Shell 命令前缀注入显式取消命令（POSIX `env -u ...`、PowerShell `Remove-Item Env:... -ErrorAction SilentlyContinue`、CMD `set "KEY="`），防止同一终端切换账号时受先前环境变量污染；托管代理与浏览器启动变量采用大小写不敏感优先覆盖与 Windows 键去重。
- 瞬时 `Unavailable` 时沿用已持久化 `identity.explicit_default_slot` 生成一致命令。

## 4. 元数据校验、状态机与并发安全

- **OAuth 元数据防污染**：仅当 CLI 报告 `authMethod` 为 `claude.ai` / `oauth` **且** `status.email` 非空并与对应槽位 `.claude.json` 的 `oauthAccount.emailAddress` 忽略大小写一致时，才合并 `displayName` 与 `organizationType`；API Key / Helper / Bedrock / Vertex / Foundry 登录完全忽略陈旧 `oauthAccount`。
- **并发印记（`AccountProbeStamp`）与原子回滚**：
  - 探测前后校对 `(source, runtime, login_requested_at)`：用户编辑配置或重新触发 `mark_login_requested` 后，迟到的旧探测自动丢弃；`update_account` 变更认证目录或环境变量时立即清空旧身份。
  - `apply_identity_probes` 落盘失败时回滚内存修改并向上传播错误，确保下次可重试落盘。
- **跨平台子进程与前端保障**：
  - 禁用 `.cmd`/`.bat` 拼接 `cmd /C`，直接调用 Rust 标准库 `Command::new(binary)` 安全参数转义（仅过滤空路径、`\0`/`\r`/`\n` 与 `"`，保留含空格、`(x86)`、`&`、`!` 的合法路径）；
  - Unix 启用独立进程组（`process_group(0)`）并在超时时向 `-pgid` 发送 `SIGKILL`、Windows 使用 `taskkill /F /T /PID` 终止进程树，结合有界 `try_wait` 轮询及 64 KiB + `sync_channel` 超时读取，防止孙进程持有管道挂起；限制批量探测最多 4 并发工作线程；
  - 前端抽离 `accountRefresh.ts` 状态控制器，确保 `RuntimeCommandCard` 以 `{ accountId, info }` 绑定匹配当前账号、基于 `updatedAccount` 原地更新并丢弃过期慢响应，刷新操作支持 3s 静默防抖与并发防重入并提供 `role="status"` / `role="alert"` 实时播报，等待登录页同步支持焦点自动刷新与手动重检。
