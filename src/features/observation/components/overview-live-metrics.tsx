import { SegmentedBar } from "@/components/ui/chart-primitives";
import {
  MetricCard,
  type MetricChartContent,
} from "@/components/ui/metric-card";
import { useIcon } from "@/lib/icon-context";
import { compactNumber } from "@/shared/lib/format";
import { seconds, speed } from "../display";
import type { useCurrentActivities } from "./current-activities";

type CurrentActivityState = ReturnType<typeof useCurrentActivities>;

export function OverviewLiveMetrics({
  activity,
  ttftP50Ms,
  ttftP95Ms,
  todayCostText,
  todayCostUnknown = false,
  periodSamples,
  periodTokens,
  periodRangeLabel = "24h",
  trendSparkline,
  onOpenRequests,
  onOpenSessions,
  onOpenProviders,
}: {
  activity: CurrentActivityState;
  ttftP50Ms?: number | null;
  ttftP95Ms?: number | null;
  todayCostText?: string;
  todayCostUnknown?: boolean;
  periodSamples?: number | null;
  periodTokens?: number | null;
  periodRangeLabel?: string;
  trendSparkline?: number[];
  onOpenRequests: () => void;
  onOpenSessions?: () => void;
  onOpenProviders?: () => void;
}) {
  const Clock = useIcon("clock");
  const Pulse = useIcon("doc-motion");
  const Tokens = useIcon("doc-semantic-tokens");
  const CostIcon = useIcon("star");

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

  const activeTtfts = activeRows
    .map((row) =>
      row.reported ? (row.timing?.firstTokenMs ?? null) : (row.ttft ?? null),
    )
    .filter((v): v is number => v != null && Number.isFinite(v))
    .sort((a, b) => a - b);
  const medianActiveTtft =
    activeTtfts.length > 0
      ? (activeTtfts[Math.floor((activeTtfts.length - 1) / 2)] +
          activeTtfts[Math.floor(activeTtfts.length / 2)]) /
        2
      : state === "ready"
        ? (ttftP50Ms ?? null)
        : null;

  const activeRate = activeRows.reduce((sum, row) => {
    if (row.reported) {
      return sum + (row.timing?.runningTokensPerSecond ?? 0);
    }
    return sum + (row.speed ?? 0);
  }, 0);
  const hasRateSample =
    activeRate > 0 ||
    activeRows.some((row) =>
      row.reported
        ? row.timing?.runningTokensPerSecond != null
        : row.speed != null,
    );

  let turnInput = 0;
  let turnCached = 0;
  let turnOutput = 0;
  let turnTotal = 0;
  let hasTurnUsage = false;
  for (const row of activeRows) {
    if (row.reported) {
      const out = Number(row.timing?.outputTokens ?? 0);
      if (Number.isFinite(out) && out > 0) {
        turnOutput += out;
        turnTotal += out;
        hasTurnUsage = true;
      }
      continue;
    }
    const stats = row.statistics;
    const rawIn = stats.inputTokens ?? 0;
    const cached = stats.cachedInputTokens ?? 0;
    const uncached = Math.max(0, rawIn - cached);
    const out = stats.outputTokens ?? 0;
    const tot = stats.totalTokens ?? uncached + cached + out;
    if (tot > 0) {
      turnInput += uncached;
      turnCached += cached;
      turnOutput += out;
      turnTotal += tot;
      hasTurnUsage = true;
    }
  }

  const hasTtft = medianActiveTtft != null;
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
          value={
            periodSamples != null ? compactNumber(periodSamples) : activeCount
          }
          unit={periodSamples != null ? "次" : "个进行中"}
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
          leading={<Tokens size={14} className="text-fg-muted" />}
          className="self-stretch bg-card shadow-xs"
          value={periodTokens == null ? "—" : compactNumber(periodTokens)}
          unit={periodTokens == null ? undefined : "tok"}
          onClick={onOpenRequests}
          actionLabel="查看周期模型用量"
          footer={
            <p className="text-label text-fg-subtle">
              当前统计筛选下已报告的用量
            </p>
          }
        />

        <MetricCard
          label="首字延迟 (TTFT)"
          leading={<Clock size={14} className="text-fg-muted" />}
          className="self-stretch bg-card shadow-xs"
          tone={
            hasTtft && medianActiveTtft < 500
              ? "positive"
              : hasTtft && medianActiveTtft > 2500
                ? "warning"
                : "default"
          }
          value={
            hasTtft
              ? medianActiveTtft < 1000
                ? Math.round(medianActiveTtft)
                : seconds(medianActiveTtft)
              : "—"
          }
          unit={hasTtft ? (medianActiveTtft < 1000 ? "ms" : "秒") : undefined}
          meta={
            state === "ready" && ttftP95Ms != null
              ? `P95 ${seconds(ttftP95Ms)}s`
              : undefined
          }
          onClick={onOpenRequests}
          actionLabel="查看请求计时明细"
          footer={
            <p className="text-label text-fg-subtle">
              {activeTtfts.length > 0
                ? `基于 ${activeTtfts.length} 个进行中任务实测`
                : hasTtft
                  ? "近期成功请求 P50"
                  : "暂无首字延迟样本"}
            </p>
          }
        />

        <MetricCard
          label={hasRateSample ? "实时输出速率" : "本轮 Token 用量"}
          leading={<Tokens size={14} className="text-fg-muted" />}
          className="self-stretch bg-card shadow-xs"
          tone={hasRateSample && activeRate > 0 ? "positive" : "default"}
          value={
            hasRateSample
              ? speed(activeRate)
              : hasTurnUsage
                ? compactNumber(turnTotal)
                : "—"
          }
          unit={hasRateSample ? "tok/s" : hasTurnUsage ? "tok" : undefined}
          meta={
            hasTurnUsage && turnCached > 0 && turnInput + turnCached > 0
              ? `缓存 ${Math.round((turnCached / (turnInput + turnCached)) * 100)}%`
              : undefined
          }
          onClick={onOpenRequests}
          actionLabel="查看请求速率与 Token 构成"
          footer={
            hasTurnUsage ? (
              <div className="space-y-1.5">
                <SegmentedBar
                  mode="distribution"
                  className="h-1.5"
                  valueText={`入 ${compactNumber(turnInput)} · 缓 ${compactNumber(turnCached)} · 出 ${compactNumber(turnOutput)}`}
                  segments={[
                    { id: "in", label: "输入", value: turnInput },
                    { id: "cache", label: "缓存", value: turnCached },
                    { id: "out", label: "输出", value: turnOutput },
                  ]}
                />
                <p className="truncate font-mono text-label text-fg-subtle tabular-nums">
                  入 {compactNumber(turnInput)} · 缓 {compactNumber(turnCached)}{" "}
                  · 出 {compactNumber(turnOutput)}
                </p>
              </div>
            ) : (
              <p className="text-label text-fg-subtle">
                {hasRateSample
                  ? "已测进行中任务的输出吞吐"
                  : "暂无在途输出速率样本"}
              </p>
            )
          }
        />

        <MetricCard
          label="今日网关费用"
          leading={<CostIcon size={14} className="text-fg-muted" />}
          className="self-stretch bg-card shadow-xs"
          value={todayCostText ?? "未知"}
          state={todayCostUnknown ? "unavailable" : "ready"}
          statusMessage={
            todayCostUnknown ? "网关费用暂不可核实（未知不计零）" : undefined
          }
          onClick={onOpenProviders}
          actionLabel="查看模型费用与订阅账户"
          footer={
            <p className="text-label text-fg-subtle">
              仅统计经网关请求 · 官方订阅独立展示
            </p>
          }
        />
      </div>
    </section>
  );
}
