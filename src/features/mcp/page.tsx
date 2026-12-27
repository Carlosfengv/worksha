import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import type { SortingState } from "@tanstack/react-table";
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import { PageActions, PageBody, PageHeader } from "@/components/ui/page-layout";
import { TabItem, TabPanel, Tabs, TabsList } from "@/components/ui/tabs";
import { useIcon } from "@/lib/icon-context";
import { useWorkspaceNavigation } from "@/shared/hooks/use-workspace-navigation";
import { useAgentDirectory } from "@/shared/hooks/use-agent-directory";
import { useTablePagination } from "@/shared/hooks/use-table-pagination";
import { ConnectionEmpty } from "@/shared/ui/connection-empty";
import { date } from "@/features/sessions/display";
import { McpGroupsTable } from "./components/mcp-groups-table";
import { McpUsageComparison } from "./components/mcp-usage-comparison";
import { DirectoryFilters, NativeFilters } from "./components/mcp-filters";
import { McpPluginRecords } from "./components/mcp-plugin-records";
import { McpServiceDetail } from "./components/mcp-service-detail";
import {
  DirectoryEmpty,
  DirectorySummary,
  McpSources,
  UnverifiedToolsLink,
} from "./components/mcp-source-info";
import { Tokens } from "./components/mcp-token-summary";
import {
  defaultFilters,
  directoryRows,
  groupTitle,
  mcpHref,
} from "./directory";
import { useMcpSnapshot } from "./hooks/use-mcp-snapshot";
import type { McpPageProps } from "./plugin";
import type { McpFilters } from "./types";

export function McpPage({
  selectedId,
  initialAgent = "all",
  initialDays = "all",
  initialModel = "all",
  initialProject = "all",
  initialTool = "all",
  initialOutcome = "all",
  inactiveSources,
  refreshToken,
  sourceRevision,
}: McpPageProps) {
  const { agentNames, agentProducts } = useAgentDirectory();
  const { setTitle, open } = useWorkspaceNavigation();
  const Refresh = useIcon("rotate-ccw");
  const Back = useIcon("arrow-left");
  const filters = useMemo<McpFilters>(
    () => ({
      agent: initialAgent,
      days: initialDays,
      model: initialModel,
      project: initialProject,
      tool: initialTool,
      outcome: initialOutcome,
    }),
    [
      initialAgent,
      initialDays,
      initialModel,
      initialProject,
      initialTool,
      initialOutcome,
    ],
  );
  const { agent, project } = filters;
  const external = agentProducts.filter((p) => p.sourceId);
  const externalAgent = external.find((p) => p.id === agent);
  const [view, setView] = useState("services");
  const [search, setSearch] = useState("");
  const [filter, setFilter] = useState("all");
  const [sorting, setSorting] = useState<SortingState>([
    { id: "latest", desc: true },
  ]);
  const pluginView =
    !!externalAgent ||
    (!selectedId && external.length > 0 && view === "plugins");
  const tab = pluginView ? "plugins" : view === "analysis" ? view : "services";
  const {
    data,
    sources,
    progress,
    loading,
    error,
    more,
    loadMore,
    reload,
    epoch,
  } = useMcpSnapshot(
    !pluginView,
    selectedId,
    filters,
    refreshToken,
    sourceRevision,
    inactiveSources,
  );
  const selected = data?.groups.find((g) => g.id === data.selectedGroupId);
  const selectedTitle = selected && groupTitle(selected);
  const { initializing } = progress;
  const rows = useMemo(
    () =>
      data && !selectedId
        ? directoryRows(data, agentNames, search, filter)
        : [],
    [agentNames, data, filter, search, selectedId],
  );
  const services = useMemo(
    () => rows.filter((row) => row.identity === "server_name"),
    [rows],
  );
  const unverified = rows.find((row) => row.identity === "unattributed");
  const pagination = useTablePagination(services.length, 20);
  const body = useRef<HTMLDivElement>(null);
  const title = useRef<HTMLHeadingElement>(null);
  const previous = useRef<{
    id: string;
    top: number;
    filters: McpFilters;
    epoch: symbol;
  } | null>(null);
  useEffect(() => {
    if (selectedTitle && selectedId) setTitle(selectedTitle);
  }, [selectedTitle, selectedId, setTitle]);
  useLayoutEffect(() => {
    if (!selectedId) return;
    body.current?.scrollTo(0, 0);
    title.current?.focus({ preventScroll: true });
  }, [selectedId]);
  useLayoutEffect(() => {
    const position = previous.current;
    if (selectedId || !position || (!data && !error)) return;
    previous.current = null;
    if (position.epoch !== epoch || document.activeElement !== document.body)
      return;
    body.current?.scrollTo(0, position.top);
    const trigger = body.current?.querySelector<HTMLElement>(
      `[data-mcp-group="${CSS.escape(position.id)}"]`,
    );
    (trigger ?? title.current)?.focus({ preventScroll: true });
    trigger?.scrollIntoView({ block: "nearest", inline: "nearest" });
  }, [selectedId, data, error, epoch]);

  function firstPage() {
    pagination.onChange((old) => ({ ...old, pageIndex: 0 }));
  }
  function change(patch: Partial<McpFilters>) {
    if (!selectedId) firstPage();
    window.location.hash = mcpHref(selectedId, { ...filters, ...patch });
  }
  function reset() {
    setSearch("");
    setFilter("all");
    change(defaultFilters);
  }
  function changeTab(value: string) {
    setView(value);
    if (value !== "plugins" && externalAgent)
      window.location.hash = mcpHref(undefined, defaultFilters);
  }
  function remember(id: string) {
    previous.current = {
      id,
      top: body.current?.scrollTop ?? 0,
      filters,
      epoch,
    };
  }
  // The shell handles resource links in its capture phase, before a link's click.
  function rememberLink(target: EventTarget) {
    if (selectedId || !(target instanceof Element)) return;
    const id = target
      .closest("tr")
      ?.querySelector<HTMLElement>("[data-mcp-group]")?.dataset.mcpGroup;
    if (id) remember(id);
  }
  function openGroup(id: string) {
    remember(id);
    const row = rows.find((r) => r.id === id);
    const tool = row?.identity === "unattributed" && row.matchedTool;
    open(mcpHref(id, tool ? { ...filters, tool: tool.id } : filters), {
      title: row && groupTitle(row),
    });
  }
  function backToList() {
    const saved = previous.current;
    window.location.hash = mcpHref(
      undefined,
      saved?.epoch === epoch
        ? saved.filters
        : { ...defaultFilters, agent, days: filters.days },
    );
  }
  const filtered =
    filter !== "all" || Object.values(filters).some((v) => v !== "all");
  const notice = error ? (
    <Alert status="danger">
      <AlertTitle>MCP 数据读取未完成</AlertTitle>
      <AlertDescription>
        {error}
        {data ? " 当前显示上次读取的快照。" : ""}
      </AlertDescription>
      <div className="flex flex-wrap gap-2">
        <Button
          size="sm"
          variant="tertiary"
          disabled={loading}
          onClick={reload}
        >
          重试
        </Button>
        {project !== "all" && (
          <Button
            size="sm"
            variant="tertiary"
            onClick={() => change({ project: "all" })}
          >
            清除项目筛选
          </Button>
        )}
        {selectedId && filtered && (
          <Button size="sm" variant="ghost" onClick={reset}>
            重置筛选
          </Button>
        )}
      </div>
    </Alert>
  ) : loading && !data ? (
    <p role="status" className="py-4 text-body text-fg-muted">
      正在读取本机配置和会话中的工具调用…
    </p>
  ) : initializing ? (
    <div
      role="status"
      className="flex flex-wrap items-baseline gap-x-3 gap-y-1"
    >
      <span className="text-body font-medium">正在统计历史调用</span>
      <span className="text-label text-fg-muted tabular-nums">
        已检查 {progress.checked} / {progress.total} 个会话来源，完成后自动更新
      </span>
    </div>
  ) : null;

  return (
    <PageBody ref={body} className="relative p-4 lg:p-6">
      <section
        className="@container min-w-0 space-y-4"
        aria-label={selectedId ? "MCP 聚合详情" : "MCP 工作区"}
      >
        <PageHeader className="items-center px-0">
          <h2
            ref={title}
            tabIndex={-1}
            className="min-w-0 text-title font-medium wrap-anywhere"
          >
            {selectedId ? (selectedTitle ?? "MCP 服务详情") : "MCP 工具目录"}
          </h2>
          <PageActions>
            {selectedId && (
              <Button
                variant="tertiary"
                size="sm"
                leadingIcon={Back}
                onClick={backToList}
              >
                返回 MCP 列表
              </Button>
            )}
            {!pluginView && (
              <>
                {data && !selectedId && (
                  <span className="hidden text-label text-fg-muted @2xl:inline">
                    更新于 {date(data.asOf)}
                  </span>
                )}
                <Button
                  variant="tertiary"
                  size="sm"
                  leadingIcon={Refresh}
                  loading={loading}
                  disabled={loading}
                  onClick={reload}
                >
                  重新读取 MCP 配置
                </Button>
              </>
            )}
          </PageActions>
        </PageHeader>
        {selectedId && !pluginView ? (
          <>
            <div className="flex flex-wrap items-center gap-2">
              <NativeFilters filters={filters} change={change} />
            </div>
            {notice}
            {data &&
              (selected ? (
                <McpServiceDetail
                  data={data}
                  group={selected}
                  filters={filters}
                  change={change}
                  initializing={initializing}
                  loading={loading}
                  more={more}
                  loadMore={loadMore}
                />
              ) : initializing ? null : (
                <ConnectionEmpty
                  title="当前范围内没有该 MCP"
                  action="查看全部服务"
                  onAction={backToList}
                />
              ))}
          </>
        ) : (
          <Tabs
            value={tab}
            onValueChange={changeTab}
            variant="underline"
            color="default"
          >
            <TabsList aria-label="MCP 视图">
              <TabItem value="services" label="服务目录" />
              <TabItem value="analysis" label="调用分析" />
              {external.length > 0 && (
                <TabItem value="plugins" label="插件记录" />
              )}
            </TabsList>
            {!pluginView && (
              <div className="space-y-3 pt-3">
                <DirectoryFilters
                  filters={filters}
                  change={change}
                  search={search}
                  setSearch={(value) => {
                    firstPage();
                    setSearch(value);
                  }}
                  filter={filter}
                  setFilter={(value) => {
                    firstPage();
                    setFilter(value);
                  }}
                  reset={reset}
                />
                {notice}
                {data && !initializing && !rows.length && (
                  <DirectoryEmpty
                    sources={sources}
                    search={search}
                    filtered={filtered}
                    clear={() => setSearch("")}
                    hasPlugins={external.length > 0}
                    openPlugins={() => changeTab("plugins")}
                  />
                )}
              </div>
            )}
            <TabPanel
              value="services"
              className="space-y-3 pt-3"
              onPointerDownCapture={(event) => rememberLink(event.target)}
              onKeyDownCapture={(event) => {
                if (event.key === "Enter") rememberLink(event.target);
              }}
            >
              {!!rows.length && !initializing && (
                <DirectorySummary
                  rows={services}
                  sources={sources}
                  unverified={unverified}
                  onOpen={openGroup}
                />
              )}
              {!!services.length && (
                <>
                  <McpGroupsTable
                    rows={services}
                    initializing={initializing}
                    filters={filters}
                    onOpen={openGroup}
                    pagination={pagination}
                    sorting={sorting}
                    onSort={(value) => {
                      firstPage();
                      setSorting(value);
                    }}
                  />
                  <p className="text-label text-fg-muted">
                    同名服务合并显示。工具来自已授权会话，不代表服务当前在线或支持的全部工具。
                  </p>
                </>
              )}
            </TabPanel>
            <TabPanel value="analysis" className="space-y-4 pt-3">
              {!initializing && unverified && (
                <UnverifiedToolsLink group={unverified} onOpen={openGroup} />
              )}
              {data && !initializing && services.length > 0 && (
                <>
                  <McpUsageComparison rows={services} onOpen={openGroup} />
                  {!search.trim() && filter === "all" && (
                    <div className="flex flex-wrap items-baseline gap-3 text-body">
                      <span className="text-label text-fg-muted">
                        关联模型 Token · 已去重
                      </span>
                      <Tokens group={data.usageSummary} />
                    </div>
                  )}
                </>
              )}
            </TabPanel>
            {external.length > 0 && (
              <TabPanel value="plugins" className="pt-3">
                {pluginView && (
                  <McpPluginRecords
                    products={external}
                    initialAgent={externalAgent?.id}
                  />
                )}
              </TabPanel>
            )}
          </Tabs>
        )}
        {data && !pluginView && <McpSources data={data} sources={sources} />}
      </section>
    </PageBody>
  );
}
