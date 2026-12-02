import type { UiPlugin } from "@/app/plugin-registry";
import type { Provider } from "@/features/providers/types";
import type { ComponentType } from "react";

export interface ModelServicesPageProps {
  providers: Provider[];
  selectedId?: string;
  cloneFrom?: string;
  canOpenGateway?: boolean;
  canUseIam?: boolean;
  canConfigureProviders?: boolean;
  providersLoaded?: boolean;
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
        label: "模型服务与网关",
        icon: "doc-thinking-steps",
        footer: false,
        ownsBody: true,
        refreshInHeader: false,
        resetScrollOnObject: true,
        render: ({ data, route, featureAvailable }) => (
          <ModelServicesPage
            providers={data?.providers ?? []}
            providersLoaded={!!data}
            selectedId={route.objectId}
            cloneFrom={route.from}
            canOpenGateway={featureAvailable("lan-gateway")}
            canUseIam={featureAvailable("iam")}
            canConfigureProviders={featureAvailable("providers")}
          />
        ),
      },
    ],
  };
}
