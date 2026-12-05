import type { UiPlugin } from "@/app/plugin-registry";
import type { Snapshot } from "@/app/types";
import {
  readProviderModelSelection,
  type ProviderModelSelection,
} from "@/features/providers/navigation";
import type { ComponentType } from "react";

export interface AgentsPageProps {
  data: Snapshot | null;
  selectedId?: string;
  selectedTab?: string;
  modelSelection?: ProviderModelSelection;
  refresh: () => Promise<void>;
}

export function createAgentsPlugin(
  AgentsPage: ComponentType<AgentsPageProps>,
): UiPlugin {
  return {
    id: "builtin.agents",
    version: 1,
    pages: [
      {
        id: "agents",
        label: "本机 Agents",
        icon: "brain",
        footer: false,
        ownsBody: false,
        refreshInHeader: false,
        resetScrollOnObject: true,
        describeResourceTab: (id, data) =>
          data?.agents.find(
            (agent) =>
              agent.id === id || agent.configId === id || agent.family === id,
          )?.name,
        render: ({ data, refresh, route, routeSearch }) => (
          <AgentsPage
            data={data}
            selectedId={route.objectId}
            selectedTab={route.tab}
            modelSelection={
              route.tab === "connection"
                ? readProviderModelSelection(routeSearch)
                : undefined
            }
            refresh={refresh}
          />
        ),
      },
    ],
  };
}
