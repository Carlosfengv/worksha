import type { ReactNode } from "react";
import {
  NavItem,
  NavItemContent,
  NavItemLabel,
  NavItemTrigger,
} from "@/components/ui/nav-item";
import { NavMenu } from "@/components/ui/nav-menu";
import {
  PageActions,
  PageContentHeader,
  PageTitle,
} from "@/components/ui/page-layout";
import { requestsViewHref } from "../request-display";

export function InvocationHeader({
  active,
  requestSearch = "",
  actions,
}: {
  active: "logs" | "trends";
  requestSearch?: string;
  actions?: ReactNode;
}) {
  const items = [
    {
      id: "logs" as const,
      label: "调用日志",
      href: requestsViewHref(requestSearch, "logs"),
    },
    {
      id: "trends" as const,
      label: "趋势与热力图",
      href: requestsViewHref(requestSearch, "trends"),
    },
  ];

  return (
    <PageContentHeader className="gap-x-4 px-4 py-1.5">
      <div className="flex min-w-0 flex-wrap items-center gap-x-4 gap-y-1">
        <PageTitle className="text-title font-medium">请求与调用日志</PageTitle>
        <NavMenu
          aria-label="请求与调用视图"
          orientation="horizontal"
          variant="underline"
          activeValue={active}
          className="max-w-full overflow-x-auto"
        >
          {items.map((item) => (
            <NavItem key={item.id} value={item.id} active={active === item.id}>
              <NavItemTrigger
                href={item.href}
                title={item.label}
                className="h-control-md"
              >
                <NavItemContent>
                  <NavItemLabel>{item.label}</NavItemLabel>
                </NavItemContent>
              </NavItemTrigger>
            </NavItem>
          ))}
        </NavMenu>
      </div>
      {actions && <PageActions>{actions}</PageActions>}
    </PageContentHeader>
  );
}
