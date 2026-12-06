import {
  NavItem,
  NavItemContent,
  NavItemLabel,
  NavItemTrigger,
} from "@/components/ui/nav-item";
import { NavMenu } from "@/components/ui/nav-menu";
import { PageContentHeader, PageTitle } from "@/components/ui/page-layout";
import { requestsViewHref } from "../request-display";

export function InvocationHeader({
  active,
  requestSearch = "",
  canReadRequests = true,
  canReadSessions = true,
  canReadMcp = true,
}: {
  active: "records" | "calls" | "mcp" | "trends";
  requestSearch?: string;
  canReadRequests?: boolean;
  canReadSessions?: boolean;
  canReadMcp?: boolean;
}) {
  const items = [
    ...(canReadRequests
      ? [
          {
            id: "records" as const,
            label: "模型请求",
            href: requestsViewHref(requestSearch, "records"),
          },
          ...(canReadSessions
            ? [
                {
                  id: "calls" as const,
                  label: "会话调用",
                  href: requestsViewHref(requestSearch, "calls"),
                },
              ]
            : []),
        ]
      : []),
    ...(canReadMcp
      ? [
          {
            id: "mcp" as const,
            label: "MCP 工具目录",
            href: "#/mcp",
          },
        ]
      : []),
    ...(canReadRequests
      ? [
          {
            id: "trends" as const,
            label: "趋势与热力图",
            href: requestsViewHref(requestSearch, "trends"),
          },
        ]
      : []),
  ];

  return (
    <PageContentHeader className="justify-start gap-x-4 px-4 py-1.5">
      <PageTitle className="text-title font-medium">请求与调用日志</PageTitle>
      <NavMenu
        aria-label="请求与调用视图"
        orientation="horizontal"
        className="max-w-full overflow-x-auto"
      >
        {items.map((item) => (
          <NavItem key={item.id} value={item.id} active={active === item.id}>
            <NavItemTrigger href={item.href} title={item.label}>
              <NavItemContent>
                <NavItemLabel>{item.label}</NavItemLabel>
              </NavItemContent>
            </NavItemTrigger>
          </NavItem>
        ))}
      </NavMenu>
    </PageContentHeader>
  );
}
