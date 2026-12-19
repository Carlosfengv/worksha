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
          purpose: "把同一项目的多段会话整理为可追溯的任务交接",
          scenes: ["activity", "projects"],
          supportScenes: [],
          operations: [
            "查看项目知识、工作历史和引用记录",
            "按需读取本地仓库指南，预览接手任务",
            "授权模型服务自动整理与跨 Agent 注入",
            "编辑或忘记任务",
            "复制交接摘要",
            "导出或撤销只读 MCP 连接",
          ],
          conditions:
            "依赖 Sessions 和已授权的项目会话。启用后按需下载本机检索模型，最多约 709 MB。自动整理与注入需要单独授权模型服务，MCP 连接需手动导出。",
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
