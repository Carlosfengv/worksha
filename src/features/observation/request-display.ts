import type { RequestQuery, SourceReport } from "./request-types";
import { recordAgentKey } from "@/shared/types/agent";

export function unifiedCoverage(report?: SourceReport | null) {
  const covered = report?.unified?.foldedOpenCodeUsage ?? 0;
  const possibleOverlap =
    report?.unified && report.gateway.requests > 0
      ? Math.max(0, report.unlinkedNative - covered)
      : 0;
  return { covered, possibleOverlap };
}

export function requestAgentName(
  record: { agentId: string; agentProductId?: string | null },
  names: Record<string, string>,
) {
  return record.agentId === "model-router"
    ? "模型服务 · 意图分类"
    : (names[recordAgentKey(record)] ?? "未知");
}
export const requestStates: Record<string, string> = {
  waiting: "等待输出",
  streaming: "输出中",
  success: "成功",
  recovered: "已恢复",
  failed: "失败",
  cancelled: "已取消",
  unknown: "结果未知",
};
export const requestIssues: Record<string, string> = {
  authentication: "鉴权 / 权限拒绝",
  upstream_rejection: "上游 HTTP 4xx",
  upstream_error: "上游 HTTP 5xx",
  rate_limit: "限流 429",
  timeout: "超时",
  connection: "连接失败",
  stream: "断流 / 响应不完整",
  protocol: "协议 / 解析失败",
  unmeasurable: "TTFT 不可测",
};
export const requestMetrics: Record<string, string> = {
  calls: "请求量",
  tokens: "Token",
  cache_ratio: "缓存命中率",
  cost: "费用",
  ttft: "首次输出 TTFT",
  duration: "总耗时",
  throughput: "输出吞吐",
};
export const durationLabel = (ms: number | null | undefined) =>
  ms == null
    ? "不可测"
    : `${(ms / 1000).toLocaleString("zh-CN", { maximumFractionDigits: 3 })} 秒`;
export const requestValue = (value: number | null, metric: string) =>
  value == null
    ? "—"
    : ["ttft", "duration"].includes(metric)
      ? durationLabel(value)
      : metric === "throughput"
        ? `${value.toFixed(1)} Token/s`
        : metric === "cache_ratio"
          ? `${(value * 100).toFixed(1)}%`
          : metric === "cost" && value > 0 && value < 1e-9
            ? "<0.000000001"
            : value.toLocaleString("zh-CN", {
                maximumFractionDigits: metric === "cost" ? 9 : 0,
              });
export function calendarRange(range: string, now = Date.now()) {
  if (range === "all") return {};
  const day = 86_400_000;
  const start =
    Math.floor((now + 8 * 3_600_000) / day) * day -
    8 * 3_600_000 -
    (range === "7" ? 6 : range === "30" ? 29 : 0) * day;
  return {
    start: new Date(start).toISOString(),
    end: new Date(now).toISOString(),
  };
}
export function requestParams(
  query: RequestQuery,
  range: string,
  snapshot?: string,
  cursor?: string,
) {
  const params = new URLSearchParams({ range });
  Object.entries({ ...query, snapshot, cursor }).forEach(([key, value]) => {
    if (value != null) params.set(key, String(value));
  });
  return params.toString();
}

export function requestsViewHref(search: string, view: "logs" | "trends") {
  const params = new URLSearchParams(search);
  if (view === "logs") params.delete("tab");
  else params.set("tab", view);
  return `#/requests${params.size ? `?${params}` : ""}`;
}

export function requestDetailReturnHref(search: string) {
  const params = new URLSearchParams(search);
  for (const key of ["detail", "attempt", "leg", "httpPart"])
    params.delete(key);
  if (params.get("tab") === "calls" || params.get("tab") === "records")
    params.delete("tab");
  return params.size ? `#/requests?${params}` : "#/requests";
}

export function sessionInvocationHref(id: string, title?: string) {
  const params = new URLSearchParams({ session: id });
  if (title) params.set("sessionTitle", title.slice(0, 300));
  return requestsViewHref(params.toString(), "logs");
}

export function invocationLogReturnPath(value?: string) {
  if (
    !value ||
    (value !== "/requests" && !value.startsWith("/requests?")) ||
    value.length > 16384 ||
    value.includes("#")
  )
    return null;
  const query = value.includes("?") ? value.slice("/requests?".length) : "";
  const params = new URLSearchParams(query);
  if (params.get("tab") === "trends") return null;
  if (params.get("tab") === "calls" || params.get("tab") === "records")
    params.delete("tab");
  return params.size ? `/requests?${params}` : "/requests";
}
