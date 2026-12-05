# macOS 独立常驻与局域网网关

当前实现复用 `local-agent-service`，不依赖浏览器、Node.js、Vite 或桌面窗口常开。默认独立数据目录是 `~/Library/Application Support/app.localagent.gateway`，与现有桌面服务分开。首次启用需显式配置本机私有 IP 和固定端口，不自动开放系统防火墙，不修改系统网络或其他 Agent 的配置。

## 安装与管理

以下 `SERVICE` 指向应用包 `Contents/MacOS/local-agent-service`，或开发构建的 `target/debug/local-agent-service`。将地址替换为网关所在 Mac 的局域网私有地址，端口应独立且未被占用。

```sh
SERVICE='/Applications/Local Agent.app/Contents/MacOS/local-agent-service'
GATEWAY_DATA="$HOME/Library/Application Support/app.localagent.gateway"
"$SERVICE" gateway configure --data-dir "$GATEWAY_DATA" --listen 192.168.1.10:43210 --concurrency 16
"$SERVICE" gateway install --data-dir "$GATEWAY_DATA"
"$SERVICE" gateway status --data-dir "$GATEWAY_DATA"
```

`configure` 在服务运行中拒绝覆盖；私有 IP 变化后需先停止所属服务，再修改配置并启动。端口冲突直接失败，不抢占、杀进程或自动换端口。也可用 `gateway serve --data-dir ...` 前台运行同样的独立服务。

`install` 为此数据目录复制稳定的服务程序，创建当前用户的独立 LaunchAgent。标签由数据目录摘要生成；`RunAtLoad` 在用户登录后启动，失败退出由 launchd 重启。正常停止不会被立即重启。它是用户登录会话内的服务，用户注销和机器睡眠会影响可用性；钥匙串锁定时凭据操作明确失败。当前不是开机前无人登录的系统 LaunchDaemon。

```sh
"$SERVICE" gateway stop --data-dir "$GATEWAY_DATA"
"$SERVICE" gateway start --data-dir "$GATEWAY_DATA"
"$SERVICE" gateway uninstall --data-dir "$GATEWAY_DATA"
```

操作只使用该目录对应的 launchd 标签和经过核对的 plist，不枚举或停止其他网关。卸载保留配置、客户端和请求历史。更新程序时先停止并卸载此服务，再用新版本重新安装；当前没有不停机升级。

日志位于该目录的 `logs/service.log`、`logs/service-error.log`。运行身份与管理令牌保存在受保护的 `runtime/`；目录 0700、敏感文件 0600。不要分发管理令牌或 `service.json`。

## 桌面管理

桌面 App 仍通过本机管理接口访问服务。可在启动进程时设置 `LOCAL_AGENT_DATA_DIR` 为上述目录，连接已运行的同版本常驻服务；没有该变量时继续使用原桌面目录。服务没有启动时桌面提示错误，不另起临时副本。现有相同应用实例会被唤起，因此切换数据目录应在该应用实例退出后进行。

设置页显示常驻状态、局域网地址、并发及客户端列表。创建客户端时选择名称、Agent、Provider、一个已启用模型和并发数，原生保存对话框导出包含 `baseUrl`、`apiKey`、`clientId`、Agent 与模型的 JSON 文件。取消不创建客户端；文件保存失败会尝试撤销本次新密钥，撤销失败明确显示需处理的客户端 ID。密钥不返回 WebView。CLI 可一次授权多个模型。

```sh
"$SERVICE" gateway providers --data-dir "$GATEWAY_DATA"
"$SERVICE" gateway client-add --data-dir "$GATEWAY_DATA" --name '工作室笔记本' --agent claude --provider PROVIDER_ID --models MODEL_ID --concurrency 2
"$SERVICE" gateway client-revoke --data-dir "$GATEWAY_DATA" --id CLIENT_ID
```

`client-add` 仅在创建响应中显示一次下游密钥；`status` 不回显密钥。磁盘仅保存随机密钥的 SHA-256 摘要。每个客户端绑定一个已保存 Provider 和显式模型集合；以后新启用的模型不会自动获得授权，停用或删除的模型不再可用。撤销立即拒绝新请求，已开始的请求可继续完成。当前创建上限 128 个，已撤销身份保留历史，未实现轮换、删除和预算管理。

## Agent 接入

客户端支持自定义模型端点时，填写 `http://网关私有IP:端口/v1` 和自己的客户端密钥。当前为显式私有地址上的 HTTP，仅用于受控局域网；未提供 TLS、公网监听、浏览器 CORS 或远程管理功能。

- `claude`、`opencode` 客户端：`POST /v1/messages`，支持 Anthropic 的 `?beta=true`。Claude Code 可通过独立进程的 `ANTHROPIC_BASE_URL=http://IP:PORT`、`ANTHROPIC_AUTH_TOKEN=客户端密钥`、`ANTHROPIC_MODEL=授权模型` 接入；不需要向客户端提供上游 Provider 密钥。
- `codex` 客户端使用 `POST /v1/responses`。模型目录使用 `GET /v1/codex/models.json?client_version=<版本>`，接受与桌面配置适配器一致的版本范围，包括 0.163.x、0.164.0、0.165.0、0.166.0 和 0.166.0-alpha.5.1。兼容性通过离线协议回放核对，模型 ID 须在客户端授权范围内。
- `GET /v1/models` 仅返回该客户端仍有效的授权模型。
- Bearer 或 `x-api-key` 认证；管理密钥不能代替客户端密钥。Origin、错误 Host、未授权模型和不适用的协议会被拒绝。

当前不提供 Chat Completions/Gemini 原生下游入口。上游复用现有 Messages / Responses / Chat Completions 转发与转换规则。

## IAM 成员网关

在单独的常驻数据目录中启用账号管理，创建 Member 并分配已发布的模型服务。在成员的「已关联资源」里设置日 Token 上限，模型服务才进入该成员的网关目录。计费日按 UTC 切换，账本按成员和模型服务持久保存。发送前按输入估算和请求输出上限预留额度，完成后按上游报告的用量结算。预留和待确认用量计入可用余额。

在服务停止时，以 `gateway configure --listen 127.0.0.1:43210 --member-gateway true` 显式开启成员入口，然后启动常驻服务。配置只接受回环监听。跨设备使用需要部署 HTTPS 或经过验证的安全隧道。

成员入口提供三条接口。登录和目录的成功响应带 `Cache-Control: no-store`。

- `POST /iam/v1/auth/login` 接收 `username` 和 `password`，返回有效期 8 小时的目录 `session` 和推理 `gatewayKey`。凭据摘要保存在进程内存，重启后需重新登录。
- `GET /iam/v1/catalog` 使用 `Authorization: Bearer <session>`，返回获授权并设置额度的服务名称、`model`、能力声明及该成员的 `dailyQuota`。
- `POST /v1/messages` 使用 `Authorization: Bearer <gatewayKey>` 或 `x-api-key`，请求体的 `model` 使用目录返回值。网关复用该服务的默认选路、流式转发和费用结算。超额或容量不足返回 429。

模型服务重新发布后，目录和新请求使用新版本，已有额度与用量保留。撤回服务授权即时阻止新的上游发送，已发送的流可完成结算。重新授权沿用原日账本。停用账号或重置其密码后，两种凭据都失效。Host 请求详情按成员账号归属显示。

### 成员端登录与 Agent 绑定

在成员设备的 Local Agent 中打开「可用模型 → 连接与账号 → 团队网关」，输入 Host 地址及成员账号密码。登录后可以查看授权服务的能力、UTC 日 Token 额度、剩余量和重置时间。打开目录时会读取 Host，支持手动刷新。Host 暂时无法连接时提示目录不可用，会话失效时提示重新登录。

连接地址填写受信任的 HTTPS 源地址，或数字形式的本机回环地址，例如 `http://127.0.0.1:43210`。使用 SSH 本地转发时，先核对 SSH 主机密钥，让本机监听端口与 Host 的成员入口端口一致。使用 HTTPS 前置代理时，代理转发到 Host 的成员回环入口，并将请求 Host 头部设为该回环监听地址和端口。客户端会验证 HTTPS 证书，也会拒绝明文的非回环地址和远端重定向。

本机 sidecar 在内存中保留目录会话和推理凭据。断开连接、会话到期或任一侧重启后，重新登录原 Host 的同一成员账号即可继续使用已有绑定。启用本机 IAM 时，由当前 Owner 会话管理连接。

在授权服务所在行点击「绑定 Claude Code」或「绑定 OpenCode」，生成配置预览。确认应用前先退出相应客户端。OpenCode CLI 和桌面端共用用户级配置，需退出两端。应用时会重新检查远端授权和本机配置版本。

应用后重新打开客户端，保持 Local Agent 运行并登录该 Host。仅支持文本的服务需用 `--tools ""` 启动 Claude Code。OpenCode 会把授权模型设为默认模型和小模型，并使用 Host 目录声明的上下文、输出上限和工具能力。两种客户端都通过本机回环入口访问所选服务，Client 记录用量和首 Token 时间，Host 按远端成员身份结算额度。

通过「本机 Agents」中对应客户端的「连接」进入配置备份与恢复，可预览并确认恢复原有配置。已经恢复的远端绑定会停止接收请求。

OpenCode 1.18.13 已验证双文件配置。OpenCode 2.3.0 已验证单文件配置。实测 2.3.0 在 `opencode.json` 的旧版 `enabled_providers` 与 `opencode.jsonc` 同时生效时，可能拒绝选择新绑定的模型。可在 OpenCode 中核对当前生效的供应商策略。 [OpenCode 配置迁移文档](https://opencode.ai/docs/migrate-v1/)

## 并发与记录

本机转发继续使用原来的 64 个槽位；局域网使用另一组槽位（默认 16，可设 1–64），每客户端另设 1–16。额度不足立即 429，不建立无界队列。槽位跟随响应体生命周期，正常结束、失败、取消、背压超时都会释放。局域网活动不冒充本机 Agent 的配置切换占用。

这是入口并发隔离，进程 CPU、存储、网络及同一 Provider 的上游配额仍然共享；没有承诺上游限流或带宽层面的完全隔离。

成功认证并进入转发的请求沿用现有元数据记录，增加可信客户端 ID、名称和 TCP 对端 IP；这些值由服务端授权记录与连接生成，不信任客户端自报身份。Session 和逻辑请求 ID 按客户端命名空间隔离。未提供可靠 Session ID 时仍保持未知；不读取远端文件、原生会话或 MCP 历史。

请求列表、详情、名称/ID/IP 搜索和 CSV 导出保留客户端归属。请求详情可按上游尝试查看白名单 HTTP 头，认证值在写入前隐藏。网关默认采集请求和响应正文，脱敏后在本机保留至多 24 小时。管理员可在「系统设置 → 存储与留存预览」调整默认采集开关及两个上限，初始值为 32 MiB 和 1,000 条请求。容量按脱敏正文的字节数计算。同一请求的客户端和上游尝试正文计为一条，超过任一上限时优先回收较早请求的正文。

默认开启时，管理员可在详情中单独关闭连接的正文采集，设置在重启后继续生效。默认关闭时，详情支持为一个连接临时开启 30 分钟。重启或切换默认开关会结束临时采集。

「请求 JSON」和「响应 JSON」保留脱敏后原正文的字段和层级。对于 SSE 响应，界面按接收顺序显示其中的 JSON 事件。

```sh
"$SERVICE" gateway requests --data-dir "$GATEWAY_DATA"
"$SERVICE" gateway requests --data-dir "$GATEWAY_DATA" --id REQUEST_ID
```

停止时沿用最长 10 秒转发排空及后续元数据提交预算。桌面退出不向带 `persistent` 身份的服务发送停止命令；明确停止／卸载服务才影响该服务自己的活动请求。

## 验证边界

`node scripts/test-lan-gateway.mjs --launchd` 使用全新临时目录、独立私有地址端口、临时来源目录及本机 HTTP 测试上游。覆盖真实 TCP 流式转发、协议回放、每客户端与总并发、双向本机/局域网隔离、撤销、取消、上游失败、搜索/导出、重启持久化和实际 launchd 安装/失败重启/停止/卸载。

在 macOS 执行 `pnpm prepare:service` 后运行 `pnpm test:iam-claude-binding` 或 `pnpm test:iam-opencode-binding`，可用已安装的 CLI 验证隔离 Client、Host 和模拟上游。测试覆盖配置预览与恢复、重启后重新登录、撤权、断开连接、两端用量及 Host 入账。`LOCAL_AGENT_TEST_CLAUDE_BINARY` 与 `LOCAL_AGENT_TEST_OPENCODE_BINARY` 可指定相应的 CLI 路径。

使用 OpenCode 2.3.0 验证单文件配置时，运行 `pnpm test:iam-opencode-binding --single-config`。

真实模型调用和第二台局域网设备的防火墙、跨机连通需分别验证，同机私有 IP 测试不能替代。
