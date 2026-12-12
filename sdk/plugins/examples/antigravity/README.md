# 接入 Google Antigravity（只读观测）

本插件包含 Antigravity 侧的原生只读桥接插件（`bridge/`）与 Worksha（Local Agent）侧的签名完整来源包（`package/`）。两者严格遵循 Antigravity 官方规范与 Worksha 插件准入标准，仅提供只读观测，不劫持模型流量或修改 Antigravity 认证与配置。

## 已支持的合规能力

- **三端独立归属**：依据 Antigravity 官方目录自动区分 **Antigravity App**（`antigravity/`）、**Antigravity CLI**（`antigravity-cli/`）与 **Antigravity IDE**（`antigravity-ide/`），无法确认时保留未知。
- **会话与上下文**：最近 40 条用户/助手消息、标题、创建/更新时间与项目路径关联。
- **模型响应与 Token**：记录每步 `PLANNER_RESPONSE` 的模型标识、输入/缓存读取/输出/总 Token 与结束状态（网关实测 TTFT 与精确费用保持未知，不伪造）。
- **实时活动状态**：由 `SessionStart`、`PreInvocation`、`PostInvocation`、`PreToolUse`、`PostToolUse`、`Stop` 钩子驱动，展示思考、工具调用、运行中与空闲状态。
- **MCP 调用观测**：记录 `call_mcp_tool` 与 `mcp__*` 工具名称、服务端目录、结果与耗时，不持久化工具参数或返回正文。

## 写入回执

桥接在同一会话内将唯一的写入请求与 `TOOL_RESULT` 或 `PostToolUse` 配对。计划完成、缺少调用 ID、显式失败或相互矛盾的结果都不能证明文件写入。桥接只发布相对路径和必要证据，不发布工具参数、正文或原始调用 ID。

缺少调用 ID 时，只有紧随请求、数量一一对应且明确指向同一路径的 `GENERIC` 成功结果才会作为来源报告展示。路径冲突和零次修改均不计入写入。

实时 JSONL 行可在 `fact` 同级提供 `writeReceipt`。版本 1 的 `request` 包含原生会话引用、项目引用、工具、相对路径和调用摘要。摘要为 `JSON.stringify([conversationId, callId])` 的 SHA-256 小写十六进制值。`result` 包含回执类型、会话引用、调用摘要、成功标记和执行时间。宿主将当前授权快照中的引用转换为统一 ID 并与已发布事实核对。旧包仍读取原有的 `fact` 字段。缺失或无法核对回执的成功声明只在来源报告中展示。

确认写入表示本次工具执行有匹配的成功证据。文件是否仍存在需另行授予项目目录访问权限。Git 提交者身份不能由文件或时间推断。

## 使用步骤

1. 在 Worksha「插件中心 → 系统模块」启用 **Antigravity**。
2. 前往「本机 Agents → Antigravity App（或 CLI / IDE）→ 连接与观测」，点击「打开 Antigravity 桥接插件文件夹」。
3. 按 `bridge/README.md` 将 `bridge` 复制到 `~/.gemini/config/plugins/worksha-readonly-bridge`。
4. 在 Antigravity 开始或继续一次对话后，桥接插件会生成 `~/.local/share/local-agent/antigravity/facts.jsonl`。
5. 回到 Worksha「连接与观测」，选择该 `facts.jsonl` 文件并确认「统一会话展示」（可按需勾选「跨重启继续自动读取并监听」）。

## 更新随包来源

修改来源清单或 Wasm 实现后，运行 `pnpm prepare:plugins`，使用发布者 Ed25519 私钥重新打包并校验后，更新 `src-tauri/resources/antigravity.laplug` 与 `sdk/plugins/bundled-sources.json` 中的摘要与公钥。签名私钥不进入仓库或应用包。
