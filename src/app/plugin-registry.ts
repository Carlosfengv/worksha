import type { ReactNode } from "react";
import type { Page, Snapshot } from "./types";
import type { IconName } from "@/lib/icon-context";
import type { SystemFeatureDetails } from "@/features/plugins/system-features";

export interface AppRoute {
  extensionPlugin?: string;
  extensionView?: string;
  deferredPlugin?: "tasks";
  defaultEntry?: true;
  domainSource?: string;
  page: Page;
  objectId?: string;
  agent?: string;
  anchor?: string;
  from?: string;
  tab?: string;
  days?: string;
  model?: string;
  project?: string;
  returnTo?: string;
  scope?: string;
  view?: "context" | "requests" | "timeline";
}
export interface PageContext {
  route: AppRoute;
  routeSearch: string;
  data: Snapshot | null;
  refresh: () => Promise<void>;
  navigate: (page: Page) => void;
  pageRefresh: number;
  featureAvailable: (page: Page) => boolean;
}
export interface PageContribution {
  id: Page;
  label: string;
  icon: IconName;
  footer?: boolean;
  ownsBody?: boolean;
  refreshInHeader?: boolean;
  resetScrollOnObject?: boolean;
  defaultSearch?: string;
  systemFeature?: SystemFeatureDetails;
  describeResourceTab?: (
    objectId: string,
    data: Snapshot | null,
  ) => string | undefined;
  collectionReturnHref?: (
    route: AppRoute,
    routeSearch: string,
  ) => string | undefined;
  render: (context: PageContext) => ReactNode;
}
export interface UiPlugin {
  id: string;
  version: 1;
  pages: readonly PageContribution[];
  slots?: readonly import("@/features/plugins/platform-directory").BuiltinSlotContribution[];
}
const hostRoutes = ["plugins", "settings"] as const;

export function createUiRegistry(plugins: readonly UiPlugin[]) {
  const ids = new Set<string>();
  const pages = new Map<Page, Readonly<PageContribution>>();
  const owners = new Map<Page, string>();
  const slots: {
    owner: string;
    contribution: NonNullable<UiPlugin["slots"]>[number];
  }[] = [];
  for (const plugin of plugins) {
    if (!plugin.id || ids.has(plugin.id) || plugin.version !== 1)
      throw new Error("页面插件描述无效或重复");
    ids.add(plugin.id);
    for (const contribution of plugin.slots ?? []) {
      slots.push({ owner: plugin.id, contribution });
    }
    for (const page of plugin.pages) {
      if (
        !/^[a-z][a-z-]*$/.test(page.id) ||
        pages.has(page.id) ||
        !page.label.trim()
      )
        throw new Error("页面贡献无效或冲突");
      pages.set(page.id, Object.freeze({ ...page }));
      owners.set(page.id, plugin.id);
    }
  }
  if (hostRoutes.some((id) => !pages.has(id))) throw new Error("宿主入口缺失");
  const navigation = Object.freeze([...pages.values()]);
  return Object.freeze({
    navigation,
    slots: Object.freeze(slots),
    resolve: (id: Page) => pages.get(id),
    owner: (id: Page) => owners.get(id),
    readRoute(hash: string): AppRoute {
      const [path, search] = hash.replace(/^#\/?/, "").split("?");
      const extension = path.split("/");
      if (extension[0] === "extensions" && extension.length === 3) {
        try {
          const plugin = decodeURIComponent(extension[1]);
          const view = decodeURIComponent(extension[2]);
          if (
            /^[a-z0-9.-]{5,100}$/.test(plugin) &&
            /^[a-z0-9_-]{1,64}$/.test(view)
          )
            return {
              page: "plugins",
              extensionPlugin: plugin,
              extensionView: view,
            };
        } catch {
          /* Invalid deep links use the existing safe fallback. */
        }
      }
      const segments = path.split("/").filter(Boolean);
      const [segment = "", rawId, rawSubId] = segments;
      const params = new URLSearchParams(search);
      const view = params.get("view");
      const decodeSegment = (value?: string) => {
        if (!value) return undefined;
        try {
          return decodeURIComponent(value);
        } catch {
          return undefined;
        }
      };

      // Canonical route aliases for the unified supply layer:
      // - #/models -> providers (tab=models)
      // - #/models/providers/:id -> providers/:id
      // - #/models/:modelId -> providers/_model::modelId
      // - #/gateway -> model-services (tab=routes|lan|iam)
      // - #/gateway/routes/:id -> model-services/:id
      // - #/gateway/lan/:id -> lan-gateway/:id
      let page = segment === "quotas" ? "providers" : segment;
      let objectId = decodeSegment(rawId);
      let tab =
        segment === "quotas" ? "quotas" : (params.get("tab") ?? undefined);

      if (segment === "models") {
        page = "providers";
        if (rawId === "providers") {
          objectId = decodeSegment(rawSubId);
        } else if (rawId) {
          const decoded = decodeSegment(rawId);
          objectId = decoded ? `_model:${decoded}` : undefined;
        } else if (!tab) {
          tab = "models";
        }
      } else if (segment === "gateway") {
        if (rawId === "lan" && rawSubId) {
          page = "lan-gateway";
          objectId = decodeSegment(rawSubId);
        } else if (rawId === "routes") {
          page = "model-services";
          objectId = decodeSegment(rawSubId);
        } else {
          page = "model-services";
          objectId = decodeSegment(rawId);
        }
      } else if (segment === "lan-gateway" && !rawId) {
        page = pages.has("model-services") ? "model-services" : "lan-gateway";
        tab = "lan";
      }

      if (page === "tasks" && !pages.has(page)) {
        return { page: "plugins", deferredPlugin: page };
      }
      if (!pages.has(page as Page)) {
        return {
          page: pages.has("overview") ? "overview" : "plugins",
          defaultEntry: true,
        };
      }
      return {
        page: page as Page,
        objectId,
        agent: params.get("agent") ?? undefined,
        anchor: params.get("anchor") ?? undefined,
        from: params.get("from") ?? undefined,
        tab,
        days:
          (page === "mcp" ? params.get("window") : null) ??
          params.get("days") ??
          undefined,
        model: params.get("model") ?? undefined,
        project: params.get("project") ?? undefined,
        returnTo: params.get("returnTo") ?? undefined,
        scope: params.get("scope") ?? undefined,
        domainSource: params.get("source") ?? undefined,
        view:
          view === "context" || view === "requests" || view === "timeline"
            ? view
            : undefined,
      };
    },
  });
}
