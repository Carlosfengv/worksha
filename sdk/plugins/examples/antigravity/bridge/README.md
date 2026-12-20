# Antigravity 只读桥接 1.4.0

桥接由 Antigravity 的[原生插件](https://antigravity.google/docs/build-plugins/)和[生命周期钩子](https://antigravity.google/docs/hooks/)驱动。Worksha 只读已授权的本地导出，不修改 Google 登录、模型、权限或网络设置。

## 安装和更新

在 Worksha 的「本机 Agents → Antigravity → 连接与观测 → 一键配置与接入」中核对路径，选择安装或同步桥接。预检会列出本机版本与随附版本。同步旧版后，请在 App 或 CLI 里发起新对话，再核对快照中的模型调用数。无法核实版本或本机版本更高时，Worksha 会保留原插件并拒绝覆盖。也可手动把本目录安装到 `~/.gemini/config/plugins/worksha-readonly-bridge`。全局安装覆盖所有工作区，若只需要单个项目，可手动安装到项目的 `.agents/plugins/worksha-readonly-bridge`，避免同一工作区重复安装。

外部桥接需要本机 Node.js（使用 Node 24 验证）。在 Antigravity 中启用后开始新会话，再到 Worksha 授权读取 `~/.local/share/local-agent/antigravity/facts.jsonl`。可通过 `WORKSHA_ANTIGRAVITY_EXPORT_DIR` 指定允许写入的私有绝对路径，使用自定义路径时需手动授权对应快照。Worksha 桌面应用本身不依赖 Node。

## 数据范围

- 仅接入 App 和 CLI。全局 Hook 收到可识别的 IDE 事件时直接应答，不读取其会话日志。同步时仅保留通过摘要校验且隐私设置一致的历史 IDE 快照记录。旧版缺少校验信息的记录不会重新导出。已保存在 Worksha 中的历史数据仍按原客户端归类。
- 本地导出目录权限为 0700，文件为 0600。默认在单个快照预算内保留最近 64 个会话的用户与助手正文。Worksha 打开会话后按时间顺序每页读取最多 40 条记录，超长消息可以跨页续读。标题可能包含用户输入。在启动 Antigravity 的环境中设置 `WORKSHA_ANTIGRAVITY_METADATA_ONLY=1` 后，下次成功发布将省略正文并使用会话标识代替标题。路径、模型、用量及工具执行元数据仍保留。此设置不会清除已授权保留的历史记录。
- 升级后首次发布会从索引中的 App 和 CLI 日志重建正文。也可以在本目录执行 `node hook.mjs --sync`，使用与 Hook 相同的导出目录和隐私设置，无需发起模型调用。Worksha 仍只读原来授权的 `facts.jsonl`。
- `sessions-index.json` 用于跟踪本地会话、路径和回执，下一次成功发布会从旧索引移除最后一条用户输入。`status.json` 记录最近一次发布的时间、响应数、部分会话数，以及是否有更早的会话移出窗口（`historyTruncated`）。工具参数、返回正文及原始错误不写入快照。
- 对话日志最多读取末尾 16 MiB。每次快照最多 4096 条事实、8 MiB。超限时保留近期窗口并标注部分覆盖。重复步骤与存在冲突的分支分开处理。缓存只复用通过摘要核对的已发布事实，简单追加日志仅解析增量，涉及工具回执时重新匹配。
- 不注册 `PreToolUse`。收到 `Stop` 时返回不继续执行的决定，其他已注册事件返回空 JSON。没有开始时间的工具耗时为未知，后台任务仍在执行时保留运行中。

## 轮次与用量

- 兼容官方 Hooks 示例中的 `~/` 路径和绝对路径。路径不可读时标记部分覆盖。每次显式用户输入开始一轮，后续模型调用沿用本轮标识，包括未返回正文的工具调用。
- 正文截断时仍可保留证据完整的调用合计。原始数据不完整、响应超限或缺少字段时，对应会话总量显示未知。仅元数据模式不提供原文或依赖用户消息的本轮计时。
- 最新显式输入的时间来自日志，输出量只累加该轮可核对的调用。缺少流式证据时不提供首字延迟或解码速度。最长 30 秒没有新的活跃事件即标为过期，快照本身仍按来源有效期判断。
- 分端概览、CLI 历史核对、规则预览及任务记忆交接见 [Worksha 来源说明](../README.md)。这些操作不向桥接添加后台轮询、规则扫描或配置写入。

## 可选的 CLI 状态与额度

Worksha 的「Antigravity CLI → 概览」提供两个独立按钮。需要启用随附的可信来源并授权桥接快照。原生历史模式下不读取 CLI 额度和状态。

1. 「联网查询额度」调用版本管理中选定或默认位置 `~/.local/bin/agy` 下通过 Google 签名检查的官方 CLI，核对版本后执行 [`agy usage --json`](https://antigravity.google/docs/cli/commands/usage/)。需要 1.5.22 或更新版本和 CLI 账号登录，Gemini API Key 登录不支持。结果仅适用于当前 CLI 登录，5 分钟后过期。若要在前台自动补查，请到「额度与费用 → Google · Antigravity CLI」单独开启。切换登录后会读取新账号。关闭自动更新、撤权或退出应用后停止。
2. 「读取本地状态」读取默认导出目录内的 `cli-status.json`。需另行启用 [CLI 状态栏](https://antigravity.google/docs/cli/statusline/)。若全局桥接已同步，且没有现成的自定义状态栏，可将以下字段合入 `~/.gemini/antigravity-cli/settings.json`。请保留其他设置，不要覆盖已有脚本。

```json
{
  "statusLine": {
    "type": "command",
    "command": "sh \"$HOME/.gemini/config/plugins/worksha-readonly-bridge/run-hook.sh\" --status-line",
    "stack_with_default": true
  }
}
```

状态栏只导出更新时间、上下文占比、运行中和已完成的子代理数量、后台任务数、工具待确认状态与参考美元费用。多个 CLI 会话共用最新快照，90 秒后标记过期。费用包含子代理，实际账单以服务商为准。不会把状态栏累计用量再次计入 Worksha。自定义导出目录不适用此默认路径按钮。

如需随会话采集额度，请先同步 1.4.0 或更新版本的桥接，在上述命令末尾追加 ` --quota`，即使用 `--status-line --quota`。仅增加 `cli-quota.json`，保留采集时间、分组标识、剩余比例或次数、停用状态和重置时间。原状态栏命令不会自动启用此功能。额度页显示该文件和联网查询中较新的结果。缺失窗口不会推算为满额。删除 `--quota` 可停止继续导出额度。

## 停止与撤权

在 Worksha 撤权会停止宿主读取。若要停止本地导出，还需在 Antigravity 插件设置中停用桥接或运行 `agy plugin disable worksha-readonly-bridge`。若另行配置了状态栏，请在 CLI 中停用该自定义命令或恢复原设置。已有本地导出文件会保留。
