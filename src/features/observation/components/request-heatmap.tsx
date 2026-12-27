import { useState } from "react";
import {
  Select,
  SelectTrigger,
  SelectContent,
  SelectItem,
} from "@/components/ui/select";
import { Button } from "@/components/ui/button";
import {
  HeatmapChart,
  HeatmapCells,
  HeatmapXAxis,
  HeatmapYAxis,
  HeatmapTooltip,
  HeatmapLegend,
  HeatmapInteractionProvider,
  HeatmapInteractionBoundary,
  HEATMAP_DEFAULT_LEVEL_COLORS,
} from "@/components/ui/heatmap-chart";
import type { HeatmapDay, RequestDashboard } from "../request-types";
import { requestValue } from "../request-display";
import {
  heatmapDateKey,
  requestHeatmapColumns,
  requestHeatmapValue,
} from "../request-visualization";
export function RequestHeatmap({
  data,
  onDay,
  onAllDates,
}: {
  data: RequestDashboard;
  onDay: (start: string, end: string) => void;
  onAllDates?: () => void;
}) {
  const [metric, setMetric] = useState("tokens");
  const heatmap = data.heatmap;
  if (!heatmap) return null;
  const currency = data.query.currency ?? "USD";
  const value = (day: HeatmapDay) => requestHeatmapValue(day, metric, currency);
  const max = Math.max(0, ...heatmap.days.map((d) => value(d) ?? 0));
  const columns = requestHeatmapColumns(heatmap.days, metric, currency);
  const byDate = new Map(heatmap.days.map((day) => [day.date, day]));
  const zeroColor = "color-mix(in oklch, var(--chart-1) 12%, var(--muted))";
  const native = data.query.source === "native";
  const unit = native ? "模型响应记录" : "请求";
  const rangeDays = heatmap.days.filter(
    (d) => !["future", "out_of_range"].includes(d.state),
  ).length;
  const caption = (d: HeatmapDay) =>
    d.state === "future"
      ? `${d.date} · 未来日期`
      : d.state === "out_of_range"
        ? `${d.date} · 当前日期范围之外`
        : d.state !== "recorded"
          ? `${d.date} · 未记录，无法区分无用量或采集缺口`
          : `${d.date} · ${d.records} 条${unit} · ${requestValue(value(d), metric)}${metric === "cost" ? ` ${currency}` : metric === "tokens" ? " Token" : ""}${d.usageMissing ? ` · ${d.usageMissing} 条用量缺失` : ""}${d.cost.unknownCalls && metric === "cost" ? ` · ${d.cost.unknownCalls} 次费用未知` : ""}`;
  return (
    <section
      className="min-w-0 space-y-3 rounded-xl border border-border bg-card p-4"
      aria-label="用量热力图"
    >
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div className="space-y-0.5">
          <h3 className="text-body font-medium">用量热力图 · 最近 53 周</h3>
          <p className="text-label text-fg-muted">
            点击有记录的日期查看当天明细（Asia/Shanghai）。
          </p>
        </div>
        <div className="flex flex-wrap items-center gap-2">
          {rangeDays < 32 && onAllDates && (
            <Button size="sm" variant="tertiary" onClick={onAllDates}>
              查看全部日期的年度分布
            </Button>
          )}
          <Select
            value={metric}
            onValueChange={(v) => setMetric(v ?? "tokens")}
          >
            <SelectTrigger aria-label="热力图指标" />
            <SelectContent>
              <SelectItem value="tokens">Token</SelectItem>
              <SelectItem value="calls">{unit}量</SelectItem>
              <SelectItem value="cost">费用（{currency}）</SelectItem>
            </SelectContent>
          </Select>
        </div>
      </div>
      {rangeDays < 32 && (
        <p className="text-label text-fg-muted">
          当前日期筛选覆盖 {rangeDays} 天，范围外的格子不表示零用量。
        </p>
      )}
      <HeatmapInteractionProvider>
        <HeatmapInteractionBoundary>
          <div className="min-w-0 overflow-x-auto">
            <HeatmapChart
              data={columns}
              className="min-w-160"
              animate={false}
              colorScale={(count) =>
                count == null || !Number.isFinite(count)
                  ? "var(--surface-raised)"
                  : count === 0
                    ? zeroColor
                    : HEATMAP_DEFAULT_LEVEL_COLORS[
                        Math.max(
                          1,
                          Math.min(4, Math.ceil((count / (max || 1)) * 4)),
                        )
                      ]
              }
              onCellSelect={(bin) => {
                const day = byDate.get(heatmapDateKey(bin.date));
                if (day?.state === "recorded") onDay(day.start, day.end);
              }}
            >
              <HeatmapCells hideGhostCells={false} />
              <HeatmapXAxis />
              <HeatmapYAxis />
              <HeatmapTooltip
                formatHeader={(_, date) => heatmapDateKey(date)}
                formatLabel={(_, date) => {
                  const day = byDate.get(heatmapDateKey(date));
                  return day ? caption(day) : "当前年度范围之外";
                }}
              />
            </HeatmapChart>
          </div>
          <HeatmapLegend
            lessLabel="已知用量较少"
            moreLabel="较多"
            interactive={false}
            colorScale={(level) =>
              level === 0
                ? zeroColor
                : HEATMAP_DEFAULT_LEVEL_COLORS[
                    Math.max(0, Math.min(4, level ?? 0))
                  ]
            }
          />
        </HeatmapInteractionBoundary>
      </HeatmapInteractionProvider>
      <p className="text-label text-fg-muted">
        浅蓝表示零值，灰色表示未知、未记录或范围外。
        {heatmap.missingTime} 条无日期 · {heatmap.outsideWindow} 条早于窗口。
      </p>
    </section>
  );
}
