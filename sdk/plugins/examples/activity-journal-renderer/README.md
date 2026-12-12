# 活动日报文档插件

插件在隔离的 Wasm 进程中运行。`package/plugin.yaml` 管理整理提示词和展示声明，`src/lib.rs` 解析 Markdown，`src/report.rs` 生成分析文字、图表和配图位置，`src/document.css` 同时控制预览和离线排版。输入及权限见 [插件开发说明](../../docs/agent-playbook.md#插件提供的正文和报告)。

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
