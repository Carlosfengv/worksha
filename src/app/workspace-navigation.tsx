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
import type { Snapshot } from "./types";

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

export function describeRoute(
  route: AppRoute,
  data: Snapshot | null,
): string | undefined {
  const page = pageRegistry.resolve(route.page);
  const id = route.objectId;
  if (!id) return page?.label;
  return page?.describeResourceTab?.(id, data);
}
