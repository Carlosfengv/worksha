import { timeBounds } from "@/shared/lib/time-range";
import { Button } from "@/components/ui/button";
import {
  ChartLegend,
  SegmentedBar,
  chartCategoricalColors,
  chartSeriesColor,
} from "@/components/ui/chart-primitives";
import { useIcon } from "@/lib/icon-context";
import { periodTokenFormatter } from "../display";
import { requestParams, requestsViewHref } from "../request-display";
import type { CallAnalysis } from "../types";

function modelShare(tokens: number, total: number) {
  const percent = (tokens / total) * 100;
  if (percent < 0.1) return "<0.1%";
  if (tokens < total && percent > 99.9) return ">99.9%";
  return `${Number(percent.toFixed(1))}%`;
}

function distribution(analysis?: CallAnalysis) {
  const total = analysis?.knownTokens;
  const models = analysis?.modelTokens;
  if (!total || !models?.length) return [];
  const used = new Set<string>();
  const top = models.slice(0, models.length > 4 ? 3 : 4);
  const segments = top.map(({ id, tokens }) => {
    const preferred = chartSeriesColor(id);
    const color = used.has(preferred)
      ? (chartCategoricalColors.find((color) => !used.has(color)) ?? preferred)
      : preferred;
    used.add(color);
    return { id: `model:${id}`, label: id, value: tokens, color };
  });
  if (models.length > top.length) {
    segments.push({
      id: "others",
      label: `其他 ${models.length - top.length} 个模型`,
      value: models.slice(top.length).reduce((n, m) => n + m.tokens, 0),
      color: "var(--chart-6)",
    });
  }
  return segments.map((item) => {
    const ratio = modelShare(item.value, total);
    return {
      ...item,
      ratio,
      exact: `${item.label} · ${item.value.toLocaleString("zh-CN")} Token · ${ratio}`,
    };
  });
}

export function OverviewModelShare({
  period,
  analysis,
  notice,
}: {
  period: string;
  analysis?: CallAnalysis;
  notice: string | null;
}) {
  const Layers = useIcon("doc-surfaces");
  const Arrow = useIcon("arrow-right");
  const rows = distribution(analysis);
  const format = periodTokenFormatter([analysis?.knownTokens]);
  const details =
    analysis &&
    requestParams(
      {
        source: analysis.query.source,
        agent: analysis.query.agent ?? undefined,
        provider: analysis.query.provider,
        metric: "tokens",
        dimension: "model",
        start: analysis.windowStart,
        end: timeBounds(analysis.query.window)?.end ?? analysis.asOf,
      },
      "custom",
    );
  return (
    <section
      aria-label="模型 Token 占比"
      className="flex min-w-0 flex-col gap-3 rounded-xl border-hairline border-border bg-card p-3 shadow-xs @4xl:col-span-2"
    >
      <div className="flex items-center justify-between gap-1">
        <h3 className="flex min-w-0 items-center gap-2 text-body text-fg-muted">
          <Layers size={14} className="hidden shrink-0 @xl:block" />
          {period} 模型 Token 占比
        </h3>
        {details && (
          <Button asChild size="xs" variant="ghost" trailingIcon={Arrow}>
            <a
              aria-label="查看各模型 Token 用量明细"
              href={requestsViewHref(details, "trends")}
            >
              明细
            </a>
          </Button>
        )}
      </div>
      {rows.length > 0 ? (
        <>
          <SegmentedBar
            mode="distribution"
            segments={rows}
            total={analysis?.knownTokens}
            className="h-2"
            valueText={`已知 Token 分布，${rows.map((item) => item.exact).join("，")}`}
          />
          <ChartLegend
            className="gap-1.5"
            items={rows.map(({ id, label, color, value, ratio, exact }) => ({
              id,
              color,
              label: (
                <span className="block truncate text-fg-default" title={exact}>
                  {label}
                </span>
              ),
              value: (
                <span className="text-fg-muted" title={exact}>
                  {format(value)}
                </span>
              ),
              ratio: (
                <span className="inline-block min-w-11 text-right font-medium text-fg-default @xl:min-w-14">
                  {ratio}
                </span>
              ),
            }))}
          />
        </>
      ) : (
        <p className="text-label text-fg-subtle" role="status">
          {notice ??
            (analysis?.samples === 0
              ? "所选范围内暂无调用"
              : analysis?.knownTokens == null
                ? "调用未上报 Token 用量"
                : analysis.knownTokens === 0
                  ? "已知用量为 0，暂无占比"
                  : "模型用量明细暂不可用")}
        </p>
      )}
    </section>
  );
}
