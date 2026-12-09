import type { ReactNode } from "react";
import { Button } from "@/components/ui/button";
import {
  StatusOverview,
  type StatusOverviewChartColors,
  type StatusOverviewStatus,
  type StatusTimelineItem,
} from "@/components/ui/status-overview";
import type { GatewayActivity } from "@/features/observation/types";
import type { Provider } from "@/features/providers/types";
import { useIcon } from "@/lib/icon-context";
import { seconds } from "../display";

const BUCKET_COUNT = 30;

const HEALTH_CHART_COLORS: StatusOverviewChartColors = {
  operational: "var(--success-border)",
  degraded: "var(--warning-border)",
  down: "var(--danger-border)",
  maintenance: "var(--info-border)",
  unknown: "var(--neutral-status-border)",
};

const LEGEND_ITEMS = [
  { key: "operational", label: "正常", barClass: "bg-success-border" },
  { key: "degraded", label: "降级 / 限流", barClass: "bg-warning-border" },
  { key: "down", label: "异常", barClass: "bg-danger-border" },
  { key: "empty", label: "无采样", barClass: "bg-border" },
] as const;

const DOT_CLASS: Record<StatusOverviewStatus, string> = {
  operational: "bg-success-border",
  degraded: "bg-warning-border",
  down: "bg-danger-border",
  maintenance: "bg-info-border",
  unknown: "bg-border",
  empty: "bg-border",
};

function formatRangeTime(ms: number, rangeHours: number): string {
  const date = new Date(ms);
  if (rangeHours >= 48) {
    return new Intl.DateTimeFormat("zh-CN", {
      month: "numeric",
      day: "numeric",
      hour: "2-digit",
      minute: "2-digit",
      hour12: false,
    }).format(date);
  }
  return new Intl.DateTimeFormat("zh-CN", {
    hour: "2-digit",
    minute: "2-digit",
    hour12: false,
  }).format(date);
}

function buildTooltip(
  period: string,
  status: StatusOverviewStatus,
  statusTitle: string,
  detail: string,
): ReactNode {
  return (
    <div className="space-y-1">
      <p className="font-mono text-label text-fg-subtle tabular-nums">
        {period}
      </p>
      <p className="flex items-center gap-2 text-body font-medium text-fg-default">
        <span
          aria-hidden="true"
          className={`size-1.5 shrink-0 rounded-full ${DOT_CLASS[status]}`}
        />
        {statusTitle}
      </p>
      <p className="text-label text-fg-muted">{detail}</p>
    </div>
  );
}

function buildProviderSegments(
  provider: Provider,
  activities: GatewayActivity[] | undefined,
  nowMs: number,
  windowMs: number,
  rangeHours: number,
): {
  status: Exclude<StatusOverviewStatus, "empty">;
  statusLabel: string;
  p50Text: string | null;
  items: StatusTimelineItem[];
  note: string | null;
} {
  const startMs = nowMs - windowMs;
  const stepMs = Math.max(1, windowMs / BUCKET_COUNT);
  const bucketPeriod = (idx: number) => {
    const from = startMs + idx * stepMs;
    const to = Math.min(nowMs, from + stepMs);
    return `${formatRangeTime(from, rangeHours)} – ${formatRangeTime(to, rangeHours)}`;
  };

  if (!provider.configured) {
    return {
      status: "unknown",
      statusLabel: "未配置",
      p50Text: null,
      items: Array.from({ length: BUCKET_COUNT }, (_, idx) => {
        const period = bucketPeriod(idx);
        return {
          id: `${provider.id}:empty:${idx}`,
          status: "empty",
          ariaLabel: `${provider.name} · ${period} · 未配置凭据`,
          tooltip: buildTooltip(
            period,
            "empty",
            "未配置",
            "尚未配置有效凭据，未接入网关采样。",
          ),
        };
      }),
      note: "尚未配置有效凭据",
    };
  }

  const matched = (activities ?? []).filter(
    ({ request }) =>
      request.providerId === provider.id ||
      request.provider === provider.name ||
      request.provider === provider.id,
  );

  if (matched.length === 0) {
    return {
      status: "unknown",
      statusLabel: "待采样",
      p50Text: null,
      items: Array.from({ length: BUCKET_COUNT }, (_, idx) => {
        const period = bucketPeriod(idx);
        return {
          id: `${provider.id}:idle:${idx}`,
          status: "empty",
          ariaLabel: `${provider.name} · ${period} · 无采样`,
          tooltip: buildTooltip(
            period,
            "empty",
            "无采样",
            "已配置凭据，该时段暂无经网关请求记录。",
          ),
        };
      }),
      note: "已配置 · 暂无近期网关样本",
    };
  }

  const buckets: GatewayActivity[][] = Array.from(
    { length: BUCKET_COUNT },
    () => [],
  );
  const latencies: number[] = [];
  let errorCount = 0;
  let rateLimitCount = 0;

  for (const item of matched) {
    const req = item.request;
    const ts = Date.parse(req.startedAt);
    const idx = Number.isFinite(ts)
      ? Math.min(
          BUCKET_COUNT - 1,
          Math.max(0, Math.floor((ts - startMs) / stepMs)),
        )
      : BUCKET_COUNT - 1;
    buckets[idx].push(item);

    const sampleMs = req.ttftMs ?? req.durationMs;
    if (sampleMs != null && Number.isFinite(sampleMs)) {
      latencies.push(sampleMs);
    }
    if (req.httpStatus === 429) {
      rateLimitCount += 1;
    } else if (
      req.status === "error" ||
      req.status === "failed" ||
      (req.httpStatus != null && req.httpStatus >= 400)
    ) {
      errorCount += 1;
    }
  }

  latencies.sort((a, b) => a - b);
  const p50 =
    latencies.length > 0
      ? latencies[Math.floor((latencies.length - 1) / 2)]
      : null;
  const p50Text =
    p50 == null
      ? null
      : p50 < 1000
        ? `p50 ${Math.round(p50)} ms`
        : `p50 ${seconds(p50)} s`;

  const items: StatusTimelineItem[] = buckets.map((bucket, idx) => {
    const period = bucketPeriod(idx);
    if (bucket.length === 0) {
      return {
        id: `${provider.id}:b:${idx}`,
        status: "empty",
        ariaLabel: `${provider.name} · ${period} · 无采样`,
        tooltip: buildTooltip(
          period,
          "empty",
          "无采样",
          "该时段无经网关采样记录。",
        ),
      };
    }
    const bucket429 = bucket.filter(
      ({ request }) => request.httpStatus === 429,
    ).length;
    const bucketErr = bucket.filter(
      ({ request }) =>
        request.status === "error" ||
        request.status === "failed" ||
        (request.httpStatus != null && request.httpStatus >= 500),
    ).length;
    const hasSlow = bucket.some(({ request }) => (request.ttftMs ?? 0) > 2500);
    const segStatus: StatusOverviewStatus =
      bucketErr > 0
        ? "down"
        : bucket429 > 0 || hasSlow
          ? "degraded"
          : "operational";
    const statusTitle =
      segStatus === "down"
        ? "存在失败"
        : segStatus === "degraded"
          ? bucket429 > 0
            ? "触发 429 限流"
            : "首字延迟偏高"
          : "响应正常";
    const detail =
      segStatus === "down"
        ? `共 ${bucket.length} 条请求，其中 ${bucketErr} 条失败。`
        : segStatus === "degraded" && bucket429 > 0
          ? `共 ${bucket.length} 条请求，其中 ${bucket429} 次限流。`
          : `共 ${bucket.length} 条网关采样请求。`;
    return {
      id: `${provider.id}:b:${idx}`,
      status: segStatus,
      ariaLabel: `${provider.name} · ${period} · ${statusTitle} · ${detail}`,
      tooltip: buildTooltip(period, segStatus, statusTitle, detail),
    };
  });

  const overallStatus: Exclude<StatusOverviewStatus, "empty"> =
    errorCount > 0 && errorCount >= matched.length / 2
      ? "down"
      : rateLimitCount > 0 || errorCount > 0
        ? "degraded"
        : "operational";

  const statusLabel =
    overallStatus === "down"
      ? "异常"
      : overallStatus === "degraded"
        ? "降级"
        : "正常";

  const note =
    rateLimitCount > 0
      ? `近期 ${rateLimitCount} 次 429 限流`
      : errorCount > 0
        ? `近期 ${errorCount} 次请求错误`
        : `${matched.length} 条实测样本`;

  return { status: overallStatus, statusLabel, p50Text, items, note };
}

export function ProviderHealthPanel({
  providers,
  gatewayActivities,
  nowMs,
  rangeHours,
  onOpenProviders,
}: {
  providers: Provider[];
  gatewayActivities?: GatewayActivity[];
  nowMs: number;
  rangeHours: number;
  onOpenProviders: () => void;
}) {
  const Arrow = useIcon("arrow-right");
  const windowMs = Math.max(1, rangeHours) * 3_600_000;
  const startLabel = formatRangeTime(nowMs - windowMs, rangeHours);
  const activeProviders = providers.filter(
    (provider) =>
      provider.configured ||
      (gatewayActivities ?? []).some(
        ({ request }) =>
          request.providerId === provider.id ||
          request.provider === provider.name ||
          request.provider === provider.id,
      ),
  );
  const ordered = activeProviders.slice(0, 6);

  return (
    <section
      aria-label="供应商健康度"
      className="flex min-w-0 flex-col justify-between gap-4 rounded-xl border border-border bg-surface-floating p-4"
    >
      <div className="space-y-4">
        <div className="flex items-start justify-between gap-2">
          <div className="min-w-0">
            <h2 className="text-title font-medium text-fg-default">
              供应商健康度
            </h2>
            <p className="text-label text-fg-subtle">
              已配置 {activeProviders.length} 个 · 近{" "}
              {rangeHours === 168 ? "7 天" : `${rangeHours} 小时`} ·{" "}
              {BUCKET_COUNT} 时段网关实测
            </p>
          </div>
          <Button
            variant="ghost"
            size="xs"
            trailingIcon={Arrow}
            onClick={onOpenProviders}
          >
            模型与供应商
          </Button>
        </div>

        {ordered.length > 0 ? (
          <div className="space-y-4">
            {ordered.map((provider, index) => {
              const health = buildProviderSegments(
                provider,
                gatewayActivities,
                nowMs,
                windowMs,
                rangeHours,
              );
              return (
                <div
                  key={provider.id}
                  className={
                    index > 0
                      ? "border-t-hairline border-border-subtle pt-4"
                      : undefined
                  }
                >
                  <StatusOverview
                    variant="chart"
                    railHeight={24}
                    chartColors={HEALTH_CHART_COLORS}
                    ariaLabel={`${provider.name} 健康度`}
                    label={provider.name}
                    rangeLabel={health.p50Text ?? provider.protocol}
                    summary={{
                      label: "当前状态",
                      value: health.statusLabel,
                      status: health.status,
                    }}
                    content={{
                      type: "timeline",
                      start: nowMs - windowMs,
                      end: nowMs,
                      items: health.items,
                      footer: (
                        <div className="flex items-center justify-between gap-3 text-label text-fg-subtle tabular-nums">
                          <span>{startLabel}</span>
                          {health.note && (
                            <span className="truncate text-fg-muted">
                              {health.note}
                            </span>
                          )}
                          <span>现在</span>
                        </div>
                      ),
                    }}
                    emptyContent="暂无采样"
                  />
                </div>
              );
            })}
          </div>
        ) : (
          <div className="rounded-lg border border-border-subtle bg-card p-4 text-center text-label text-fg-muted">
            暂无已配置的上游供应商（共 {providers.length}{" "}
            个可用预设），前往「模型与供应商」接入 API
            或本机模型后将自动展示健康度。
          </div>
        )}
      </div>

      {ordered.length > 0 && (
        <div className="flex flex-wrap items-center justify-between gap-2 border-t-hairline border-border-subtle pt-3">
          <ul
            aria-label="状态图例"
            className="flex flex-wrap items-center gap-x-4 gap-y-1.5 text-label text-fg-muted"
          >
            {LEGEND_ITEMS.map((item) => (
              <li key={item.key} className="flex items-center gap-1.5">
                <span
                  aria-hidden="true"
                  className={`h-3 w-1.5 rounded-full ${item.barClass}`}
                />
                {item.label}
              </li>
            ))}
          </ul>
          {activeProviders.length > ordered.length && (
            <p className="text-label text-fg-subtle">
              前 {ordered.length} / {activeProviders.length} 个已配置供应商
            </p>
          )}
        </div>
      )}
    </section>
  );
}
