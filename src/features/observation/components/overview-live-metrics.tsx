import { useMemo } from "react";
import {
  MetricCard,
  type MetricChartContent,
} from "@/components/ui/metric-card";
import { useIcon } from "@/lib/icon-context";
import { compactNumber } from "@/shared/lib/format";
import { formatCacheRatio } from "@/shared/lib/usage-metrics";
import { periodTokenFormatter } from "../display";
import type { CallAnalysis, Overview } from "../types";
import { OverviewGatewayCost } from "./overview-gateway-cost";
import { OverviewModelShare } from "./overview-model-share";
import type { useCurrentActivities } from "./current-activities";

type CurrentActivityState = ReturnType<typeof useCurrentActivities>;

function callDetailCount(value: number | null | undefined) {
  if (value == null) return "—";
  if (value < 1_000_000) return compactNumber(value);
  return value.toLocaleString("zh-CN", {
    notation: "compact",
    maximumSignificantDigits: 3,
  });
}

export function OverviewLiveMetrics({
  activity,
  overview,
  error,
  periodNotice,
  periodUsage,
  periodRangeLabel = "24h",
  onOpenRequests,
  onOpenSessions,
}: {
  activity: CurrentActivityState;
  overview: Overview | null;
  error: string | null;
  periodNotice: string | null;
  periodUsage?: CallAnalysis;
  periodRangeLabel?: string;
  onOpenRequests: () => void;
  onOpenSessions?: () => void;
}) {
  const Pulse = useIcon("doc-motion");
  const Tokens = useIcon("doc-semantic-tokens");
  const modelCalls = periodUsage?.samples;
  const mcpCalls = periodUsage?.mcpCalls;
  const observedCalls =
    modelCalls == null ? null : modelCalls + (mcpCalls ?? 0);
  const sparkline = useMemo<MetricChartContent | undefined>(() => {
    if (periodUsage?.query.metric !== "calls") return;
    const data = periodUsage.buckets.map((bucket) => bucket.value);
    if (
      data.length < 24 ||
      !data.every(
        (value): value is number => value != null && Number.isFinite(value),
      )
    )
      return;
    return {
      type: "visualization",
      chart: "area",
      data,
      accessibleLabel: "周期模型调用趋势",
    };
  }, [periodUsage]);
  const callDetails = [
    { label: "会话数", value: periodUsage?.sessionCount },
    { label: "模型调用", value: modelCalls },
    { label: "MCP 调用", value: mcpCalls },
  ];
  const denseCounts = callDetails.some(
    ({ value }) => (value ?? 0) >= 1_000_000,
  );
  const callSummary = [
    `观测调用 ${observedCalls?.toLocaleString("zh-CN") ?? "—"} 次`,
    ...callDetails.map(
      ({ label, value }) => `${label} ${value?.toLocaleString("zh-CN") ?? "—"}`,
    ),
    "会话按所选周期内有调用的已识别会话去重",
    mcpCalls == null
      ? "当前范围无法统计 MCP 调用，合计仅含模型调用"
      : "合计为模型调用与 MCP 调用之和",
    ...(sparkline ? ["折线图显示模型调用趋势"] : []),
  ];
  const periodTokens = periodUsage?.knownTokens;
  const cacheRatio = periodUsage?.cacheRatio;
  const hitRate =
    periodUsage?.knownCachedInputTokens != null &&
    cacheRatio != null &&
    cacheRatio >= 0 &&
    cacheRatio <= 1
      ? formatCacheRatio(cacheRatio)
      : null;
  const tokenDetails = [
    { label: "输入", value: periodUsage?.knownInputTokens },
    {
      label: "缓存命中",
      value: periodUsage?.knownCachedInputTokens,
      subset: true,
    },
    { label: "输出", value: periodUsage?.knownOutputTokens },
  ];
  const tokenCount = periodTokenFormatter([
    periodTokens,
    ...tokenDetails.map(({ value }) => value),
  ]);
  const tokenSummary = [
    { label: "总计", value: periodTokens },
    ...tokenDetails,
  ].map(
    ({ label, value, subset }) =>
      `${subset ? "其中" : ""}${label} ${value?.toLocaleString("zh-CN") ?? "—"}`,
  );
  if (hitRate) {
    tokenSummary.push(
      `缓存命中率 ${hitRate}（仅统计同时上报输入和缓存命中的调用）`,
    );
  }

  const state = activity.performance.state;
  const stateMessage =
    state === "error"
      ? "实时观测暂不可读取"
      : state === "stale"
        ? "实时快照已过期"
        : state === "loading"
          ? "正在读取实时活动…"
          : null;
  const activeRows = activity.rows.filter((row) => row.active);
  const activeCount = activeRows.length;
  const gatewayActive = activeRows.filter(
    (row) => !row.reported && row.source === "网关请求",
  ).length;
  const reportedActive = activeRows.filter((row) => row.reported).length;
  const nativeActive = activeCount - gatewayActive - reportedActive;
  const sources = [
    { id: "gateway", label: "网关", value: gatewayActive },
    { id: "native", label: "原生", value: nativeActive },
    { id: "reported", label: "上报", value: reportedActive },
  ].filter(({ value }) => value > 0);
  const sourceSummary = sources
    .map(({ label, value }) => `${label} ${value}`)
    .join(" · ");

  return (
    <section aria-label="实时核心指标" className="min-w-0 space-y-2">
      <div
        role="status"
        className="flex flex-wrap items-baseline gap-x-3 gap-y-1 text-label text-fg-muted"
      >
        {(state === "ready" || activeCount > 0) && (
          <span>
            <strong className="font-medium text-fg-default">
              进行中 · 已观测 {activeCount} 个
            </strong>
            {activity.coverageIncomplete && " · 部分来源未覆盖"}
          </span>
        )}
        {sourceSummary && <span>{sourceSummary}</span>}
        {stateMessage && <span>{stateMessage}</span>}
        {periodUsage && (activity.overviewExpired || error) && (
          <span>
            周期统计更新于{" "}
            {new Date(periodUsage.asOf).toLocaleTimeString("zh-CN")}
          </span>
        )}
      </div>

      <div className="grid min-w-0 grid-cols-1 gap-3 @md:grid-cols-2 @4xl:grid-cols-5">
        <MetricCard
          label={`${periodRangeLabel} 观测调用`}
          role="group"
          aria-label="周期观测调用"
          title={
            periodUsage ? callSummary.join("\n") : (periodNotice ?? undefined)
          }
          leading={<Pulse size={14} className="text-fg-muted" />}
          className="self-stretch bg-card shadow-xs @4xl:px-2 @5xl:px-3"
          tone={activeCount > 0 ? "positive" : "default"}
          value={observedCalls == null ? "—" : compactNumber(observedCalls)}
          unit={observedCalls == null ? undefined : "次"}
          meta={
            activeCount > 0
              ? `进行中 ${activeCount}`
              : state === "ready"
                ? "当前空闲"
                : undefined
          }
          content={sparkline}
          onClick={onOpenSessions ?? onOpenRequests}
          actionLabel="查看会话与任务列表"
          footer={
            <dl className="mt-1 flex justify-between gap-0.5 text-center whitespace-nowrap tabular-nums">
              {callDetails.map(({ label, value }) => (
                <div key={label}>
                  <dt className="text-fg-muted">{label}</dt>
                  <dd
                    className={`font-medium text-fg-default ${denseCounts ? "text-label" : "text-body"}`}
                  >
                    {callDetailCount(value)}
                  </dd>
                </div>
              ))}
            </dl>
          }
        />

        <MetricCard
          label={`${periodRangeLabel} 已知 Token`}
          role="group"
          aria-label="周期已知 Token"
          title={periodUsage && tokenSummary.join("\n")}
          leading={<Tokens size={14} className="text-fg-muted" />}
          className="self-stretch bg-card shadow-xs"
          value={tokenCount(periodTokens)}
          unit={periodTokens == null ? undefined : "tok"}
          onClick={onOpenRequests}
          actionLabel="查看周期模型用量"
          footer={
            <dl className="mt-2 space-y-1.5 tabular-nums">
              {tokenDetails.map(({ label, value, subset }) => (
                <div
                  key={label}
                  className={`flex items-baseline justify-between gap-1 ${subset ? "text-label text-fg-muted" : "text-body text-fg-default"}`}
                >
                  <dt className="shrink-0 text-fg-muted">
                    {subset && (
                      <span
                        className={
                          hitRate ? "@4xl:sr-only @6xl:not-sr-only" : undefined
                        }
                      >
                        其中
                      </span>
                    )}
                    {label}
                  </dt>
                  <dd className="flex flex-wrap items-baseline justify-end gap-x-1.5 font-medium">
                    <span>{tokenCount(value)}</span>{" "}
                    {subset && hitRate && (
                      <span className="text-fg-subtle">{hitRate}</span>
                    )}
                  </dd>
                </div>
              ))}
            </dl>
          }
        />

        <OverviewModelShare
          period={periodRangeLabel}
          analysis={periodUsage}
          notice={periodNotice}
        />
        <OverviewGatewayCost
          overview={overview}
          now={activity.now}
          expired={activity.overviewExpired}
          error={error}
        />
      </div>
    </section>
  );
}
