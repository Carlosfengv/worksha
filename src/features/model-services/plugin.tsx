import type { UiPlugin } from "@/app/plugin-registry";
import type { Provider } from "@/features/providers/types";
import {
  readProviderModelSelection,
  type ProviderModelSelection,
} from "@/features/providers/navigation";
import type { ComponentType, ReactNode } from "react";

export interface ModelServicesPageProps {
  providers: Provider[];
  selectedId?: string;
  selectedTab?: string;
  cloneFrom?: string;
  canUseIam?: boolean;
  canConfigureProviders?: boolean;
  providersLoaded?: boolean;
  providerStoreId?: string;
  modelSelection?: ProviderModelSelection;
  lanGateway?: ReactNode;
  refreshSnapshot?: () => Promise<void>;
}

export interface GatewayPanelProps {
  selectedId?: string;
  providers: Provider[];
  storeId?: string;
}

export function createModelServicesPlugin(
  ModelServicesPage: ComponentType<ModelServicesPageProps>,
  GatewayPanel?: ComponentType<GatewayPanelProps>,
): UiPlugin {
  return {
    id: "builtin.model-services",
    version: 1,
    pages: [
      {
        id: "model-services",
        label: "路由与网关",
        icon: "doc-thinking-steps",
        footer: false,
        ownsBody: true,
        refreshInHeader: false,
        resetScrollOnObject: true,
        render: ({ data, route, routeSearch, refresh, featureAvailable }) => (
          <ModelServicesPage
            providers={data?.providers ?? []}
            providersLoaded={!!data}
            selectedId={route.objectId}
            selectedTab={route.tab}
            cloneFrom={route.from}
            providerStoreId={data?.providerWriteProtocol?.storeId}
            modelSelection={readProviderModelSelection(routeSearch)}
            canUseIam={featureAvailable("iam")}
            canConfigureProviders={featureAvailable("providers")}
            refreshSnapshot={refresh}
            lanGateway={
              GatewayPanel && featureAvailable("lan-gateway") ? (
                <GatewayPanel
                  providers={data?.providers ?? []}
                  storeId={data?.settingsWriteProtocol?.storeId}
                />
              ) : undefined
            }
          />
        ),
      },
    ],
  };
}
