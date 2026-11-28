import {
  NavItem,
  NavItemContent,
  NavItemLabel,
  NavItemLeading,
  NavItemTrigger,
} from "@/components/ui/nav-item";
import { useIcon, type IconName } from "@/lib/icon-context";
import { pageRegistry } from "./builtin-plugins";
import type { AppRoute } from "./plugin-registry";
import type { Snapshot } from "./types";
import {
  closeTabs,
  openHome,
  openResource,
  resourceTab,
  type WorkspaceResourceTab,
  type WorkspaceTabs,
} from "./workspace-tabs";

export const queryString = (hash: string) => hash.split("?")[1] ?? "";
export const defaultHash = "#/overview";
export const closeOnDelete = (
  workspace: WorkspaceTabs,
  tab: WorkspaceResourceTab,
) => openHome(closeTabs(workspace, [tab.tabKey]), tab.ownerPage);

export type CloseRequest = { keys: string[]; goHome?: boolean };

export function NavigationLink({
  item,
  active,
}: {
  item: { id: string; label: string; icon: IconName; href?: string };
  active: boolean;
}) {
  const Icon = useIcon(item.icon);
  return (
    <NavItem value={item.id} active={active}>
      <NavItemTrigger href={item.href ?? `#/${item.id}`}>
        <NavItemLeading>
          <Icon size={18} />
        </NavItemLeading>
        <NavItemContent>
          <NavItemLabel>{item.label}</NavItemLabel>
        </NavItemContent>
      </NavItemTrigger>
    </NavItem>
  );
}

export function describeTab(
  route: AppRoute,
  data: Snapshot | null,
): string | undefined {
  const page = pageRegistry.resolve(route.page);
  const id = route.objectId;
  if (!id) return page?.label;
  return page?.describeResourceTab?.(id, data);
}

export function routeWorkspace(
  state: WorkspaceTabs,
  href: string,
  options?: { pin?: boolean; title?: string },
) {
  const route = pageRegistry.readRoute(href);
  const tab = resourceTab(route, href, options?.title);
  return tab
    ? openResource(state, tab, options?.pin ?? tab.pinned)
    : openHome(state, route.page, queryString(href));
}
