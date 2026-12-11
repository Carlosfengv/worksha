import type { PluginAuthoringKit } from "./api";

export function buildPluginAuthoringPrompt(kit: PluginAuthoringKit): string {
  return [
    "请帮我为 Local Agent 开发一个可安装的本地插件（.laplug 包）。",
    "",
    "## 本机环境与随附资料（绝对路径）",
    `- Local Agent 版本：${kit.appVersion}`,
    `- 宿主插件 API 版本：${kit.hostApiVersion}（manifest.hostApi 使用 "^1.0.0"）`,
    `- Wasm 组件 WIT ABI：${kit.witAbi}`,
    `- 开发手册（请先完整阅读）：${kit.playbookPath}`,
    `- 随附文档目录：${kit.docsDir}`,
    `- 权威 JSON Schema 目录：${kit.contractsDir}`,
    `- 最小可运行模板目录：${kit.templatesDir}`,
    `- 打包与校验工具（$SERVICE）：${kit.serviceBinaryPath}`,
    "",
    "## 必须遵守的开发步骤",
    "1. 先阅读上面的开发手册（agent-playbook.md），再根据我的需求查阅对应模板和 JSON Schema。",
    "2. 先评估我的需求是否在 Local Agent 宿主能力边界内：系统自带页面不可直接修改源码，如需增强请通过扩展插槽（slots）实现；若有超出当前宿主支持的能力，先如实说明并给出可行替代方案，不要编造未定义的字段或能力。",
    "3. 优先使用声明式规则包（单个 plugin.yaml，runtime.kind = declarative），无需编译器；仅当必须编写自定义路由策略、自定义转换或复杂解析逻辑时才使用 Wasm 组件（无 WASI）。",
    "4. 在独立工作目录中编写插件源码，私钥（publisher.key）保存在 package/ 目录之外；严禁使用 io.localagent.* 或系统保留标识。",
    "5. 使用随包工具完成签名打包与离线准入校验，直到 check 返回 valid: true：",
    `   - 生成私钥（如未创建）："${kit.serviceBinaryPath}" --plugin-sdk keygen "<工作目录>/publisher.key"`,
    `   - 打包签名："${kit.serviceBinaryPath}" --plugin-sdk pack "<工作目录>/package" "<工作目录>/<plugin-id>-1.0.0.laplug" "<工作目录>/publisher.key"`,
    `   - 离线校验："${kit.serviceBinaryPath}" --plugin-sdk check "<工作目录>/<plugin-id>-1.0.0.laplug"`,
    "6. 交付时请告诉我最终 .laplug 文件的绝对路径、实现的能力与插槽，以及安装后是否还需要额外授权目录、账户或模型服务。",
    "",
    "---",
    "## 我的插件需求（请替换下方文字，描述你想做的插件）",
    "[在这里描述你想开发的插件功能、数据来源或希望挂载的页面位置]",
  ].join("\n");
}
