import type { UiPlugin } from "@/app/plugin-registry";
import type { ComponentType } from "react";

export interface McpPageProps {
  selectedId?: string;
  initialAgent?: string;
  initialDays?: string;
  initialModel?: string;
  initialProject?: string;
  refreshToken?: string | number;
  canReadRequests?: boolean;
  canReadSessions?: boolean;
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
        label: "MCP",
        icon: "doc-thinking-steps",
        footer: false,
        ownsBody: true,
        refreshInHeader: false,
        resetScrollOnObject: false,
        render: ({ data, route, pageRefresh, featureAvailable }) => (
          <McpPage
            selectedId={route.objectId}
            initialAgent={route.agent}
            initialDays={route.days}
            initialModel={route.model}
            initialProject={route.project}
            refreshToken={`${pageRefresh}:${JSON.stringify(data?.hiddenProjects ?? [])}`}
            canReadRequests={featureAvailable("requests")}
            canReadSessions={featureAvailable("sessions")}
          />
        ),
      },
    ],
  };
}
