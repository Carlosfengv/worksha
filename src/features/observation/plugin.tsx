import type { UiPlugin } from "@/app/plugin-registry";
import type { Page, Snapshot } from "@/app/types";
import type { ComponentType } from "react";
import { requestDetailReturnHref } from "./request-display";

export interface OverviewPageProps {
  data: Snapshot | null;
  navigate: (page: Page) => void;
  refresh?: () => Promise<void>;
  canManageModelServices?: boolean;
}

export interface RequestsPageProps {
  selectedId?: string;
  routeSearch?: string;
  canReadSessionCalls?: boolean;
  canReadMcp?: boolean;
}

export function createOverviewPlugin(
  OverviewPage: ComponentType<OverviewPageProps>,
): UiPlugin {
  return {
    id: "builtin.overview",
    version: 1,
    pages: [
      {
        id: "overview",
        label: "总览",
        icon: "doc-semantic-tokens",
        footer: false,
        ownsBody: true,
        refreshInHeader: false,
        resetScrollOnObject: false,
        render: ({ data, navigate, refresh, featureAvailable }) => (
          <OverviewPage
            data={data}
            navigate={navigate}
            refresh={refresh}
            canManageModelServices={featureAvailable("model-services")}
          />
        ),
      },
    ],
  };
}

export function createRequestsPlugin(
  RequestsPage: ComponentType<RequestsPageProps>,
): UiPlugin {
  return {
    id: "builtin.requests",
    version: 1,
    pages: [
      {
        id: "requests",
        label: "请求与调用日志",
        icon: "list",
        footer: false,
        ownsBody: true,
        refreshInHeader: false,
        resetScrollOnObject: false,
        defaultSearch: "tab=calls",
        collectionReturnHref: (_route, routeSearch) =>
          requestDetailReturnHref(routeSearch),
        render: ({ route, routeSearch, featureAvailable }) => (
          <RequestsPage
            selectedId={route.objectId}
            routeSearch={routeSearch}
            canReadSessionCalls={featureAvailable("sessions")}
            canReadMcp={featureAvailable("mcp")}
          />
        ),
      },
    ],
  };
}
