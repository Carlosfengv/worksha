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

export function OverviewLiveMetrics({
  activity,
  overview,
  error,
  periodNotice,
  periodUsage,
  periodRangeLabel = "24h",
  trendSparkline,
  onOpenRequests,
  onOpenSessions,
}: {
  activity: CurrentActivityState;
  overview: Overview | null;
  error: string | null;
  periodNotice: string | null;
  periodUsage?: CallAnalysis;
  periodRangeLabel?: string;
  trendSparkline?: number[];
  onOpenRequests: () => void;
  onOpenSessions?: () => void;
}) {
  const Pulse = useIcon("doc-motion");
  const Tokens = useIcon("doc-semantic-tokens");
  const periodSamples = periodUsage?.samples;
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

  const sparklineContent: MetricChartContent | undefined =
    trendSparkline && trendSparkline.length >= 24
      ? {
          type: "visualization",
          chart: "area",
          data: trendSparkline,
          accessibleLabel: "周期请求波动趋势",
        }
      : undefined;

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
      </div>

      <div className="grid min-w-0 grid-cols-1 gap-3 @md:grid-cols-2 @4xl:grid-cols-5">
        <MetricCard
          label={`${periodRangeLabel} 观测调用`}
          leading={<Pulse size={14} className="text-fg-muted" />}
          className="self-stretch bg-card shadow-xs"
          tone={activeCount > 0 ? "positive" : "default"}
          value={periodSamples != null ? compactNumber(periodSamples) : "—"}
          unit={periodSamples != null ? "次" : undefined}
          meta={activeCount > 0 ? `进行中 ${activeCount}` : "当前空闲"}
          content={sparklineContent}
          onClick={onOpenSessions ?? onOpenRequests}
          actionLabel="查看会话与任务列表"
          footer={
            <p className="text-label text-fg-subtle">
              {sourceSummary
                ? `实时在途：${sourceSummary}`
                : `已观测会话活动 ${activity.rows.length} 条`}
            </p>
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
