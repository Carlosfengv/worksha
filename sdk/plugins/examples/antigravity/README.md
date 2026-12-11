# 接入 Google Antigravity（只读观测）

本插件包含 Antigravity 侧的原生只读桥接插件（`bridge/`）与 Worksha（Local Agent）侧的签名完整来源包（`package/`）。两者严格遵循 Antigravity 官方规范与 Worksha 插件准入标准，仅提供只读观测，不劫持模型流量或修改 Antigravity 认证与配置。

## 已支持的合规能力

- **三端独立归属**：依据 Antigravity 官方目录自动区分 **Antigravity App**（`antigravity/`）、**Antigravity CLI**（`antigravity-cli/`）与 **Antigravity IDE**（`antigravity-ide/`），无法确认时保留未知。
- **会话与上下文**：最近 40 条用户/助手消息、标题、创建/更新时间与项目路径关联。
- **模型响应与 Token**：记录每步 `PLANNER_RESPONSE` 的模型标识、输入/缓存读取/输出/总 Token 与结束状态（网关实测 TTFT 与精确费用保持未知，不伪造）。
- **实时活动状态**：由 `SessionStart`、`PreInvocation`、`PostInvocation`、`PreToolUse`、`PostToolUse`、`Stop` 钩子驱动，展示思考、工具调用、运行中与空闲状态。
- **MCP 调用观测**：记录 `call_mcp_tool` 与 `mcp__*` 工具名称、服务端目录、结果与耗时，不持久化工具参数或返回正文。

## 使用步骤

1. 在 Worksha「插件中心 → 系统模块」启用 **Antigravity**。
2. 前往「本机 Agents → Antigravity App（或 CLI / IDE）→ 连接与观测」，点击「打开 Antigravity 桥接插件文件夹」。
3. 按 `bridge/README.md` 将 `bridge` 复制到 `~/.gemini/config/plugins/worksha-readonly-bridge`。
4. 在 Antigravity 开始或继续一次对话后，桥接插件会生成 `~/.local/share/local-agent/antigravity/facts.jsonl`。
5. 回到 Worksha「连接与观测」，选择该 `facts.jsonl` 文件并确认「统一会话展示」（可按需勾选「跨重启继续自动读取并监听」）。

## 更新随包来源

修改来源清单或 Wasm 实现后，运行 `pnpm prepare:plugins`，使用发布者 Ed25519 私钥重新打包并校验后，更新 `src-tauri/resources/antigravity.laplug` 与 `sdk/plugins/bundled-sources.json` 中的摘要与公钥。签名私钥不进入仓库或应用包。
