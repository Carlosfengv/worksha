# Antigravity 只读桥接插件（`worksha-readonly-bridge`）

本目录是一个严格遵循 Google Antigravity 原生插件与 `hooks.json` 规范的只读观测插件，用于将 Antigravity（App / CLI / IDE）的会话、响应、活动和 MCP 执行元数据发布给 Worksha（Local Agent）。

## 合规边界

- **严格只读**：不读取系统钥匙串，不修改 Antigravity 模型配置、认证状态、权限策略或沙箱设置，不探测未公开端口。
- **不拦截执行**：`hooks.json` 位于插件根目录，仅使用标准 camelCase protojson 契约，所有钩子限时 5 秒、fail-open，仅输出 `{}`。
- **隐私脱敏**：不持久化工具调用参数或工具返回正文；仅导出最近 40 条用户/助手消息（每条最多 4096 字符）、模型 Token 计数、活动阶段和 MCP 工具名称/耗时/状态。
- **独立产品归属**：按 Antigravity 官方目录（`antigravity/`、`antigravity-cli/`、`antigravity-ide/`）区分 App / CLI / IDE，无法确认时保留未知状态。

## 安装到 Antigravity

将本目录（`bridge/`）复制为 Antigravity 全局插件（需要本机有 `node` 在 `PATH` 中）：

```sh
mkdir -p ~/.gemini/config/plugins
cp -R /path/to/bridge ~/.gemini/config/plugins/worksha-readonly-bridge
```

安装后重启或开启新的 Antigravity 对话，插件会在触发钩子时向 `~/.local/share/local-agent/antigravity/facts.jsonl`（目录 `0700`、文件 `0600`）写入带帧校验的只读快照，并在同目录写入 `status.json`。

> 如开启了 Antigravity Terminal Sandbox 且限制了工作区外路径写入，请确保允许钩子写入导出目录，或通过环境变量 `WORKSHA_ANTIGRAVITY_EXPORT_DIR` 指定受允许的绝对路径。

## 可选：接入 Worksha MCP 观测入口

Worksha 的 `integration.connector@1` 扩展支持导出带认证凭据的回环 **Streamable HTTP** MCP 入口。若需在 Worksha 中统一观测外部 MCP 调用，可将导出的 `url` 写入 `~/.gemini/config/mcp_config.json`（Antigravity 仅支持 Stdio 与 Streamable HTTP，不支持旧版 HTTP+SSE）。

## 停用与卸载

在 Antigravity 设置 → 插件中停用 `worksha-readonly-bridge`（或运行 `agy plugin disable worksha-readonly-bridge`），或删除 `~/.gemini/config/plugins/worksha-readonly-bridge`。停用后原有对话与导出文件均保留。
