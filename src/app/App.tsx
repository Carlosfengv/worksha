import { countActiveAgents } from "@/features/agents/bundled-source";
import {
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
import { accountsResource } from "@/features/accounts/queries";
import { useSubscriptionRefresh } from "@/features/accounts/use-subscription-refresh";
import {
  builtinPluginResource,
  pluginDirectoryResource,
} from "@/features/plugins/queries";
import { pluginNavigation } from "@/features/plugins/navigation";
import {
  ExtensionSlotContext,
  platformEntry,
  usePlatformDirectory,
} from "@/features/plugins/platform-directory";
import { PlatformSlotContent } from "@/features/plugins/extension-slot";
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
import { Button } from "@/components/ui/button";
import { PageBody, PageContent, PageLayout } from "@/components/ui/page-layout";
import { IconProvider } from "@/lib/icon-context";
import { useAppTheme } from "@/shared/hooks/use-theme";
import { WorkspaceNavigationContext } from "@/shared/hooks/use-workspace-navigation";
import { DirtyLeaveDialog } from "./dirty-leave-dialog";
import { WorkspaceSidebar } from "./workspace-sidebar";
import {
  WorkspaceTitlebar,
  type TitlebarBreadcrumb,
} from "./workspace-titlebar";
import {
  collectionHash,
  createHistory,
  defaultHash,
  homeSections,
  initialNavigation,
  isDetailRoute,
  navigateState,
  normalizeHash,
  pushHistory,
  queryString,
  replaceHistory,
  sectionForPage,
  stepHistoryEntry,
  type NavigationHistory,
  type NavigationState,
} from "./router";
import { describeRoute } from "./workspace-navigation";
import "@/styles/app.css";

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

type PendingNavigation =
  | { kind: "href"; href: string; replace?: boolean; title?: string }
  | { kind: "history"; delta: -1 | 1 };

function Workspace() {
  const initialHash = normalizeHash(window.location.hash || defaultHash);
  const [nav, setNav] = useState<NavigationState>(() =>
    navigateState(
      initialNavigation(initialHash),
      initialHash,
      pageRegistry.readRoute(initialHash),
    ),
  );
  const navRef = useRef(nav);
  const [history, setHistory] = useState<NavigationHistory>(() =>
    createHistory(initialHash),
  );
  const historyRef = useRef(history);
  const [dirty, setDirty] = useState(false);
  const dirtyRef = useRef(false);
  const [pendingLeave, setPendingLeave] = useState<PendingNavigation | null>(
    null,
  );
  const [sidebarCollapsed, setSidebarCollapsed] = useState(false);
  const [pageRefresh, setPageRefresh] = useState(0);
  const [commandOpen, setCommandOpen] = useState(false);
  const { isDark, setTheme } = useAppTheme();
  const returnLink = useRef<{ home: string; href: string } | undefined>(
    undefined,
  );

  const { data, error, loading, refresh } = useSnapshot();
  const { data: appVersion } = useSharedRead(
    appVersionResource,
    isDesktopRuntime(),
  );
  const { data: sidebarAccounts, error: accountError } = useSharedRead(
    accountsResource,
    isDesktopRuntime() && Boolean(data),
  );
  useSubscriptionRefresh(accountError ? null : sidebarAccounts);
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
            plugin.activationEpoch === entry.epoch &&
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
          (plugin) =>
            plugin.id ===
            (page === "tasks" ? "builtin.workbench" : pageRegistry.owner(page)),
        )?.runtimeActive
      );
    },
    [builtin.data, builtin.error],
  );

  const updateDirty = useCallback((next: boolean) => {
    dirtyRef.current = next;
    setDirty(next);
  }, []);

  const commitHref = useCallback(
    (
      href: string,
      options?: { mode?: "push" | "replace" | "none"; title?: string },
    ) => {
      const normalized = normalizeHash(href);
      const route = pageRegistry.readRoute(normalized);
      const next = navigateState(
        navRef.current,
        normalized,
        route,
        options?.title,
      );
      if (next !== navRef.current) {
        navRef.current = next;
        setNav(next);
      }
      updateDirty(false);
      const mode = options?.mode ?? "push";
      if (mode !== "none") {
        if (mode === "replace") {
          if (window.location.hash !== normalized) {
            window.history.replaceState(null, "", normalized);
          }
          const nextHistory = replaceHistory(historyRef.current, normalized);
          historyRef.current = nextHistory;
          setHistory(nextHistory);
        } else {
          if (window.location.hash !== normalized) {
            window.history.pushState(null, "", normalized);
          }
          const nextHistory = pushHistory(historyRef.current, normalized);
          historyRef.current = nextHistory;
          setHistory(nextHistory);
        }
      }
    },
    [updateDirty],
  );

  const open = useCallback(
    (
      href: string,
      options?: { pin?: boolean; title?: string; replace?: boolean },
    ) => {
      const normalized = normalizeHash(href);
      if (normalized === navRef.current.hash) return;
      if (dirtyRef.current) {
        setPendingLeave({
          kind: "href",
          href: normalized,
          replace: options?.replace,
          title: options?.title,
        });
        return;
      }
      commitHref(normalized, {
        mode: options?.replace ? "replace" : "push",
        title: options?.title,
      });
    },
    [commitHref],
  );

  const executeStepHistory = useCallback(
    (delta: -1 | 1) => {
      const stepped = stepHistoryEntry(historyRef.current, delta);
      if (!stepped.target) return;
      historyRef.current = stepped.history;
      setHistory(stepped.history);
      if (window.location.hash !== stepped.target) {
        window.history.replaceState(null, "", stepped.target);
      }
      commitHref(stepped.target, { mode: "none" });
    },
    [commitHref],
  );

  const stepHistory = useCallback(
    (delta: -1 | 1) => {
      if (dirtyRef.current) {
        setPendingLeave({ kind: "history", delta });
        return;
      }
      executeStepHistory(delta);
    },
    [executeStepHistory],
  );

  useEffect(() => {
    const sync = () => {
      const currentHash = normalizeHash(window.location.hash || defaultHash);
      if (currentHash === navRef.current.hash) return;
      if (dirtyRef.current) {
        window.history.replaceState(null, "", navRef.current.hash);
        setPendingLeave({ kind: "href", href: currentHash });
        return;
      }
      const nextHistory = pushHistory(historyRef.current, currentHash);
      historyRef.current = nextHistory;
      setHistory(nextHistory);
      commitHref(currentHash, { mode: "none" });
    };
    window.addEventListener("hashchange", sync);
    return () => window.removeEventListener("hashchange", sync);
  }, [commitHref]);

  useEffect(() => {
    if (!builtin.data && !builtin.error) return;
    if (
      pageRegistry.readRoute(window.location.hash).defaultEntry &&
      !featureAvailable("overview")
    ) {
      commitHref("#/plugins", { mode: "replace" });
    }
  }, [builtin.data, builtin.error, commitHref, featureAvailable]);

  const route = useMemo(() => {
    const current = pageRegistry.readRoute(nav.hash);
    if (
      current.page === "model-services" &&
      current.tab === "lan" &&
      !current.objectId &&
      !featureAvailable("model-services") &&
      featureAvailable("lan-gateway")
    ) {
      return { ...current, page: "lan-gateway" as const };
    }
    return current;
  }, [nav.hash, featureAvailable]);
  const routeSearch = queryString(nav.hash);
  const detailView = isDetailRoute(route);
  const currentSection = sectionForPage(route.page);
  const showSidebar = !sidebarCollapsed;

  const navigate = useCallback(
    (page: Page) => {
      const target = pageRegistry.resolve(page);
      open(collectionHash(navRef.current, page, target?.defaultSearch));
    },
    [open],
  );

  const backToCollection = useCallback(
    (fallbackPage?: Page) => {
      const current = pageRegistry.resolve(route.page);
      const customReturn = current?.collectionReturnHref?.(route, routeSearch);
      if (customReturn) {
        open(customReturn);
        return;
      }
      const targetPage =
        fallbackPage ??
        (route.extensionPlugin
          ? extensionNavigation.find(
              (item) =>
                item.pluginId === route.extensionPlugin &&
                item.viewId === route.extensionView,
            )?.group === "supply"
            ? "agents"
            : "overview"
          : route.page === "lan-gateway"
            ? featureAvailable("model-services")
              ? "model-services"
              : "lan-gateway"
            : route.page);
      if (route.page === "lan-gateway" && targetPage === "model-services") {
        open("#/gateway?tab=lan");
        return;
      }
      const resolved = pageRegistry.resolve(targetPage);
      open(collectionHash(navRef.current, targetPage, resolved?.defaultSearch));
    },
    [extensionNavigation, featureAvailable, open, route, routeSearch],
  );

  const navigateFromLink = (event: MouseEvent) => {
    if (
      event.defaultPrevented ||
      event.button !== 0 ||
      event.altKey ||
      event.shiftKey ||
      event.metaKey ||
      event.ctrlKey ||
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
    const nextRoute = pageRegistry.readRoute(href);
    if (
      !detailView &&
      event.detail === 0 &&
      link?.hasAttribute("data-workspace-resource")
    ) {
      returnLink.current = { home: nav.hash, href: normalizeHash(href) };
    }
    event.preventDefault();
    event.stopPropagation();
    const title =
      link?.dataset.workspaceTitle || describeRoute(nextRoute, data);
    open(href, { title });
  };

  useLayoutEffect(() => {
    const pending = returnLink.current;
    if (detailView || !pending || pending.home !== nav.hash) return;
    const frame = window.requestAnimationFrame(() => {
      returnLink.current = undefined;
      const link = [
        ...document.querySelectorAll<HTMLAnchorElement>(
          "a[data-workspace-resource]",
        ),
      ].find(
        (element) =>
          normalizeHash(element.getAttribute("href") ?? "") === pending.href &&
          element.getClientRects().length > 0,
      );
      link?.focus({ preventScroll: true });
    });
    return () => window.cancelAnimationFrame(frame);
  }, [detailView, nav.hash]);

  const setTitle = useCallback((title: string) => {
    if (navRef.current.resourceTitle === title) return;
    const next = { ...navRef.current, resourceTitle: title };
    navRef.current = next;
    setNav(next);
  }, []);

  const renderPage = (activeRoute: AppRoute, hash: string) => {
    const current = pageRegistry.resolve(activeRoute.page);
    const { extensionPlugin, extensionView } = activeRoute;
    const platformView =
      extensionPlugin && extensionView
        ? platformEntry(platform, extensionPlugin, extensionView)
        : undefined;
    const context: PageContext = {
      route: activeRoute,
      routeSearch: queryString(hash),
      data,
      refresh,
      navigate,
      pageRefresh,
      featureAvailable,
    };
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
      ) : !extensionPlugin && featureAvailable(activeRoute.page) ? (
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
              content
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
        page === "requests" && !featureAvailable("requests")
          ? "mcp"
          : page === "model-services" && !featureAvailable("model-services")
            ? "lan-gateway"
            : page;
      const item = pageRegistry.resolve(target);
      if (!item || !featureAvailable(target)) return [];
      return [
        {
          id: page,
          label: item.label,
          icon: item.icon,
          href: collectionHash(nav, target, item.defaultSearch),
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
  const navCounts = useMemo<Partial<Record<string, number>>>(() => {
    if (!data) return {};
    const observedSessions = data.sessionSources.reduce(
      (sum, source) => sum + (source.sessionCount || 0),
      0,
    );
    const activeAgents = countActiveAgents(data.agents);
    const configuredProviders = data.providers.filter(
      (provider) => provider.configured,
    ).length;
    return {
      sessions: observedSessions,
      agents: activeAgents,
      providers: configuredProviders,
    };
  }, [data]);
  const iamEnabled = featureAvailable("iam");

  const activeExtension = route.extensionPlugin
    ? extensionNavigation.find(
        (item) =>
          item.pluginId === route.extensionPlugin &&
          item.viewId === route.extensionView,
      )
    : undefined;

  const detailOwnerPage: Page = activeExtension
    ? activeExtension.group === "supply"
      ? "agents"
      : "overview"
    : route.page === "lan-gateway" && featureAvailable("model-services")
      ? "model-services"
      : route.page;

  const detailTitle =
    activeExtension?.label ??
    nav.resourceTitle ??
    describeRoute(route, data) ??
    route.objectId ??
    pageRegistry.resolve(route.page)?.label ??
    "详情";

  const breadcrumb: TitlebarBreadcrumb | undefined = detailView
    ? {
        ownerLabel: pageRegistry.resolve(detailOwnerPage)?.label ?? "返回",
        title: detailTitle,
        dirty,
        onBack: () => backToCollection(),
      }
    : undefined;

  const currentSectionLabel =
    pageRegistry.resolve(
      featureAvailable(currentSection) ? currentSection : route.page,
    )?.label ?? "总览";

  const navigationValue = useMemo(
    () => ({
      open,
      close: (goHome = true) => {
        updateDirty(false);
        if (goHome) backToCollection();
      },
      dismiss: () => {
        backToCollection();
      },
      setTitle,
      setDirty: updateDirty,
    }),
    [backToCollection, open, setTitle, updateDirty],
  );

  return (
    <AgentDirectoryProvider products={data?.agents}>
      <ExtensionSlotContext.Provider
        value={{ builtin: builtinSlots, platform }}
      >
        <AppShell layout="stacked" className="h-dvh overflow-hidden">
          <WorkspaceTitlebar
            extensions={extensionNavigation}
            destinations={[
              ...homeNavigation.flatMap(({ items }) => items),
              ...systemLinks,
            ]}
            open={open}
            commandOpen={commandOpen}
            onCommandOpenChange={setCommandOpen}
            sidebarVisible={showSidebar}
            sidebarCollapsed={sidebarCollapsed}
            onToggleSidebar={() => setSidebarCollapsed((c) => !c)}
            canGoBack={history.index > 0}
            canGoForward={history.index < history.entries.length - 1}
            onStepHistory={stepHistory}
            iamEnabled={iamEnabled}
            currentSectionLabel={currentSectionLabel}
            breadcrumb={breadcrumb}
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
                <WorkspaceSidebar
                  homeNavigation={homeNavigation}
                  systemLinks={systemLinks}
                  activeExtensionId={activeExtension?.id}
                  currentSection={currentSection}
                  appVersion={appVersion ?? undefined}
                  activeBuiltinCount={activeBuiltinCount}
                  totalBuiltinCount={totalBuiltinCount}
                  navCounts={navCounts}
                  snapshot={data}
                  accounts={
                    accountError ? undefined : sidebarAccounts?.accounts
                  }
                  iamEnabled={iamEnabled}
                  status={status}
                  hasData={Boolean(data)}
                  hasError={Boolean(error)}
                  loading={loading}
                  isDark={isDark}
                  onOpen={open}
                  onOpenCommand={() => setCommandOpen(true)}
                  onNavigateFromLink={navigateFromLink}
                  onRefresh={() => {
                    setPageRefresh((n) => n + 1);
                    void refresh();
                  }}
                  onSetTheme={setTheme}
                />
              )}
              <PageContent
                key="content"
                className="workspace-stage shadow-floating-drop"
                onClickCapture={navigateFromLink}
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
                <WorkspaceNavigationContext.Provider value={navigationValue}>
                  {renderPage(route, nav.hash)}
                </WorkspaceNavigationContext.Provider>
              </PageContent>
            </PageLayout>
          </AppShellMain>
          <DirtyLeaveDialog
            open={pendingLeave !== null}
            onCancel={() => setPendingLeave(null)}
            onConfirm={() => {
              const action = pendingLeave;
              setPendingLeave(null);
              if (!action) return;
              updateDirty(false);
              if (action.kind === "history") {
                executeStepHistory(action.delta);
              } else {
                commitHref(action.href, {
                  mode: action.replace ? "replace" : "push",
                  title: action.title,
                });
              }
            }}
          />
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
