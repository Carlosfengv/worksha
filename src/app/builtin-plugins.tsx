import { createAgentsPlugin } from "@/features/agents/plugin";
import { createIamPlugin } from "@/features/iam/plugin";
import { createMcpPlugin } from "@/features/mcp/plugin";
import { createModelServicesPlugin } from "@/features/model-services/plugin";
import {
  createOverviewPlugin,
  createRequestsPlugin,
} from "@/features/observation/plugin";
import { systemFeatureCatalog } from "@/features/plugins/system-features";
import { createProjectsPlugin } from "@/features/projects/plugin";
import { createProvidersPlugin } from "@/features/providers/plugin";
import { createSessionsPlugin } from "@/features/sessions/plugin";
import { createMemoryPlugin } from "@/features/task-memory/plugin";
import { retryableLazy as lazy } from "./render-boundary";
import { createUiRegistry, type UiPlugin } from "./plugin-registry";

const AccountsPage = lazy(() =>
  import("@/features/iam/page").then((module) => ({
    default: module.AccountsPage,
  })),
);
const OverviewPage = lazy(() =>
  import("@/features/observation/overview-page").then((module) => ({
    default: module.OverviewPage,
  })),
);
const AgentsPage = lazy(() =>
  import("@/features/agents/page").then((module) => ({
    default: module.AgentsPage,
  })),
);
const ProvidersPage = lazy(() =>
  import("@/features/providers/page").then((module) => ({
    default: module.ProvidersPage,
  })),
);
const ModelServicesPage = lazy(() =>
  import("@/features/model-services/page").then((module) => ({
    default: module.ModelServicesPage,
  })),
);
const SettingsPage = lazy(() =>
  import("@/features/settings/page").then((module) => ({
    default: module.SettingsPage,
  })),
);
const GatewayPanel = lazy(() =>
  import("@/features/settings/gateway-panel").then((module) => ({
    default: module.GatewayPanel,
  })),
);
const PluginManager = lazy(() =>
  import("@/features/plugins/manager").then((module) => ({
    default: module.PluginManager,
  })),
);
const RequestsPage = lazy(() =>
  import("@/features/observation/requests-page").then((module) => ({
    default: module.RequestsPage,
  })),
);
const SessionsPage = lazy(() =>
  import("@/features/sessions/page").then((module) => ({
    default: module.SessionsPage,
  })),
);
const McpPage = lazy(() =>
  import("@/features/mcp/page").then((module) => ({ default: module.McpPage })),
);
const projectsPlugin = createProjectsPlugin(
  lazy(() =>
    import("@/features/projects/page").then(({ ProjectsPage }) => ({
      default: ProjectsPage,
    })),
  ),
);

export const builtinPlugins: readonly UiPlugin[] = [
  createOverviewPlugin(OverviewPage),
  createAgentsPlugin(AgentsPage),
  createProvidersPlugin(ProvidersPage),
  createModelServicesPlugin(ModelServicesPage, GatewayPanel),
  createMcpPlugin(McpPage),
  createSessionsPlugin(SessionsPage),
  createMemoryPlugin(
    lazy(() =>
      import("@/features/task-memory/page").then(({ MemoryPage }) => ({
        default: MemoryPage,
      })),
    ),
  ),
  createRequestsPlugin(RequestsPage),
  projectsPlugin,
  createIamPlugin(AccountsPage),
  {
    id: "builtin.plugins",
    version: 1,
    pages: [
      {
        id: "plugins",
        label: "插件中心",
        icon: "square-library",
        footer: false,
        ownsBody: true,
        refreshInHeader: false,
        resetScrollOnObject: false,
        render: ({ data, route, routeSearch, refresh }) => (
          <PluginManager
            key={route.deferredPlugin ?? routeSearch}
            initialScene={
              route.deferredPlugin ??
              new URLSearchParams(routeSearch).get("scene") ??
              undefined
            }
            systemFeatures={systemFeatureCatalog(
              builtinPlugins.flatMap((plugin) =>
                plugin.pages.map((page) => ({
                  id: plugin.id,
                  page: page.id,
                  name: page.label,
                  details: page.systemFeature,
                })),
              ),
              data?.version,
            )}
            providers={data?.providers ?? []}
            refreshSnapshot={refresh}
          />
        ),
      },
    ],
  },
  {
    id: "builtin.settings",
    version: 1,
    pages: [
      {
        id: "lan-gateway",
        label: "常驻与局域网",
        icon: "lock",
        render: ({ data, route }) => (
          <GatewayPanel
            selectedId={route.objectId}
            providers={data?.providers ?? []}
            storeId={data?.settingsWriteProtocol?.storeId}
          />
        ),
      },
      {
        id: "settings",
        label: "系统设置",
        icon: "settings",
        footer: true,
        ownsBody: true,
        refreshInHeader: true,
        resetScrollOnObject: false,
        render: ({ data, refresh, route, featureAvailable }) => (
          <SettingsPage
            data={data}
            refresh={refresh}
            section={route.tab}
            accountSettings={
              featureAvailable("iam") ? <AccountsPage /> : undefined
            }
          />
        ),
      },
    ],
  },
];
export const pageRegistry = createUiRegistry(builtinPlugins);
