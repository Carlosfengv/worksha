import { useCallback, useEffect, useRef, useState } from "react";
import { AppShellHeader } from "@/components/ui/app-shell";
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
import {
  DropdownContent,
  DropdownMenu,
  DropdownTrigger,
} from "@/components/ui/dropdown";
import { Kbd } from "@/components/ui/kbd";
import { MenuItem } from "@/components/ui/menu-item";
import {
  NavItem,
  NavItemAction,
  NavItemContent,
  NavItemLabel,
  NavItemLeading,
  NavItemTrigger,
} from "@/components/ui/nav-item";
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
import { pageRegistry } from "./builtin-plugins";
import type { WorkspaceTabs } from "./workspace-tabs";

type Destination = { id: string; href: string; label: string; icon: IconName };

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

export function WorkspaceTitlebar({
  workspace,
  extensions,
  destinations,
  activate,
  pin,
  close,
  open,
  commandOpen,
  onCommandOpenChange,
  sidebarVisible = true,
  sidebarCollapsed = false,
  canToggleSidebar = true,
  onToggleSidebar,
  canGoBack = false,
  canGoForward = false,
  onStepHistory,
  iamEnabled = false,
  currentSectionLabel,
}: {
  workspace: WorkspaceTabs;
  extensions: readonly Destination[];
  destinations: readonly Destination[];
  activate: (key: string) => void;
  pin: (key: string) => void;
  close: (keys: string[], goHome?: boolean) => void;
  open: (href: string) => void;
  commandOpen?: boolean;
  onCommandOpenChange?: (open: boolean) => void;
  sidebarVisible?: boolean;
  sidebarCollapsed?: boolean;
  canToggleSidebar?: boolean;
  onToggleSidebar?: () => void;
  canGoBack?: boolean;
  canGoForward?: boolean;
  onStepHistory?: (delta: -1 | 1) => void;
  iamEnabled?: boolean;
  currentSectionLabel?: string;
}) {
  const Home = useIcon("home");
  const SidebarIcon = useIcon("doc-sidebar");
  const BackIcon = useIcon("chevron-left");
  const ForwardIcon = useIcon("chevron-right");
  const Pin = useIcon("pin");
  const Close = useIcon("x");
  const More = useIcon("ellipsis");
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
  const activeElement = useRef<HTMLElement>(null);
  const { activeTabKey } = workspace;
  const tabs = workspace.tabs.map((tab) => ({
    ...tab,
    title:
      extensions.find((entry) => entry.href === tab.routeHash)?.label ??
      tab.title,
  }));

  useEffect(() => {
    activeElement.current?.scrollIntoView({
      block: "nearest",
      inline: "nearest",
    });
  }, [activeTabKey]);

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
      } else if (key === "b" && canToggleSidebar && onToggleSidebar) {
        event.preventDefault();
        onToggleSidebar();
      } else if (key === "1") {
        event.preventDefault();
        activate("home");
      } else if (key === "w" && activeTabKey !== "home") {
        if (
          !event.metaKey &&
          event.target instanceof Element &&
          event.target.closest(
            "input,textarea,select,[contenteditable]:not([contenteditable=false])",
          )
        )
          return;
        event.preventDefault();
        close([activeTabKey]);
      }
    };
    window.addEventListener("keydown", shortcut);
    return () => window.removeEventListener("keydown", shortcut);
  }, [
    activate,
    activeTabKey,
    canToggleSidebar,
    close,
    onToggleSidebar,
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
            {canToggleSidebar && onToggleSidebar && (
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
                  title="后退"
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
                  title="前进"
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
          {tabs.length === 0 ? (
            <div className="flex shrink-0 items-center gap-1.5 text-label">
              <span className="font-medium text-fg-muted">Local Agent</span>
              <span className="text-border">/</span>
              <span className="text-fg-subtle">
                {currentSectionLabel ?? "总览"}
              </span>
            </div>
          ) : (
            <NavItem
              value="home"
              active={activeTabKey === "home"}
              className="w-max shrink-0"
            >
              <NavItemTrigger
                className="h-7 gap-1.5 px-2"
                render={<button type="button" />}
                onClick={() => activate("home")}
                aria-label="Home"
              >
                <NavItemLeading>
                  <Home size={14} />
                </NavItemLeading>
                <NavItemLabel>Home</NavItemLabel>
                <Kbd className="max-lg:hidden">⌘1</Kbd>
              </NavItemTrigger>
            </NavItem>
          )}
          <nav
            aria-label="工作区标签"
            className="flex min-w-0 items-center gap-1 overflow-x-auto [scrollbar-width:none]"
          >
            {tabs.map((tab) => (
              <NavItem
                key={tab.tabKey}
                value={tab.tabKey}
                active={tab.tabKey === activeTabKey}
                ref={tab.tabKey === activeTabKey ? activeElement : undefined}
                data-workspace-tab={tab.tabKey}
                data-pinned={tab.pinned}
                className="w-max max-w-56 shrink-0"
              >
                <NavItemTrigger
                  className="h-7"
                  render={<button type="button" />}
                  title={tab.title}
                  onClick={() => activate(tab.tabKey)}
                  onDoubleClick={() => pin(tab.tabKey)}
                >
                  {tab.dirty && (
                    <span aria-label="有未发布变更" className="text-fg-warning">
                      ●
                    </span>
                  )}
                  <NavItemContent>
                    <NavItemLabel className={tab.pinned ? undefined : "italic"}>
                      {tab.title}
                    </NavItemLabel>
                  </NavItemContent>
                </NavItemTrigger>
                {!tab.pinned && (
                  <NavItemAction
                    title="固定标签"
                    aria-label={`固定标签 ${tab.title}`}
                    onClick={() => pin(tab.tabKey)}
                  >
                    <Pin aria-hidden="true" />
                  </NavItemAction>
                )}
                <NavItemAction
                  title="关闭标签"
                  aria-label={`关闭标签 ${tab.title}`}
                  onClick={() => close([tab.tabKey])}
                >
                  <Close aria-hidden="true" />
                </NavItemAction>
              </NavItem>
            ))}
          </nav>
          {tabs.length > 0 && (
            <DropdownMenu>
              <DropdownTrigger
                render={
                  <Button
                    variant="ghost"
                    size="xs"
                    iconOnly
                    aria-label="标签操作"
                  >
                    <More aria-hidden="true" />
                  </Button>
                }
              />
              <DropdownContent>
                {activeTabKey !== "home" && tabs.length > 1 && (
                  <MenuItem
                    index={0}
                    label="关闭其他动态标签"
                    onSelect={() =>
                      close(
                        tabs
                          .filter(({ tabKey }) => tabKey !== activeTabKey)
                          .map(({ tabKey }) => tabKey),
                      )
                    }
                  />
                )}
                <MenuItem
                  index={1}
                  label="关闭全部动态标签并回 Home"
                  onSelect={() =>
                    close(
                      tabs.map(({ tabKey }) => tabKey),
                      true,
                    )
                  }
                />
                {tabs.map((tab, index) => (
                  <MenuItem
                    key={tab.tabKey}
                    index={index + 2}
                    label={tab.title}
                    onSelect={() => activate(tab.tabKey)}
                  />
                ))}
              </DropdownContent>
            </DropdownMenu>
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
                aria-label="搜索与切换标签"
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
            <CommandInput autoFocus placeholder="搜索页面、标签或插件入口…" />
            <CommandList>
              <CommandEmpty>没有匹配的页面或标签</CommandEmpty>
              <CommandGroup heading="工作区">
                <CommandTab
                  id="home"
                  title="Home"
                  icon="home"
                  onSelect={() => {
                    activate("home");
                    setCommand(false);
                  }}
                />
                {tabs.map((tab) => (
                  <CommandTab
                    key={tab.tabKey}
                    id={tab.tabKey}
                    title={tab.title}
                    page={tab.ownerPage}
                    onSelect={() => {
                      activate(tab.tabKey);
                      setCommand(false);
                    }}
                  />
                ))}
              </CommandGroup>
              <CommandGroup heading="跳转到">
                {[...destinations, ...extensions]
                  .filter(
                    (entry) =>
                      !tabs.some((tab) => tab.routeHash === entry.href),
                  )
                  .map((entry) => (
                    <CommandTab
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
            </CommandList>
          </Command>
        </DialogContent>
      </Dialog>
    </AppShellHeader>
  );
}

function CommandTab({
  id,
  title,
  page,
  icon,
  onSelect,
}: {
  id: string;
  title: string;
  page?: WorkspaceTabs["homePage"];
  icon?: IconName;
  onSelect: () => void;
}) {
  const item = page ? pageRegistry.resolve(page) : undefined;
  const Icon = useIcon(icon ?? item?.icon ?? "file-text");
  return (
    <CommandItem value={id} keywords={[title]} onSelect={onSelect}>
      <NavItemLeading>
        <Icon size={16} />
      </NavItemLeading>
      {title}
    </CommandItem>
  );
}
