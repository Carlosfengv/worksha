# Worksha AI Agent 插件开发手册

本手册面向外部 AI Agent（如 Claude Code、OpenCode、Cursor 等），用于根据用户的自然语言需求独立完成 Worksha 插件的设计、编写、签名打包、离线校验与交付。

> 完整开发不依赖 Worksha 源码仓库。所有契约、模板文档与打包校验工具均随本机 `Worksha.app` 分发。

---

## 1. 随包资料与工具

当用户通过插件中心复制开发 Prompt 时，Prompt 会提供以下本机真实路径（下文以 `$SDK_DIR` 和 `$SERVICE` 表示）：

| 路径 | 内容 |
| --- | --- |
| `$SDK_DIR/docs/agent-playbook.md` | 本开发手册（主入口） |
| `$SDK_DIR/docs/authoring-guide.md` | 声明式规则包与 Wasm 组件创作说明 |
| `$SDK_DIR/plugin-standard.md` | 插件标准、准入与安全生命周期规则 |
| `$SDK_DIR/docs/*.md` | 专题文档（路由策略、完整历史来源、插槽贡献、供应商接入等） |
| `$SDK_DIR/contracts/plugins/` | 权威 JSON Schema（`manifest.schema.json`、`platform/definition.schema.json` 等） |
| `$SDK_DIR/wit/plugin.wit` | Wasm 组件 WIT 接口（`local-agent:plugin@1.0.0`） |
| `$SDK_DIR/support.rs` | Rust `define_plugin!` 宏与生命周期辅助代码 |
| `$SDK_DIR/templates/` | 可直接参考的最小完整插件模板 |
| `$SERVICE` | 随包 `local-agent-service` 可执行文件，提供 `--plugin-sdk` 打包与校验工具 |

---

## 2. 开发前必做：需求评估与架构选型

在写代码前，先用下面的决策表判断用户需求属于哪一类，并**优先选择声明式规则包（`plugin.yaml`）**——它无需 Rust/Node 编译器，单文件即可打包校验，成功率最高。

| 用户需求场景 | 推荐形态 | 所需文件 | 核心能力 | 参考模板 |
| --- | --- | --- | --- | --- |
| 看板、数据表、表单、详情卡片、统计行、工具栏动作、侧栏自定义页 | **声明式规则包**（优先） | `plugin.yaml` | `ui.platform@1`, `storage.plugin-data@1` | `templates/session-kanban.yaml` |
| 接入新的本地目录型 Agent（JSON / JSONL 会话日志） | **声明式规则包**（优先） | `plugin.yaml` | `ui.platform@1`, `source.directory.read` | `templates/cursor-dir-agent.yaml` |
| 网关请求日志按天/按小时归档为 JSONL 或 CSV | **声明式规则包**（优先） | `plugin.yaml` | `ui.platform@1` + `platform.logSink` | `templates/gateway-log-archive.yaml` |
| 供应商连接预设（免手填协议/默认地址草稿） | **声明式清单包** | `manifest.json` | `provider.catalog@1`, `ui.contribution@1` | `templates/provider-presets-manifest.json` |
| 自定义模型服务路由排序策略 | **Wasm 组件** | `manifest.json` + `plugin.wasm` | `kind: routing-policy`, `domain.routing-policy@1` | `templates/pure-policy-manifest.json` + `templates/pure-policy.rs` |
| 日志自定义格式转换（如 OTLP）/ 自定义排序渲染与表单校验动作 | **Wasm 组件** | `plugin.yaml` + `plugin.wasm` | `ui.platform@1` + `logSink.format: wasm` 或 `platform.wasm` | `templates/gateway-log-archive.rs` |
| 非标准格式或复杂多文件只读历史解析、自定义额度/模型目录/协议适配 | **Wasm 组件** | `manifest.json` + `plugin.wasm` | 对应专题文档声明的能力 | 查阅 `$SDK_DIR/docs/` 对应专题 |

### 明确的能力红线（遇到以下需求必须先告知用户，切勿编造字段）

1. **不能修改系统自带模块源码**：总览、Agents、Providers、模型服务、MCP、Sessions、请求、项目、账号管理均编译在应用内。若用户想增强这些页面，应使用 `platform.slots` 外挂卡片、标签页、工具栏或操作栏。
2. **不能编写任意 React / HTML / CSS / JS 页面**：界面完全由宿主按 `platform.views` 和 `platform.slots`（或受控详情贡献）原生渲染。
3. **不能直接读写宿主 SQLite 或执行 SQL**：插件自定义数据必须通过 `storage.plugin-data@1` 声明 `collections` 或 `kv.set`。
4. **不能绕过权限与沙箱**：Wasm 无 WASI，无法直接访问本机文件、环境变量、系统时钟、子进程或网络套接字；所有资源访问必须经由宿主授权与 `host.call`。
5. **不能冒充系统身份**：`publisher` 和 `id` 不得使用 `io.localagent.*` 或内置系统标识。
6. **若需要编译 Wasm 但本机缺少工具链**：先检查本机是否安装了 `rustc`（含 `wasm32-unknown-unknown` target）或可产出无 WASI 组件的工具链；若缺失，先告知用户是安装工具链还是降级为声明式方案。

---

## 3. 声明式规则包（`plugin.yaml`）权威规范

包源目录中**只需放一个 `plugin.yaml`**（也支持 `plugin.toml` 或 `plugin.jsonc`），顶层包含 `manifest` 和 `platform` 两个键。运行 `--plugin-sdk pack` 时，工具会自动把 `plugin.yaml` 规范化为 `manifest.json` 和 `platform.json` 并执行完整契约校验。

> 注意：源目录里**不要**同时放 `plugin.yaml` 和 `manifest.json`/`platform.json`，也不要手动放 `files.json` 或 `signature.json`（由 `pack` 自动生成）。

### 3.1 `manifest` 必填字段与硬约束

```yaml
manifest:
  manifestVersion: 1
  id: dev.local.my-plugin          # 必须以 "<publisher>." 开头，仅允许 ASCII 字母/数字/连字符/点
  publisher: dev.local             # 发布者命名空间，禁止使用 io.localagent.*
  version: 1.0.0                   # 严格 SemVer，迭代更新时递增（如 1.0.1）
  displayName: 我的自定义插件       # 1~120 字符，不含控制字符
  hostApi: "^1.0.0"                # 必须匹配当前宿主 API 1.0.0
  runtime: { kind: declarative }   # 声明式固定为 declarative
  capabilities: [ui.platform@1, storage.plugin-data@1]
```

关键校验规则：
- 使用 `platform` 时，`capabilities` 必须包含 `ui.platform@1`。
- 只要 `platform.collections` 非空，或任一视图的 `actions` 包含 `kv.set`，`capabilities` **必须**包含 `storage.plugin-data@1`。
- 只要使用 `platform.adapter.kind: agent-adapter`，`capabilities` **必须**包含 `source.directory.read`，且 `manifest.agent` 必须声明：
  ```yaml
  agent:
    productId: "dev.local.my-plugin:my-agent"   # 格式：<pluginId>:<localId>
    displayName: My Agent
  ```
- `source.directory.read` 不能与 `session.source@1`、`account.quota-source@1`、`provider.models@1` 混用。

### 3.2 `platform` 完整字段速查

必须包含 `schemaVersion: 1`，其余字段按需填写（完整 JSON Schema 见 `$SDK_DIR/contracts/plugins/platform/definition.schema.json`）：

#### A. `collections`（数据集合，最多 16 个；每集合最多 32 个字段）
- 键名与字段名须为合法 `localId`（ASCII 字母、数字、`-`、`_`）。
- 支持的 `FieldKind`（共 9 种）：
  - 基础类型：`text`、`textarea`、`number`、`boolean`、`enum`
  - 宿主实体引用：`ref:session`、`ref:project`、`ref:agent`、`ref:provider`
- 硬性校验：
  - `kind: enum` **必须**提供非空、无重复的 `options`（最多 32 项）；**非 `enum` 字段禁止提供 `options`**。
  - `groupBy`（看板分组字段）**必须**指向同一个集合中 `kind: enum` 且 `required: true` 的字段。

#### B. `views`（视图，最多 24 个）
- 支持的 `ViewKind`（共 7 种）：
  - `kanban`：看板（绑定的 `collection` 必须声明 `groupBy`）
  - `data-table`：交互式数据表
  - `form`：表单
  - `stat-row`：统计摘要行
  - `detail-list`：详情列表
  - `action-bar`：操作栏
  - `markdown-tree`：左侧时间树 + 右侧 Markdown 笔记阅读器（需搭配 `platform.journal`，且不绑定 `collection` / `actions`）
  - `deliverables-explorer`：跨 Agent 交付产物浏览与多维筛选视图（需搭配 `platform.deliverables`，且不绑定 `collection` / `actions`）
  - `skill-explorer` 展示 Skill 使用概览、执行明细和可选的任务成果，搭配 [platform.skills](#skill-observation)，仅允许主页侧栏挂载。
- 可选字段：`collection`、`primaryField`（必须是该集合中的字段名）、`actions`（最多 5 个）。
- 支持的 `PlatformAction`（共 5 种）：`records.create`、`records.update`、`records.move`、`records.delete`、`kv.set`。
  - 除 `kv.set` 外，其余 4 个动作均要求视图绑定有效 `collection`。

#### C. `slots`（挂载插槽，最多 32 个）
- 全部 21 个合法 `SlotPoint`：
  - 导航与总览：`nav.home-sidebar`、`overview.section`
  - 列表工具栏：`sessions.toolbar.actions`、`requests.toolbar.actions`
  - 会话详情：`session.inspector.card`、`session.inspector.tab`、`session.detail.actions`
  - 项目详情：`project.detail.tab`、`project.detail.card`、`project.detail.actions`
  - 请求详情：`request.detail.card`、`request.detail.actions`
  - Agent 详情：`agent.detail.tab`、`agent.detail.card`、`agent.detail.actions`
  - Provider 详情：`provider.detail.tab`、`provider.detail.card`、`provider.detail.actions`
  - 账户详情：`account.detail.tab`、`account.detail.card`、`account.detail.actions`
- 硬性校验（最容易踩坑，请逐条核对）：
  1. `slot.id` 必须在 `slots` 内唯一，且**不能与 `platform.views` 中的任何键重名**。
  2. `group`（仅限 `observation` 或 `supply`）与 `icon`（如 `list-checks`、`file-archive`、`folder`、`star`、`layers` 等合法 `localId`）**只能**用在 `point: nav.home-sidebar` 上，其他插槽禁止填写。
  3. 凡是 `*.toolbar.actions` 和 `*.detail.actions` 类型的插槽，其 `viewId` 对应的视图**必须是 `kind: action-bar`**。
  4. 若填写 `filterByContext`，必须指向对应集合中匹配该插槽实体类型的引用字段（如 `project.detail.*` → `ref:project`；`session.inspector.*` / `session.detail.*` → `ref:session`；`agent.detail.*` → `ref:agent`；`provider.detail.*` → `ref:provider`）。

#### D. `adapter`（目录型 Agent 会话映射）
```yaml
platform:
  schemaVersion: 1
  adapter:
    kind: agent-adapter
    sourceMapper:
      format: jsonl              # json 或 jsonl
      glob: "**/sessions/*.jsonl" # 相对路径，支持 * 与 **，禁止 . 或 ..
      sessionId: "$.session_id"  # 必填
      title: "$.title"           # 必填
      project: "$.workspace"     # 可选：项目绝对路径
      model: "$.model"           # 可选
      createdAt: "$.created_at"  # 可选：RFC 3339
      updatedAt: "$.updated_at"  # 可选：RFC 3339
      usage: { inputTokens: "$.usage.input", outputTokens: "$.usage.output" }
      activity: { phase: "$.activity.phase", occurredAt: "$.activity.at" }
      conversation: { messages: "$.messages", role: "$.role", text: "$.text" }
```
- 路径规则：所有字段映射**必须以 `$.` 开头**，每段仅允许 ASCII 字母、数字、`_`、`-`（不支持数组下标 `[0]` 或 JSONPath 过滤器）。
- `activity.phase` 接受值：`running`、`thinking`、`generating`、`tool`、`idle`、`unknown`。
- 资源上限：单文件 2 MiB，单次扫描 16 MiB，最多 256 个匹配文件。

#### E. `logSink`（网关日志归档）
```yaml
platform:
  schemaVersion: 1
  logSink:
    format: jsonl          # jsonl | csv | wasm（wasm 时 runtime 必须是 wasm-component）
    rotatePolicy: daily    # daily | hourly
    filter:                # 可选，不需要过滤时可省略或留 null
      agent: null
      clientScope: null
      model: null
      outcome: null
```

#### F. `journal`（跨 Agent 网关活动周期总结与 Markdown 笔记）

随附示例 `templates/activity-journal.yaml` 默认使用手动整理。
- 清单必须同时声明：`capabilities: [ui.platform@1, activity.journal@1]`、`requires: [host.activity-journal@1]`、`permissions: [{ kind: gateway.logs.read-all }]`（安装时宿主会向用户明确提示需要读取全部网关日志并要求勾选确认）。
```yaml
platform:
  schemaVersion: 1
  journal:
    defaultCadence: "1h"
    cadences: ["1h", "2h", "4h", "daily", "weekly", "monthly", "manual"]
    defaultSchedules: ["1h", "daily", "weekly", "monthly"]
    promptTemplate: null     # 可选，自定义中文 Markdown 整理提示词（<= 4096 字节）
```
- 省略 `defaultSchedules` 保留旧版单周期行为。声明后可使用 `monthly` 和独立的日历周期。列表首项须等于 `defaultCadence`，默认手动使用空列表和 `manual`。可选项 `cadences` 必须包含 `manual`。自动周期不可重复，最多选一种小时间隔。已有用户只继承原频率。
- 多周期宿主通过 `configure-journal` 的 `schedules` 保存完整选择。手动运行日、周、月报默认覆盖本期截至当前，`previous: true` 选择上个完整自然周期，已生成时复用原稿。重整原稿需指定笔记 ID。
- 多周期模式下，没有可整理的材料时，`run-journal` 的返回值用 `skipped` 区分无活动（`no-activity`）、覆盖不全（`partial-coverage`）、缺少实质内容（`insufficient-detail`）。这时不调用模型、不创建文件，也不要在阅读界面清空已选笔记。旧版单周期模式仍可在本机写一句说明。
- 有公共模板时可再提供 `periodPrompts`，包含 `hourly`、`daily`、`weekly`、`monthly` 四段各不超过 1536 字节的规则，每次只追加所选周期的一段。正式示例在精简、项目和时间线标记后加 `<!-- journal:overview -->`，保留项目标题核对和截断回退，允许略去没有实质进展的话题。
- 省略 `promptTemplate` 或设为 `null` 时，默认提示词要求按可见项目写 Markdown。每个项目用二级标题和短段落，讲清当时的问题、实际改动和有依据的结果，省去例行计数和重复进度。声明式插件显示原文。需要排版时，按下文提供文档组件。复制和保存时始终保留 Markdown 标记。小时笔记保留具体问题、限制和已知结果，日报写当天变化，周报串起跨天进展。只有标题时，按话题或需求记录。只有请求计数等信息、看不出具体工作时，宿主在本机写一句说明。需要按模型或用量汇总时可提供自定义模板，原有统计和请求明细仍可用。
- 自定义模板也可以用 `promptTemplate: "<!-- journal:compact -->\n给明天的自己留几句话。"` 选用精简素材。新版宿主会去掉开头的注释，按周期附上去重后的记录。旧版宿主会把这段提示词和原有明细一起交给模型。
- 默认写法会在模型漏写项目名时，在笔记末尾补上该项目和最多两个已送入模型的会话标题。这个步骤在本机执行。自定义模板需要明确选用，例如 `promptTemplate: "<!-- journal:compact -->\n<!-- journal:projects -->\n按项目写清在做什么，保留项目原名。"`。只选精简素材时保持模型原文。
- 精简模板可在 `<!-- journal:projects -->` 之后加一行 `<!-- journal:timeline -->`。在已获原生摘录授权的范围内，宿主标注片段的本地时间，优先保留后续结论。对比表和同一回复的取舍、限制共用原有的摘录条数和字数预算。正文撰写和排版仍由插件定义。
- 运行状态标注只适用于同一会话、同一时段里明确配对的成功调用及结构化回执。回执须包含唯一的应用运行版本和已启用插件版本，并与此前助手短回复中的两个版本一致。宿主只补充本次核对的时间和状态，工具的参数、标识符和返回正文不写入标注。它只表示会话在当时核对到的版本，不能据此推断安装包已发布或所有功能已验收。
- 宿主按单条消息时间选取左闭右开的周期。网关请求和活跃会话单独计数，历史笔记保留旧口径。默认仅使用元数据，正文和诊断摘录分别授权。只有授权指定引擎和可见来源后才能发送。接收者或来源范围发生变化时请重新确认。
- 手动和定时整理都会在本机查询已授权来源的索引，即使没有网关请求，也能按时间筛选会话事件。宿主只给事件标注已观测到的类别，如新提问、工具调用、写入成功、出错或中断，不从工具参数、文件路径、返回正文或错误详情中提取文字。会话标题可能来自第一条提问。写入成功只说明有写入回执，无法据此判断整个任务是否完成。
- 网关优先保留本时段最近的 400 条候选记录。精简素材保留与主题相关的报错和中断提示，合并重复请求。开启原生对话摘录后，在原有摘录数量限制内优先保留所读片段的最初提问、最新补充和最后答复。优先保留已交付的结果和会改变结论的进展。诊断摘录仍须独立授权。
- 可见项目的本时段事件还可以包含图片生成成功、回复附图或预览链接、截图、三维模型文件等类别，仅作证据提示。图片生成成功需要明确回执。展示链接不代表已生成、选定或安装。事件不含文件名、路径、图注或图片内容，与本机预览目录权限相互独立。授权对话摘录后，12 个原生会话名额中最多 4 个优先留给有产物的会话，先兼顾不同项目，再补入同一项目的其他产物记录。每个会话仍限 6 条，每条正文最多 180 字，优先保留交付回复与其后的反馈。
- 引擎支持直接 Provider、默认模型可确定的模型服务、Claude Code 和 OpenCode。动态路由或嵌套服务需重新选择。
- 连接未建立、引擎明确报错或未返回可用正文时，保留已确认的发送范围。可查看错误后手动重试，自动整理至少等 10 分钟再试。整理期间会显示运行状态。若无法确认送达或笔记是否写入，自动整理会暂停。请核对后再确认发送范围，避免重复发送。已发送的内容无法撤回。
- 首次选好接收方后，在「设置发送范围」中确认一次。手动和定时整理共用这份授权。之后可在笔记页的「插件设置」或插件中心的「活动笔记设置」里更改摘录项、撤销发送授权和选择保存目录。
- 同一已启用的日报插件升级时（声明式或仅提供文档渲染的组件），宿主核验发布者、签名密钥、能力、依赖和权限。只有这些条件不变且版本升高时，才沿用有效的发送授权和输出目录许可。会话配图的目录许可只在文档组件间沿用。每次发送仍核对接收方、来源与摘录范围。停用后重新启用、回退版本或撤销授权后，需重新确认。
- 默认输出到 App 受管目录。自定义目录须通过原生选择器独立授权。目录身份变化或从平台 v3 迁移后，需要重新选择目录或明确恢复默认目录。已有文件与笔记保留。
#### 插件提供的正文和报告

在清单中使用 `runtime: { kind: wasm-component, entry: plugin.wasm, abi: "local-agent:plugin@1.0.0" }`，在 `platform` 中增加 `wasm: { journalDocument: true }`。保留上面的两项能力和一项权限。此组件不能同时申请普通 render、action、数据集、日志归档或其他能力。源码示例见仓库的 `sdk/plugins/examples/activity-journal-renderer`。

宿主只在用户查看文档时调用 `journal.render`。此阶段禁止所有 `host.call`。输入包含 `mode`（`note` 或 `report`）、`markdown`、`title` 和 `timeLabel`。报告输入另有 `insights`、`requestCount`、`sessionCount` 和按时间升序排列的 `trend`。每个趋势点包含 `dateKey`、`timeLabel`、`sessionCount` 和 `requestCount`。旧数据的统计可以为 null。

组件自行解析 Markdown，返回 `{ "html": "<article>…</article>", "css": "article { line-height: 1.8 }" }`。响应上限 512 KiB，CSS 上限 32 KiB。使用静态语义标签和简单的字体、颜色、弹性或网格布局规则。用 `<figure data-illustration></figure>` 指定一处可选配图位置。宿主仅接受经过筛选的内容，使用隔离样式展示，导出时使用同一份内容。脚本、链接、表单、外部资源和任意图片地址不可用。没有渲染器或渲染失败时仍可读取和复制原文。

- `journal-images` 的主目录与 Markdown 保存目录分开授权。旧版只读许可仅在打开文档时匹配仍有效的 PNG、JPEG、WebP。选择主目录并确认 `saveSnapshots: true` 后，可用 `appendImages: true` 额外添加最多七个互不重叠的图片目录。追加目录只允许有会话交付记录的图片，排除单纯的文件写入、过程图和模型文件。已有授权不会自动扩大。宿主不遍历目录、不截屏、不执行产物。
- 候选文件须来自有权读取的会话和本篇统计中的可见项目，修改时间须在整理时段内。优先使用有成功回执的截图、助手回复中的截图或预览链接，也支持成功写入的图片。开启快照后可读取 3MF 内置预览图，或按二进制 STL 的几何数据绘制模型预览。跳过已识别的输入图、符号链接、硬链接和归属不明的同名项目。单文件上限 8 MiB，图片上限 1600 万像素，预览最长边 1200 像素。先兼顾不同项目，同一项目可展示两种不同类型的产物，重复图片仅展示一次，每篇至多四张。
- 匹配成功时，`journal.render` 输入增加 `imageProjects` 和同序的 `imageInfo` 数组。前者只含项目名，后者只含 `kind` 和 `timeLabel`。类型包括 `design`、`generated`、`preview`、`screenshot`、`progress`、`image`、`3mf` 和 `stl`，未知类型仍可按普通配图展示。组件可用 `<figure data-session-image="0"><figcaption>…</figcaption></figure>` 放置第一张图，每个下标只能用一次。宿主仅保留图注文字并填入本机重新编码的预览。图片数据和目录不传给 Wasm 组件或整理模型。没有这两个数组时仍可正常排版。 有明确交付记录却没有可用图片时，组件可依据 `imageStatus` 提醒用户检查目录授权（`outside`）或文件是否仍为交付时的版本（`unavailable`）。
- 预览在模型调用前生成，成功发布时与笔记一起提交到本地数据库，仅在来源和目录权限仍然有效时显示。每个插件最多缓存 128 MiB，超出后从最早的快照开始回收。添加图片目录时保留已存快照。浏览旧笔记可按原有时段和项目补图，保留 Markdown 原文。删除笔记、更换主目录和撤销目录读取授权会清理对应快照，已导出的 HTML 不受影响。
- 重新整理时，开启快照并保留有效的目录授权后，宿主可沿用原笔记的本机预览。只匹配同一插件、同一原笔记、相同的会话访问范围和本次统计中仍可见的项目。仅时间相同的其他笔记不会参与。预览数据不进入模型请求。
- 文档查询可返回 `selectedNote.sessionDeliveries`。桌面只拿到交付项的标识、项目、类型、时间和显示名。传入 `journal.render` 的 `deliveryInfo` 只含 `project`、`kind`（`html`、`file`、`commit`）和 `timeLabel`，顺序与查询一致。用 `<span data-session-delivery="0"></span>` 放置第一项，每个序号最多一次。没有数据时省略整个分组。宿主重建按钮和文字，忽略占位内的内容。插件不能指定网址、文件路径或执行动作。
- 交付记录按笔记时段和当时记录的项目匹配当前可见的原生会话，每篇最多 16 项、每项目最多 5 项。切换笔记或 `sessionAccess` 变化时丢弃旧操作。点击时桌面重新核对插件、笔记和来源权限，在访达中定位文件或打开受支持的 Git 提交网址。离线 HTML 仅保留显示名和网址文本。文件入口不提供文件读取权限，图片仍遵循独立的目录授权。
- 示例插件的「图文报告」沿用当前笔记的 Markdown。新笔记的 `selectedNote.insights` 在本机按整理时段记录项目分布、成功写入或出现异常的会话数，以及网关请求结果。按项目名称归类，最多列出六项，其余合并显示。写入和异常可以发生在同一会话，不能相加推算会话总数。旧笔记缺少明细时只展示已有统计。
- 趋势图取本篇及之前同频、不重叠的最多七篇，只用时段和计数。用户可手选一张 PNG、JPEG 或 WebP 配图，由桌面应用在本机重新编码，随报告导出为独立 HTML。配图不写入 Markdown，不发送给整理模型，也不向插件提供文件路径。切换笔记或返回正文后清除临时配图。

#### G. `deliverables`（跨 Agent 交付产物收集与浏览）

随附示例 `templates/deliverables-hub.yaml` 默认显示近 30 天的写入。
- 清单同时声明 `capabilities: [ui.platform@1, deliverables.collector@1]`、`requires: [host.deliverables@1]` 和 `permissions: [{ kind: deliverables.read }]`。宿主仅在进入视图或主动刷新时采集。来源的文件授权不包含项目目录。
```yaml
platform:
  schemaVersion: 1
  deliverables:
    defaultDays: 30              # 0（全部）| 1（今天）| 7（近 7 天）| 30（近 30 天）
    includeGitCommits: true      # 在 Git 仓库交付中关联展示时间窗内的提交记录
    includeUncommittedGit: true  # 在 Git 仓库交付中展示工作区未提交变更及归属证据
    separateNonCodeFiles: true   # 兼容旧查询，允许工程内非代码产物同时出现在独立文件清单
```
- 宿主按已获准的写入记录展示独立文件、代码工作区和 Git 仓库。未经项目目录授权时文件状态未知。授权后仅检查目录内相关路径，Git 提交与当前工作区变更仅供关联，不能用于证明 Agent 执行了提交。
- 桌面视图通过 `filter.arrangement` 选择 `outcome`（按成果）、`directory`（按目录）或 `file`（按文件）。省略该字段的旧查询继续使用原有的 `gitRepos`、`workspaces` 和 `files`。新查询使用 `deliverables.nodes`，同一分组内同一路径合并为一条文件记录，保留最近 30 次匹配的写入明细。不同视图中的写入计数都按调用去重。当前筛选的顶层条目数与实际涉及的文件数分别统计。
- 按成果查看已授权的 Git 仓库时，先列出相关提交，再列出工作区变更和未关联的写入。每个仓库核验最多 500 条匹配路径和 30 条提交。加减行数只覆盖关联路径。提交和文件节点的 `commitHash` 标识历史版本。同一路径在多次提交中或提交后又被修改时可以出现多次，仓库和总文件数仍按路径去重。会话记录说明在同一路径上发生过写入。
- 桌面宿主通过 `filter.gitDetail` 按需读取详情，保留原筛选条件和授权版本，使用宿主提供的节点 ID，不接受自定义文件路径。文本差异只在本机展示。对指向 github.com 或 gitlab.com 的有效 `origin`，用户单次确认后才以本机 gh 或 glab 身份（未安装时匿名）查询仓库和提交哈希对应的 PR 或 MR。唯一关联的提交在界面中归入同一合并请求，无法核验或关联不唯一时保留独立提交。详情不传给插件渲染器。
- 按成果浏览时，工程文件沿项目内相对路径展开。无核验许可时可使用已经可见的会话项目路径归组，不额外访问磁盘。项目外的多份文档、表格、演示文稿和配图在同一来源、会话及具体输出目录下可组成一项成果。桌面和下载目录本身不作为项目。分组仅说明文件关联，不能证明任务已经完成。可用 `project`、`document`、`data`、`presentation`、`media`、`audio-video`、`code`、`config`、`archive`、`other` 筛选，不能同时传旧版 `scenario` 分类。
- 当写入路径在会话项目之外，同一来源和会话在某个具体目录下涉及至少两个常见工程子目录（如 `packages`、`tests`、`docs`），且其中含有代码或配置写入时，按共同路径归组。已核验的仓库和工程优先。多个同名任务用输出目录区分。目录节点的可选 `overview` 在分页前按筛选结果汇总，包含各类型文件数、最近一次操作和相对路径，顶层还可含最近会话标题。
- `parentId` 为空的是顶层节点。宿主会预载一部分子目录。顶层续页使用响应的 `nextCursor`，展开目录时使用该节点的 `childrenCursor` 作为同一查询的 `cursor`，返回的 `nextCursor` 仅用于该目录后续加载。保留原节点并在对应父级追加，快照失效后重新读取。只接受宿主生成的游标。
- v1 外部写入事实只声明执行结果。只有实时快照同时提供可核对的 `writeReceipt` v1，且调用、会话、项目、路径、成功结果和时间与当前已授权事实相符时，宿主才将其计入确认写入。单独声明成功的事实列入 `sourceReports`。文件存在与否不改变历史证据。筛选先于分页，`nextCursor` 仅在同一查询、来源版本与授权范围有效。结果不完整时查看 `issues`，不要将缺失范围当作零。

---

<a id="skill-observation"></a>

#### H. `skills`（Skill 观测）

复制随包的 `templates/skill-observation.yaml`，使用标准 SDK 签名、校验和安装流程。视图由宿主渲染，使用现有会话索引及已授权的 Hermes 会话库，不运行插件代码。调用摘要和关联写入是两类权限。

- 只读摘要要求声明 `capabilities: [ui.platform@1, skills.observation@1]`、`requires: [host.skill-observation@1]` 和 `permissions: [{ kind: domain.query, query: skills.observation@1 }]`。仅支持签名的声明式包。使用 `nav.home-sidebar` 和 `skill-explorer`，不绑定集合或动作。
- 示例启用 `platform.skills.insights: true`，同步增加能力 `storage.plugin-data@1` 和宿主要求 `host.skill-insights@1`。这三处必须一致。没有启用 insights 的包仅统计 Claude Code 和 OpenCode，无法查看扩展指标或提交反馈。
- `platform.skills.defaultDays` 取 1、7、30 或 0，分别表示今天、近 7 天、近 30 天和全部时间。按调用开始时间和上海自然日筛选，缺少时间的记录仅计入全部时间。
- `platform.skills.includeWrites` 默认为 false。设为 true 时必须同时申请 `deliverables.read`。制作仅看调用的包时，移除该权限并关闭此选项。改动清单后重新打包签名。

宿主的 `PlatformSlotQuery.filter` 支持 `days`、`agent`（`claude`、`opencode`，扩展模式增加 `codex` 和 `hermes`）、`query`（名称子串，最多 200 个字符）、`result`（`returned`、`error`、`unknown`，扩展模式增加 `observed`）、`calls`（默认 false）。不限制某个条件时省略相应字段。明细模式 `calls: true` 还可传矩阵行的 `skillId`，即 `rows[].id`。返回值见 `PlatformSlotView.skills`。每页最多 25 组或 25 次，`totals` 覆盖全部匹配结果。筛选、授权或来源快照变化后从首页重新读取。

每条原生显式工具调用计一次，回执只补全结果。Claude Code 读取结构化 `skill`，OpenCode 兼容 `skill`、`id` 和 `name`。同名合并不表示安装路径或版本一致。缺名、无可信回合、缺时间、结果未知和来源不可用均单独展示。工具正常返回不代表任务通过验收。报错率只使用已知结果，结果覆盖率以显式调用为分母。

扩展模式下，Hermes 以可见的 `skill_view(name)` 主文档请求为准，保留配置名称，排除列表和附属资源读取。按需读取已授权会话，读取受限时标记来源不完整。Codex 仅采用结构化的用户侧 Skill 指令块或有成功回执的单文件读取。支持结构化读取、单一绝对路径的 `cat` 命令、直接参数数组及 `sh`、`bash`、`zsh` 的 `-c` 或 `-lc` 单命令包装。变量展开、复合命令与多文件读取不会推算成调用。同回合同文档合并，普通提及、命令搜索、编辑和无回执的读取不计。此类记录的结果为 `observed`，不代表已执行。显式调用数等于 `attempts` 减去 `insights.observed`。

写入关联要求同一来源、会话、已知回合，且写入在 Skill 正常返回或 Codex 观测成立后发起并有成功回执。时间相同需有原生顺序证据。多个调用可共享一条写入，汇总按写入事件和文件路径分别去重。明细每次最多展示 16 个文件事件，`truncated` 表明还有记录。未获写入权限时计数为空，文件事件为空数组。扩展模式同时定位同回合后续的最后一条可关联回复，复用会话中已有的交付引用。未申请写入权限时不返回引用。视图不打开产物或 Git。关联只说明时间和回合关系，无法确定贡献归属或内容质量。

`totals.insights` 及各行按当前集合独立去重。`responseTokens` 只计能明确连接触发记录的模型响应。`turnTokens` 计所在回合全部有用量的响应，包括其他工作。两个口径均返回十进制字符串，缺失为 null，真实零值保留。跨 Skill 的共享用量不可相加，不分摊会话累计值。查看 `coveredCalls`、`coveredTurns` 和 `measuredResponses` 判断覆盖度。

宿主在原明细页使用 `set-skill-feedback` 管理操作。反馈对象分别来自 `details.contribution`、`details.reply.evaluation` 和 `fileEvents[].evaluation`。附当前视图、筛选、游标、授权版本、激活代次、目标标识和原反馈版本。新建时原版本为空，清除时评价和原因均为空。原因限 200 字，使用插件本地存储配额并可随插件数据清除。共享回复或同一写入的同一文件只评价一次，贡献反馈单独记录。直接采纳率的分母为直接采纳、修改后采纳和未采纳之和。不确定计入已评数量，分母为零时不显示百分比。

##### 任务成果与过程分析

从 1.3.0 起，示例在 insights、quality 的基础上同时声明 `platform.skills.taskOutcomes: true` 和 `requires` 中的 `host.skill-outcomes@1`。两项一起省略可保留原来的明细评价方式。无需新增数据权限。旧版宿主需要先升级才能安装该包。

- 选择「使用概览」中的 Skill 查看相关任务，也可在「任务成果」中直接查看一轮任务的最终回复定位、文件和各 Skill 的执行记录。「执行明细」保留单次调用、Token、规则检查和版本对照入口。
- 以同一来源、会话和已知回合为一个任务。首次正常返回或观测成立后，有可定位的回复或可见的成功写入才列入。取最后一条关联回复，文件按路径合并，已删除的文件不列为成果。没有足够证据时仅保留执行明细。未获文件权限时，文件数为 null。
- 传 `{ calls: true, tasks: true }` 查询，可选时间、来源、名称或 `skillId`，不与 `result`、`verdict`、`targetId`、`benchmark` 组合。先按任务去重再分页，每页最多 25 个。`skills.tasks` 返回当前页，`totals.insights.tasks` 返回匹配范围内的任务、多个 Skill 共同涉及的任务及满意、不满意数量。跨 Skill 不可相加。
- 单个任务最多展开 12 个 Skill 和 16 个文件，另有完整计数。过程分析区分显式调用、报错、报错后再次调用正常返回、结果未知和仅观测到指令。每个 Skill 的 `subsequentReply` 和 `subsequentFiles` 仅统计它首次正常返回或观测后出现的最终回复及文件改动，无法统计文件时返回 null。多次写入、执行与交付的先后顺序仅供核查，不推断返工原因、内容正确性或各 Skill 的贡献比例。
- 宿主通过 `set-skill-task-feedback` 提交当前页的 `targetId`、`expectedVersion`、`expectedEpoch`、`viewId`、`filter`、`cursor` 和 `satisfied`。满意传 true，不满意传 false，撤销传 null。跳过不写入。任务评价与原贡献、回复、写入反馈独立保存。同一任务从多个 Skill 进入共用一条评价，关联成果标识变化后重新评价。任务满意度不参与单个 Skill 的规则判定。

##### 质量评测、版本与离线基准

示例从 1.2.0 起在扩展模式上同时启用 `platform.skills.quality: true` 和 `requires` 中的 `host.skill-quality@1`。两者均省略时保留 1.1.0 行为。未声明该能力的包不能使用评测筛选和管理操作。升级前确认宿主支持此能力，沿用原发布者和签名密钥。

1. 在概览中选中 Skill 后，进入「执行明细」并选择「评测与对照」。同名 Skill 共用规则，可要求回复、成功写入或两者，并限制字符数、文件后缀、回合 Token 和调用耗时。文件条件需要写入权限。任务成果模式默认仅要求有回复或写入。1.2.0 模式默认还要求本次贡献已直接或修改后采纳。用户保存过的规则保持不变。回复和文件的评价只计入产物采纳，不代替贡献评价。工具报错或缺少回执时规则判定为待判定。Codex 仅检查可见交付条件，执行结果保持未知。任一交付条件明确不满足即未通过，缺证据且无失败项时待判定。规则通过率仅以有明确判定的记录为分母，不能证明内容正确。
2. 在调用明细核对逐项证据，选择「加入基准」。宿主优先采用原生调用的 `skill_version` 或 `skillVersion`。Codex 使用指令注入中去掉名称、路径及首尾空白的非空正文 SHA-256。缺少版本时由用户标注。版本标签和来源共同分组，不使用 Agent 版本、安装路径或插件包版本替代。给同任务同输入的样本标注相同任务和环境，每项限 80 字，不要包含敏感信息。
3. 在「历史样本对照」选择基线和可选候选版本，勾选 1 至 32 个独立回合。仅检查历史证据，不会执行 Skill、发送提示词或产生模型费用。双版报告要求至少一组任务、环境、来源、产品、配置和已知模型一致且双方均有判定的样本。选择时显示可比组数及排除数量，宿主保存前再次校验。无配对时可保存单版报告。仅比较明确判定的配对记录，先在组内计算候选减基线，再对各组取算术平均。用量和耗时仅纳入两侧都有读数的组，部分回合用量不参与对照。历史差异不保证因果关系。
4. 每个 Skill 最多保存 12 份可见报告。报告保留当时规则、判定和用量。规则、判定口径、版本或证据指纹变化时标记过期。旧报告保留历史判定，复查样本直接打开当前证据。移出样本或关闭来源后，涉及该样本的整份报告隐藏。报告可单独删除，清除插件数据会同时清除反馈、规则、样本和报告。

查询可附 `verdict`（`pass`、`fail` 或 `unknown`），明细可用贡献 `targetId` 定位。用 `{ calls: true, days: 0, skillId, benchmark: true }` 获取 `skills.lab`，不附其他筛选。管理操作 `skill-quality` 附当前视图、筛选、游标、授权版本、激活代次和 `skills.qualityRevision`。动作 `set-case` 绑定当前页的贡献标识、评测指纹和样本，传 null 移出。其余动作在基准页执行，分别为 `set-rules`、`run`、`delete-run`。`run` 提交版本和目标标识到指纹的映射，宿主重新校验并计算结果。若使用判定筛选，保存后原分页游标可能失效，应保留筛选回到第一页。来源或授权变化后重新查询，不自动重放写入。

## 4. Wasm 组件插件要点（仅当声明式无法满足时使用）

1. **WIT 接口**（见 `$SDK_DIR/wit/plugin.wit`）：
   - `package local-agent:plugin@1.0.0;`
   - 仅导出 `invoke(method: string, payload: string) -> result<string, string>`
   - 仅导入 `host.call(method: string, payload: string) -> result<string, string>`
   - **禁止导入 WASI**。
2. **生命周期方法**（必须全部实现）：
   - `plugin.initialize`：原样返回传入的 `payload`
   - `plugin.prepare` / `plugin.activate` / `plugin.health` / `plugin.deactivate` / `plugin.dispose`：返回 `{"ready":true}`
   - Rust 可直接复用 `$SDK_DIR/support.rs` 中的 `define_plugin!` 宏。
3. **常见 Wasm 能力要求**：
   - **纯路由策略（`kind: routing-policy`）**：`capabilities: ["domain.routing-policy@1"]`、`requires: ["host.pure-policy@1"]`、`permissions: []`、`runtime.entry: "plugin.wasm"`，处理 `policy.rank` 方法，详见 `$SDK_DIR/docs/routing-policy.md` 与 `templates/pure-policy.rs`。
   - **日志转换（`sink.transform`）**：在 `plugin.yaml` 中设置 `runtime: { kind: wasm-component, entry: plugin.wasm, abi: local-agent:plugin@1.0.0 }`、`logSink.format: wasm`，处理 `sink.transform` 返回 `{"lines":[...]}`，详见 `templates/gateway-log-archive.rs`。
   - **自定义渲染/动作校验**：`platform.wasm: { render: true, action: true }`，分别处理 `platform.render` 与 `platform.action`，详见 `$SDK_DIR/docs/authoring-guide.md`。
4. **编译与组件化**（Rust 示例）：
   ```sh
   cargo build --release --target wasm32-unknown-unknown
   "$SERVICE" --plugin-sdk componentize target/wasm32-unknown-unknown/release/<crate>.wasm "$WORK/package/plugin.wasm"
   ```

---

## 5. 标准打包、签名、校验与交付流程

在用户指定的独立工作目录（例如 `./my-local-agent-plugin`）中执行以下闭环，**切勿把私钥放进 `package/` 目录**：

```sh
WORK="/absolute/path/to/plugin-workspace"
mkdir -p "$WORK/package"

# 1. 生成发布者私钥（如已有个人私钥可复用，方便后续升级同一插件）
if [ ! -f "$WORK/publisher.key" ]; then
  "$SERVICE" --plugin-sdk keygen "$WORK/publisher.key"
fi

# 2. 将写好的 plugin.yaml（或 manifest.json + plugin.wasm）放入 "$WORK/package/"

# 3. 打包并签名（如果输出文件已存在，先删除旧包或递增版本号）
OUT="$WORK/my-plugin-1.0.0.laplug"
rm -f "$OUT"
"$SERVICE" --plugin-sdk pack "$WORK/package" "$OUT" "$WORK/publisher.key"

# 4. 离线准入校验（必须看到 "valid": true）
"$SERVICE" --plugin-sdk check "$OUT"
```

### 可选：直接导出最新 JSON Schema 核对字段

如不确定某个能力的精确 Schema，可直接查阅 `$SDK_DIR/contracts/plugins/`，或运行：

```sh
"$SERVICE" --plugin-sdk schemas "$WORK/schemas/core"
"$SERVICE" --plugin-sdk schemas-platform "$WORK/schemas/platform"
"$SERVICE" --plugin-sdk schemas-policy "$WORK/schemas/policy"
"$SERVICE" --plugin-sdk schemas-sources "$WORK/schemas/sources"
```

---

## 6. 常见校验错误码速查

| 错误码 | 高频原因 | 修复方法 |
| --- | --- | --- |
| `invalid_input` | YAML 语法错误；`id` 未以 `<publisher>.` 开头；`version` 非 SemVer；`slot.id` 与 `views` 键重名；非 `nav.home-sidebar` 插槽填了 `group`/`icon`；`*.actions` 插槽未指向 `action-bar` 视图；`enum` 缺少 `options` 或非 `enum` 填了 `options`；`kanban` 集合未配 `groupBy`；`sourceMapper` 路径未以 `$.` 开头；输出 `.laplug` 文件已存在 | 逐项对照第 3 节硬约束与 `$SDK_DIR/contracts/plugins/` 修正；重新 `pack` 前删除同名旧 `.laplug` |
| `permission_denied` | 声明了 `collections` 或 `kv.set` 但缺 `storage.plugin-data@1`；声明了 `agent-adapter` 但缺 `source.directory.read`；能力与权限未一一匹配；使用了保留前缀 `io.localagent.*` | 按第 3.1 节补齐或精简 `capabilities` / `permissions` / `requires`，更换自定义 `publisher` |
| `unsupported` | 填写了宿主未实现的能力名、`requires`、或声明式 `runtime` 搭配了必须 Wasm 的能力（如 `session.source@1`、`account.quota-source@1`） | 检查 `$SDK_DIR/contracts/plugins/manifest.schema.json` 与能力矩阵 |
| `incompatible_api` | `manifestVersion` 不是 `1`，`platform.schemaVersion` 不是 `1`，或 `hostApi` 不匹配 `1.0.0` | 确认 `manifestVersion: 1`、`hostApi: "^1.0.0"`、`schemaVersion: 1` |
| `resource_limit` | 超过集合/字段/视图/插槽数量上限，或包体积超过限制（压缩 32 MiB / 解压 128 MiB / 1000 文件） | 精简声明数量或移除打包目录中的无关构建产物 |

---

## 7. 最终交付给用户的内容

`--plugin-sdk check` 返回 `"valid": true` 后，向用户简洁汇报：
1. **产出的 `.laplug` 文件绝对路径**（以及私钥保存路径，提醒妥善保留私钥以便后续升级）。
2. **插件实现了哪些页面/插槽/能力**，以及如果存在宿主能力限制时采用了何种替代设计。
3. **安装与授权步骤**：打开 Worksha → 左侧「插件中心」→ 点击「上传插件」选择该 `.laplug` → 核对发布者公钥并勾选信任 → 点击「安装并启用」；如涉及目录读取、日志归档或模型服务路由绑定，提醒用户在对应详情页完成独立资源授权。
