import type { UiPlugin } from "@/app/plugin-registry";
import type { ComponentType } from "react";

export interface McpPageProps {
  selectedId?: string;
  initialAgent?: string;
  initialDays?: string;
  initialModel?: string;
  initialProject?: string;
  initialTool?: string;
  initialOutcome?: string;
  inactiveSources?: string[];
  sourceRevision?: string;
  refreshToken?: string | number;
}

export function createMcpPlugin(
  McpPage: ComponentType<McpPageProps>,
): UiPlugin {
  return {
    id: "builtin.mcp",
    version: 1,
    pages: [
      {
        id: "mcp",
        label: "MCP 工具目录",
        icon: "doc-thinking-steps",
        footer: false,
        ownsBody: true,
        refreshInHeader: false,
        resetScrollOnObject: false,
        render: ({ data, route, routeSearch, pageRefresh }) => {
          const params = new URLSearchParams(routeSearch);
          return (
            <McpPage
              selectedId={route.objectId}
              initialAgent={route.agent}
              initialDays={route.days}
              initialModel={route.model}
              initialProject={route.project}
              initialTool={
                route.objectId ? (params.get("tool") ?? undefined) : undefined
              }
              initialOutcome={
                route.objectId
                  ? (params.get("outcome") ?? undefined)
                  : undefined
              }
              inactiveSources={data?.sessionSources
                ?.filter((s) => s.runtimeActive === false)
                .map((s) => s.agentId)}
              sourceRevision={JSON.stringify([
                data?.hiddenProjects,
                data?.sessionSources?.map((source) => [
                  source.agentId,
                  source.enabled,
                  source.runtimeActive,
                  source.authorizationRevision,
                ]),
              ])}
              refreshToken={JSON.stringify([
                pageRefresh,
                data?.sessionSources?.map((source) => source.status),
              ])}
            />
          );
        },
      },
    ],
  };
}
