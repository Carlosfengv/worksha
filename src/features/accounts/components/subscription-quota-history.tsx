import { useState } from "react";
import { curveLinear } from "@visx/curve";
import { ChartTooltip, Grid, XAxis, YAxis } from "@/components/ui/chart-core";
import { Line, LineChart } from "@/components/ui/line-chart";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
} from "@/components/ui/select";
import { date } from "@/features/sessions/display";
import { quotaPercent } from "../forecast";
import type { BillingAccount } from "../types";

export function SubscriptionQuotaHistory({
  history,
}: {
  history: BillingAccount["quotaHistory"];
}) {
  const [selected, setSelected] = useState<string | null>(null);
  if (!history) return null;
  if (history.state !== "ready") {
    return (
      <p className="text-label text-fg-muted">
        {history.state === "empty" ? "暂无额度历史样本" : "额度历史暂不可用"}
      </p>
    );
  }
  const windows = new Map(
    history.samples.map((sample) => [sample.windowId, sample.windowLabel]),
  );
  const window =
    selected && windows.has(selected)
      ? selected
      : history.samples.at(-1)?.windowId;
  const samples = history.samples.filter(
    (sample) => sample.windowId === window,
  );
  const latest = samples.at(-1);
  if (!latest) return null;
  const data: Record<string, unknown>[] = [];
  for (const [index, sample] of samples.entries()) {
    const at = Date.parse(sample.observedAt);
    const previous = samples[index - 1];
    if (
      previous &&
      (sample.segment == null || previous.segment !== sample.segment)
    ) {
      data.push({
        date: new Date((at + Date.parse(previous.observedAt)) / 2),
        used: null,
      });
    }
    data.push({
      date: new Date(at),
      used:
        sample.usedPercent ??
        (sample.remainingPercent == null
          ? null
          : 100 - sample.remainingPercent),
    });
  }
  const singleAt = samples.length === 1 ? Date.parse(latest.observedAt) : null;
  const scope = {
    account: "同一账号",
    credential: "同一凭据",
    source: "来源快照",
  }[latest.scope];
  return (
    <section aria-label="订阅额度历史" className="min-w-0 space-y-2">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <h4 className="text-body font-medium">额度历史</h4>
        {windows.size > 1 ? (
          <Select value={window} onValueChange={setSelected}>
            <SelectTrigger aria-label="历史额度窗口" />
            <SelectContent>
              {[...windows].map(([id, label]) => (
                <SelectItem key={id} value={id}>
                  {label}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        ) : (
          <span className="text-label text-fg-muted">{latest.windowLabel}</span>
        )}
      </div>
      <figure aria-label="额度历史用量图" className="min-w-0 space-y-2">
        <LineChart
          data={data}
          xDomain={
            singleAt == null
              ? undefined
              : [new Date(singleAt - 60000), new Date(singleAt + 60000)]
          }
          yDomain={[0, 100]}
          className="h-48 w-full"
          aspectRatio="auto"
          yDomainTween={false}
          animationDuration={0}
        >
          <Grid />
          <XAxis numTicks={2} />
          <YAxis numTicks={3} formatValue={(value) => `${value}%`} />
          <Line
            dataKey="used"
            curve={curveLinear}
            showMarkers
            animate={false}
            fadeEdges={false}
          />
          <ChartTooltip />
        </LineChart>
        <figcaption className="text-label text-fg-muted">
          最近样本 {date(latest.observedAt)} · {scope} · 已用{" "}
          {quotaPercent(latest.usedPercent)} · 剩余{" "}
          {quotaPercent(latest.remainingPercent)}
        </figcaption>
      </figure>
    </section>
  );
}
