# Worksha 后端功能信息架构

Worksha 管理两类相互独立的工作。第一类是**记录 Agent 做过什么**，从获准读取的历史中还原项目、会话、模型响应和工具执行。第二类是**控制下一次模型请求怎么走**，把客户端连接到已验证的供应商或已发布的模型服务，执行路由和预算策略。两类工作可以分别使用，只有具备可核对的证据时才能合并统计或归属费用。

## 功能总图

| 信息域 | 用户要解决的问题 | 主要对象 | 产生的信息或动作 |
| --- | --- | --- | --- |
| [A　Agent 与来源](#agents) | 本机有什么？允许读什么？ | 产品、安装实例、来源、授权 | 可用能力、读取范围、来源修订 |
| [B　供应商与模型服务](#supply) | 哪些模型可以用？怎样组合？ | 供应商、上游账户、模型、服务版本 | 验证记录、模型目录、已发布的路由策略 |
| [C　连接与网关](#gateway) | 哪个客户端把请求发给谁？ | 连接绑定、路由版本、轮次、预算 | 配置变更、实际派发、重试、回执 |
| [D　项目与会话](#work) | 在哪里做了什么？ | 项目、会话、消息、写入、工具执行 | 对话、活动、项目变更、MCP 记录 |
| [E　请求与计量](#measurement) | 调用了多少？花费多少？还剩多少？ | 响应、逻辑请求、尝试、额度快照 | 用量、时延、费用、额度、诊断与导出 |
| [F　项目记忆](#memory) | 哪些结论可以继续用？ | 来源证据、记忆条目、项目规则、使用回执 | 交接、检索、核验、受控注入与反馈 |
| [G　扩展与成果](#extensions) | 谁可以处理这些记录？能产出什么？ | 插件版本、能力、目录授权、成果 | 扩展来源、技能分析、笔记、交付物、日志 |
| [H　身份与运行](#operation) | 谁能访问？数据留在哪里？ | 应用账号、授权、运行实例、存储 | 成员配额、生命周期、保留与恢复 |

这些分组描述业务归属。一个对象可以被多个领域引用。例如项目身份由会话证据产生，供路由、费用、记忆和笔记使用。项目详情插件有独立的启停条件。

```mermaid
flowchart TB
    A["A · 产品与来源授权"] -->|只读扫描或插件发布| D["D · 项目与会话"]
    A -->|独立的配置授权| C["C · 连接与网关"]
    B["B · 供应商与模型服务"] -->|目标模型或服务版本| C
    D -->|原生响应、会话身份| E["E · 请求与计量"]
    C -->|逻辑请求与上游尝试| E
    B -->|账户读取适配器| E
    D -->|获准使用的证据| F["F · 项目记忆"]
    F -.->|另行授权的上下文| C
    D -->|已发布事实| G["G · 扩展与成果"]
    E -->|统计与日志| G
    H["H · 身份与运行"] -.->|权限、存储和恢复| A
    H -.->|服务授权与成员配额| C
    H -.->|插件和目录权限| G
```

### 实现状态怎么读

判定顺序为 [服务启动与装配](../crates/local-agent-service/src/main.rs) → [注册入口](../crates/local-agent-service/src/routes.rs) → [准入检查](../crates/local-agent-service/src/routes/admission.rs) → 处理函数 → 领域对象、存储或外部副作用。还须检查 [定时采集](../crates/local-agent-service/src/tasks.rs) 和 [独立网关命令](../crates/local-agent-service/src/daemon.rs)。以下默认值指桌面模式的初始组合，实际运行受用户选择、插件激活、授权和来源状态约束。

| 状态 | 当前后端边界 |
| --- | --- |
| 默认装配 | `builtin.providers`、`builtin.agents`、`builtin.model-services`、`builtin.sessions`、`builtin.requests`、`builtin.overview`、`builtin.mcp`。有处理能力，数据可能未接入 |
| 按需启用 | `builtin.projects`、`builtin.task-memory`、`builtin.iam`。前两者各自依赖会话，彼此无直接插件依赖。IAM 的初始化与登录保护另有状态 |
| 另需授权或配置 | 例如改写 Agent 配置、主动查询额度、接管推理、分享记忆、同步统计、开放 LAN、安装和授权外部包。已有读取授权不能替代这些操作的授权 |
| 按需启用的 Agent 对话 | `builtin.workbench` 依赖 Sessions，默认关闭。通过 `/api/workbench/conversation` 核对模型目录，桌面授权后可执行原生文本对话。网关校验固定模型与接收方。Claude 转到 OpenCode 时新建会话并检查双方授权。旧任务、审批和共享控制路由保持停用，历史数据保留 |
| 仅有契约 | 通用清理计划和重置券直接兑换的执行器均标为 `unsupported`。已有留存预览、路由归档、额度读取各有单独实现 |

依据见 [功能注册及依赖](../crates/local-agent-service/src/plugin_host/features.rs)、[项目注册](../crates/local-agent-service/src/projects.rs)、[插件选择与工作台拦截](../crates/local-agent-service/src/plugin_host/builtin.rs) 和 [预留契约](../crates/local-agent-core/src/plugin/plans.rs)。其中 Agents 和模型服务依赖 Providers，总览依赖会话及请求，MCP 依赖会话。

<a id="agents"></a>

## A　Agent 与来源

- **识别产品和安装实例**。枚举 CLI、桌面应用及捆绑入口，检查版本、首选安装和可用发布渠道。受管安装支持预览、应用、查询、取消及符合条件的回退。实际可安装范围还受平台、渠道、包身份和版本限制。
- **确定读取范围**。Claude、Codex、OpenCode、Hermes 四个原生来源默认只读开启，可分别撤权并持久化。扫描、增量更新、历史回读和来源状态沿用来源授权。外部包需经过安装、启用、来源授权和结果发布。
- **单独处理桥接**。Antigravity 注册了桥接检查、安装、初始快照，以及受限的访问、状态、历史和额度读取。DeepSeek Harness、Grok 的接入走各自受验证的来源包和连接逻辑。通用桥接命令仅分派给已登记的适配器。

| 原生来源 | 可识别的产品 ID | 原生配置 ID | 客户端协议 | 配置描述中声明的附加能力 |
| --- | --- | --- | --- | --- |
| Claude | `claude-code-cli` | `claude` | Messages | 动态绑定、成员接入、启动器 |
| Claude | `claude-code-desktop` | `claude-desktop` | Messages | 模型目录 |
| Codex | `codex-cli`、`codex-desktop` | `codex` | Responses | 模型目录、启动器 |
| OpenCode | `opencode-cli`、`opencode-desktop` | `opencode` | Messages | 模型目录、动态绑定、成员接入 |
| Hermes | `hermes` | `hermes` | Chat Completions | 模型目录、动态绑定 |

这里有 **4 个来源、7 个产品、5 种原生配置**。安装与版本适配器还包括 `dsh`、`antigravity`、`grok`，共 8 项。共享配置的产品可能同时受一次写入影响。缺少明确客户端证据时保留家族或未知归属。表中“动态绑定”对应格式的 `dynamic` 声明，具体服务接入还要检查连接计划。

源码入口为 [产品目录](../resources/agent-catalog.json)、[配置描述](../resources/agent-connection-profiles.json)、[适配器](../crates/local-agent-service/src/agent_adapters.rs)、[版本维护](../crates/local-agent-service/src/providers/versions.rs)、[受管渠道](../crates/local-agent-service/src/providers/installation/inventory/releases.rs)、[只读默认值](../crates/local-agent-core/src/storage.rs) 和 [统一来源目录](../crates/local-agent-service/src/domain/query.rs)。

<a id="supply"></a>

## B　供应商与模型服务

| 对象 | 后端负责的动作 | 关键边界 |
| --- | --- | --- |
| 供应商 `Provider` | 用预设、原生导入或自定义配置创建连接。探测端点，读取和更新模型目录，验证具体模型，记录可用性与延迟 | 地址、协议、凭据引用、模型选择和修订号共同定义目标。发现目录、通过验证、实际可用是三个状态 |
| 凭据和上游账户 | 创建凭据引用，处理旧凭据迁移、恢复、取消和操作查询。维护供应商下的多个上游账户 | 钥匙串保存受管凭据，服务负责使用。授权读取某个账户额度与授权该账户路由请求分开 |
| 模型服务 `ModelService` | 预览草稿，验证成员，选择默认模型，组合模型或子服务，发布版本、删除和查询操作结果 | `id` 标识服务，`version_id` 标识一次发布。客户端目录可以是完整目录或单别名。发布版本与绑定生效版本分别追踪 |
| 路由策略 `RoutingPolicy` | 选择候选顺序、停用模型、分类规则、失败回退、冷却、并发与速率上限、账户池及亲和策略 | 策略默认关闭。启用后仍须满足模型能力、验证、账户状态、预算和时限。外部策略需独立安装授权 |

**发布能力有明确上限。** `Capabilities::validate` 允许文本输入和可选的标准工具，校验上下文与输出上限，拒绝把思考、图片或文件输入声明为已发布能力。历史中可以观察到这些活动，不代表服务可以对外承诺相同能力。

关键入口为 [供应商操作](../crates/local-agent-service/src/providers.rs)、[模型目录适配器](../crates/local-agent-service/src/provider_models/adapters.rs)、[服务发布](../crates/local-agent-service/src/model_services.rs)、[版本与能力](../crates/local-agent-core/src/model_services.rs)、[嵌套服务](../crates/local-agent-core/src/model_services/nested.rs) 和 [策略执行](../crates/local-agent-core/src/model_services/policy.rs)。

<a id="gateway"></a>

## C　连接与网关

### 建立和变更连接

1. **选定客户端与作用范围**。可用路径包括固定供应商、动态绑定、模型服务、产品专用桥接、成员服务、本机应用连接和受支持的启动器。部分路径改写原生配置，启动器只影响子进程。
2. **核对并预览**。服务接入计划会检查产品、协议、当前配置、服务修订和验证证据。计划明确是无需改动、只改路由，还是需要更新配置，列出受影响的产品。可用性保留健康、降级、不可用和未知。
3. **确认并发布**。按通道复核授权和版本。配置切换支持应用、检查、延后、取消和恢复。动态变更记录原目标、预期代次和新版本。已有轮次是否沿用旧路由由连续性证据决定。
4. **核查与恢复**。用操作编号查回执，区分受管、仍被引用、待处理、已归档、待核对和待清理的绑定。服务重启时恢复预算并处理中断的探测。结果未知时保留待核查状态。

### 每次推理经过的控制

- 本机 `/gateway/{id}/{*path}` 按客户端和绑定校验请求，处理受支持的 Messages、Responses、Chat Completions、模型目录等请求。兼容采集入口 `/capture/…` 有独立的校验。协议转换、工具和流式响应处理取决于具体适配器。
- 服务路由在满足上下文、工具和策略约束的候选中选择模型与账户。一次逻辑请求可能触发多次上游尝试。策略回退保留决策原因，不自动修改用户偏好。
- 对支持预算的绑定，按会话、日、月以及主备池处理 Token 与美元预算。分别记录在途预留、已结算和待核查用量，支持预警、核查和循环熔断解除。**预算约束下一次派发，费用记录描述已经发生的尝试**。
- 本机应用可通过单独的连接和密钥交付流程接入。常驻模式另可配置 LAN 监听、下游客户端、模型范围、并发与撤销。LAN 的 Messages、Responses 和模型目录有明确的路径白名单。成员网关需单独启用，要求回环监听。

追踪一次连接变更可从 [接入计划](../crates/local-agent-service/src/agent_adapters/connection.rs) 进入 [生命周期判定](../crates/local-agent-service/src/agent_adapters/connection/lifecycle.rs) 与 [绑定、变更、轮次](../crates/local-agent-core/src/routing.rs)。追踪一次请求可读 [网关入口](../crates/local-agent-service/src/gateway/mod.rs)、[转发](../crates/local-agent-service/src/observation/proxy.rs)、[预算](../crates/local-agent-core/src/routing/budget.rs)、[熔断](../crates/local-agent-core/src/routing/loop_guard.rs) 和 [LAN](../crates/local-agent-service/src/lan.rs)。

<a id="work"></a>

## D　项目与会话

[外部完整来源的事实契约](../crates/local-agent-core/src/domain/facts.rs) 定义了七类事实。原生来源另有自己的索引与解析器。下表用共同含义说明关系，各来源能提供的字段和覆盖范围不同。

| 事实 | 关系和用途 |
| --- | --- |
| 项目 `Project` | 原生项目按规范路径、项目根和 Git 证据识别，同名目录可分开。外部项目使用来源标识，路径提示不授予本地文件访问权 |
| 会话 `Session` | 可关联项目和一个或多个客户端。可查标题、时间、原生对话、模型与用量、上下文和失败位置。仅有网关记录时只能补充有证据的摘要 |
| 响应 `Response` | 属于会话，携带模型、结果、时间、用量和可选响应标识。可进入调用分析，来源自报的标识不足以单独确认费用 |
| 活动 `Activity` | 表示会话正在处理、思考、生成或调用工具等阶段。历史事件时间、采样时间和实时心跳分开，历史活动无法单独证明当前仍在运行 |
| 写入 `Write` | 关联会话、项目、相对路径和结果，用于变更归属和交付物整理。事件记录与磁盘现状需分别核对 |
| MCP 目录 `McpCatalog` | 描述服务、配置来源、可见工具。工具列表未知与读到空列表不同。已配置也不能推出连接正常 |
| MCP 执行 `McpExecution` | 表示一次工具调用，可关联服务、会话和响应。按服务及工具统计返回、报错、未知和耗时。关联响应的 Token 不能当作工具独立计费 |

**项目身份有多个消费者。** 会话和请求可以直接按项目筛选。启用项目插件后，才有独立的项目聚合、监听端口、Git 状态、文件差异和隐藏恢复。隐藏影响项目可见性和相关消费者，原生记录仍在。外部项目可见性走领域事实接口，不能用外部路径直接读取本地 Git。

**三种读取分别处理。** 历史消息由会话来源提供。Agent 自己的规则或记忆文件通过 `/api/agents/{id}/memory` 读取。跨会话维护的 Worksha 项目记忆由 F 域管理。

**MCP 的筛选有先后顺序。** 原生 MCP 查询按会话开始时间筛选，服务和工具统计基于筛选后的集合，工具与结果选项再作用于明细。外部 MCP 事实按来源授权查询。

关键入口为 [会话合并与回读](../crates/local-agent-service/src/sessions.rs)、[项目分组](../crates/local-agent-core/src/projects/mod.rs)、[项目读取器](../crates/local-agent-core/src/projects/readers.rs)、[原生活动](../crates/local-agent-service/src/observation/native_publication.rs)、[MCP 查询](../crates/local-agent-core/src/sessions/mcp.rs)、[原生记忆文件](../crates/local-agent-core/src/sessions/memory.rs) 和 [外部事实消费](../crates/local-agent-service/src/domain/consumer.rs)。

<a id="measurement"></a>

## E　请求与计量

### 从一条记录追到费用

| 计量单位 | 产生位置 | 可以回答的问题 | 不能据此推断 |
| --- | --- | --- | --- |
| 原生模型响应 `ModelResponse` | 会话日志、原生数据库或已发布的来源事实 | 客户端记录了哪些回复、模型和用量 | 完整的上游请求次数、网关成本 |
| 逻辑请求 `LogicalRequest` | 网关按请求身份归并多次尝试 | 用户请求的结果、重试链和总耗时 | 每一次重试都对应一条原生回复 |
| 上游尝试 `Attempt` | 网关每次实际派发的观测记录 | 经过哪个供应商、模型，消耗多少、费用证据是什么 | 仅凭会话 ID 就能确定具体回复费用 |
| 账户快照 `AccountSnapshot` | 额度适配器主动读取或本地采集 | 套餐、余额、额度窗口、重置时间、快照新鲜度 | 已知每个项目的实际账单，或未来请求必定获准 |

例如一次请求首个模型失败、回退模型成功，客户端记下一条回复。此时可以同时有 **1 条原生响应、1 次逻辑请求、2 次上游尝试**。费用逐次核对，缺金额的尝试标记为未知。用量合并时保留来源和覆盖信息，不能把三个数相加。

- **关联与去重**。按来源、会话、响应标识和冲突证据核对。唯一响应匹配支持更精确的归属，仅有会话匹配时限制在会话范围。OpenCode 的受管调用还可按绑定、时间、模型、用量等条件唯一匹配，折叠重复用量。该规则不生成精确响应关联或新的费用证据。
- **查询与导出**。支持原生、网关和合并口径，按 Agent、模型、供应商、项目或会话查看各自支持的维度。可读取趋势、分布、热力图、缓存用量、重试、首字时延与吞吐量，以及冻结快照、游标分页和分块 CSV 导出。`/api/domain/requests` 与 `/api/request-dashboard` 是两条查询链，授权与聚合范围要分别核对。
- **成本与额度**。费用分已报告、按适用价格估计、未知，保留币种和覆盖数。账户目录接入 Claude、Codex、Antigravity、DeepSeek、OpenRouter、Kimi 国内、Kimi 国际、MiniMax M Plan 八类读取器。Claude 读取状态栏快照。Codex、Antigravity、MiniMax M Plan 的订阅自动刷新有单独的资格和授权检查。不得据此推断所有账户都支持定时联网。
- **诊断与探测**。请求诊断保存受限的 HTTP 元数据和脱敏正文样本。原生遥测有独立的准备、开启、撤销和样本读取。供应商或服务的主动延迟测量单独控制，不能混同于历史请求的被动统计。

### 时间与归属

固定时间窗按左闭右开 `[start, end)` 理解。支持固定窗口不代表所有查询使用相同的时间字段。

| 读取目标 | 当前筛选依据 |
| --- | --- |
| 项目会话数 | 会话创建时间 |
| 项目模型调用、写入 | 各自的发生时间，可以来自更早创建的会话 |
| 项目关联费用 | 先取窗口内创建的会话，再查其关联尝试。跨窗会话会使费用与窗口内调用分属不同范围 |
| 原生 MCP 明细 | 先按会话创建时间筛选，再统计其中的执行 |
| 总览、请求与计时 | 主要依据事件或逻辑请求时间。计时仅使用符合条件的网关样本，不能假设它继承了全部分析筛选 |

关键入口为 [请求单位](../crates/local-agent-core/src/domain/requests.rs)、[请求归并](../crates/local-agent-core/src/requests.rs)、[OpenCode 用量折叠](../crates/local-agent-core/src/observation/sql/opencode.rs)、[统计与计时](../crates/local-agent-core/src/observation/sql/overview.rs)、[费用归属](../crates/local-agent-core/src/observation/sql/fees.rs)、[价格证据](../crates/local-agent-core/src/provider_cost.rs)、[账户读取器](../crates/local-agent-service/src/billing/sources.rs)、[自动刷新](../crates/local-agent-service/src/billing/automatic.rs) 和 [刷新结果发布](../crates/local-agent-service/src/billing/refresh.rs)。

<a id="memory"></a>

## F　项目记忆

**最小可追溯单元是带来源证据和修订号的记忆条目。** 一个项目可以汇集多个会话的证据。保存、整理、交接和向模型发送内容是不同动作。

| 环节 | 可执行操作 | 主要约束 |
| --- | --- | --- |
| 手动维护 | 选择来源、预览、保存、搜索、合并、查看版本、撤回和忘记。按项目整理进展、约定与知识 | 当前来源、项目可见性、临时会话、过期与条目版本决定能否使用 |
| 自动整理 | 指定项目、参与的 Agent 和整理服务，设置范围、暂停、恢复，按批次提取决定或回填历史 | 默认仅本次运行，持续授权另行保存和复核。历史回填、对话命令、自动决定与后续维护分别受配置约束 |
| 项目核验 | 将获准的历史摘录与同一工作树、分支中的文件证据比对，保留位置、覆盖与冲突。部分明确条件可本地推演并核对回答 | 读取项目文件、交给整理服务核验、将项目结论用于后续请求有不同授权。模型归纳不能替代原始依据 |
| 检索与使用 | 本地关键词、语义召回、重排、上下文与反馈检查。合适时给明确获准的服务版本附带资料，记录使用与评价 | 本机检索模型有下载、加载、待机和失败状态。自动整理或注入可能向上游发送内容并产生费用。临时会话或目标不符时跳过 |
| 单项分享 | 导出给客户端的只读 MCP 配置，提供 `memory_search` 和 `memory_handoff`，支持撤销 | 绑定单条任务的修订与授权范围，令牌仅驻留内存，最长 8 小时。只读分享不授予任务执行权 |

主要代码为 [动作分派](../crates/local-agent-service/src/task_memory.rs)、[自动整理配置](../crates/local-agent-service/src/task_memory/automatic.rs)、[持续授权恢复](../crates/local-agent-service/src/task_memory/automatic/continuity.rs)、[历史归并](../crates/local-agent-service/src/task_memory/history.rs)、[文件核验](../crates/local-agent-service/src/task_memory/history/verification.rs)、[注入判定](../crates/local-agent-service/src/task_memory/injection.rs)、[证据和反馈](../crates/local-agent-service/src/task_memory/activity.rs) 与 [MCP 只读分享](../crates/local-agent-service/src/task_memory/mcp.rs)。

<a id="extensions"></a>

## G　扩展与成果

| 能力 | 后端对象与动作 | 产出和约束 |
| --- | --- | --- |
| 内置插件管理 | 查看组合和依赖，变更启用、停用与移除状态，按操作编号核查 | 宿主管理运行代次、资源释放和在途工作。期望启用和实际运行分别记录 |
| 外部包管理 | 检查包、版本、发布者和能力，安装、选择、授权、停用、撤销和卸载 | 声明式扩展与 Wasm 组件由宿主校验。只有已激活且具备相应授权的版本可以提供能力 |
| 来源和集成 | 发布会话或完整事实，扩展供应商目录、适配协议、提供路由策略、预览和恢复配置计划，启停连接器 | 宿主限定读取范围、代理外部交互。插件的 MCP 连接器、D 域的 MCP 观测、F 域的记忆分享是三种能力 |
| 插件数据与动作 | 受限记录集合、增删改移、键值、领域对象摘要、目录授权和日志投递 | 插件数据和主库业务记录分别管理。外部包不能把对象引用当作文件读取权限 |
| 技能分析 | 从已观测的技能调用中统计结果、写入、质量及任务反馈 | 由已安装包声明可选的分析能力。一次调用有返回，仍不足以证明整个任务成功 |
| 活动笔记 | 按授权范围选择会话与网关证据，交给供应商、模型服务或本机 Claude Code / OpenCode 整理，可关联图片和交付物 | 可手动生成，也可按 1、2、4 小时或日、周、月调度。每个周期独立保存进度，休眠后只选择最近已闭合周期。目标和目录需要授权 |
| 交付物 | 汇合写入、会话、磁盘状态与 Git 提交，按项目或工作区查询成果 | 区分来源声称的写入、文件仍可读取和版本库已有提交。缺失时保留实际证据状态 |

关键入口为 [插件宿主](../crates/local-agent-service/src/plugin_host.rs)、[外部 API 组合](../crates/local-agent-service/src/plugin_host/external/api.rs)、[高级扩展动作](../crates/local-agent-core/src/plugin/advanced.rs)、[平台能力](../crates/local-agent-core/src/plugin/platform.rs)、[技能](../crates/local-agent-service/src/plugin_host/external/platform/skills.rs)、[笔记](../crates/local-agent-service/src/plugin_host/external/journal.rs)、[周期计算](../crates/local-agent-service/src/plugin_host/external/journal/schedule.rs)、[交付物](../crates/local-agent-service/src/plugin_host/external/deliverables.rs) 和 [日志投递](../crates/local-agent-service/src/plugin_host/external/sink.rs)。

<a id="operation"></a>

## H　身份与运行

- **身份与成员**。IAM 支持初始化、登录、退出、恢复、账号维护、所有者与成员角色、模型服务授权和成员配额。应用账号决定谁可使用资源，上游账户决定以哪个身份向供应商发请求，额度账户反映外部套餐或余额，LAN 客户端密钥标识下游调用者。
- **进程与权限**。Tauri 负责本机交互、服务连接和 IPC。本机管理请求校验 Host、来源头和服务令牌，业务操作再受 IAM 与插件准入限制。推理、遥测、插件连接器和记忆分享有各自的认证与生命周期。
- **运行组合**。桌面和常驻网关共用服务二进制。后台组合排除声明为采集器或界面贡献的能力。恢复组合保留诊断和必要的恢复入口。服务启动时会注册会话扫描、活动、监听端口等作业，执行还取决于对应插件。笔记调度、同步、延迟探测、记忆整理各有额外运行条件。
- **保留和恢复**。支持设置修订、操作回执、容量清单、留存影响预览和路由会话归档。活跃、结果未知、时间未知的记录有保护规则。受管缓存回收、业务归档、删除用户原生日志是三种不同操作。

| 数据归属 | 主要存放位置 | 使用边界 |
| --- | --- | --- |
| 连接与控制 | [`local-agent.sqlite3`](../crates/local-agent-core/src/storage.rs) 及系统钥匙串 | 主库保存配置、引用、授权、路由、账本、插件控制、记忆和回执。受管凭据由 [凭据服务](../crates/local-agent-core/src/providers/vault.rs) 处理 |
| 观测记录 | [`observations.sqlite3`](../crates/local-agent-core/src/observation.rs) | 网关观测可持久化，查询使用 [可重建的临时索引](../crates/local-agent-core/src/observation/sql/mod.rs)，冻结分页快照有生命周期 |
| 诊断 | [`request-diagnostics.sqlite3`](../crates/local-agent-service/src/observation/request_diagnostics/store.rs)、[`diagnostics.sqlite3`](../crates/local-agent-core/src/observation/telemetry.rs) | HTTP 诊断和原生遥测分开。新建请求诊断库的[正文开关](../crates/local-agent-service/src/observation/request_diagnostics/settings.rs)默认开启，容量默认 32 MiB、1,000 条请求，正文最长保留 24 小时。具体连接可排除 |
| 原生历史与缓存 | 用户原始文件、[`native-usage.sqlite3`](../crates/local-agent-core/src/sessions/usage_index.rs)、可选 [`sessions.sqlite3`](../crates/local-agent-core/src/sessions/storage.rs) | 原生文件只读。统计缓存、全文检索与正文保存有不同范围。可另行配置 [ClickHouse 统计同步](../crates/local-agent-service/src/settings/native_storage.rs)，发送版本化统计分组 |
| 扩展和成果 | [`plugins/platform.sqlite3`](../crates/local-agent-service/src/plugin_host/external/platform_store.rs)、插件包和授权目录 | 插件数据、目录授权、笔记进度和配图索引。目录身份、插件版本和主库身份共同限制复用 |

运行入口见 [桌面后端](../src-tauri/src/backend.rs)、[管理认证](../crates/local-agent-service/src/api.rs)、[IAM](../crates/local-agent-service/src/iam.rs)、[成员网关](../crates/local-agent-service/src/iam/member_gateway.rs)、[留存预览](../crates/local-agent-service/src/settings/retention.rs) 与 [路由归档](../crates/local-agent-core/src/routing/retention.rs)。

## 跨域查找示例

| 需要解释的现象 | 按此顺序核对 |
| --- | --- |
| 有对话却没有网关费用 | A 确认来源与客户端身份 → D 找到原生回复 → C 确认该轮是否经网关 → E 检查尝试、响应匹配和计价证据 |
| 发布了新模型，已有对话仍走旧目标 | B 比较已发布版本与能力 → C 核对绑定代次、已装目录、轮次继承和回退原因 → E 对照实际派发模型 |
| 会话在，项目记忆没有被使用 | D 核对项目、分支、可见性和临时状态 → F 核对来源、规则、接收服务版本、反馈和回执 → C 确认本次请求走了适用通道 |
| 工具已配置，统计仍为空 | A 核对来源是否运行且有权限 → D 区分目录与执行，核对会话起始时间和覆盖范围 → E 检查关联响应是否有可用计量 |
| 笔记漏了一天 | G 核对插件、目标和目录授权、闭合周期与进度 → H 核对运行模式 → D 和 E 核对当时能读取的证据 |

判断空结果时先检查 [领域状态契约](../crates/local-agent-core/src/domain/contracts.rs) 的启用意图、运行状态、授权、新鲜度与覆盖范围。来源未读、过期、失败、部分覆盖和确认无数据应分别保留。
