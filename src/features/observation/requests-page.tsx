import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import { useBackendReadEpoch } from "@/shared/hooks/use-backend-read-epoch";
import { backendReadEpoch } from "@/shared/lib/backend-recovery";
import { Button } from "@/components/ui/button";
import { PageActions, PageBody } from "@/components/ui/page-layout";
import {
  Accordion,
  AccordionItem,
  AccordionTrigger,
  AccordionContent,
} from "@/components/ui/accordion";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
} from "@/components/ui/select";
import { date } from "@/features/sessions/display";
import { ExtensionSlot } from "@/features/plugins/extension-slot";
import { PublishedSources } from "@/features/domain/published-sources";
import { observationApi } from "./api";
import { calendarRange, requestsViewHref } from "./request-display";
import type { RequestDashboard, RequestQuery } from "./request-types";
import type {
  InvocationKind,
  InvocationRange,
  InvocationSource,
} from "./invocation-log-data";
import { RequestToolbar } from "./components/request-toolbar";
import { RequestMetrics } from "./components/request-metrics";
import { RequestTrends } from "./components/request-trends";
import { RequestSources } from "./components/request-sources";
import { RequestHeatmap } from "./components/request-heatmap";
import { RequestDetail } from "./components/request-detail";
import { UnifiedInvocationLog } from "./components/unified-invocation-log";
import { InvocationHeader } from "./components/invocation-header";

function parseKind(value: string | null): "all" | InvocationKind {
  if (
    value === "model" ||
    value === "mcp" ||
    value === "skill" ||
    value === "tool"
  )
    return value;
  return "all";
}

function parseSource(value: string | null): InvocationSource {
  if (value === "native" || value === "gateway" || value === "linked")
    return value;
  return "unified";
}

function parseRange(value: string | null): InvocationRange {
  if (
    value === "today" ||
    value === "7" ||
    value === "30" ||
    value === "custom"
  )
    return value;
  return "all";
}

export function RequestsPage({
  selectedId,
  routeSearch = "",
  canReadSessionCalls = true,
  canReadMcp = true,
}: {
  selectedId?: string;
  routeSearch?: string;
  canReadSessionCalls?: boolean;
  canReadMcp?: boolean;
}) {
  const params = useMemo(() => new URLSearchParams(routeSearch), [routeSearch]);
  const trendsView = params.get("tab") === "trends";
  const range = params.get("range") ?? "today";
  const query = useMemo<RequestQuery>(() => {
    const q: RequestQuery = { source: "unified" };
    for (const key of [
      "source",
      "start",
      "end",
      "agent",
      "result",
      "provider",
      "model",
      "session",
      "project",
      "search",
      "client",
      "issue",
      "sort",
      "metric",
      "dimension",
      "currency",
      "snapshot",
      "cursor",
    ] as const) {
      const value = params.get(key);
      if (value) q[key] = value;
    }
    const scope = params.get("clientScope") ?? params.get("scope");
    if (scope === "lan" || scope === "local") q.clientScope = scope;
    q.descending = params.get("descending") !== "false";
    return q;
  }, [params]);
  const nativeView = query.source === "native";
  const unifiedView = query.source === "unified";
  const unit = unifiedView ? "观测记录" : nativeView ? "模型响应记录" : "请求";
  const bodyRef = useRef<HTMLDivElement>(null);
  const titleRef = useRef<HTMLHeadingElement>(null);
  const exporting = useRef(false);
  const epoch = useBackendReadEpoch(!selectedId && trendsView);
  const [interval, setIntervalSeconds] = useState("5");
  const [revision, setRevision] = useState(0);
  const [state, setState] = useState<{
    key: string;
    data: RequestDashboard | null;
    error: string | null;
    loading: boolean;
  }>({ key: "", data: null, error: null, loading: true });
  const [exportState, setExportState] = useState({
    running: false,
    message: "",
    error: false,
  });
  const key = JSON.stringify([query, range]);
  const data = state.key === key ? state.data : null;
  const error = state.key === key ? state.error : null;

  useLayoutEffect(() => {
    if (!selectedId) return;
    bodyRef.current?.scrollTo(0, 0);
    titleRef.current?.focus({ preventScroll: true });
  }, [selectedId]);

  const change = useCallback(
    (patch: Record<string, string | undefined>) => {
      const next = new URLSearchParams(params);
      next.delete("snapshot");
      next.delete("cursor");
      if (next.get("tab") === "calls" || next.get("tab") === "records")
        next.delete("tab");
      if ((patch.range ?? next.get("range")) !== "custom") {
        next.delete("start");
        next.delete("end");
      }
      for (const [k, v] of Object.entries(patch)) {
        if (v === undefined) next.delete(k);
        else next.set(k, v);
      }
      window.location.hash = next.size ? `/requests?${next}` : "/requests";
    },
    [params],
  );

  useEffect(() => {
    if (selectedId || !trendsView) return;
    let alive = true,
      running = false;
    const load = async () => {
      if (running) return;
      running = true;
      setState((old) => ({
        key,
        data: old.key === key ? old.data : null,
        error: null,
        loading: true,
      }));
      try {
        const bounds =
          query.snapshot || range === "custom" ? {} : calendarRange(range);
        const result = await observationApi.requestDashboard({
          ...query,
          ...bounds,
        });
        if (alive && epoch === backendReadEpoch())
          setState({ key, data: result, error: null, loading: false });
      } catch (reason) {
        if (alive && epoch === backendReadEpoch())
          setState((old) => ({
            key,
            data: old.key === key ? old.data : null,
            error: reason instanceof Error ? reason.message : String(reason),
            loading: false,
          }));
      } finally {
        running = false;
      }
    };
    if (range !== "custom" || (query.start && query.end)) void load();
    const timer =
      interval !== "0" && !query.snapshot
        ? window.setInterval(
            () => {
              if (!exporting.current && !document.hidden && document.hasFocus())
                void load();
            },
            Number(interval) * 1000,
          )
        : null;
    return () => {
      alive = false;
      if (timer) window.clearInterval(timer);
    };
  }, [key, query, range, revision, interval, selectedId, epoch, trendsView]);

  const refresh = () => {
    if (query.snapshot) change({});
    else setRevision((n) => n + 1);
  };

  if (selectedId)
    return (
      <PageBody ref={bodyRef} className="relative p-4 lg:p-6">
        <RequestDetail
          key={selectedId}
          id={selectedId}
          returnSearch={routeSearch}
          titleRef={titleRef}
          canReadSessionCalls={canReadSessionCalls}
        />
      </PageBody>
    );

  if (!trendsView) {
    return (
      <UnifiedInvocationLog
        kind={parseKind(params.get("kind"))}
        agent={query.agent}
        sessionId={query.session}
        sessionTitle={params.get("sessionTitle") ?? undefined}
        project={query.project}
        range={parseRange(params.get("range"))}
        start={query.start}
        end={query.end}
        result={query.result}
        provider={query.provider}
        model={query.model}
        issue={query.issue}
        client={query.client}
        clientScope={query.clientScope}
        search={query.search}
        initialSource={parseSource(params.get("source"))}
        onFilterChange={change}
        returnHref={requestsViewHref(routeSearch, "logs").slice(1)}
        canReadSessionCalls={canReadSessionCalls}
        canReadMcp={canReadMcp}
        onClearScope={() =>
          change({ session: undefined, sessionTitle: undefined })
        }
        renderHeader={(actions) => (
          <InvocationHeader
            active="logs"
            requestSearch={routeSearch}
            actions={actions}
          />
        )}
      />
    );
  }

  return (
    <>
      <InvocationHeader active="trends" requestSearch={routeSearch} />
      <PageBody
        ref={bodyRef}
        className="relative max-w-none space-y-2 px-4 py-2"
      >
        <RequestToolbar
          params={params}
          data={data}
          onChange={change}
          actions={
            <PageActions>
              <ExtensionSlot points={["requests.toolbar.actions"]} />
              <Select
                size="sm"
                value={interval}
                onValueChange={(v) => setIntervalSeconds(v ?? "5")}
              >
                <SelectTrigger aria-label="请求刷新间隔" contentSized />
                <SelectContent>
                  <SelectItem value="5">5 秒刷新</SelectItem>
                  <SelectItem value="15">15 秒刷新</SelectItem>
                  <SelectItem value="0">暂停刷新</SelectItem>
                </SelectContent>
              </Select>
              <Button
                variant="tertiary"
                size="sm"
                loading={state.key === key && state.loading}
                onClick={refresh}
              >
                刷新
              </Button>
              <Button
                variant="tertiary"
                size="sm"
                disabled={!data}
                loading={exportState.running}
                onClick={() => {
                  if (!data || exporting.current) return;
                  exporting.current = true;
                  setExportState({ running: true, message: "", error: false });
                  void observationApi
                    .exportRequests(data.snapshot)
                    .then((result) =>
                      setExportState({
                        running: false,
                        error: false,
                        message:
                          result.status === "saved"
                            ? `已导出 ${result.count} 条${unit}至 ${result.fileName}`
                            : "已取消导出",
                      }),
                    )
                    .catch((reason) =>
                      setExportState({
                        running: false,
                        error: true,
                        message:
                          reason instanceof Error
                            ? reason.message
                            : String(reason),
                      }),
                    )
                    .finally(() => {
                      exporting.current = false;
                    });
                }}
              >
                导出 CSV
              </Button>
            </PageActions>
          }
        />
        {exportState.message && (
          <p
            role={exportState.error ? "alert" : "status"}
            className="text-label"
          >
            {exportState.message}
          </p>
        )}
        {error && (
          <p role="alert" className="text-body">
            {data ? "数据更新失败，保留旧快照：" : "请求读取失败："}
            {error} 可点击刷新重试。
          </p>
        )}
        {range === "custom" && !(query.start && query.end) ? (
          <p className="text-body text-fg-muted">选择起止时间后应用筛选。</p>
        ) : !data && !error ? (
          <p role="status" className="text-body text-fg-muted">
            正在读取请求…
          </p>
        ) : data ? (
          <>
            <div className="flex flex-wrap items-center gap-x-3 gap-y-1 text-label text-fg-muted">
              <p>
                当前筛选 {data.total} 条 · 更新于 {date(data.asOf)}
              </p>
              {query.snapshot && <p>固定快照 · 刷新获取最新记录</p>}
              {!!data.missingTime && <p>{data.missingTime} 条记录的时间未知</p>}
              {(query.session || query.project) && (
                <>
                  <p aria-label="请求关联范围">
                    {query.session
                      ? `会话 ${query.session}`
                      : `项目 ${query.project}`}
                  </p>
                  <Button
                    size="sm"
                    variant="tertiary"
                    onClick={() =>
                      change({ session: undefined, project: undefined })
                    }
                  >
                    查看全部请求（移除关联范围）
                  </Button>
                </>
              )}
            </div>
            {data.sourceError && <p role="alert">{data.sourceError}</p>}
            <div className="space-y-6 pt-2">
              <RequestMetrics
                summary={data.summary}
                nativeView={nativeView}
                unifiedView={unifiedView}
                providerLabel={
                  query.provider
                    ? (data.providers.find(({ id }) => id === query.provider)
                        ?.label ?? query.provider)
                    : undefined
                }
                onResult={(result) => change({ result, tab: undefined })}
                onIssue={(issue) => change({ issue, tab: undefined })}
              />
              <RequestTrends
                data={data}
                onChange={change}
                onBucket={(start, end) =>
                  change({ range: "custom", start, end, tab: undefined })
                }
                onGroup={(id) => {
                  if (!id) return;
                  change({
                    [data.query.dimension ?? "agent"]: id,
                    tab: undefined,
                  });
                }}
              />
              <RequestHeatmap
                data={data}
                onDay={(start, end) =>
                  change({ range: "custom", start, end, tab: undefined })
                }
                onAllDates={() => change({ range: "all" })}
              />
            </div>
            <Accordion className="w-full" type="multiple">
              <AccordionItem value="coverage">
                <AccordionTrigger>记录范围与统计口径</AccordionTrigger>
                <AccordionContent>
                  <p className="text-label text-fg-muted">
                    已记录历史：{date(data.recordedStart)} 至{" "}
                    {date(data.recordedEnd)}
                    {data.summary.provisional
                      ? ` · ${data.summary.provisional} 条数据暂定`
                      : ""}
                  </p>
                  {!!data.missingTime && (
                    <p className="text-label text-fg-muted">
                      时间未知的记录仅纳入全部日期，不分配到趋势或热力图。
                    </p>
                  )}
                  <p className="text-label text-fg-muted">{data.coverage}</p>
                </AccordionContent>
              </AccordionItem>
            </Accordion>
          </>
        ) : null}
        <Accordion className="w-full">
          <AccordionItem value="sources">
            <AccordionTrigger>观测来源与覆盖范围</AccordionTrigger>
            <AccordionContent>
              <RequestSources
                source={query.source ?? "unified"}
                report={data?.sourceReport}
                onChange={(source) => change({ source })}
              />
              <PublishedSources mode="requests" productId={query.agent} />
            </AccordionContent>
          </AccordionItem>
        </Accordion>
      </PageBody>
    </>
  );
}
