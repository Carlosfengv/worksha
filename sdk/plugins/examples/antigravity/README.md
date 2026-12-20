# 接入 Google Antigravity（只读观测）

本插件包含 Antigravity 侧的原生只读桥接插件（`bridge/`）与 Worksha 侧的签名完整来源包（`package/`）。桥接 1.4.0 沿用签名来源包 1.0.0。请先更新 Worksha，再在「连接与观测」选择同步桥接。

## 已支持的合规能力

- **客户端归属**。本机 Agent 列表与接入向导只列出 **Antigravity App**（`antigravity/`）和 **Antigravity CLI**（`antigravity-cli/`）。桥接 1.2.0 跳过已识别的 IDE 事件，不再读取 IDE 会话日志。历史记录保留 `antigravity-ide/` 的独立归属和详情链接，避免混入 App 或 CLI 统计。无法确认时保留未知。
- **会话与上下文**。保留快照预算内的用户与助手正文、标题、时间和项目归属。新版帧头的 `conversationPages: 1` 让宿主为随附的签名读取器分开提供统计记录和正文页。每页最多 40 条，正文事件预算为 320 KiB。超过整页的单条正文按 UTF-8 边界续读，用量仅计一次。翻页沿用同一份快照和文件授权。
- **模型响应与 Token**：记录每步 `PLANNER_RESPONSE` 的模型标识、输入/缓存读取/输出/总 Token 与结束状态（网关实测 TTFT 与精确费用保持未知，不伪造）。
- **实时活动状态**：由 `SessionStart`、`PreInvocation`、`PostInvocation`、`PostToolUse`、`Stop` 钩子驱动。后台任务未结束时保留运行中。
- **MCP 调用观测**：按会话和调用 ID 合并 `call_mcp_tool`、`mcp_<server>_<tool>` 与旧式 `mcp__*` 的执行证据。计划不算执行，缺少可靠时间或服务归属时保留未知。
- **用量分析**：统一会话正文按本页有用量的回复分模型统计缓存命中率和 Token，用量字段完整时显示相邻同模型回复的变化。
- **可选 CLI 查询**：按需查询官方额度和读取状态栏元数据。配置方法、隐私、范围和停用流程见 [桥接说明](bridge/README.md)。

## 按客户端核对

授权统一展示后，概览按单一可确认的客户端汇总已保留的会话、调用、项目和 MCP 执行。归属未知或同时指向多端的会话不计入单端概览。最近一页最多 40 次调用，按模型对比有明确时间的相邻调用。CLI 额度可通过状态栏导出或授权查询，在概览和「额度与费用」共享，不用于推算其他客户端的余额。

CLI 可按次执行官方 [`agy conversations list --sort age --limit 100`](https://antigravity.google/docs/cli/conversations/)，按 ID 与快照核对。标题与原始列表不传给界面。未匹配的会话可能在快照窗口之外，目录结果不能用来恢复历史正文或用量。

可在文件选择器中单独选择 [规则文件](https://antigravity.google/docs/rules/) 预览。支持 `AGENTS.md`、`GEMINI.md`、`.agents/rules/*.md` 和 `~/.gemini/config/rules/*.md`。仅读取本人拥有、无链接、最大 64 KiB 的 UTF-8 文件。敏感字段经本地脱敏，文本引用不展开。预览不代表客户端已应用该规则。

在任务记忆中可将单项只读交接导出为 [Antigravity MCP 配置](https://antigravity.google/docs/cli/mcp/)，手动合并到可信的本机配置。外部快照不用于自动提取任务记忆。已获授权的工作日志区分快照消息数、时段内 MCP 执行和有回执的写入，摘录需要单独授权。隐藏项目或撤销来源授权后，对应交付物不再展示。

## 写入回执

桥接在同一会话内将唯一的写入请求与 `TOOL_RESULT` 或 `PostToolUse` 配对。计划完成、缺少调用 ID、显式失败或相互矛盾的结果都不能证明文件写入。桥接只发布相对路径和必要证据，不发布工具参数、正文或原始调用 ID。

缺少调用 ID 时，只有紧随请求、数量一一对应且明确指向同一路径的 `GENERIC` 成功结果才会作为来源报告展示。路径冲突和零次修改均不计入写入。

实时 JSONL 行可在 `fact` 同级提供 `writeReceipt`。版本 1 的 `request` 包含原生会话引用、项目引用、工具、相对路径和调用摘要。摘要为 `JSON.stringify([conversationId, callId])` 的 SHA-256 小写十六进制值。`result` 包含回执类型、会话引用、调用摘要、成功标记和执行时间。宿主将当前授权快照中的引用转换为统一 ID 并与已发布事实核对。旧包仍读取原有的 `fact` 字段。缺失或无法核对回执的成功声明只在来源报告中展示。

确认写入表示本次工具执行有匹配的成功证据。文件是否仍存在需另行授予项目目录访问权限。Git 提交者身份不能由文件或时间推断。

## 使用步骤

1. 在 Worksha「插件中心 → 系统模块」启用 **Antigravity**。
2. 前往「本机 Agents → Antigravity App 或 Antigravity CLI→ 连接与观测」，点击「打开 Antigravity 桥接插件文件夹」。
3. 按 `bridge/README.md` 将 `bridge` 复制到 `~/.gemini/config/plugins/worksha-readonly-bridge`。
4. 在 Antigravity 开始或继续一次对话后，桥接插件会生成 `~/.local/share/local-agent/antigravity/facts.jsonl`。
5. 回到 Worksha「连接与观测」，选择该 `facts.jsonl` 文件并确认「统一会话展示」（可按需勾选「跨重启继续自动读取并监听」）。

## 更新随包来源

修改来源清单或 Wasm 实现后，运行 `pnpm prepare:plugins`，使用发布者 Ed25519 私钥重新打包并校验后，更新 `src-tauri/resources/antigravity.laplug` 与 `sdk/plugins/bundled-sources.json` 中的摘要与公钥。签名私钥不进入仓库或应用包。
