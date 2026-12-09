import type { MouseEvent } from "react";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Kbd } from "@/components/ui/kbd";
import { NavMenu } from "@/components/ui/nav-menu";
import { PageSidebar } from "@/components/ui/page-layout";
import type { BillingAccount } from "@/features/accounts/types";
import { useIcon, type IconName } from "@/lib/icon-context";
import { SidebarQuotaCard } from "./sidebar-quota-card";
import type { Snapshot } from "./types";
import { NavigationLink } from "./workspace-navigation";
import { IamAccountDock } from "./workspace-titlebar";

export interface SidebarNavItem {
  id: string;
  label: string;
  icon?: IconName;
  href?: string;
}

export interface SidebarNavGroup {
  group: string;
  items: SidebarNavItem[];
  extensions: SidebarNavItem[];
}

export function WorkspaceSidebar({
  homeNavigation,
  systemLinks,
  activeExtensionId,
  currentSection,
  appVersion,
  activeBuiltinCount,
  totalBuiltinCount,
  navCounts,
  snapshot,
  accounts,
  iamEnabled,
  status,
  hasData,
  hasError,
  loading,
  isDark,
  onOpen,
  onOpenCommand,
  onNavigateFromLink,
  onRefresh,
  onSetTheme,
}: {
  homeNavigation: SidebarNavGroup[];
  systemLinks: readonly SidebarNavItem[];
  activeExtensionId?: string;
  currentSection: string;
  appVersion?: string;
  activeBuiltinCount?: number;
  totalBuiltinCount?: number;
  navCounts?: Partial<Record<string, number>>;
  snapshot?: Snapshot | null;
  accounts?: BillingAccount[];
  iamEnabled: boolean;
  status: string;
  hasData: boolean;
  hasError: boolean;
  loading: boolean;
  isDark: boolean;
  onOpen: (href: string) => void;
  onOpenCommand: () => void;
  onNavigateFromLink: (event: MouseEvent<HTMLElement>) => void;
  onRefresh: () => void;
  onSetTheme: (theme: "dark" | "light") => void;
}) {
  const SearchIcon = useIcon("search");
  const RefreshIcon = useIcon("rotate-ccw");
  const MoonIcon = useIcon("moon");
  const SunIcon = useIcon("sun");

  return (
    <PageSidebar
      key="sidebar"
      width="220px"
      aria-label="应用导航"
      className="flex flex-col overflow-hidden rounded-none border-0 bg-transparent py-0.5 pr-2 max-lg:w-48 max-lg:border-0"
      onClickCapture={onNavigateFromLink}
    >
      <div className="mb-2 shrink-0">
        <Button
          variant="tertiary"
          size="sm"
          aria-label="搜索或跳转"
          leadingIcon={SearchIcon}
          onClick={onOpenCommand}
          className="w-full justify-start bg-surface-floating"
          contentClassName="w-full"
          labelClassName="flex flex-1 items-center justify-between gap-2"
        >
          <span className="flex-1 truncate text-left text-fg-muted">
            搜索或跳转…
          </span>
          <Kbd className="shrink-0">⌘K</Kbd>
        </Button>
      </div>
      <div className="min-h-0 flex-1 overflow-y-auto">
        {homeNavigation.map(
          ({ group, items, extensions }) =>
            (items.length > 0 || extensions.length > 0) && (
              <section key={group} className="mb-3">
                <h2 className="px-2.5 py-1 text-label font-medium text-fg-subtle">
                  {group}
                </h2>
                <NavMenu
                  activeValue={activeExtensionId ?? currentSection}
                  aria-label={group}
                >
                  {items.map((item) => {
                    const count = navCounts?.[item.id];
                    return (
                      <NavigationLink
                        key={item.id}
                        item={item}
                        active={
                          !activeExtensionId && currentSection === item.id
                        }
                        trailing={
                          count !== undefined && count > 0 ? (
                            <span
                              aria-hidden="true"
                              className="font-mono text-label text-fg-subtle tabular-nums"
                            >
                              {count}
                            </span>
                          ) : undefined
                        }
                      />
                    );
                  })}
                  {extensions.map((item) => (
                    <NavigationLink
                      key={item.id}
                      item={item}
                      active={activeExtensionId === item.id}
                    />
                  ))}
                </NavMenu>
              </section>
            ),
        )}
      </div>
      {appVersion && (
        <p
          className="shrink-0 truncate px-2.5 pt-1 font-mono text-label text-fg-subtle select-text"
          title={`Local Agent v${appVersion}`}
        >
          v{appVersion}
        </p>
      )}
      <div className="mt-2 shrink-0 space-y-1.5 border-t border-border-subtle pt-2">
        <SidebarQuotaCard
          data={snapshot ?? null}
          accounts={accounts}
          onOpen={onOpen}
        />
        <NavMenu aria-label="系统入口" activeValue={currentSection}>
          {systemLinks.map((item) => (
            <NavigationLink
              key={item.id}
              item={item}
              active={currentSection === item.id}
              trailing={
                item.id === "plugins" &&
                activeBuiltinCount !== undefined &&
                totalBuiltinCount !== undefined ? (
                  <span className="font-mono text-label text-fg-subtle tabular-nums">
                    {activeBuiltinCount}/{totalBuiltinCount}
                  </span>
                ) : undefined
              }
            />
          ))}
        </NavMenu>
        {iamEnabled && <IamAccountDock open={onOpen} />}
        <div className="flex items-center justify-between gap-1 border-t border-border-subtle pt-2">
          <div className="flex min-w-0 items-center gap-1">
            <Badge
              variant="dot"
              status={hasError ? "warning" : hasData ? "success" : "neutral"}
              size="sm"
              role="status"
              title={status}
              className="truncate"
            >
              <span className="max-lg:hidden">{status}</span>
              <span className="lg:hidden">
                {status.replace(/^本地服务/, "")}
              </span>
            </Badge>
            <Button
              variant="ghost"
              size="xs"
              iconOnly
              aria-label="刷新本地状态"
              loading={loading}
              onClick={onRefresh}
            >
              <RefreshIcon aria-hidden="true" />
            </Button>
          </div>
          <div
            role="group"
            aria-label="深浅色外观"
            className="inline-flex shrink-0 items-center rounded-md border border-border bg-surface-base p-0.5"
          >
            <Button
              variant={isDark ? "secondary" : "ghost"}
              size="xs"
              iconOnly
              aria-label="深色模式"
              aria-pressed={isDark}
              onClick={() => onSetTheme("dark")}
            >
              <MoonIcon aria-hidden="true" />
            </Button>
            <Button
              variant={!isDark ? "secondary" : "ghost"}
              size="xs"
              iconOnly
              aria-label="浅色模式"
              aria-pressed={!isDark}
              onClick={() => onSetTheme("light")}
            >
              <SunIcon aria-hidden="true" />
            </Button>
          </div>
        </div>
      </div>
    </PageSidebar>
  );
}
