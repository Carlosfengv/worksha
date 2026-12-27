import type { UiPlugin } from "@/app/plugin-registry";
import type { ComponentType } from "react";

export function createMemoryPlugin(
  Page: ComponentType<{ from?: string }>,
): UiPlugin {
  return {
    id: "builtin.task-memory",
    version: 1,
    pages: [
      {
        id: "task-memory",
        label: "项目记忆",
        icon: "brain",
        systemFeature: {
          purpose: "记住项目约定和进展，换个 Agent 也能接着做",
          scenes: ["activity", "projects"],
          supportScenes: [],
          operations: [
            "查看项目知识、工作历史和引用记录",
            "对照项目文件检查回答，查看冲突",
            "自动整理对话，让不同 Agent 使用相关记忆",
            "更正、停用或忘记记忆",
            "复制交接摘要",
            "导出或撤销只读 MCP 连接",
          ],
          conditions:
            "需要已授权的项目会话。按需下载本地检索模型，最多约 709 MB。自动整理和对话引用需单独授权模型服务，MCP 连接需手动导出。",
        },
        render: ({ data, route, pageRefresh }) => (
          <Page
            key={JSON.stringify([
              route.from,
              pageRefresh,
              data?.sessionSources.map((s) => [
                s.agentId,
                s.enabled,
                s.runtimeActive,
                s.authorizationRevision,
              ]),
              data?.hiddenProjects,
            ])}
            from={route.from}
          />
        ),
      },
    ],
  };
}
