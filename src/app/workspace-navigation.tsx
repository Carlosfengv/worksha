import type { ReactNode } from "react";
import {
  NavItem,
  NavItemContent,
  NavItemLabel,
  NavItemLeading,
  NavItemTrailing,
  NavItemTrigger,
} from "@/components/ui/nav-item";
import { useIcon, type IconName } from "@/lib/icon-context";
import { pageRegistry } from "./builtin-plugins";
import type { AppRoute } from "./plugin-registry";
import type { Page, Snapshot } from "./types";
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

export type CloseRequest = { keys: string[]; goHome?: boolean | Page };

export function NavigationLink({
  item,
  active,
  trailing,
}: {
  item: { id: string; label: string; icon?: IconName; href?: string };
  active: boolean;
  trailing?: ReactNode;
}) {
  const Icon = useIcon(item.icon ?? "file-text");
  return (
    <NavItem value={item.id} active={active}>
      <NavItemTrigger href={item.href ?? `#/${item.id}`} title={item.label}>
        {item.icon && (
          <NavItemLeading>
            <Icon size={16} />
          </NavItemLeading>
        )}
        <NavItemContent>
          <NavItemLabel>{item.label}</NavItemLabel>
        </NavItemContent>
        {trailing !== undefined && (
          <NavItemTrailing>{trailing}</NavItemTrailing>
        )}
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
