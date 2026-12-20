import { useEffect, useState, useRef } from "react";
import { Button } from "@/components/ui/button";
import { accountsResource } from "@/features/accounts/queries";
import { useSharedRead } from "@/shared/hooks/use-shared-read";
import { agentOnboardingApi } from "@/features/plugins/api";
import type { AntigravityStatus } from "@/features/plugins/onboarding-types";
import type { AccountSnapshot } from "@/features/accounts/types";
import { formatDateTime } from "@/shared/lib/date-time";
import { useBackendReadEpoch } from "@/shared/hooks/use-backend-read-epoch";

function resetLabel(reset: number | null, now: number) {
  const end = reset == null ? NaN : reset * 1000;
  if (!Number.isFinite(end)) return "重置时间未知";
  if (end <= now) return "已到重置时间，请刷新";
  const minutes = Math.ceil((end - now) / 60000);
  return `${Math.floor(minutes / 60)} 小时 ${minutes % 60} 分钟后重置 · ${formatDateTime(end)}`;
}

function Quota({ data, now }: { data: AccountSnapshot; now: number }) {
  return (
    <div className="space-y-2">
      {!data.windows.length && <p>CLI 未返回额度分组。</p>}
      {data.windows.map((bucket, i) => {
        const passed = bucket.resetsAt != null && bucket.resetsAt * 1000 <= now;
        const balance = bucket.disabled
          ? "已停用"
          : passed
            ? "待刷新"
            : bucket.remainingPercent != null
              ? "剩余 " +
                bucket.remainingPercent.toLocaleString("zh-CN", {
                  maximumFractionDigits: 2,
                }) +
                "%"
              : bucket.remainingAmount != null
                ? "剩余 " +
                  bucket.remainingAmount.toLocaleString("zh-CN") +
                  " 次"
                : "余量未知";
        return (
          <div
            key={i}
            className="flex flex-wrap items-baseline justify-between gap-x-4 gap-y-1 border-b border-border pb-2 last:border-0"
          >
            <span className="break-all">{bucket.label}</span>
            <span className="tabular-nums">{balance}</span>
            <span className="basis-full text-label text-fg-muted">
              {resetLabel(bucket.resetsAt, now)}
            </span>
          </div>
        );
      })}
    </div>
  );
}

function Status({ data }: { data: AntigravityStatus }) {
  return (
    <dl className="space-y-1.5 text-label">
      {[
        [
          "上下文占用",
          data.usedPercent == null
            ? "未知"
            : data.usedPercent.toLocaleString("zh-CN", {
                maximumFractionDigits: 2,
              }) + "%",
        ],
        ["运行中的子代理", data.runningAgents ?? "未知"],
        ["已完成的子代理", data.completedAgents ?? "未知"],
        ["后台任务", data.backgroundTasks ?? "未知"],
        ["工具等待确认", data.confirmationPending ? "是" : "否"],
        [
          "参考费用（含子代理，非账单）",
          data.estimatedUsd == null
            ? "未知"
            : data.estimatedUsd.toLocaleString("zh-CN", {
                style: "currency",
                currency: "USD",
                maximumFractionDigits: 6,
              }),
        ],
      ].map(([label, value]) => (
        <div key={label} className="flex flex-wrap justify-between gap-x-3">
          <dt className="text-fg-muted">{label}</dt>
          <dd className="tabular-nums">{value}</dd>
        </div>
      ))}
    </dl>
  );
}

function CliRead({ kind }: { kind: "quota" | "status" }) {
  const [status, setStatus] = useState<AntigravityStatus | null>(null);
  const directory = useSharedRead(accountsResource, kind === "quota");
  const google = directory.data?.accounts.find(
    (a) => a.id === "native-antigravity",
  );
  const reading = google?.state === "refreshing";
  const data =
    kind === "status"
      ? status
      : directory.error || google?.error || reading
        ? null
        : google?.snapshot;
  const epoch = useBackendReadEpoch();
  const [readEpoch, setReadEpoch] = useState(epoch);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [now, setNow] = useState(() => Date.now());
  const inFlight = useRef(false);
  const observedAtMs =
    data && "windows" in data ? Date.parse(data.asOf) : data?.observedAtMs;
  useEffect(() => {
    if (observedAtMs == null) return;
    setNow(Date.now());
    const timer = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(timer);
  }, [observedAtMs]);
  const read = async () => {
    if (inFlight.current) return;
    inFlight.current = true;
    setReadEpoch(epoch);
    setStatus(null);
    setBusy(true);
    setError(null);
    try {
      const result = await agentOnboardingApi.readAntigravityCli(kind);
      setNow(Date.now());
      if ("usedPercent" in result) setStatus(result);
    } catch (e) {
      setError(
        e instanceof Error ? e.message : "读取失败，请检查授权与 CLI 状态。",
      );
    } finally {
      if (kind === "quota") await directory.invalidate();
      inFlight.current = false;
      setBusy(false);
    }
  };
  const stale =
    data &&
    observedAtMs != null &&
    (!Number.isFinite(observedAtMs) ||
      now < observedAtMs ||
      now - observedAtMs >=
        ("windows" in data ? data.validForSeconds * 1000 : 90000));
  const issue =
    directory.error || google?.error || (readEpoch === epoch && !data && error);
  return (
    <section
      aria-label={kind === "quota" ? "CLI 额度" : "CLI 状态"}
      className="min-w-0 space-y-3"
    >
      <div className="flex flex-wrap items-center justify-between gap-2">
        <h3 className="text-body font-medium">
          {kind === "quota" ? "当前 CLI 账号额度" : "最近一次 CLI 状态"}
        </h3>
        <Button
          size="sm"
          variant="tertiary"
          disabled={busy || reading}
          onClick={() => void read()}
        >
          {busy
            ? "正在读取…"
            : kind === "quota"
              ? "联网查询额度"
              : "读取本地状态"}
        </Button>
      </div>
      {kind === "quota" ? (
        <p className="text-label text-fg-muted">
          点击后调用一次官方 agy usage --json。需要 CLI 1.5.22
          或更高版本和账号登录，不支持 Gemini API Key。结果仅适用于 CLI。
          <a className="underline" href="#/models?tab=quotas">
            在额度与费用中管理自动更新
          </a>
        </p>
      ) : (
        <details className="text-label text-fg-muted">
          <summary className="cursor-pointer">如何单独启用状态栏导出</summary>
          <p className="mt-2">
            同步桥接后，按桥接 README 在 CLI
            中启用状态栏脚本。仅读取默认目录下的
            cli-status.json，多个会话共用最近一次快照。
          </p>
        </details>
      )}
      {issue && (
        <p role="alert" className="text-label text-fg-muted">
          {issue}
        </p>
      )}
      {(kind === "quota" || readEpoch === epoch) &&
        data &&
        observedAtMs != null && (
          <div aria-live="polite" className="space-y-2 text-body">
            <p className="text-label text-fg-muted">
              {stale ? "已过期 · " : "更新于 "}
              {formatDateTime(observedAtMs)}
            </p>
            {!stale &&
              ("windows" in data ? (
                <Quota data={data} now={now} />
              ) : (
                <Status data={data} />
              ))}
          </div>
        )}
    </section>
  );
}

export function AntigravityCli() {
  return (
    <div className="grid gap-5 border-b border-border pb-4 lg:grid-cols-2">
      <CliRead kind="quota" />
      <CliRead kind="status" />
    </div>
  );
}
