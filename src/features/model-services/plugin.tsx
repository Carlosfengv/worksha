import type { UiPlugin } from "@/app/plugin-registry";
import type { Provider } from "@/features/providers/types";
import type { ComponentType } from "react";

export interface ModelServicesPageProps {
  providers: Provider[];
  selectedId?: string;
  cloneFrom?: string;
}

export function createModelServicesPlugin(
  ModelServicesPage: ComponentType<ModelServicesPageProps>,
): UiPlugin {
  return {
    id: "builtin.model-services",
    version: 1,
    pages: [
      {
        id: "model-services",
        label: "模型服务与路由",
        icon: "globe",
        footer: false,
        ownsBody: false,
        refreshInHeader: false,
        resetScrollOnObject: true,
        render: ({ data, route }) => (
          <ModelServicesPage
            providers={data?.providers ?? []}
            selectedId={route.objectId}
            cloneFrom={route.from}
          />
        ),
      },
    ],
  };
}
