import { useCallback, useEffect, useState } from "react";
import { AppShellHeader } from "@/components/ui/app-shell";
import {
  Breadcrumb,
  BreadcrumbItem,
  BreadcrumbLink,
  BreadcrumbList,
  BreadcrumbPage,
  BreadcrumbSeparator,
} from "@/components/ui/breadcrumb";
import { Button } from "@/components/ui/button";
import {
  Command,
  CommandEmpty,
  CommandGroup,
  CommandInput,
  CommandItem,
  CommandList,
} from "@/components/ui/command";
import { Dialog, DialogContent, DialogTitle } from "@/components/ui/dialog";
import { Kbd } from "@/components/ui/kbd";
import { NavItemLeading } from "@/components/ui/nav-item";
import { SidebarAccountMenu } from "@/components/ui/sidebar-account-menu";
import {
  TopNav,
  TopNavActions,
  TopNavBrand,
  TopNavNavigation,
} from "@/components/ui/top-nav";
import { useIamAction } from "@/features/iam/actions";
import { useIam } from "@/features/iam/context";
import { useIcon, type IconName } from "@/lib/icon-context";

export type NavDestination = {
  id: string;
  href: string;
  label: string;
  icon: IconName;
};

export interface TitlebarBreadcrumb {
  ownerLabel: string;
  title: string;
  dirty?: boolean;
  onBack: () => void;
}

export function IamAccountDock({
  open,
  menuSide = "top",
  menuAlign = "start",
}: {
  open: (href: string) => void;
  menuSide?: "top" | "bottom";
  menuAlign?: "start" | "end";
}) {
  const { status, logout } = useIam();
  const action = useIamAction();

  if (!status?.enabled || !status.account) return null;

  return (
    <div className="min-w-0">
      <SidebarAccountMenu
        primary={status.account.displayName}
        description={status.account.username}
        menuSide={menuSide}
        menuAlign={menuAlign}
        sections={[
          {
            items: [
              {
                id: "plugins",
                label: "插件中心",
                onSelect: () => open("#/plugins"),
              },
              {
                id: "settings",
                label: "系统与账号设置",
                onSelect: () => open("#/settings"),
              },
            ],
          },
          {
            items: [
              {
                id: "logout",
                label: "退出登录",
                disabled: action.busy,
                onSelect: () =>
                  void action.run(async () => {
                    await logout?.();
                  }),
              },
            ],
          },
        ]}
      />
      {action.error && (
        <span role="alert" className="sr-only">
          {action.error}
        </span>
      )}
    </div>
  );
}

function isEditableElement(target: EventTarget | null) {
  return (
    target instanceof Element &&
    Boolean(
      target.closest(
        "input,textarea,select,[contenteditable]:not([contenteditable=false])",
      ),
    )
  );
}

export function WorkspaceTitlebar({
  extensions,
  destinations,
  open,
  commandOpen,
  onCommandOpenChange,
  sidebarVisible = true,
  sidebarCollapsed = false,
  onToggleSidebar,
  canGoBack = false,
  canGoForward = false,
  onStepHistory,
  iamEnabled = false,
  currentSectionLabel,
  breadcrumb,
}: {
  extensions: readonly NavDestination[];
  destinations: readonly NavDestination[];
  open: (href: string) => void;
  commandOpen?: boolean;
  onCommandOpenChange?: (open: boolean) => void;
  sidebarVisible?: boolean;
  sidebarCollapsed?: boolean;
  onToggleSidebar?: () => void;
  canGoBack?: boolean;
  canGoForward?: boolean;
  onStepHistory?: (delta: -1 | 1) => void;
  iamEnabled?: boolean;
  currentSectionLabel?: string;
  breadcrumb?: TitlebarBreadcrumb;
}) {
  const SidebarIcon = useIcon("doc-sidebar");
  const BackIcon = useIcon("chevron-left");
  const ForwardIcon = useIcon("chevron-right");
  const Search = useIcon("search");
  const [internalCommand, setInternalCommand] = useState(false);
  const command = commandOpen ?? internalCommand;
  const setCommand = useCallback(
    (next: boolean | ((prev: boolean) => boolean)) => {
      const resolved = typeof next === "function" ? next(command) : next;
      setInternalCommand(resolved);
      onCommandOpenChange?.(resolved);
    },
    [command, onCommandOpenChange],
  );

  useEffect(() => {
    const shortcut = (event: KeyboardEvent) => {
      if (
        !(event.metaKey || event.ctrlKey) ||
        event.altKey ||
        event.shiftKey ||
        event.defaultPrevented ||
        event.isComposing
      )
        return;
      const key = event.key.toLowerCase();
      if (key === "k") {
        event.preventDefault();
        setCommand((visible) => !visible);
      } else if (key === "b" && onToggleSidebar) {
        event.preventDefault();
        onToggleSidebar();
      } else if (key === "1") {
        event.preventDefault();
        open("#/overview");
      } else if (
        key === "[" &&
        canGoBack &&
        onStepHistory &&
        !isEditableElement(event.target)
      ) {
        event.preventDefault();
        onStepHistory(-1);
      } else if (
        key === "]" &&
        canGoForward &&
        onStepHistory &&
        !isEditableElement(event.target)
      ) {
        event.preventDefault();
        onStepHistory(1);
      }
    };
    window.addEventListener("keydown", shortcut);
    return () => window.removeEventListener("keydown", shortcut);
  }, [
    canGoBack,
    canGoForward,
    onStepHistory,
    onToggleSidebar,
    open,
    setCommand,
  ]);

  return (
    <AppShellHeader
      aria-label="窗口工具栏"
      className="shrink-0 bg-surface-base"
    >
      <TopNav navigationAlign="left" className="h-10 min-h-0 gap-0 px-2.5">
        <TopNavBrand
          className={
            sidebarVisible
              ? "h-full w-48 shrink-0 justify-between pr-2 pl-0 lg:w-55"
              : "h-full shrink-0 gap-1 pr-2 pl-0"
          }
        >
          <div data-tauri-drag-region className="h-full w-18 shrink-0" />
          <div className="flex items-center gap-0.5">
            {onToggleSidebar && (
              <Button
                variant="ghost"
                size="xs"
                iconOnly
                aria-label={sidebarCollapsed ? "展开导航栏" : "收起导航栏"}
                title="收起 / 展开导航栏 (⌘B)"
                onClick={onToggleSidebar}
              >
                <SidebarIcon aria-hidden="true" size={15} />
              </Button>
            )}
            {onStepHistory && (
              <>
                <Button
                  variant="ghost"
                  size="xs"
                  iconOnly
                  aria-label="后退"
                  title="后退 (⌘[)"
                  disabled={!canGoBack}
                  onClick={() => onStepHistory(-1)}
                >
                  <BackIcon aria-hidden="true" size={15} />
                </Button>
                <Button
                  variant="ghost"
                  size="xs"
                  iconOnly
                  aria-label="前进"
                  title="前进 (⌘])"
                  disabled={!canGoForward}
                  onClick={() => onStepHistory(1)}
                >
                  <ForwardIcon aria-hidden="true" size={15} />
                </Button>
              </>
            )}
          </div>
        </TopNavBrand>

        <TopNavNavigation className="gap-1.5">
          {breadcrumb ? (
            <Breadcrumb aria-label="资源位置" className="min-w-0">
              <BreadcrumbList className="flex-nowrap text-label">
                <BreadcrumbItem className="shrink-0">
                  <BreadcrumbLink
                    render={
                      <button
                        type="button"
                        className="cursor-pointer"
                        onClick={breadcrumb.onBack}
                      />
                    }
                  >
                    ← {breadcrumb.ownerLabel}
                  </BreadcrumbLink>
                </BreadcrumbItem>
                <BreadcrumbSeparator />
                <BreadcrumbItem className="min-w-0">
                  <BreadcrumbPage className="flex min-w-0 items-center gap-1.5 truncate">
                    {breadcrumb.dirty && (
                      <span
                        aria-label="有未保存变更"
                        className="shrink-0 text-fg-warning"
                      >
                        ●
                      </span>
                    )}
                    <span className="truncate">{breadcrumb.title}</span>
                  </BreadcrumbPage>
                </BreadcrumbItem>
              </BreadcrumbList>
            </Breadcrumb>
          ) : (
            <div className="flex shrink-0 items-center gap-1.5 text-label">
              <span className="flex items-center gap-1 font-semibold text-fg-default">
                <img
                  src="/worksha.svg"
                  alt=""
                  className="size-6"
                  draggable={false}
                />
                Worksha
              </span>
              <span className="text-border">/</span>
              <span className="text-fg-subtle">
                {currentSectionLabel ?? "总览"}
              </span>
            </div>
          )}
          <div
            data-tauri-drag-region
            aria-label="窗口拖拽区"
            className="h-full min-w-16 flex-1"
          />
        </TopNavNavigation>

        <TopNavActions className="px-0">
          {!sidebarVisible && (
            <>
              <Button
                variant="ghost"
                size="xs"
                leadingIcon={Search}
                aria-label="搜索与跳转"
                onClick={() => setCommand(true)}
              >
                <Kbd className="max-sm:hidden">⌘K</Kbd>
              </Button>
              {iamEnabled && (
                <div className="max-w-40">
                  <IamAccountDock
                    open={open}
                    menuSide="bottom"
                    menuAlign="end"
                  />
                </div>
              )}
            </>
          )}
        </TopNavActions>
      </TopNav>

      <Dialog open={command} onOpenChange={setCommand}>
        <DialogContent className="p-0">
          <DialogTitle className="sr-only">搜索或跳转</DialogTitle>
          <Command label="搜索或跳转">
            <CommandInput autoFocus placeholder="搜索页面或插件入口…" />
            <CommandList>
              <CommandEmpty>没有匹配的页面或入口</CommandEmpty>
              <CommandGroup heading="页面导航">
                {destinations.map((entry) => (
                  <CommandDestination
                    key={entry.id}
                    id={entry.href}
                    title={entry.label}
                    icon={entry.icon}
                    onSelect={() => {
                      open(entry.href);
                      setCommand(false);
                    }}
                  />
                ))}
              </CommandGroup>
              {extensions.length > 0 && (
                <CommandGroup heading="扩展视图">
                  {extensions.map((entry) => (
                    <CommandDestination
                      key={entry.id}
                      id={entry.href}
                      title={entry.label}
                      icon={entry.icon}
                      onSelect={() => {
                        open(entry.href);
                        setCommand(false);
                      }}
                    />
                  ))}
                </CommandGroup>
              )}
            </CommandList>
          </Command>
        </DialogContent>
      </Dialog>
    </AppShellHeader>
  );
}

function CommandDestination({
  id,
  title,
  icon,
  onSelect,
}: {
  id: string;
  title: string;
  icon: IconName;
  onSelect: () => void;
}) {
  const Icon = useIcon(icon);
  return (
    <CommandItem value={id} keywords={[title]} onSelect={onSelect}>
      <NavItemLeading>
        <Icon size={16} />
      </NavItemLeading>
      {title}
    </CommandItem>
  );
}
