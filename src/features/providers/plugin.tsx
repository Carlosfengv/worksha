import type { UiPlugin } from "@/app/plugin-registry";
import type { Snapshot } from "@/app/types";
import type { ComponentType } from "react";
import { modelDirectoryId } from "./navigation";

export interface ProvidersPageProps {
  data: Snapshot | null;
  refresh: () => Promise<void>;
  selectedId?: string;
  selectedTab?: string;
  routeSearch?: string;
  canCreateRoutingGroup?: boolean;
}

export function createProvidersPlugin(
  ProvidersPage: ComponentType<ProvidersPageProps>,
): UiPlugin {
  return {
    id: "builtin.providers",
    version: 1,
    pages: [
      {
        id: "providers",
        label: "模型与供应商",
        icon: "doc-surfaces",
        footer: false,
        ownsBody: false,
        refreshInHeader: false,
        resetScrollOnObject: true,
        defaultSearch: "tab=models",
        describeResourceTab: (id, data) =>
          id === "_new"
            ? "添加供应商"
            : (modelDirectoryId(id) ??
              data?.providers.find((provider) => provider.id === id)?.name),
        render: ({ data, refresh, route, routeSearch, featureAvailable }) => (
          <ProvidersPage
            key={
              route.objectId === "_new" || modelDirectoryId(route.objectId)
                ? routeSearch
                : undefined
            }
            data={data}
            refresh={refresh}
            selectedId={route.objectId}
            selectedTab={route.tab}
            routeSearch={routeSearch}
            canCreateRoutingGroup={featureAvailable("model-services")}
          />
        ),
      },
    ],
  };
}
