# Worksha

本地 AI Agent 网关与可观测性桌面应用。统一管理模型连接，查看会话与调用，追踪用量、费用和运行状态。

Worksha 使用 Tauri 2 和 Rust，界面与本地服务随 macOS 应用包分发。应用运行时无需 Node.js、Vite 或外部浏览器，业务数据保存在本机 SQLite 中。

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

带侧栏入口的扩展启用后会自动出现，停用或卸载后入口移除。通过本机服务变更插件时，窗口会在下次刷新插件目录时同步，无需重启。

项目和 Agent 对话是两个默认关闭的内置插件，可分别在插件中心启用。项目页面和监听随项目插件启停。

**从会话页面发消息**　启用「Agent 对话」并授权读取对应来源。打开「会话与任务流」，点「新建对话」选择 Agent 和可信的本机项目目录，或在原会话阅读器点「继续对话」。在系统弹窗核对项目、模型与接收方，确认后手动发送。发送可能产生费用，内容会保存在 Agent 原生历史中。仅支持文本，禁用工具。关闭对话或空闲 15 分钟后需重新授权。发送结果不明时先核对原生历史，避免重复计费。

- OpenCode 需要签名有效的 Desktop 2.x 本机共享服务和已启用的模型。首次打开项目时，Worksha 会等待指定模型加载，核对完成前不会发消息。若提示尚未加载，请检查项目中的模型配置后重新核对。仅续聊同一服务可核对、空闲且会话权限明确禁用全部工具的会话。其他历史保留只读，可在原客户端继续。
- 通过 Worksha 网关时，先在 Agents 连接并同步多模型服务。选择具体模型，核对弹窗中的上游模型、接收方域名和连接方式。动态默认入口不会自动代选。续聊 OpenCode 时沿用原会话的固定模型，无法核对接收方的旧会话仍可在原客户端继续。
- Claude Code 需要签名有效的 2.1.259 或更高 2.x CLI。支持本人直接计费的 Anthropic API Key，直连或通过当前 Worksha 网关调用 `api.anthropic.com` 的 Claude 模型。Worksha 不代登录，不读取或转发订阅令牌。使用与分发仍需符合[认证及商业条款](https://code.claude.com/docs/en/legal-and-compliance)。
- [Anthropic 的网关说明](https://code.claude.com/docs/en/llm-gateway)不支持将 Claude Code 路由到非 Claude 模型。要让 DeepSeek 等模型接续讨论，在 Claude 原会话点「继续对话」，选择「转到 OpenCode」并确认新会话。可点「带入对话摘录」，检查、编辑后手动发送。原会话不变，之后在新建的 OpenCode 会话中继续。

对话只通过随本次桌面进程启动的本地服务执行。常驻服务、旧任务看板和自动审批不在此入口开放。参见[工作台与原会话校验](docs/architecture.md#agent-任务工作台)。

在「总览」点「自定义」，或在各页面的日期筛选中选「自定义时间…」。单击日期选择整天，依次点两个日期包含首尾两天，也可以按北京时间填写精确到分钟的起止时间。点「应用」后范围固定，包含开始时刻，不含结束时刻。选择快捷周期可恢复滚动统计。会话与 MCP 按会话开始时间筛选，调用日志按调用发生时间筛选。活动笔记的「手动整理范围」只影响本次整理，选好时间后仍需点「立即整理」。

在「请求与调用日志」或「会话与任务流」的「全部项目」中输入项目名或目录路径，按路径区分同名项目。点击日志行中的项目名可直接筛选该项目，其他筛选条件会保留。点清除按钮或选择「全部项目」可取消项目筛选。此功能无需启用项目插件。

「MCP 工具目录」按最近调用排列本机配置和已授权会话中出现的服务。首次读取期间，目录先显示已发现的服务和本机配置，等所选范围内的会话来源完成检查后自动显示调用次数。部分会话未读到时，页面会提示统计范围受限。

OpenCode 的内置工具留在原会话中。既没有服务标记，也不能从配置唯一关联的工具调用，可点「查看原因」核对工具名、调用详情和原会话。这些记录不计入 MCP 服务数、调用排行、报错数或关联 Token。展开「数据来源与读取范围」可查看各来源的读取状态。尚未发现 Hermes 会话库时，Worksha 会继续检查已授权目录。

搜索工具名后，点工具名查看它的调用，点报错次数追溯对应会话。把指针停在 Agent 名称上可查看客户端和配置适用范围，点服务名可查看配置文件路径和使用统计。「未读到本机配置」表示会话里有调用记录，但在当前读取范围内没有找到对应配置。「未见调用」只描述所选范围内的可读记录。目录不会启动服务或探测连接。外部来源提供的清单和调用在「插件记录」中单独查看。

在「请求与调用日志」选择「全部来源」时，响应 ID 能精确匹配的用量只计一次。OpenCode 未保存上游响应 ID 时，Worksha 还会核对受管路由、会话、模型、时间和用量。唯一对应的记录仅在合并统计中折叠，可切换到单个来源查看原始数据。无法唯一核对时保留两条记录并提示可能重叠。

「活动日报与笔记」按网关逻辑请求统计。重试成功算一次成功，图文报告可另列尝试次数。若模型明确返回截断的笔记，或项目标题与记录不符，默认项目模板会改为列出本时段可核对的项目和会话，并提示原因。

在「图文报告」中点「导出 HTML」，选择本机文件夹即可保存离线报告。文件名按日期生成，如 `活动洞察-2026-12-12.html`。同名报告会自动编号，原文件保留。取消选择不会写入文件。

Codex 将同一项目的会话续写到多个文件时，Worksha 合并显示为一个会话。调用日志按去重后的模型响应统计 Token，会话页优先显示原生累计值。子会话可能继承已有用量，因此两种合计可能不同。列表中的「部分读取」标记表示该会话有记录未能读取，详情中可查看原因。

[项目记忆](docs/plugin-functions.md#项目记忆)也默认关闭。在插件中心启用后，从会话的「管理项目记忆」或「项目记忆 → 手动整理」选择同一项目的多段对话，勾选需要保留的目标、约束、决定和待办，核对后保存。可复制摘要给下一个 Agent，或单独导出一项任务的短期只读 MCP 连接。手动整理在本机完成，无需模型账号或启用项目插件。

在「项目记忆 → 设置自动记忆」中可按项目选择参与的 Agent 和固定模型服务或已接入本机的动态路由服务。模型从近期对话中提取仍生效的决定，生成中英文检索词和场景短句。启用项目记忆后，Worksha 从 Hugging Face 按需下载本机 E5 检索和 BGE 重排模型，合计约 709 MB。安装包不含这些模型。下载期间和离线时仍可手动整理和搜索，详见[项目记忆](docs/plugin-functions.md#项目记忆)。另行打开跨 Agent 注入后，经过 Worksha 本机网关、能唯一识别项目且与任务相关的提问会带上其他会话的用户摘录。两项功能都可能向选定的供应商发送内容并产生费用。默认仅本次运行有效。勾选「重启后继续此项目的自动记忆」后，重启会按原范围继续，暂停即取消。对只整理新内容、使用已确认约定的项目，可在「项目记忆」核对上次授权并点「确认按原设置恢复」。本机检索和重排模型按需加载，空闲后自动释放。

Hermes Agent 与其他内置原生会话来源一样默认开启只读观测。可在「本机 Agents → Hermes Agent → 连接与观测」关闭，已有选择在升级和重启后保留。应用只读 `~/.hermes/state.db` 和 `~/.hermes/profiles/*/state.db`，自动刷新会话与用量。[Hermes 会话存储](https://hermesagent.com/docs/developer-guide/session-storage)

支持 Chat Completions 的本机客户端可在「Agents → 添加本机连接」获取授权模型目录和连接文件。文件含回环 Base URL 与 Key，通过系统保存面板交付，权限为 `0600`。绑定详情支持轮换 Key、撤销绑定、配置预算和核查冻结用量。总览提供熔断原因、会话链接与可用的放行操作。详见[模型服务](docs/model-services.md#本机-chat-completions-连接和预算)与[轮次保护](docs/dynamic-routing.md#轮次保护与放行)。

### 订阅额度和重置时间

在「额度与费用 → 账户用量与额度」选择账户。目录会自动检查本地快照。联网自动更新默认关闭，需逐个账户确认。开启后首次在前台读取一次，之后在快照到期（通常 5 分钟）或某个窗口到达重置时间后补查。失焦或隐藏时暂停发起自动请求，恢复前台后核对。查询失败会延长重试间隔，授权失败需核对登录或凭据并手动刷新。重置后没有新数据的窗口显示待更新。不会触发模型调用、登录或兑换。

- **Codex** 先确认手动读取，再单独开启自动更新。使用本机 [App Server](https://learn.chatgpt.com/docs/app-server) 查询当前登录的套餐、窗口和可用的重置券信息。切换登录后会读取新账号。撤销读取授权后需重新确认两项授权。此接入适用于现有本地开源应用，托管或商业分发需另行核对厂商要求。
- **Claude Code** 选择「最近一次 Claude Code 会话额度 → 接入 Claude 额度」，预览并确认状态栏接入，或使用独立启动入口。仅接收[状态栏](https://code.claude.com/docs/en/statusline)提供的窗口。取两个入口中最新的采集结果，空闲时等待下一次会话输出。无需提供 Claude.ai 令牌。
- **Google · Antigravity CLI** 需启用随附来源并授权桥接快照。可在本次桌面运行期间授权定时查询当前 CLI 登录，或单独在[状态栏桥接](sdk/plugins/examples/antigravity/bridge/README.md#可选的-cli-状态与额度)开启额度导出。额度按 CLI 分组展示。Gemini 网页和移动应用的个人用量请在[官方设置](https://support.google.com/gemini/answer/16275805?hl=en)中查看。
- **MiniMax M Plan** 使用已配置的订阅凭据查询。与 Codex 一样，开启选择保存在本机。可在同一账户下点「关闭自动更新」。

### 缓存原生会话与用量

内置来源会在本机缓存模型用量。要在重启后复用会话与搜索索引，请打开「设置 → 存储与留存预览 → 原生会话与数仓」。首次建立索引需要读取已授权的历史。之后启动仍会核对来源和文件版本，只重新解析新增、变化或缓存损坏的日志。OpenCode 和 Hermes 会核对原生库的会话元数据。

可以选择存储目录、会话数量和保留天数。默认最多保留 50,000 个会话索引，容量预算为 **900 MiB**（约 944 MB），由会话、搜索、本地统计、外发队列和独立模型用量缓存共用。超限优先回收旧索引。原始文件和应用的其他数据库另计。标题可能来自首条消息。保存和搜索对话正文需要另外开启。

- **本地轻量数仓**复用 SQLite，按 UTC 日期、来源和模型统计用量，无需额外进程。设置页显示最近七个有统计的日期，可用只读 SQL 查询所选目录下的 `daily_usage` 视图。
- **外部 ClickHouse** 可独立开启，也可以和本地数仓同时使用。填写已有数据库、用户和 HTTPS 根地址。本机回环地址也允许 HTTP。用户需有建表和写入权限，密码存入系统钥匙串。同步仅发送按会话去标识化的统计。关闭同步或撤权后，已发往外部的数据仍由目标端管理。

更换位置或重建会清理旧缓存并重新建立索引。清理并关闭会保留原生文件和独立模型用量缓存。关闭某个来源会清除该来源的本地缓存及待同步数据。详见[原生会话存储](docs/database-design.md#原生会话存储)。

### 管理客户端版本与原生历史

「本机 Agents」的「安装与版本」列显示已安装、未安装或随应用安装，以及检测到的版本。桌面端和 CLI 分开显示。多个副本并存时优先显示首选版本，其次是 PATH 命中的独立命令。只发现配置目录、会话或插件授权不能证明客户端已安装。

打开列表时，对已安装客户端复用 24 小时内的查新结果，缺少结果或结果过期时自动查询公开发布信息。也可以点击「检查更新」立即复查。发现新版后，点击「更新至…」可预览变更，确认后才下载安装。其他客户端会提示通过应用内或原安装渠道更新。查新失败时保留本机版本。

「版本管理」提供完整清单，列出本机发现的独立命令、桌面应用和应用内的 CLI。指向同一可执行文件的入口合并展示。PATH 首选表示本地服务继承的搜索顺序。进程匹配只核对启动路径，磁盘版本与正在运行的版本可能不同。

「在线查新」按需查询 npm、Google 发布清单或 Homebrew，分开显示独立 CLI、桌面应用和 OpenCode 的 1.x、2.x 发行线。查新失败或上次成功已超过 24 小时，旧结果标为过期。验证基线、预发布版本、系统要求与插件兼容性分别提示。仅供核对的渠道仍通过原安装方维护。随包 CLI 跟随所属应用更新。

「更新与回滚」支持在 macOS 上为 Claude Code 2.x 和 OpenCode 1.x、2.x 选择当前架构有原生平台包的正式版。输入完整版本号或选择查新结果，预览目标路径、包摘要和兼容性提示后确认。新程序独立保存在 Worksha 数据目录。已受管版本可离线切换，也可以回滚到上一次首选或恢复自动选择。

「安装与升级」支持以下三种受管安装。在线查新后，先预览再确认。选中已安装的受管版本后，可以用「在访达中显示」定位程序。

| Agent | 可安装的版本 | 首选的使用范围 |
| --- | --- | --- |
| Codex CLI | 带有完整运行清单的 0.x 正式版，支持指定版本 | 保存 CLI 和配套资源，按完整路径使用。安装校验不启动 Codex，不更改桌面端 |
| DeepSeek Harness（DSH） | Apple 芯片 Mac 的当前发布版，可能包含 RC | 保留完整签名应用与随包 CLI，可从访达打开。检查桥接兼容性，安装不启用桥接 |
| Antigravity CLI | Google 为当前 Mac 架构发布的最新 agy | 用于已授权的额度和历史查询。恢复自动选择后使用 `~/.local/bin/agy`，不更改桌面端 |

DSH 和 Antigravity CLI 支持回切本机已保留的副本。Claude Code 与 OpenCode 的任务首选影响「活动笔记」等功能下次调用本机 CLI，变更后可能需要重新授权。安装和切换均保留原有安装、Shell、客户端配置和已有进程。首选文件被替换或移除后需重新选择。不同版本可能共用客户端数据，回滚只恢复程序选择。

在 DeepSeek Harness 或 Antigravity 的「连接与观测」选择「授权并同步原生历史」，允许随附的签名来源读取本机会话。DSH 支持 `~/.dsh/sessions` 中的 JSONL 和 Zstandard 压缩日志。Antigravity 支持 `~/.gemini/antigravity` 与 `~/.gemini/antigravity-cli` 下的 `brain` 对话日志。两者都不必安装 Agent 端桥接。该授权包含统一展示和重启后同步，可在插件中心撤权。切换来源会替换当前读取授权，原文件保留。需要实时事件时可选桥接快照，模型控制仍须单独授权。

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

给其他 Apple 芯片 Mac 安装时，在仓库根目录运行 `pnpm package:macos`。安装包位于 `target/release/bundle/pkg/`。macOS 安装器会要求先退出应用，再安装或更新 `/Applications/Worksha.app`。可用 `pnpm package:macos --debug` 构建测试安装包。

打包时使用普通用户权限。脚本在生成最终安装包前将组件载荷和安装清单中的属主统一为 `root:wheel`，不更改本地 App 文件的归属。可运行 `pnpm test:package:macos` 验证打包工具的权限提示、文件归属、安装脚本和解包内容。

版本格式为 `主版本.次版本.YYMMDDHHmm`。打包前按构建机当地时间更新版本，同一前缀下末段至少递增 1。构建命令同步前端、桌面配置、Rust 工作区和锁文件。可运行 `pnpm bump:version` 单独生成版本，或通过 `pnpm package:macos --app <应用路径>` 为已构建的应用生成安装包。

Worksha 沿用原应用标识 `app.localagent.desktop`、数据目录和钥匙串服务。确认新版已安装后，安装器先归档已识别的 `Local Agent.app` 和 `Local Agent Test dd10794.app`，校验各自的归档后移除旧 App。安装日志会记录 `/Applications/.local-agent-rollback.*/` 下的具体归档路径。若需恢复旧 App，请先退出新版，再用管理员权限将该归档解压到 `/Applications`。

新版首次启动时会继续使用已有网关数据。OpenCode 中归属已确认的旧连接会自动更新地址，仍使用会话原先保存的供应商 ID、模型 ID 和变体。需要改写配置时，服务会等 OpenCode CLI 和桌面端退出，并保留加密备份。在两套独立数据目录并存时，已确认的旧动态绑定会通过新版监听地址继续使用原库的模型目录和会话路由记录。有等价新版路由的旧固定连接会自动重接。无法确认的连接会在 OpenCode 配置状态中显示提示。

本机开发验收可单独构建应用包。

```sh
pnpm tauri build --debug --bundles app
pnpm sign:desktop --app 'target/debug/bundle/macos/Worksha.app'
```

构建命令自动准备随包服务和前端资源，签名命令为开发包和服务分别签名并执行校验。产物路径为：

```text
target/debug/bundle/macos/Worksha.app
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
pnpm test:agent-adapters
pnpm test:connections
pnpm cache:run node scripts/test-agent-connections.mjs
pnpm test:external-routing-policy
pnpm test:dynamic-routing
pnpm test:model-services
pnpm test:protocol-completion
pnpm test:agent-budgets
pnpm test:loop-guards
```

先完成共享调试产物的构建，再运行依赖该产物的脚本。其他专项入口见 `package.json`，持续集成范围以 `.github/workflows/ci.yml` 为准。自动回归使用临时数据与模拟上游。原生交互使用打包窗口验证，真实模型调用验收使用隔离配置下的 Claude Code 和 OpenCode。开发约定见 [AGENTS.md](AGENTS.md)。

版本管理的联网专项单独运行 `pnpm test:agent-version-updates`。它查询真实发布源，在临时数据目录下载并验证 Claude Code 和 OpenCode 平台包，检查安装、取消、跨主版本升级、降级、重启与回滚。另用 `pnpm test:agent-vendor-updates` 验证 Antigravity CLI 和 Apple 芯片 Mac 上的 DSH 完整应用。测试只对 CLI 执行 `--version`，不启动 DSH 或调用模型。Codex 安装、回滚和资源校验通过 Rust 离线夹具测试，不运行 Codex。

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
