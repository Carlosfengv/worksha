import type { UiPlugin } from "@/app/plugin-registry";
import type { Page, Snapshot } from "@/app/types";
import type { ComponentType } from "react";

export interface OverviewPageProps {
  data: Snapshot | null;
  navigate: (page: Page) => void;
}

export interface RequestsPageProps {
  selectedId?: string;
  routeSearch?: string;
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
        icon: "home",
        footer: false,
        ownsBody: false,
        refreshInHeader: false,
        resetScrollOnObject: false,
        render: ({ data, navigate }) => (
          <OverviewPage data={data} navigate={navigate} />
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
        label: "调用与工具",
        icon: "file-text",
        footer: false,
        ownsBody: true,
        refreshInHeader: false,
        resetScrollOnObject: false,
        render: ({ route, routeSearch }) => (
          <RequestsPage selectedId={route.objectId} routeSearch={routeSearch} />
        ),
      },
    ],
  };
}
