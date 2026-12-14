# Local Agent

本地 AI Agent 网关与可观测性桌面应用。统一管理模型连接，查看会话与调用，追踪用量、费用和运行状态。

Local Agent 使用 Tauri 2 和 Rust，界面与本地服务随 macOS 应用包分发。应用运行时无需 Node.js、Vite 或外部浏览器，业务数据保存在本机 SQLite 中。

应用处于开发与验收阶段，尚未完成完整功能及正式发布验收。内容按天到期、完整归档恢复和部分客户端能力仍未完成。当前构建版本显示在左侧导航底部的「插件中心」分隔线上方。

## 功能概览

| 功能           | 已接入能力                                                                  |
| -------------- | --------------------------------------------------------------------------- |
| Agent 与会话   | 原生来源授权、实时活动、会话检索、分页对话、工具与 MCP 记录，以及跨页面定位 |
| 请求           | 请求筛选、调用详情、关联会话、诊断和 CSV 导出                               |
| Provider 管理  | 供应商与自定义连接、模型目录、连接验证、凭据管理及本机配置导入              |
| 配置与恢复     | 切换预览、加密备份、原配置恢复、操作回执与未知结果核查                      |
| 模型服务与路由 | 跨 Provider 模型组合、固定入口、动态路由、版本发布与策略恢复                |
| 本机预算与保护 | 每个绑定独立的主备预算、待核查用量、工具循环熔断和总览放行                  |
| 用量与账户     | Token、计时、费用，以及各来源提供的套餐、额度和余额信息                     |
| 插件扩展       | 本地签名包、独立授权、Wasm 执行、完整只读来源与详情扩展                     |
| 常驻网关       | 可选的用户级常驻服务、局域网模型入口和独立客户端授权                        |

不同 Agent、版本和来源提供的能力不同。安装、授权、连接成功和模型验证分别表达；缺失、过期或无法核验的数据保留明确状态。

插件中心按功能场景组织入口，说明与[实际页面和操作](docs/plugin-functions.md)对应。系统自带和用户上传插件均可启用、停用和卸载。变更前展示依赖、连带影响和受影响的模型服务，后台重新复核。系统插件卸载后保留历史数据与配置，可从应用随附版本重新安装。上传扩展使用一个入口，按[准入规则](docs/plugin-standard.md)检查后安装并启用。具体文件和账户另行授权。

项目是默认关闭的内置插件，可在插件中心启用，项目页面和监听随它启停。任务工作台待接入，已有数据保留。现有任务实现见[架构说明](docs/architecture.md#agent-任务工作台)。

[任务记忆](docs/plugin-functions.md#任务记忆)也默认关闭。在插件中心启用后，从会话的「整理记忆」或「任务记忆 → 整理会话」选择同一项目的多段对话，勾选需要保留的目标、约束、决定和待办，核对后保存。可复制摘要给下一个 Agent，或单独导出一项任务的短期只读 MCP 连接。手动整理在本机完成，无需模型账号或启用项目插件。

在「任务记忆 → 配置自动化」中可按项目选择参与的 Agent 和固定模型服务或已接入本机的动态路由服务。模型从近期对话中提取仍生效的决定，生成中英文检索词和场景短句。macOS 构建可在本机用 E5 检索，再用独立的 BGE 模型比较问题与候选记忆。模型不可用时逐级回退。构建前运行 `pnpm prepare:memory-model` 准备约 709 MB 的可选模型资源，详见[任务记忆](docs/plugin-functions.md#任务记忆)。另行打开跨 Agent 注入后，经过 Worksha 本机网关、能唯一识别项目且与任务相关的提问会带上其他会话的用户摘录。两项功能都可能向选定的供应商发送内容并产生费用，服务重启后要重新授权。

Hermes Agent 与其他内置原生会话来源一样默认开启只读观测。可在「本机 Agents → Hermes Agent → 连接与观测」关闭，已有选择在升级和重启后保留。应用只读 `~/.hermes/state.db` 和 `~/.hermes/profiles/*/state.db`，自动刷新会话与用量。[Hermes 会话存储](https://hermesagent.com/docs/developer-guide/session-storage)

支持 Chat Completions 的本机客户端可在「Agents → 添加本机连接」获取授权模型目录和连接文件。文件含回环 Base URL 与 Key，通过系统保存面板交付，权限为 `0600`。绑定详情支持轮换 Key、撤销绑定、配置预算和核查冻结用量。总览提供熔断原因、会话链接与可用的放行操作。详见[模型服务](docs/model-services.md#本机-chat-completions-连接和预算)与[轮次保护](docs/dynamic-routing.md#轮次保护与放行)。

## 快速开始

### 环境要求

| 工具    | 版本或要求                                                                         |
| ------- | ---------------------------------------------------------------------------------- |
| 系统    | macOS，安装 Xcode Command Line Tools                                               |
| Node.js | 24.19.0，以 [.nvmrc](.nvmrc) 为准                                                  |
| pnpm    | 11.8.0，以 [package.json](package.json) 为准                                       |
| Rust    | 1.92.0，包含 rustfmt 和 Clippy，以 [rust-toolchain.toml](rust-toolchain.toml) 为准 |

### 启动开发窗口

在仓库根目录运行：

```sh
pnpm install --frozen-lockfile
pnpm tauri dev
```

开发命令自动编译本地服务并启动原生窗口，界面支持热更新。`pnpm dev` 和 `pnpm preview` 仅辅助界面开发，浏览器环境不开放本机能力。

### 打包应用

给其他 Apple 芯片 Mac 安装时，在仓库根目录运行 `pnpm package:macos`。安装包位于 `target/release/bundle/pkg/`。macOS 安装器在原位置替换 `/Applications/Local Agent.app`，并在安装前要求退出正在运行的应用。可用 `pnpm package:macos --debug` 构建测试安装包。

版本格式为 `主版本.次版本.YYMMDDHHmm`。打包前按构建机当地时间更新版本，同一前缀下末段至少递增 1。构建命令同步前端、桌面配置、Rust 工作区和锁文件。可运行 `pnpm bump:version` 单独生成版本，或通过 `pnpm package:macos --app <应用路径>` 为已构建的应用生成安装包。

确认新版已安装后，安装器先归档已识别的 `Local Agent Test dd10794.app`，校验归档后移除旧 App。安装日志会记录 `/Applications/.local-agent-rollback.*/` 下的具体归档路径。若需恢复旧 App，请先退出新版，再用管理员权限将该归档解压到 `/Applications`。

新版首次启动时会继续使用已有网关数据。OpenCode 中归属已确认的旧连接会自动更新地址，仍使用会话原先保存的供应商 ID、模型 ID 和变体。需要改写配置时，服务会等 OpenCode CLI 和桌面端退出，并保留加密备份。在两套独立数据目录并存时，已确认的旧动态绑定会通过新版监听地址继续使用原库的模型目录和会话路由记录。有等价新版路由的旧固定连接会自动重接。无法确认的连接会在 OpenCode 配置状态中显示提示。

本机开发验收可单独构建应用包。

```sh
pnpm tauri build --debug --bundles app
pnpm sign:desktop --app 'target/debug/bundle/macos/Local Agent.app'
```

构建命令自动准备随包服务和前端资源，签名命令为开发包和服务分别签名并执行校验。产物路径为：

```text
target/debug/bundle/macos/Local Agent.app
```

双击应用包即可启动。Developer ID 签名、Apple 公证和正式更新渠道仍需单独完成与验收。原生测试结束后按 [测试 App 回收流程](docs/test-app-cleanup.md) 清理本次产物。

## 开发检查

按顺序准备桌面服务、插件夹具和浏览器：

```sh
pnpm install --frozen-lockfile
pnpm prepare:service
rustup target add wasm32-unknown-unknown
pnpm prepare:plugins
pnpm prepare:policy-fixtures
pnpm exec playwright install chromium
```

运行主要检查：

```sh
pnpm check
pnpm check:rust
pnpm test:rust
pnpm test:display
pnpm test:frontend
pnpm test:service
pnpm test:plugins
pnpm build
```

`pnpm check` 包含类型、ESLint、Zeron 文件完整性、语义样式、依赖边界、IPC 契约、生成绑定和格式检查。Rust 检查包含格式与严格 Clippy；`test:rust` 覆盖完整 workspace，`test:service` 验证独立进程及持久化行为。

控制面、来源与网关专项：

```sh
pnpm test:credential-recovery
pnpm test:plugin-database
pnpm test:retention-preview
pnpm test:sqlite-wal
pnpm test:plugin-source-host
pnpm test:external-routing-policy
pnpm test:dynamic-routing
pnpm test:model-services
pnpm test:protocol-completion
pnpm test:agent-budgets
pnpm test:loop-guards
```

先完成共享调试产物的构建，再运行依赖该产物的脚本。其他专项入口见 `package.json`，持续集成范围以 `.github/workflows/ci.yml` 为准。自动回归使用临时数据与模拟上游。原生交互使用打包窗口验证，真实模型调用验收使用隔离配置下的 Claude Code 和 OpenCode。开发约定见 [AGENTS.md](AGENTS.md)。

## 构建缓存

从仓库内运行 Cargo 时默认关闭增量编译，保留已编译的依赖。修改 Rust 代码后的编译可能变慢。主项目 Debug 和 Release 的共享缓存预算分别为 8 GiB 和 4 GiB，可用 `LOCAL_AGENT_DEBUG_CACHE_GIB`、`LOCAL_AGENT_RELEASE_CACHE_GIB` 调整为非负整数。插件 SDK 的宿主和 Wasm 目标各按每个构建配置 1 GiB 计算。

运行 `pnpm clean:cache` 预览，运行 `pnpm clean:cache --apply` 回收。清理会跳过占用中的构建，删除遗留的 `incremental`，超出预算时整组回收对应的 `deps`、`build` 和 `.fingerprint`。预算在清理时生效，构建中的峰值、安装包、应用数据和验收资料不计入其中。原生 App 仍按[专用流程](docs/test-app-cleanup.md)回收。

`pnpm check:rust` 和 `pnpm test:rust`、`test:backend`、`test:domain`、`test:frontend`、`test:providers`、`test:accounts`、`test:dynamic-routing` 的受管步骤退出时自动检查缓存。前端测试的 Vite 缓存和后三组测试自建的服务副本随本次命令回收。外部指定的 `LOCAL_AGENT_TEST_SERVICE_BINARY` 保持不变。

自定义测试可以用 `pnpm cache:run` 包裹命令，例如 `pnpm cache:run node scripts/test-service.mjs`。子进程可将临时文件写到 `LOCAL_AGENT_TEST_SCRATCH` 下。命令成功或失败退出都会删除本次目录。被强制终止留下的带标记目录，满 24 小时后在下一次空闲清理时回收。请把日志、截图和测试结果保存在该目录之外。

## 技术与结构

前端采用 React 19、TypeScript、Vite、Tailwind CSS 4 和 Zeron UI；桌面采用 Tauri 2；后台采用 Rust、Tokio、Axum 和 SQLite WAL。

| 路径                            | 职责                                           |
| ------------------------------- | ---------------------------------------------- |
| `src/app/`                      | 应用组合、路由、外壳和初始化                   |
| `src/features/`                 | 领域页面、业务组件、状态、IPC 与类型           |
| `src/shared/`                   | 共享界面、Hook 与桌面通信                      |
| `src/components/ui/`、`.zeron/` | Zeron 官方组件与安装记录                       |
| `src-tauri/`                    | 原生生命周期、受控命令与本地服务通信           |
| `crates/local-agent-core/`      | 可独立测试的业务规则、来源解析、存储与配置事务 |
| `crates/local-agent-service/`   | 本地 HTTP 服务、网关、插件宿主与后台任务       |
| `contracts/`                    | 版本化协议、schema 与生成类型                  |
| `sdk/plugins/`                  | 插件 SDK、示例与隔离测试夹具源码               |
| `resources/`                    | Agent、Provider 与错误契约等随包目录           |
| `tests/`、`scripts/`            | 回归测试、校验与构建工具                       |

前端通过受控 Tauri 命令访问本地服务，凭据由后台管理。来源读取、配置变更和插件授权遵循各自的确认流程。测试输出放在 `.work/`；依赖、构建包、缓存和生成的 Wasm 不进入版本库。

## 许可与安全

项目许可见 [LICENSE](LICENSE)。第三方依赖与资源许可见 [第三方说明](THIRD_PARTY_NOTICES.md)、`licenses/` 和 `public/licenses/`。

安全问题的报告要求与渠道现状见 [SECURITY](SECURITY.md)。
