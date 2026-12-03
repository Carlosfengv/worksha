import {
  Activity,
  Suspense,
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type MouseEvent,
} from "react";
import { appApi } from "./api";
import { pageRegistry } from "./builtin-plugins";
import { useSharedRead } from "@/shared/hooks/use-shared-read";
import { isDesktopRuntime } from "@/shared/lib/desktop-command";
import { createReadResource } from "@/shared/lib/read-resource";
import {
  builtinPluginResource,
  pluginDirectoryResource,
} from "@/features/plugins/queries";
import {
  pluginNavigation,
  resolvePluginView,
} from "@/features/plugins/navigation";
import {
  ExtensionSlotContext,
  platformEntry,
  usePlatformDirectory,
} from "@/features/plugins/platform-directory";
import { PlatformSlotContent } from "@/features/plugins/extension-slot";
import {
  requestDetailReturnHref,
  requestsViewHref,
} from "@/features/observation/request-display";
import { useBackendReadEpoch } from "@/shared/hooks/use-backend-read-epoch";
import type { AppRoute, PageContext } from "./plugin-registry";
import { RenderBoundary, retryableLazy } from "./render-boundary";
import { AgentDirectoryProvider } from "@/shared/hooks/use-agent-directory";
import { BuiltinCompositionNotice } from "@/features/plugins/builtin-composition-notice";
import type { Page } from "./types";
import { useSnapshot } from "./use-snapshot";
import { IamSession } from "@/features/iam/session";
import {
  Alert,
  AlertAction,
  AlertDescription,
  AlertTitle,
} from "@/components/ui/alert";
import { AppShell, AppShellMain } from "@/components/ui/app-shell";
import {
  Breadcrumb,
  BreadcrumbItem,
  BreadcrumbLink,
  BreadcrumbList,
  BreadcrumbPage,
  BreadcrumbSeparator,
} from "@/components/ui/breadcrumb";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Kbd } from "@/components/ui/kbd";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogTitle,
} from "@/components/ui/dialog";
import { NavMenu } from "@/components/ui/nav-menu";
import {
  PageBody,
  PageContent,
  PageContentHeader,
  PageLayout,
  PageSidebar,
  PageTitle,
} from "@/components/ui/page-layout";
import { IconProvider, useIcon } from "@/lib/icon-context";
import { useAppTheme } from "@/shared/hooks/use-theme";
import { WorkspaceNavigationContext } from "@/shared/hooks/use-workspace-navigation";
import { IamAccountDock, WorkspaceTitlebar } from "./workspace-titlebar";
import {
  activeHash,
  closeTabs,
  homeHash,
  homeSections,
  initialWorkspace,
  openHome,
  pinTab,
  pruneUnavailableTabs,
  resourceTab,
  setTabDirty,
  type WorkspaceTabs,
} from "./workspace-tabs";
import "@/styles/app.css";

import {
  closeOnDelete,
  defaultHash,
  describeTab,
  NavigationLink,
  queryString,
  routeWorkspace,
  type CloseRequest,
} from "./workspace-navigation";

const ExtensionsPage = retryableLazy(() =>
  import("@/features/plugins/page").then(({ ExtensionsPage }) => ({
    default: ExtensionsPage,
  })),
);
const MemberWorkspace = retryableLazy(() =>
  import("@/features/iam/member-workspace").then(({ MemberWorkspace }) => ({
    default: MemberWorkspace,
  })),
);
const appVersionResource = createReadResource(() => appApi.version(), {
  interval: false,
});

function Workspace() {
  const [workspace, setWorkspace] = useState(() =>
    routeWorkspace(initialWorkspace, window.location.hash || defaultHash),
  );
  const stateRef = useRef(workspace);
  const [sidebarCollapsed, setSidebarCollapsed] = useState(false);
  const [navHistory, setNavHistory] = useState<{
    entries: string[];
    index: number;
  }>(() => ({
    entries: [window.location.hash || defaultHash],
    index: 0,
  }));
  const steppingHistory = useRef(false);
  const [pageRefresh, setPageRefresh] = useState(0);
  const [commandOpen, setCommandOpen] = useState(false);
  const { isDark, setTheme } = useAppTheme();
  const SearchIcon = useIcon("search");
  const RefreshIcon = useIcon("rotate-ccw");
  const SunIcon = useIcon("sun");
  const MoonIcon = useIcon("moon");
  const [closeRequest, setCloseRequest] = useState<CloseRequest | null>(null);
  const openDelay = useRef<number | undefined>(undefined);
  const returnLink = useRef<{ home: string; href: string } | undefined>(
    undefined,
  );
  const { data, error, loading, refresh } = useSnapshot();
  const { data: appVersion } = useSharedRead(
    appVersionResource,
    isDesktopRuntime(),
  );
  const builtin = useSharedRead(builtinPluginResource);
  const uploaded = useSharedRead(pluginDirectoryResource);
  const readEpoch = useBackendReadEpoch();
  const directory =
    !uploaded.error && uploaded.data?.readEpoch === readEpoch
      ? uploaded.data
      : undefined;
  const platformCatalog = usePlatformDirectory(directory);
  const platform = useMemo(
    () =>
      (platformCatalog.data?.items ?? []).filter((entry) =>
        directory?.items.some(
          (plugin) =>
            plugin.manifest.id === entry.pluginId &&
            plugin.digest === entry.digest &&
            plugin.enabled &&
            plugin.runtimeStatus === "active",
        ),
      ),
    [directory, platformCatalog.data],
  );
  const builtinSlots = useMemo(
    () =>
      pageRegistry.slots
        .filter(
          ({ owner }) =>
            !builtin.error &&
            builtin.data?.host.plugins.some(
              (plugin) => plugin.id === owner && plugin.runtimeActive,
            ),
        )
        .map(({ contribution }) => contribution),
    [builtin.data, builtin.error],
  );
  const extensionNavigation = useMemo(
    () => pluginNavigation(directory, platform),
    [directory, platform],
  );
  const activeTab = workspace.tabs.find(
    ({ tabKey }) => tabKey === workspace.activeTabKey,
  );
  const canToggleSidebar =
    !activeTab ||
    activeTab.kind === "plugins" ||
    activeTab.ownerPage === "settings";
  const showSidebar = canToggleSidebar && !sidebarCollapsed;
  const featureAvailable = useCallback(
    (page: Page) => {
      if (page === "plugins" || page === "settings") return true;
      if (page === "lan-gateway") {
        const owner = builtin.data?.host.plugins.find(
          (plugin) => plugin.id === "builtin.settings",
        );
        return owner?.runtimeActive ?? true;
      }
      return (
        !builtin.error &&
        !!builtin.data?.host.plugins.find(
          (plugin) => plugin.id === pageRegistry.owner(page),
        )?.runtimeActive
      );
    },
    [builtin.data, builtin.error],
  );
  const update = useCallback(
    (
      transition: (state: WorkspaceTabs) => WorkspaceTabs,
      historyMode: "push" | "replace" | "none" = "push",
    ) => {
      const before = stateRef.current;
      const next = transition(before);
      if (next === before) return;
      stateRef.current = next;
      setWorkspace(next);
      const hash = activeHash(next);
      if (historyMode !== "none" && window.location.hash !== hash) {
        if (historyMode === "replace") {
          window.history.replaceState(null, "", hash);
          setNavHistory((prev) => ({
            entries: prev.entries.map((item, i) =>
              i === prev.index ? hash : item,
            ),
            index: prev.index,
          }));
        } else {
          window.history.pushState(null, "", hash);
          if (!steppingHistory.current) {
            setNavHistory((prev) => {
              const sliced = prev.entries.slice(0, prev.index + 1);
              if (sliced[sliced.length - 1] === hash) return prev;
              const nextEntries = [...sliced, hash].slice(-48);
              return { entries: nextEntries, index: nextEntries.length - 1 };
            });
          }
        }
      }
    },
    [],
  );

  const stepHistory = useCallback((delta: -1 | 1) => {
    setNavHistory((prev) => {
      const nextIndex = prev.index + delta;
      const target = prev.entries[nextIndex];
      if (!target) return prev;
      steppingHistory.current = true;
      try {
        window.location.hash = target;
      } finally {
        window.setTimeout(() => {
          steppingHistory.current = false;
        }, 0);
      }
      return { ...prev, index: nextIndex };
    });
  }, []);

  const open = useCallback(
    (href: string, options?: { pin?: boolean; title?: string }) => {
      window.clearTimeout(openDelay.current);
      const hash = href.startsWith("#") ? href : `#${href}`;
      update((state) => routeWorkspace(state, hash, options));
    },
    [update],
  );
  const activate = useCallback(
    (key: string) => {
      window.clearTimeout(openDelay.current);
      update((state) =>
        key === "home" || state.tabs.some((tab) => tab.tabKey === key)
          ? { ...state, activeTabKey: key }
          : state,
      );
    },
    [update],
  );
  const requestClose = useCallback(
    (keys: string[], goHome?: CloseRequest["goHome"]) => {
      if (
        stateRef.current.tabs.some(
          (tab) => keys.includes(tab.tabKey) && tab.dirty,
        )
      ) {
        setCloseRequest({ keys, goHome });
      } else update((state) => closeTabs(state, keys, goHome));
    },
    [update],
  );

  useEffect(() => {
    const sync = () => {
      window.clearTimeout(openDelay.current);
      const currentHash = window.location.hash || defaultHash;
      if (!steppingHistory.current) {
        setNavHistory((prev) => {
          if (prev.entries[prev.index] === currentHash) return prev;
          const sliced = prev.entries.slice(0, prev.index + 1);
          const nextEntries = [...sliced, currentHash].slice(-48);
          return { entries: nextEntries, index: nextEntries.length - 1 };
        });
      }
      update((state) => routeWorkspace(state, currentHash), "none");
    };
    window.addEventListener("hashchange", sync);
    return () => {
      window.removeEventListener("hashchange", sync);
      window.clearTimeout(openDelay.current);
    };
  }, [update]);
  useEffect(() => {
    if (!builtin.data && !builtin.error) return;
    if (
      pageRegistry.readRoute(window.location.hash).defaultEntry &&
      !featureAvailable("overview")
    ) {
      update((state) => routeWorkspace(state, "#/plugins"), "replace");
    }
    update(
      (state) =>
        pruneUnavailableTabs(state, (tab) => {
          if (tab.kind !== "extension")
            return builtin.error ? true : featureAvailable(tab.ownerPage);
          const { extensionPlugin, extensionView } = pageRegistry.readRoute(
            tab.routeHash,
          );
          return (
            !directory ||
            !!platformEntry(platform, extensionPlugin!, extensionView!) ||
            (!platformCatalog.data &&
              !platformCatalog.error &&
              directory.items.some(
                (item) =>
                  item.manifest.id === extensionPlugin &&
                  item.enabled &&
                  item.manifest.capabilities.includes("ui.platform@1"),
              )) ||
            resolvePluginView(directory, extensionPlugin!, extensionView!)
              .reason === "ready"
          );
        }),
      "none",
    );
  }, [
    builtin.data,
    builtin.error,
    directory,
    platform,
    platformCatalog.data,
    platformCatalog.error,
    featureAvailable,
    update,
  ]);

  const navigate = (page: Page) =>
    open(page === "requests" ? "#/requests?tab=calls" : `#/${page}`);
  const navigateFromLink = (event: MouseEvent, doubleClick = false) => {
    if (
      event.defaultPrevented ||
      event.button !== 0 ||
      event.altKey ||
      event.shiftKey ||
      !(event.target instanceof Element)
    )
      return;
    const target = event.target;
    const link =
      target.closest<HTMLAnchorElement>("a[href]") ??
      (!target.closest(
        "button,input,select,textarea,[role=button],[role=switch],[data-workspace-row-preview]",
      )
        ? target
            .closest("tr")
            ?.querySelector<HTMLAnchorElement>("a[data-workspace-resource]")
        : null);
    const href = link?.getAttribute("href");
    if (
      !href ||
      !href.startsWith("#") ||
      link?.target ||
      link?.hasAttribute("download")
    )
      return;
    const route = pageRegistry.readRoute(href);
    if (route.defaultEntry || !resourceTab(route, href)) return;
    if (
      !activeTab &&
      event.detail === 0 &&
      link?.hasAttribute("data-workspace-resource")
    ) {
      returnLink.current = { home: homeHash(workspace), href };
    }
    event.preventDefault();
    event.stopPropagation();
    const title = link?.dataset.workspaceTitle || describeTab(route, data);
    const pin =
      doubleClick ||
      event.metaKey ||
      event.ctrlKey ||
      link?.hasAttribute("data-workspace-pin");
    window.clearTimeout(openDelay.current);
    if (pin || event.detail === 0 || !route.objectId)
      open(href, { pin: pin || undefined, title });
    else
      openDelay.current = window.setTimeout(() => open(href, { title }), 250);
  };

  const renderPage = (route: AppRoute, hash: string) => {
    const current = pageRegistry.resolve(route.page);
    const { extensionPlugin, extensionView } = route;
    const platformView =
      extensionPlugin && extensionView
        ? platformEntry(platform, extensionPlugin, extensionView)
        : undefined;
    const context: PageContext = {
      route,
      routeSearch: queryString(hash),
      data,
      refresh,
      navigate,
      pageRefresh,
      featureAvailable,
    };
    const requestSearch = route.page === "requests" ? context.routeSearch : "";
    const content =
      platformView && extensionView ? (
        <PlatformSlotContent
          key={`${platformView.digest}:${extensionView}`}
          plugin={platformView}
          id={extensionView}
        />
      ) : extensionPlugin && extensionView ? (
        <ExtensionsPage
          key={`${extensionPlugin}:${extensionView}`}
          pluginId={extensionPlugin}
          viewId={extensionView}
          providers={data?.providers ?? []}
          refreshSnapshot={refresh}
          directory={{
            data: directory ?? null,
            error: uploaded.error,
            loading:
              !directory &&
              !uploaded.error &&
              (uploaded.loading || !!uploaded.data),
          }}
          reloadDirectory={uploaded.invalidate}
        />
      ) : !extensionPlugin && featureAvailable(route.page) ? (
        current?.render(context)
      ) : undefined;
    return (
      <RenderBoundary resetKey={hash}>
        <Suspense
          fallback={
            <div role="status" className="p-4 text-body text-fg-muted">
              正在加载页面…
            </div>
          }
        >
          {content ? (
            !extensionPlugin && current?.ownsBody ? (
              <>
                {!route.objectId &&
                  route.tab !== "calls" &&
                  (route.page === "requests" || route.page === "mcp") && (
                    <PageContentHeader className="justify-start gap-x-4 px-4 py-1.5">
                      <PageTitle className="text-title font-medium">
                        请求与调用日志
                      </PageTitle>
                      <NavMenu
                        aria-label="请求与调用视图"
                        orientation="horizontal"
                        className="max-w-full overflow-x-auto"
                      >
                        {featureAvailable("requests") && (
                          <>
                            <NavigationLink
                              item={{
                                id: "records",
                                label: "模型请求",
                                href: requestsViewHref(
                                  requestSearch,
                                  "records",
                                ),
                              }}
                              active={
                                route.page === "requests" &&
                                !["trends", "calls"].includes(route.tab ?? "")
                              }
                            />
                            {featureAvailable("sessions") && (
                              <NavigationLink
                                item={{
                                  id: "calls",
                                  label: "会话调用",
                                  href: requestsViewHref(
                                    requestSearch,
                                    "calls",
                                  ),
                                }}
                                active={
                                  route.page === "requests" &&
                                  route.tab === "calls"
                                }
                              />
                            )}
                          </>
                        )}
                        {featureAvailable("mcp") && (
                          <NavigationLink
                            item={{
                              id: "mcp",
                              label: "MCP 工具目录",
                              href: "#/mcp",
                            }}
                            active={route.page === "mcp"}
                          />
                        )}
                        {featureAvailable("requests") && (
                          <NavigationLink
                            item={{
                              id: "trends",
                              label: "趋势与热力图",
                              href: requestsViewHref(requestSearch, "trends"),
                            }}
                            active={
                              route.page === "requests" &&
                              route.tab === "trends"
                            }
                          />
                        )}
                      </NavMenu>
                    </PageContentHeader>
                  )}
                {content}
              </>
            ) : (
              <PageBody className="relative max-w-none p-4">{content}</PageBody>
            )
          ) : (
            <PageBody className="p-4">
              <Alert>
                <AlertTitle>
                  {extensionPlugin && !directory && !uploaded.error
                    ? "正在读取插件状态"
                    : builtin.loading && !builtin.data
                      ? "正在读取插件状态"
                      : builtin.error || (uploaded.error && extensionPlugin)
                        ? "功能状态待核查"
                        : "此功能已停用或卸载"}
                </AlertTitle>
                <AlertDescription>
                  可以在插件中心检查依赖和恢复功能。历史数据和配置仍保留。
                </AlertDescription>
                <AlertAction>
                  <Button asChild variant="secondary">
                    <a href="#/plugins">打开插件中心</a>
                  </Button>
                </AlertAction>
              </Alert>
            </PageBody>
          )}
        </Suspense>
      </RenderBoundary>
    );
  };

  const collectionHash = homeHash(workspace);
  useLayoutEffect(() => {
    const pending = returnLink.current;
    if (activeTab || !pending || pending.home !== collectionHash) return;
    const frame = window.requestAnimationFrame(() => {
      returnLink.current = undefined;
      const link = [
        ...document.querySelectorAll<HTMLAnchorElement>(
          "a[data-workspace-resource]",
        ),
      ].find(
        (element) =>
          element.getAttribute("href") === pending.href &&
          element.getClientRects().length > 0,
      );
      link?.focus({ preventScroll: true });
    });
    return () => window.cancelAnimationFrame(frame);
  }, [activeTab, collectionHash]);
  const status =
    loading && !data
      ? "正在连接"
      : error
        ? "连接中断"
        : data
          ? "本地服务已连接"
          : "本地服务未连接";
  const homeNavigation = homeSections.map(([group, pages]) => ({
    group,
    items: pages.flatMap((page) => {
      const target =
        page === "requests" && !featureAvailable("requests") ? "mcp" : page;
      const item = pageRegistry.resolve(page);
      if (!item || !featureAvailable(target)) return [];
      return [
        {
          ...item,
          href:
            target === "requests"
              ? "#/requests?tab=calls"
              : page === "providers" &&
                  workspace.sectionSearch.providers === undefined
                ? "#/providers?tab=models"
                : homeHash(workspace, target),
        },
      ];
    }),
    extensions: extensionNavigation.filter(
      (item) => item.group === (group === "观测" ? "observation" : "supply"),
    ),
  }));
  const systemLinks = [
    {
      id: "plugins",
      label: "插件中心",
      icon: "square-library",
      href: "#/plugins",
    },
    { id: "settings", label: "系统设置", icon: "settings", href: "#/settings" },
  ] as const;
  const activeBuiltinCount = builtin.data?.host.plugins.filter(
    (plugin) => plugin.runtimeActive,
  ).length;
  const totalBuiltinCount = builtin.data?.host.plugins.length;
  const iamEnabled = featureAvailable("iam");
  const currentTitlebarLabel = activeTab
    ? activeTab.title
    : (pageRegistry.resolve(workspace.homeSection)?.label ?? "总览");

  return (
    <AgentDirectoryProvider products={data?.agents}>
      <ExtensionSlotContext.Provider
        value={{ builtin: builtinSlots, platform }}
      >
        <AppShell layout="stacked" className="h-dvh overflow-hidden">
          <WorkspaceTitlebar
            workspace={workspace}
            extensions={extensionNavigation}
            destinations={[
              ...homeNavigation.flatMap(({ items }) => items),
              ...systemLinks,
            ]}
            activate={activate}
            pin={(key) => update((state) => pinTab(state, key), "none")}
            close={requestClose}
            open={open}
            commandOpen={commandOpen}
            onCommandOpenChange={setCommandOpen}
            sidebarVisible={showSidebar}
            sidebarCollapsed={sidebarCollapsed}
            canToggleSidebar={canToggleSidebar}
            onToggleSidebar={() => setSidebarCollapsed((c) => !c)}
            canGoBack={navHistory.index > 0}
            canGoForward={navHistory.index < navHistory.entries.length - 1}
            onStepHistory={stepHistory}
            iamEnabled={iamEnabled}
            currentSectionLabel={currentTitlebarLabel}
          />
          <AppShellMain className="flex min-h-0 flex-col overflow-hidden bg-surface-base px-2.5 pb-2.5">
            <PageLayout
              size="full"
              gutter="none"
              data-workspace-layout
              className="overflow-hidden bg-transparent"
              style={
                showSidebar
                  ? { gridTemplateColumns: "auto minmax(0, 1fr)" }
                  : undefined
              }
            >
              {showSidebar && (
                <PageSidebar
                  key="sidebar"
                  width="220px"
                  aria-label="应用导航"
                  className="flex flex-col overflow-hidden rounded-none border-0 bg-transparent py-0.5 pr-2 max-lg:w-48 max-lg:border-0"
                >
                  <div className="mb-2 shrink-0">
                    <Button
                      variant="tertiary"
                      size="sm"
                      aria-label="搜索与切换标签"
                      leadingIcon={SearchIcon}
                      onClick={() => setCommandOpen(true)}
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
                              activeValue={
                                activeTab ? undefined : workspace.homeSection
                              }
                              aria-label={group}
                            >
                              {items.map((item) => (
                                <NavigationLink
                                  key={item.id}
                                  item={item}
                                  active={
                                    !activeTab &&
                                    workspace.homeSection === item.id
                                  }
                                />
                              ))}
                              {extensions.map((item) => (
                                <NavigationLink
                                  key={item.id}
                                  item={item}
                                  active={false}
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
                    <NavMenu
                      aria-label="系统入口"
                      activeValue={activeTab?.ownerPage}
                    >
                      {systemLinks.map((item) => (
                        <NavigationLink
                          key={item.id}
                          item={item}
                          active={activeTab?.ownerPage === item.id}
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
                    {iamEnabled && <IamAccountDock open={open} />}
                    <div className="flex items-center justify-between gap-1 border-t border-border-subtle pt-2">
                      <div className="flex min-w-0 items-center gap-1">
                        <Badge
                          variant="dot"
                          status={
                            error ? "warning" : data ? "success" : "neutral"
                          }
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
                          onClick={() => {
                            setPageRefresh((n) => n + 1);
                            void refresh();
                          }}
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
                          onClick={() => setTheme("dark")}
                        >
                          <MoonIcon aria-hidden="true" />
                        </Button>
                        <Button
                          variant={!isDark ? "secondary" : "ghost"}
                          size="xs"
                          iconOnly
                          aria-label="浅色模式"
                          aria-pressed={!isDark}
                          onClick={() => setTheme("light")}
                        >
                          <SunIcon aria-hidden="true" />
                        </Button>
                      </div>
                    </div>
                  </div>
                </PageSidebar>
              )}
              <PageContent
                key="content"
                className="workspace-stage shadow-floating-drop"
                onClickCapture={navigateFromLink}
                onDoubleClickCapture={(event) => navigateFromLink(event, true)}
              >
                {data?.agentDirectoryError && (
                  <Alert status="warning">
                    <AlertTitle>Agent 来源目录暂不可读取</AlertTitle>
                    <AlertDescription>
                      已有客户端的观测继续保留，请稍后重试。
                    </AlertDescription>
                  </Alert>
                )}
                <BuiltinCompositionNotice
                  composition={data?.builtinComposition}
                  className="px-3 pb-3"
                />
                {error && (
                  <Alert status="default">
                    <AlertTitle>
                      {data
                        ? "连接暂时中断，保留上次读取的配置"
                        : "本机数据尚未连接"}
                    </AlertTitle>
                    <AlertDescription>{error}</AlertDescription>
                    <AlertAction>
                      <Button
                        variant="secondary"
                        size="sm"
                        onClick={() => open("#/settings?tab=connection")}
                      >
                        查看连接诊断
                      </Button>
                    </AlertAction>
                  </Alert>
                )}
                <Activity mode={activeTab ? "hidden" : "visible"}>
                  <WorkspaceNavigationContext.Provider
                    value={{
                      open,
                      close: () => undefined,
                      dismiss: () => undefined,
                      setDirty: () => undefined,
                      setTitle: () => undefined,
                    }}
                  >
                    {renderPage(
                      pageRegistry.readRoute(collectionHash),
                      collectionHash,
                    )}
                  </WorkspaceNavigationContext.Provider>
                </Activity>
                {workspace.tabs.map((tab) => {
                  const route = pageRegistry.readRoute(tab.routeHash);
                  const extension = route.extensionPlugin
                    ? extensionNavigation.find(
                        (item) =>
                          item.pluginId === route.extensionPlugin &&
                          item.viewId === route.extensionView,
                      )
                    : undefined;
                  const routeName = describeTab(route, data);
                  const ownerPage = extension
                    ? extension.group === "supply"
                      ? "agents"
                      : "overview"
                    : tab.ownerPage;
                  const title =
                    extension?.label ??
                    (tab.title !== (route.objectId ?? route.page)
                      ? tab.title
                      : (routeName ?? tab.title));
                  const back = () =>
                    update((state) =>
                      ownerPage === "requests" && state.homePage !== "requests"
                        ? routeWorkspace(
                            state,
                            requestDetailReturnHref(queryString(tab.routeHash)),
                          )
                        : openHome(
                            state,
                            ["plugins", "settings", "iam"].includes(ownerPage)
                              ? undefined
                              : ownerPage,
                          ),
                    );
                  return (
                    <Activity
                      key={tab.tabKey}
                      mode={
                        activeTab?.tabKey === tab.tabKey ? "visible" : "hidden"
                      }
                    >
                      <WorkspaceNavigationContext.Provider
                        value={{
                          open,
                          close: (goHome = true) =>
                            update((state) =>
                              goHome
                                ? closeOnDelete(state, tab)
                                : closeTabs(state, [tab.tabKey]),
                            ),
                          dismiss: (returnToCollection) =>
                            requestClose(
                              [tab.tabKey],
                              returnToCollection ? ownerPage : undefined,
                            ),
                          setTitle: (title) =>
                            update((state) => {
                              if (
                                state.tabs.find(
                                  (item) => item.tabKey === tab.tabKey,
                                )?.title === title
                              )
                                return state;
                              return {
                                ...state,
                                tabs: state.tabs.map((item) =>
                                  item.tabKey === tab.tabKey
                                    ? { ...item, title }
                                    : item,
                                ),
                              };
                            }, "none"),
                          setDirty: (dirty) =>
                            update(
                              (state) => setTabDirty(state, tab.tabKey, dirty),
                              "none",
                            ),
                        }}
                      >
                        {tab.kind !== "plugins" &&
                          tab.ownerPage !== "settings" && (
                            <PageContentHeader className="px-4 py-2">
                              <Breadcrumb aria-label="资源位置">
                                <BreadcrumbList>
                                  <BreadcrumbItem>
                                    <BreadcrumbLink
                                      render={
                                        <button type="button" onClick={back} />
                                      }
                                    >
                                      ←{" "}
                                      {["plugins", "settings", "iam"].includes(
                                        ownerPage,
                                      )
                                        ? "Home"
                                        : pageRegistry.resolve(ownerPage)
                                            ?.label}
                                    </BreadcrumbLink>
                                  </BreadcrumbItem>
                                  <BreadcrumbSeparator />
                                  <BreadcrumbItem>
                                    <BreadcrumbPage>{title}</BreadcrumbPage>
                                  </BreadcrumbItem>
                                </BreadcrumbList>
                              </Breadcrumb>
                            </PageContentHeader>
                          )}
                        {renderPage(route, tab.routeHash)}
                      </WorkspaceNavigationContext.Provider>
                    </Activity>
                  );
                })}
              </PageContent>
            </PageLayout>
          </AppShellMain>
          <Dialog
            open={closeRequest !== null}
            onOpenChange={(visible) => {
              if (!visible) setCloseRequest(null);
            }}
          >
            <DialogContent>
              <DialogTitle>标签含有未保存修改</DialogTitle>
              <DialogDescription>
                关闭标签将丢弃其中尚未发布的变更。
              </DialogDescription>
              <DialogFooter>
                <Button
                  variant="secondary"
                  onClick={() => setCloseRequest(null)}
                >
                  继续编辑
                </Button>
                <Button
                  variant="destructive"
                  onClick={() => {
                    if (!closeRequest) return;
                    update((state) =>
                      closeTabs(state, closeRequest.keys, closeRequest.goHome),
                    );
                    setCloseRequest(null);
                  }}
                >
                  放弃未保存修改
                </Button>
              </DialogFooter>
            </DialogContent>
          </Dialog>
        </AppShell>
      </ExtensionSlotContext.Provider>
    </AgentDirectoryProvider>
  );
}

export default function App() {
  return (
    <RenderBoundary scope="application" resetKey="application">
      <IconProvider>
        <IamSession
          member={(account) => (
            <Suspense fallback={<p role="status">正在加载资源工作区…</p>}>
              <MemberWorkspace account={account} />
            </Suspense>
          )}
        >
          <Workspace />
        </IamSession>
      </IconProvider>
    </RenderBoundary>
  );
}
