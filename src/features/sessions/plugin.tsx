import type { UiPlugin } from "@/app/plugin-registry";
import type { Page, Snapshot } from "@/app/types";
import type { ComponentType } from "react";

export interface SessionsPageProps {
  conversationAvailable?: boolean;
  memoryAvailable?: boolean;
  projectsAvailable?: boolean;
  initialUnified?: boolean;
  nativeOnly?: boolean;
  initialDomainSource?: string;
  data: Snapshot | null;
  navigate: (page: Page) => void;
  selectedId?: string;
  initialAgent?: string;
  initialProject?: string;
  anchor?: string;
  returnAgent?: string;
  returnTab?: string;
  returnTo?: string;
  initialView?: "context" | "requests" | "timeline";
}

export function createSessionsPlugin(
  SessionsPage: ComponentType<SessionsPageProps>,
): UiPlugin {
  return {
    id: "builtin.sessions",
    version: 1,
    pages: [
      {
        id: "sessions",
        label: "会话与任务流",
        icon: "message-circle",
        footer: false,
        ownsBody: true,
        refreshInHeader: false,
        resetScrollOnObject: false,
        render: ({ data, navigate, route, featureAvailable }) => (
          <SessionsPage
            conversationAvailable={featureAvailable("tasks")}
            memoryAvailable={featureAvailable("task-memory")}
            projectsAvailable={featureAvailable("projects")}
            initialUnified={route.scope === "unified"}
            nativeOnly={route.scope === "local"}
            initialDomainSource={route.domainSource}
            data={data}
            navigate={navigate}
            selectedId={route.objectId}
            initialAgent={route.agent}
            initialProject={route.project}
            anchor={route.anchor}
            returnAgent={route.from}
            returnTab={route.tab}
            returnTo={route.returnTo}
            initialView={route.view}
          />
        ),
      },
    ],
  };
}
