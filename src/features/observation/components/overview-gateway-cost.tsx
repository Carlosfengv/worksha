import { MetricCard, type MetricCardState } from "@/components/ui/metric-card";
import { costReason } from "@/features/providers/usage-display";
import { useIcon } from "@/lib/icon-context";
import { money, summaryMoney } from "@/shared/lib/money";
import { calendarRange } from "../request-display";
import type { Overview } from "../types";

export function OverviewGatewayCost({
  overview,
  now,
  expired,
  error,
}: {
  overview: Overview | null;
  now: number;
  expired: boolean;
  error: string | null;
}) {
  const CostIcon = useIcon("star");
  const cost = overview?.todayGatewayCost;
  const currentDay =
    cost &&
    Date.parse(cost.windowStart) ===
      Date.parse(calendarRange("today", now).start ?? "");
  const actual = cost?.actualUsd;
  const estimated = cost?.estimatedUsd;
  const known = actual != null || estimated != null;
  const unknown = cost?.unknownAttempts ?? 0;
  const subscriptions = cost?.subscriptionAttempts ?? 0;
  const reasons = Object.entries(cost?.unknownReasons ?? {}).sort(
    (a, b) => b[1] - a[1],
  );
  const details = [
    actual != null && `实际 ${money(actual, "USD", 9)}`,
    estimated != null && `估算 ${money(estimated, "USD", 9)}`,
    unknown > 0 && `${unknown} 次费用未知`,
    ...reasons.map(([reason, count]) => `${count} 次 · ${costReason(reason)}`),
    subscriptions > 0 && `${subscriptions} 次使用订阅额度，未折算费用`,
  ].filter(Boolean);

  let state: MetricCardState = "ready";
  let message: string | undefined;
  if (error) {
    state = "error";
    message = "网关费用读取失败";
  } else if (!overview) {
    state = "loading";
  } else if (!cost) {
    state = "unavailable";
    message = "网关计价数据暂不可用";
  } else if (!currentDay || expired) {
    state = "stale";
    message = currentDay ? "费用快照已过期" : "正在更新今日费用…";
  } else if (overview.collector.persistenceError) {
    state = "stale";
    message = "部分网关记录未保存";
  } else if (!known) {
    state = "unavailable";
    message =
      unknown > 0
        ? `${unknown.toLocaleString("zh-CN")} 次费用未知`
        : subscriptions > 0
          ? "仅使用订阅额度"
          : "今日暂无网关请求";
  }
  const showCost = currentDay && known && !error;
  const reason = reasons[0]?.[0];
  const reasonText =
    reason === "price_outside_period"
      ? "暂无适用于今日的价格"
      : reason && costReason(reason);
  return (
    <MetricCard
      label="今日网关费用"
      role="group"
      aria-label="今日网关费用"
      leading={<CostIcon size={14} className="text-fg-muted" />}
      className="self-stretch bg-card shadow-xs"
      title={
        currentDay && !error
          ? ["全部 Agent · 北京时间 00:00 起", ...details].join("\n")
          : undefined
      }
      value={
        showCost ? summaryMoney((actual ?? 0) + (estimated ?? 0), "USD") : "—"
      }
      valueClassName="whitespace-normal break-words"
      state={state}
      statusMessage={
        message && (
          <>
            <p>{message}</p>
            {!known && state === "unavailable" && reasonText && (
              <p>{reasonText}</p>
            )}
          </>
        )
      }
      onClick={() => {
        window.location.hash =
          "/requests?tab=trends&range=today&source=gateway&metric=cost&dimension=model";
      }}
      actionLabel="查看今日网关费用明细"
      footer={
        showCost && (
          <div className="mt-2 space-y-1.5 tabular-nums">
            {actual != null && <p>实际 {money(actual, "USD", 9)}</p>}
            {estimated != null && <p>估算 {money(estimated, "USD", 9)}</p>}
            {unknown > 0 && (
              <p className="text-fg-muted">
                {unknown.toLocaleString("zh-CN")} 次费用未知
              </p>
            )}
            {subscriptions > 0 && <p>{subscriptions} 次使用订阅额度</p>}
          </div>
        )
      }
    />
  );
}
