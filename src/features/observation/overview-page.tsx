import { TimeRangeFilter } from "@/shared/ui/time-range-filter";
import { timeBounds, timeRangeLabel } from "@/shared/lib/time-range";
import { sourceProvides } from "@/features/domain/published-sources";
import { overviewActivityResource } from "@/features/domain/queries";
import { useSharedQuery, useSharedRead } from "@/shared/hooks/use-shared-read";
import { createReadResource } from "@/shared/lib/read-resource";
import { isDesktopRuntime } from "@/shared/lib/desktop-command";
import { localConnectionsApi } from "@/features/agents/api";
import type { Page, Snapshot } from "@/app/types";
import { Button } from "@/components/ui/button";
import {
  Combobox,
  ComboboxContent,
  ComboboxEmpty,
  ComboboxInput,
  ComboboxItem,
  ComboboxList,
} from "@/components/ui/combobox";
import {
  PageActions,
  PageBody,
  PageContentHeader,
  PageTitle,
} from "@/components/ui/page-layout";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
} from "@/components/ui/select";
import { TabItem, Tabs, TabsList } from "@/components/ui/tabs";
import {
  CallAnalysisCharts,
  metricLabels,
} from "@/features/observation/components/call-analysis";
import { useOverview } from "@/features/observation/hooks/use-overview";
import type {
  OverviewLinkScope,
  OverviewQuery,
} from "@/features/observation/types";
import { collectorLabel, date } from "@/features/sessions/display";
import { useAgentDirectory } from "@/shared/hooks/use-agent-directory";
import { recordAgentKey } from "@/shared/types/agent";
import { ConnectionEmpty } from "@/shared/ui/connection-empty";
import { ExtensionSlot } from "@/features/plugins/extension-slot";
import { modelServicesResource } from "@/features/model-services/queries";
import { useIam } from "@/features/iam/context";
import { connectionView } from "@/features/agents/connection-display";
import { useIcon } from "@/lib/icon-context";
import { useMemo, useState } from "react";
import {
  AgentActivity,
  UnattributedActivities,
} from "./components/agent-activity";
import { ActivitySummary } from "./components/activity-summary";
import {
  CurrentActivities,
  useCurrentActivities,
} from "./components/current-activities";
import { OverviewAttention } from "./components/overview-attention";
import { LoopGuardAttention } from "./components/loop-guard-attention";
import { OverviewLiveMetrics } from "./components/overview-live-metrics";
import { CallTimeline } from "./components/call-timeline";
import { OverviewTopology } from "./components/overview-topology";
import { OverviewAgentDrawer } from "./components/overview-agent-drawer";
import { GROK_PLUGIN_ID } from "@/features/plugins/bundled-sources";
import { ProviderHealthPanel } from "./components/provider-health-panel";
import { activityWindowSeconds } from "./session-activities";

const budgetWarnings = createReadResource(localConnectionsApi.warnings);

export function OverviewPage({
  data,
  navigate,
  refresh,
  canManageModelServices = false,
}: {
  data: Snapshot | null;
  navigate: (page: Page) => void;
  refresh?: () => Promise<void>;
  canManageModelServices?: boolean;
}) {
  const { familyNames } = useAgentDirectory();
  const Arrow = useIcon("arrow-right");
  const [view, setView] = useState<"overview" | "topology" | "agents">(
    "overview",
  );
  const [selectedAgent, setAgent] = useState("all");
  const [linkScope, setLinkScope] = useState<OverviewLinkScope>("all");
  const [range, setRange] = useState("24");
  const bounds = timeBounds(range);
  const periodRangeLabel = bounds
    ? "所选时段"
    : Number(range) >= 72
      ? String(Number(range) / 24) + " 天"
      : `${range}h`;
  const [metric, setMetric] = useState<OverviewQuery["metric"]>("calls");
  const [provider, setProvider] = useState<string>();
  const [dimension, setDimension] =
    useState<OverviewQuery["dimension"]>("model");
  const [sourceOverride, setSourceOverride] = useState<{
    scope: OverviewLinkScope;
    value: OverviewQuery["source"];
  } | null>(null);
  const defaultSource: OverviewQuery["source"] =
    linkScope === "gateway"
      ? "gateway"
      : linkScope === "native"
        ? "native"
        : "unified";
  const source =
    sourceOverride?.scope === linkScope ? sourceOverride.value : defaultSource;
  const setSource = (value: OverviewQuery["source"]) =>
    setSourceOverride({ scope: linkScope, value });
  const [hoveredAgent, setHoveredAgent] = useState<string | null>(null);
  const [drawerAgentId, setDrawerAgentId] = useState<string | null>(null);
  const iam = useIam();
  const canConfigure =
    canManageModelServices && iam.status?.account?.role !== "member";
  const hasGatewayConfiguration = data?.agentConnections?.items.some(
    ({ mode, endpoint }) => mode === "gateway" && endpoint,
  );
  const serviceCatalog = useSharedRead(
    modelServicesResource,
    canConfigure &&
      isDesktopRuntime() &&
      ((Boolean(hasGatewayConfiguration) && linkScope !== "native") ||
        drawerAgentId !== null),
  );
  const catalog = serviceCatalog.error ? null : serviceCatalog.data;

  const warnings = useSharedRead(budgetWarnings, isDesktopRuntime());
  const budgetAlerts = new Set(
    warnings.data?.warnings
      .filter(
        (warning) => Date.parse(warning.createdAt) > Date.now() - 86_400_000,
      )
      .map((warning) => warning.bindingId),
  ).size;
  const agents = data?.agents ?? [];
  const directoryAgent = agents.find((item) => item.id === selectedAgent);
  const agent =
    directoryAgent || selectedAgent === "unknown" ? selectedAgent : "all";
  const sourceAgentSelected =
    Boolean(directoryAgent?.sourceId) &&
    directoryAgent?.pluginId !== GROK_PLUGIN_ID;
  const observation = useOverview({
    agent: agent === "all" || sourceAgentSelected ? undefined : agent,
    range: bounds ? 0 : Number(range),
    window: bounds ? range : undefined,
    metric,
    dimension,
    source,
    provider: sourceAgentSelected ? undefined : provider,
  });
  const openRequests = () => {
    if (!bounds) return navigate("requests");
    window.location.hash =
      "/requests?" +
      new URLSearchParams({
        range: "custom",
        ...bounds,
        source,
        ...(agent !== "all" ? { agent } : {}),
        ...(provider ? { provider } : {}),
      });
  };
  const eligibleSourceAgents = useMemo(
    () =>
      (data?.agents ?? []).filter(
        (item) =>
          sourceProvides(item, "activity") &&
          (agent === "all" || item.id === agent),
      ),
    [data?.agents, agent],
  );
  const sourceAgents = useMemo(
    () => eligibleSourceAgents.filter((item) => item.connected),
    [eligibleSourceAgents],
  );
  const sourceIds = [
    ...new Set(sourceAgents.flatMap((item) => item.sourceId ?? [])),
  ]
    .sort()
    .slice(0, 16);
  const published = useSharedQuery(
    overviewActivityResource,
    {
      scope: { kind: "external", sourceIds },
      rangeSeconds: activityWindowSeconds,
      productId: agent === "all" ? null : agent,
      sessionId: null,
      includeGateway: false,
      includeHistorical: true,
    },
    sourceIds.length > 0,
  );
  const publishedPage = published.error ? null : published.data;

  const overview = useMemo(
    () =>
      observation.data
        ? {
            ...observation.data,
            gatewayActivities: sourceAgentSelected
              ? observation.data.gatewayActivities.filter(
                  ({ request }) =>
                    recordAgentKey(request, data?.agents) === agent,
                )
              : observation.data.gatewayActivities,
            nativeActivities: observation.data.nativeActivities
              .filter(
                (activity) =>
                  !sourceAgentSelected &&
                  data?.sessionSources.some(
                    (source) =>
                      source.enabled &&
                      source.runtimeActive !== false &&
                      source.agentId === activity.agentId,
                  ),
              )
              .map((activity) =>
                data?.builtinComposition?.nativeActivityActive === false
                  ? { ...activity, stale: true }
                  : activity,
              ),
          }
        : null,
    [
      observation.data,
      agent,
      sourceAgentSelected,
      data?.agents,
      data?.sessionSources,
      data?.builtinComposition?.nativeActivityActive,
    ],
  );
  const nativeSources = overview?.analysis.nativeSources?.filter(
    (source) => agent === "all" || directoryAgent?.family === source.agentId,
  );
  const scopedOverview = useMemo(() => {
    if (linkScope !== "native" || !overview || !data) return overview;
    const subscribed = new Set(
      data.agents
        .filter(
          (item) =>
            !item.sourceId &&
            connectionView({
              agentId: item.configId,
              connections: data.agentConnections,
              now: Date.parse(overview.asOf),
            }).mode === "official_login",
        )
        .map(({ id }) => id),
    );
    return {
      ...overview,
      nativeActivities: overview.nativeActivities.filter((item) =>
        subscribed.has(recordAgentKey(item, data.agents)),
      ),
    };
  }, [data, linkScope, overview]);

  const activity = useCurrentActivities({
    data,
    overview: scopedOverview,
    filter: agent,
    scope: linkScope,
    error: observation.error,
    publishedPage,
    sourceAgents,
    sourceLoading: published.loading,
    sourceError: published.error,
  });
  const activityUpdatedAt = [overview?.asOf, publishedPage?.asOf]
    .filter((value): value is string => value != null)
    .sort()
    .at(-1);
  const drawerAgent = drawerAgentId
    ? data?.agents.find(({ id }) => id === drawerAgentId)
    : undefined;
  // A delayed activity heartbeat must not blank matching historical totals.
  // Keep the stale label and never carry figures across a query or read epoch.
  const analysisAge = overview
    ? activity.now - Date.parse(overview.analysis.asOf)
    : NaN;
  const recentPeriod =
    !sourceAgentSelected &&
    !observation.updating &&
    (!observation.error || observation.busy) &&
    overview &&
    analysisAge >= 0 &&
    analysisAge < 60_000 &&
    !(overview.analysis.nativeSourceError && overview.analysis.samples === 0);
  const periodNotice = sourceAgentSelected
    ? "此来源未提供周期用量"
    : observation.busy
      ? "正在更新历史统计…"
      : observation.error
        ? "周期用量读取失败"
        : observation.updating || !overview
          ? "正在读取周期用量…"
          : activity.overviewExpired
            ? "周期用量已过期"
            : overview.analysis.nativeSourceError &&
                overview.analysis.samples === 0
              ? "来源不完整，暂无可核实的用量"
              : null;
  const periodUsage =
    !periodNotice || recentPeriod ? overview?.analysis : undefined;

  return (
    <>
      <PageContentHeader className="px-3.5 py-2">
        <PageTitle id="activity-title">总览</PageTitle>
        <PageActions className="max-w-full">
          <Tabs
            value={range}
            onValueChange={setRange}
            variant="segment"
            color="default"
          >
            <TabsList aria-label="统计周期切换">
              <TabItem value="6" label="6h" />
              <TabItem value="12" label="12h" />
              <TabItem value="24" label="24h" />
              <TabItem value="72" label="3d" />
              <TabItem value="168" label="7d" />
              <TabItem value="720" label="30d" />
            </TabsList>
          </Tabs>
          <TimeRangeFilter
            label="自定义统计时间范围"
            value={range}
            onChange={setRange}
          />
          <Button
            variant="tertiary"
            size="sm"
            trailingIcon={Arrow}
            onClick={openRequests}
          >
            查看调用日志
          </Button>
          <Button
            variant="secondary"
            size="sm"
            onClick={() => navigate("agents")}
          >
            管理 Agents
          </Button>
        </PageActions>
      </PageContentHeader>

      <div className="flex min-h-0 min-w-0 flex-1 flex-col overflow-hidden xl:flex-row">
        <PageBody className="relative max-w-none space-y-3.5 p-3.5">
          <section
            className="@container space-y-3.5"
            aria-labelledby="activity-title"
          >
            <LoopGuardAttention />
            <OverviewAttention
              overview={overview}
              now={activity.now}
              error={observation.error}
              expired={activity.overviewExpired}
              nativeObservationPaused={
                activity.performance.nativeObservationPaused
              }
              publishedPage={publishedPage}
              sourceAgents={eligibleSourceAgents.filter(
                (item) =>
                  item.found &&
                  item.sourceState?.enabled !== false &&
                  item.sourceState?.runtimeActive !== false,
              )}
              sourceError={published.error}
            />
            {budgetAlerts > 0 && (
              <p role="status" className="text-label text-fg-muted">
                最近 24 小时有 {budgetAlerts} 个本机绑定触发预算预警。{" "}
                <a href="#/agents" className="underline">
                  查看绑定预算
                </a>
              </p>
            )}

            <div
              role="group"
              aria-label="活动筛选"
              className="flex min-w-0 flex-wrap items-center gap-2"
            >
              <Tabs
                value={view}
                onValueChange={(value) =>
                  setView(value as "overview" | "topology" | "agents")
                }
                variant="segment"
                color="default"
                className="min-w-0"
              >
                <TabsList aria-label="概览视图">
                  <TabItem value="overview" label="活动总览" />
                  <TabItem value="topology" label="分发拓扑" />
                  <TabItem value="agents" label="Agent 活动" />
                </TabsList>
              </Tabs>
              <Tabs
                value={linkScope}
                onValueChange={(value) =>
                  setLinkScope(value as OverviewLinkScope)
                }
                variant="segment"
                color="default"
                className="min-w-0"
              >
                <TabsList aria-label="总览链路范围">
                  <TabItem value="all" label="全部链路" />
                  <TabItem value="gateway" label="模型服务分发" />
                  <TabItem value="native" label="官方订阅直连" />
                </TabsList>
              </Tabs>
              <Select size="sm" value={agent} onValueChange={setAgent}>
                <SelectTrigger
                  aria-label="首页筛选 Agent"
                  contentSized
                  className="min-w-24 max-w-40"
                />
                <SelectContent>
                  <SelectItem value="all">全部 Agents</SelectItem>
                  {agents.map((a) => (
                    <SelectItem key={a.id} value={a.id}>
                      {a.name}
                    </SelectItem>
                  ))}
                  <SelectItem value="unknown">客户端来源未知</SelectItem>
                </SelectContent>
              </Select>
            </div>

            {view === "overview" && (
              <OverviewLiveMetrics
                activity={activity}
                overview={overview}
                error={observation.error}
                periodNotice={periodNotice}
                periodUsage={periodUsage}
                periodRangeLabel={periodRangeLabel}
                onOpenRequests={openRequests}
                onOpenSessions={() => navigate("sessions")}
              />
            )}

            {data ? (
              view === "topology" ? (
                <div className="space-y-3.5">
                  <ActivitySummary
                    {...activity.performance}
                    activeCount={
                      activity.rows.filter((row) => row.active).length
                    }
                    at={overview?.asOf}
                    gatewayReady={data.gatewayStatus === "ready"}
                    ttftP50={overview?.timings.ttftP50Ms}
                    ttftP95={overview?.timings.ttftP95Ms}
                  />
                  <OverviewTopology
                    data={data}
                    catalog={catalog}
                    catalogNotice={
                      linkScope !== "native" && serviceCatalog.error
                        ? "已配置的模型服务读取失败"
                        : linkScope !== "native" &&
                            serviceCatalog.loading &&
                            !catalog
                          ? "正在读取已配置的模型服务…"
                          : undefined
                    }
                    rows={activity.rows}
                    scope={linkScope}
                    agentFilter={agent}
                    now={activity.now}
                    gatewayActivities={overview?.gatewayActivities}
                    overviewExpired={activity.overviewExpired}
                    externalHoveredAgent={hoveredAgent}
                    selectedAgentId={drawerAgentId}
                    onSelectAgent={(id) =>
                      setDrawerAgentId((prev) => (prev === id ? null : id))
                    }
                    onManageAgents={() => navigate("agents")}
                    onOpenServices={() => navigate("model-services")}
                    onOpenProviders={() => navigate("providers")}
                  />
                  <CurrentActivities
                    activity={activity}
                    scope={linkScope}
                    onOpenSessions={() => navigate("sessions")}
                    onHoverAgent={setHoveredAgent}
                  />
                </div>
              ) : view === "agents" ? (
                <div
                  className={`grid items-start gap-4 ${agent === "all" ? "xl:grid-cols-3" : ""}`}
                >
                  {data.agents
                    .filter((a) => agent === "all" || a.id === agent)
                    .map((a) => (
                      <AgentActivity
                        key={a.id}
                        agent={a}
                        data={data}
                        overview={overview}
                        stale={
                          activity.overviewExpired || Boolean(observation.error)
                        }
                      />
                    ))}
                  <UnattributedActivities
                    overview={overview}
                    stale={
                      activity.overviewExpired || Boolean(observation.error)
                    }
                    filter={agent}
                  />
                </div>
              ) : (
                <>
                  <CallTimeline
                    overview={scopedOverview}
                    activity={activity}
                    scope={linkScope}
                    filter={agent}
                    publishedPage={publishedPage}
                    sourceAgents={sourceAgents}
                    authorization={JSON.stringify(
                      data.sessionSources
                        .map((source) => [
                          source.agentId,
                          source.authorizationRevision,
                          source.enabled,
                          source.runtimeActive,
                        ])
                        .sort(),
                    )}
                  />

                  {/* Band 2: Reference Screen #3 Hero Row — Multi-Series Trend Chart + Provider Health */}
                  <div
                    className={`grid min-w-0 gap-3.5 ${
                      !sourceAgentSelected
                        ? "xl:grid-cols-[minmax(0,1.65fr)_minmax(0,1fr)]"
                        : ""
                    }`}
                  >
                    {!sourceAgentSelected && (
                      <section
                        className="@container min-w-0 space-y-3 rounded-xl border border-border bg-card p-4"
                        aria-labelledby="analysis-title"
                        aria-busy={observation.updating}
                      >
                        <div className="flex flex-wrap items-center justify-between gap-2.5">
                          <h2
                            id="analysis-title"
                            className="text-title font-medium"
                          >
                            {periodRangeLabel} 模型调用趋势
                          </h2>
                          <div className="flex flex-wrap items-center gap-2">
                            <Tabs
                              value={metric}
                              onValueChange={(v) =>
                                setMetric(v as OverviewQuery["metric"])
                              }
                              color="default"
                              variant="segment"
                            >
                              <TabsList aria-label="分析指标">
                                {Object.entries(metricLabels).map(
                                  ([value, label]) => (
                                    <TabItem
                                      key={value}
                                      value={value}
                                      label={label}
                                    />
                                  ),
                                )}
                              </TabsList>
                            </Tabs>
                            <Select
                              size="sm"
                              value={source}
                              onValueChange={(v) =>
                                setSource(v as OverviewQuery["source"])
                              }
                            >
                              <SelectTrigger
                                aria-label="调用统计来源"
                                contentSized
                              />
                              <SelectContent>
                                <SelectItem value="unified">
                                  全部来源
                                </SelectItem>
                                <SelectItem value="native">
                                  原生响应记录
                                </SelectItem>
                                <SelectItem value="gateway">
                                  网关请求
                                </SelectItem>
                              </SelectContent>
                            </Select>
                            {(() => {
                              const items = [
                                { id: "", label: "全部供应商" },
                                ...(overview?.analysis.providerOptions ?? []),
                              ];
                              if (
                                provider &&
                                !items.some(({ id }) => id === provider)
                              )
                                items.push({ id: provider, label: provider });
                              return (
                                <div className="w-40 min-w-0">
                                  <Combobox<string>
                                    size="sm"
                                    items={items.map(({ id }) => id)}
                                    value={provider ?? ""}
                                    itemToStringLabel={(id) =>
                                      items.find((item) => item.id === id)
                                        ?.label ?? id
                                    }
                                    onValueChange={(id) =>
                                      setProvider(id || undefined)
                                    }
                                    limit={200}
                                  >
                                    <ComboboxInput
                                      aria-label="趋势供应商"
                                      placeholder="全部供应商"
                                      triggerAriaLabel="搜索供应商"
                                    />
                                    <ComboboxContent>
                                      <ComboboxEmpty>
                                        无匹配供应商
                                      </ComboboxEmpty>
                                      <ComboboxList>
                                        {(id: string) => (
                                          <ComboboxItem key={id} value={id}>
                                            {
                                              items.find(
                                                (item) => item.id === id,
                                              )?.label
                                            }
                                          </ComboboxItem>
                                        )}
                                      </ComboboxList>
                                    </ComboboxContent>
                                  </Combobox>
                                </div>
                              );
                            })()}
                            <Select
                              size="sm"
                              value={dimension}
                              onValueChange={(v) =>
                                setDimension(v as OverviewQuery["dimension"])
                              }
                            >
                              <SelectTrigger
                                aria-label="趋势分组"
                                contentSized
                              />
                              <SelectContent>
                                <SelectItem value="agent">按 Agent</SelectItem>
                                <SelectItem value="model">按模型</SelectItem>
                                <SelectItem value="provider">
                                  按 Provider
                                </SelectItem>
                              </SelectContent>
                            </Select>
                          </div>
                        </div>
                        {observation.updating && (
                          <p
                            className="text-label text-fg-subtle"
                            role="status"
                          >
                            {observation.error
                              ? "统计更新失败，保留上次结果"
                              : "正在更新统计，保留上次结果"}
                          </p>
                        )}
                        {overview ? (
                          <>
                            {overview.analysis.nativeSourceError && (
                              <p
                                role="status"
                                className="text-label text-fg-muted"
                              >
                                {overview.analysis.nativeSourceError}
                              </p>
                            )}
                            {Boolean(nativeSources?.length) && (
                              <div className="flex flex-wrap gap-x-4 gap-y-1 text-label text-fg-muted">
                                {nativeSources?.map((source) => (
                                  <span
                                    key={source.agentId}
                                    title={source.error ?? undefined}
                                  >
                                    {familyNames[source.agentId] ??
                                      source.agentId}{" "}
                                    · {collectorLabel(source.status)}
                                  </span>
                                ))}
                              </div>
                            )}
                            <CallAnalysisCharts analysis={overview.analysis} />
                          </>
                        ) : (
                          <ConnectionEmpty
                            title={
                              observation.error
                                ? "暂时无法读取分析"
                                : "正在读取调用分析"
                            }
                          />
                        )}
                      </section>
                    )}

                    {!sourceAgentSelected && (
                      <ProviderHealthPanel
                        providers={data.providers}
                        gatewayActivities={overview?.gatewayActivities}
                        nowMs={bounds ? Date.parse(bounds.end) : activity.now}
                        rangeHours={
                          bounds
                            ? (Date.parse(bounds.end) -
                                Date.parse(bounds.start)) /
                              3_600_000
                            : Number(range)
                        }
                        customLabel={bounds && timeRangeLabel(bounds)}
                        onOpenProviders={() => navigate("providers")}
                      />
                    )}
                  </div>

                  {/* Band 3: Full-Width Recent & Active Sessions Table */}
                  <CurrentActivities
                    activity={activity}
                    scope={linkScope}
                    onOpenSessions={() => navigate("sessions")}
                    onHoverAgent={setHoveredAgent}
                  />

                  <ExtensionSlot points={["overview.section"]} />
                </>
              )
            ) : (
              <ConnectionEmpty
                title="正在读取本机 Agent 和来源"
                action={refresh ? "重新读取" : undefined}
                onAction={() => void refresh?.()}
              />
            )}

            {activityUpdatedAt && (
              <p className="text-label text-fg-subtle">
                观测快照更新于 {date(activityUpdatedAt)}
              </p>
            )}
          </section>
        </PageBody>

        {data && drawerAgent && (
          <OverviewAgentDrawer
            agent={drawerAgent}
            data={data}
            canConfigure={canConfigure}
            catalog={catalog}
            now={activity.now}
            refresh={refresh}
            onClose={() => setDrawerAgentId(null)}
          />
        )}
      </div>
    </>
  );
}
