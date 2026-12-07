import { SegmentedBar } from "@/components/ui/chart-primitives";
import { MetricCard } from "@/components/ui/metric-card";
import { useIcon } from "@/lib/icon-context";
import { compactNumber } from "@/shared/lib/format";
import { seconds, speed } from "../display";
import type { useCurrentActivities } from "./current-activities";

type CurrentActivityState = ReturnType<typeof useCurrentActivities>;

export function OverviewLiveMetrics({
  activity,
  ttftP50Ms,
  ttftP95Ms,
  onOpenRequests,
}: {
  activity: CurrentActivityState;
  ttftP50Ms?: number | null;
  ttftP95Ms?: number | null;
  onOpenRequests: () => void;
}) {
  const Clock = useIcon("clock");
  const Pulse = useIcon("doc-motion");
  const Tokens = useIcon("doc-semantic-tokens");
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
  const missingMetrics = [
    !hasTtft && "首字延迟",
    !hasRateSample && "输出速率",
    !hasTurnUsage && "本轮 Token",
  ].filter(Boolean);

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
        {!stateMessage && missingMetrics.length > 0 && (
          <span>暂无{missingMetrics.join("、")}样本</span>
        )}
      </div>
      {(hasTtft || hasRateSample || hasTurnUsage) && (
        <div className="grid min-w-0 grid-cols-1 gap-2.5 @md:grid-cols-2 @4xl:grid-cols-3">
          {hasTtft && (
            <MetricCard
              label="首字延迟 (TTFT)"
              leading={<Clock size={14} className="text-fg-muted" />}
              className="self-stretch bg-surface-floating shadow-xs"
              tone={medianActiveTtft < 500 ? "positive" : "default"}
              value={
                medianActiveTtft < 1000
                  ? Math.round(medianActiveTtft)
                  : seconds(medianActiveTtft)
              }
              unit={medianActiveTtft < 1000 ? "ms" : "秒"}
              meta={
                state === "ready" && ttftP95Ms != null
                  ? `P95 ${seconds(ttftP95Ms)} 秒`
                  : undefined
              }
              onClick={onOpenRequests}
              actionLabel="查看请求计时明细"
              footer={
                <p className="text-label text-fg-subtle">
                  {activeTtfts.length > 0
                    ? `基于 ${activeTtfts.length} 个进行中任务实测`
                    : "近期成功请求 P50"}
                </p>
              }
            />
          )}

          {hasRateSample && (
            <MetricCard
              label="输出速率"
              leading={<Pulse size={14} className="text-fg-muted" />}
              className="self-stretch bg-surface-floating shadow-xs"
              tone={activeRate > 0 ? "positive" : "default"}
              value={speed(activeRate)}
              unit="tok/s"
              footer={
                <p className="text-label text-fg-subtle">
                  已测进行中任务的输出速率
                </p>
              }
            />
          )}

          {hasTurnUsage && (
            <MetricCard
              label="本轮 Token"
              leading={<Tokens size={14} className="text-fg-muted" />}
              className="self-stretch bg-surface-floating shadow-xs"
              value={compactNumber(turnTotal)}
              unit="tok"
              meta={
                turnCached > 0 && turnInput + turnCached > 0
                  ? `缓存命中 ${Math.round((turnCached / (turnInput + turnCached)) * 100)}%`
                  : undefined
              }
              onClick={onOpenRequests}
              actionLabel="查看本轮 Token 对账"
              footer={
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
                    入 {compactNumber(turnInput)} · 缓{" "}
                    {compactNumber(turnCached)} · 出 {compactNumber(turnOutput)}
                  </p>
                </div>
              }
            />
          )}
        </div>
      )}
    </section>
  );
}
