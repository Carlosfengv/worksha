# 活动日报文档插件

插件在隔离的 Wasm 进程中运行。`package/plugin.yaml` 管理整理提示词和展示声明，`src/lib.rs` 解析 Markdown，`src/report.rs` 生成分析文字、图表和配图位置，`src/document.css` 同时控制预览和离线排版。输入及权限见 [插件开发说明](../../docs/agent-playbook.md#插件提供的正文和报告)。

## 笔记和产物快照

插件 3.3.1 在小时笔记、日报和周报中都优先记录每个项目的关键改动和取舍。把问题、改前改后、当时的约束、实际选择、放弃其他方案的原因和代价写在一起。已有结果也要保留决策依据。决定暂缓、回退或维持原状时写清原因。还在比较的方案要和已经拍板的选择分开，只写有材料支持的部分。

一处变化写在句子里，多项同类调整有明确的前后记录时，在本节用 Markdown 表格逐项对照。样式变量会保留组件、主题和状态，参数和尺寸会保留单位，功能修复会交代触发条件和验证结果。目标值、备选方案和已撤销的尝试不能当作最终值。

正文和图文报告会给表格中用反引号标出的十六进制颜色和空格分隔的 `rgb()` 色值加上色样，最多 32 处。色样左半用白底、右半用深灰底，方便看出透明度的差别。实际界面效果以产物截图为准。Markdown 文件保留原始色值。

手动和定时整理沿用同一套规则。想让笔记用到具体的提问和回复，可在发送范围中开启原生对话摘录。整理只使用本时段已授权的材料，不会额外读取仓库差异。若摘录里缺少旧值或验证结果，只写已知部分。升级后已有笔记保留原文。

支持优先摘录的宿主会在授权后保留首次提问和最近的补充，并在会话中为较早的选择或改动留出一个位置。每个原生会话最多摘录 6 条，每条正文最多 180 字。长消息可能含有用省略号隔开的中段。宿主只筛选原文，是否已决定、原因是什么由插件的整理规则按上下文判断。旧版宿主仍可使用新写法，但长消息只提供首尾。

在支持快照的 App 中，打开「插件设置 → 产物快照 → 选择产物目录」，选中保存实际成果的文件夹。这个目录与 Markdown 保存目录、发送给模型的内容分别管理。例如，Codex 把截图保存在 `~/.codex/visualizations` 时，在 macOS 的目录选择窗口按 `⌘⇧G` 并输入该路径。旧版只读配图授权仍然有效，重新选择一次目录即可开启快照。

手动或定时整理时，App 先核对会话证据和文件修改时间，再保留当时的本地预览。同一项目优先展示这段时间的截图和效果图。会话里如果只交付了模型，可以读取 3MF 自带的缩略图，或从二进制 STL 的三角面生成预览。每份文件最多 8 MiB，每个项目一张，每篇最多四张。App 不会自动截取桌面、运行项目或打开外部链接。

正文和图文报告会在对应项目的第一段下显示图片、类型和会话中的时间。同一项目有多个标题时，只有一个小节提到相符的截图、预览或模型时才放在那一节。无法确定位置时，图片单列在「本阶段产物」。旧笔记可以用仍有权限读取的会话记录和文件补图，前提是保留了当时的项目统计。缺少可靠证据时只保留文字。

图片留在本机，导出的离线 HTML 会嵌入预览，复制或保存 Markdown 只保留原文。本地快照按插件保留最近 128 MiB。删除笔记、更换目录或撤销授权会清除相应快照，原文件和已经导出的 HTML 不受影响。

## 开发

在仓库根目录运行以下命令。先准备 Rust 的 `wasm32-unknown-unknown` 目标，使用项目锁定的工具链。

```sh
pnpm prepare:service
pnpm prepare:plugins
cargo test --manifest-path sdk/plugins/Cargo.toml --locked -p activity-journal-plugin --lib
target/debug/local-agent-service --plugin-sdk pack sdk/plugins/examples/activity-journal-renderer/package /tmp/journal.laplug "$PUBLISHER_KEY"
target/debug/local-agent-service --plugin-sdk check /tmp/journal.laplug
```

安装到已支持文档组件的 App 后，调整排版只需重新编译组件并签发更高版本的插件。示例使用 `dev.local` 身份，发布时沿用目标插件原有的 ID、发布者和签名密钥。打包目录仅含清单和编译后的 `plugin.wasm`，私钥放在目录之外。

## 正式发布

运行上面的准备命令后，可用同一份提示词和 Wasm 生成 `dev.carlos.activity-journal` 的发布目录。脚本沿用示例清单中的版本，发布者为 `dev.carlos`，默认每小时整理一次。发布新版本前先提高示例清单的版本号。将 `PUBLISHER_KEY` 设为原签名私钥的文件路径，私钥保存在仓库外。

```sh
stage="$(mktemp -d)"
node sdk/plugins/examples/activity-journal-renderer/stage-release.mjs "$stage/package"
target/debug/local-agent-service --plugin-sdk pack "$stage/package" "$stage/activity-journal.laplug" "$PUBLISHER_KEY"
target/debug/local-agent-service --plugin-sdk check "$stage/activity-journal.laplug"
```
