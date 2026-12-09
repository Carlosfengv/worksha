# DeepSeek Harness 模型连接桥接

适配 DeepSeek Harness 0.2.2-rc.1。这个伴随包与会话读取桥接分别启用。用 DeepSeek Harness 自带的 `dsh plugin --profile desktop add /absolute/path/to/connection-bridge` 安装伴随包，通过 DeepSeek Harness 插件面板启用。

在 Local Agent 的 Agents 列表或模型详情的「用于 Agent」中选择 DeepSeek Harness，授权并验证后预览默认模型变更。随附模型连接使用 `~/.local/share/local-agent/dsh-desktop`。使用自定义输出目录时，已有会话来源可通过所授权文件的同级目录连接。明确确认保存授权后，同一 Worksha 数据目录重启后可继续使用已发布的本机入口。撤销模型连接授权会停用该 Agent 的本机入口，并保留已有请求历史。

桥接 1.1 起，先在 DeepSeek Harness 登录官方账号，再在 Local Agent 的同一选择器选择「DeepSeek 官方账号」。模型列表来自 DeepSeek Harness 当前账号。确认切换后，DeepSeek Harness 将选中的账号模型用于新会话，账号与套餐由 DeepSeek Harness 管理。

切换范围是新会话的默认模型。桥接通过 `settingsController.mutate` 写入专用自定义 Provider，保存单用途本机网关令牌，然后通过 DeepSeek Harness 默认模型服务应用选择并回读。已有会话各自保留模型选择。已发布的入口在未撤销时可以继续服务引用它的会话。

- 上游 API Key 由 Local Agent 管理。DeepSeek Harness 只持有该绑定的本机入口令牌。
- 桥接在输出目录提供私有 Unix 套接字和配对令牌。套接字接受版本化的读状态、应用、恢复操作。它只登记对应绑定的回环网关地址和模型目录。
- 预览绑定目标版本、桥接实例、DeepSeek Harness 配置修订、默认选择和连接授权。确认前目标变化会使预览失效。
- 使用保存的授权时，可在 Worksha 重启后核对原操作和恢复预览前的选择。网关连接恢复时核对当前配置和已知入口。官方账号的恢复仍需要原桥接实例。切换成功与实际请求是不同状态。
- 该接口不接收任务创建、消息发送或任意设置编辑。
