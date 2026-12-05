import { useId, useState } from "react";
import { Alert, AlertDescription } from "@/components/ui/alert";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
  DialogTrigger,
} from "@/components/ui/dialog";
import { Field, FieldLabel } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
} from "@/components/ui/select";
import { Switch } from "@/components/ui/switch";
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/shared/ui/table";
import { useIam } from "@/features/iam/context";
import { useSharedQuery, useSharedRead } from "@/shared/hooks/use-shared-read";
import { modelLatencyApi } from "../api";
import { modelLatencyResource, probeUsageResource } from "../queries";
import type {
  ModelLatencyAction,
  ModelLatencyScope,
  ModelLatencyView,
  ProbeMetrics,
} from "../types";

const intervals = [5, 15, 30] as const;
const reasons: Record<string, string> = {
  measured: "测量完成",
  recentTraffic: "已有近 2 分钟的真实调用样本",
  cooling: "上游冷却或等待恢复",
  quota: "上游已知额度用尽",
  authRejected: "上游鉴权已拒绝",
  rejected: "上游拒绝测速",
  invalidStream: "未取得有效流式样本",
  invalidCredential: "凭据格式无效",
  network: "连接失败或超时",
  unavailable: "测速前置状态暂不可确认",
};

function measurementStatus(metrics: ProbeMetrics) {
  if (metrics.result === "pending") {
    return metrics.attemptMs != null && Date.now() - metrics.attemptMs < 30_000
      ? "正在测速"
      : "测速结果待确认";
  }
  const reason = metrics.result ? reasons[metrics.result] : null;
  return reason
    ? `${reason}${metrics.httpStatus && metrics.httpStatus >= 400 && metrics.result === "rejected" ? ` · HTTP ${metrics.httpStatus}` : ""}`
    : "暂无测量";
}

function ProbeResults({
  candidates,
}: {
  candidates: ModelLatencyView["candidates"];
}) {
  if (!candidates.length)
    return <p className="text-label text-fg-muted">暂无可测速的已启用模型。</p>;
  return (
    <Table
      size="sm"
      aria-label="独立测速与用量"
      className="min-w-96"
      containerClassName="overflow-x-auto"
    >
      <TableHeader>
        <TableRow>
          <TableHead>模型目标</TableHead>
          <TableHead>最近有效 TTFT</TableHead>
          <TableHead>探针累计用量</TableHead>
        </TableRow>
      </TableHeader>
      <TableBody>
        {candidates.map(
          ({ providerId, name, model, accountId, accountLabel, metrics }) => (
            <TableRow key={JSON.stringify([providerId, model, accountId])}>
              <TableCell>
                <p className="wrap-anywhere font-medium">
                  {name} · {model}
                </p>
                {accountLabel && (
                  <p className="text-label text-fg-muted">{accountLabel}</p>
                )}
              </TableCell>
              <TableCell>
                <p className="tabular-nums">
                  {metrics.probeTtftMs !== null
                    ? `${Math.round(metrics.probeTtftMs).toLocaleString("zh-CN")} ms`
                    : "暂无样本"}
                </p>
                {metrics.sampleMs !== null && (
                  <p className="text-label text-fg-muted">
                    {new Date(metrics.sampleMs).toLocaleString("zh-CN")}
                  </p>
                )}
                <p className="text-label text-fg-muted">
                  {measurementStatus(metrics)}
                </p>
              </TableCell>
              <TableCell>
                <p className="tabular-nums">
                  {metrics.reportedAttempts > 0
                    ? `已报告 ${metrics.reportedTokens.toLocaleString("zh-CN")} Token`
                    : metrics.attempts > 0
                      ? "用量未报告"
                      : "暂无探针用量"}
                </p>
                {metrics.attempts > metrics.reportedAttempts && (
                  <p className="text-label text-fg-muted">
                    {metrics.attempts - metrics.reportedAttempts} 次用量未知
                  </p>
                )}
              </TableCell>
            </TableRow>
          ),
        )}
      </TableBody>
    </Table>
  );
}

function LatencySettings({
  scope,
  view,
  busy,
  onSubmit,
}: {
  scope: ModelLatencyScope;
  view: ModelLatencyView;
  busy: boolean;
  onSubmit: (
    settings: Extract<ModelLatencyAction, { kind: "configure" }>["settings"],
  ) => Promise<void>;
}) {
  const id = useId();
  const profile = view.profile;
  const [interval, setIntervalMinutes] = useState(
    profile?.intervalMinutes?.toString() ?? "off",
  );
  const [preferLatency, setPreferLatency] = useState(
    Boolean(profile?.preference && view.routingEnabled),
  );
  const [freshness, setFreshness] = useState(
    String(profile?.preference?.freshnessSeconds ?? 1800),
  );
  const [slowThreshold, setSlowThreshold] = useState(
    String(profile?.preference?.slowThresholdMs ?? ""),
  );
  const stale =
    profile != null && profile.targetRevision !== view.targetRevision;
  const cadence = interval === "off" ? null : Number(interval);
  const invalid =
    (cadence !== null && !view.candidates.length) ||
    (preferLatency &&
      (!/^\d+$/.test(freshness) ||
        Number(freshness) < 60 ||
        Number(freshness) > 3600 ||
        (slowThreshold !== "" &&
          (!/^\d+$/.test(slowThreshold) ||
            Number(slowThreshold) < 100 ||
            Number(slowThreshold) > 60000))));
  return (
    <form
      className="space-y-3"
      onSubmit={(event) => {
        event.preventDefault();
        if (busy || invalid) return;
        void onSubmit({
          targetRevision: view.targetRevision,
          expectedRevision: profile?.revision ?? 0,
          intervalMinutes: cadence,
          preference: preferLatency
            ? {
                freshnessSeconds: Number(freshness),
                slowThresholdMs: slowThreshold ? Number(slowThreshold) : null,
              }
            : null,
        });
      }}
    >
      {stale && (
        <p role="status" className="text-label text-fg-muted">
          目标版本已变化。保存设置后，对新版本生效。
        </p>
      )}
      <Field>
        <FieldLabel htmlFor={`${id}-interval`}>定期测速</FieldLabel>
        <Select
          value={interval}
          onValueChange={(value) => {
            if (value) setIntervalMinutes(value);
          }}
          disabled={busy}
        >
          <SelectTrigger id={`${id}-interval`} />
          <SelectContent>
            <SelectItem value="off">关闭</SelectItem>
            {intervals.map((minutes) => (
              <SelectItem key={minutes} value={String(minutes)}>
                每 {minutes} 分钟
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
        {cadence !== null && (
          <p className="text-label text-fg-muted">
            保存后，每轮会向可测速的模型目标各发送一次短流式请求，可能产生费用。
          </p>
        )}
      </Field>
      {scope.kind === "service" && (
        <div className="space-y-3">
          <Switch
            label="新轮次按 TTFT 优先"
            checked={preferLatency}
            onCheckedChange={setPreferLatency}
            disabled={busy || !view.routingEnabled}
          />
          {preferLatency ? (
            <>
              <p className="text-label text-fg-muted">
                默认入口比较同模型的候选上游。条件规则和外部选路策略优先。
              </p>
              <div className="grid gap-3 sm:grid-cols-2">
                <Field>
                  <FieldLabel htmlFor={`${id}-freshness`}>
                    样本有效期（秒）
                  </FieldLabel>
                  <Input
                    id={`${id}-freshness`}
                    type="number"
                    min={60}
                    max={3600}
                    value={freshness}
                    onChange={(event) => setFreshness(event.target.value)}
                    disabled={busy}
                  />
                </Field>
                <Field>
                  <FieldLabel htmlFor={`${id}-threshold`}>
                    慢响应降权（ms）
                  </FieldLabel>
                  <Input
                    id={`${id}-threshold`}
                    type="number"
                    min={100}
                    max={60000}
                    placeholder="可选"
                    value={slowThreshold}
                    onChange={(event) => setSlowThreshold(event.target.value)}
                    disabled={busy}
                  />
                </Field>
              </div>
            </>
          ) : !view.routingEnabled ? (
            <p className="text-label text-fg-muted">
              发布启用了路由策略的模型服务后，可开启 TTFT 优先。
            </p>
          ) : null}
        </div>
      )}
      <Button type="submit" size="sm" disabled={busy || invalid}>
        保存测速设置
      </Button>
    </form>
  );
}

export function ModelLatencyButton({
  scope,
  name,
  label = scope.kind === "service" ? "测速与选路" : "测速",
  ariaLabel,
}: {
  scope: ModelLatencyScope;
  name: string;
  label?: string;
  ariaLabel?: string;
}) {
  const [open, setOpen] = useState(false);
  const [busy, setBusy] = useState(false);
  const [feedback, setFeedback] = useState<{
    message: string;
    error: boolean;
  } | null>(null);
  const member = useIam().status?.account?.role === "member";
  const read = useSharedQuery(modelLatencyResource, scope, open && !member);
  const view = read.error ? null : read.data;
  if (member) return null;

  const write = async (action: ModelLatencyAction) => {
    if (busy) return;
    setBusy(true);
    setFeedback(null);
    try {
      await modelLatencyApi.apply(action);
      await read.invalidate();
      setFeedback({
        message:
          action.kind === "measure" ? "已登记测速。" : "已保存测速设置。",
        error: false,
      });
    } catch (reason) {
      setFeedback({
        message: reason instanceof Error ? reason.message : String(reason),
        error: true,
      });
    } finally {
      setBusy(false);
    }
  };
  return (
    <Dialog
      open={open}
      onOpenChange={(next) => {
        if (!busy) {
          setOpen(next);
          setFeedback(null);
        }
      }}
    >
      <DialogTrigger
        render={<Button size="xs" variant="tertiary" aria-label={ariaLabel} />}
      >
        {label}
      </DialogTrigger>
      <DialogContent
        size="lg"
        className="max-h-[calc(100dvh-2rem)] overflow-y-auto"
      >
        <DialogHeader>
          <DialogTitle className="wrap-anywhere">
            {name} · {label}
          </DialogTitle>
          <DialogDescription>
            探针用量单独记录。测速可能产生上游费用。
          </DialogDescription>
        </DialogHeader>
        {feedback && (
          <Alert
            status={feedback.error ? "danger" : "info"}
            role={feedback.error ? "alert" : "status"}
          >
            <AlertDescription>{feedback.message}</AlertDescription>
          </Alert>
        )}
        {read.error && (
          <Alert status="danger" role="alert">
            <AlertDescription>{read.error}</AlertDescription>
            <Button
              size="xs"
              variant="tertiary"
              onClick={() => void read.reload()}
            >
              重新读取
            </Button>
          </Alert>
        )}
        {!view && !read.error && (
          <p role="status" className="text-label text-fg-muted">
            正在读取测速状态…
          </p>
        )}
        {view && (
          <div className="min-w-0 space-y-4">
            <ProbeResults candidates={view.candidates} />
            <div className="flex flex-wrap items-center gap-2">
              <Button
                size="sm"
                variant="secondary"
                disabled={
                  busy || view.profile?.queued || !view.candidates.length
                }
                onClick={() =>
                  void write({
                    kind: "measure",
                    scope,
                    targetRevision: view.targetRevision,
                  })
                }
              >
                立即测速
              </Button>
              {view.profile?.queued ? (
                <Badge>已排队</Badge>
              ) : (
                view.candidates.length > 0 && (
                  <p className="text-label text-fg-muted">
                    最多发送 {view.candidates.length} 次短流式请求。
                  </p>
                )
              )}
            </div>
            <LatencySettings
              key={`${view.targetRevision}:${view.profile?.revision ?? 0}`}
              scope={scope}
              view={view}
              busy={busy}
              onSubmit={(settings) =>
                write({ kind: "configure", scope, settings })
              }
            />
          </div>
        )}
        <DialogFooter>
          <Button
            size="sm"
            variant="tertiary"
            disabled={busy}
            onClick={() => setOpen(false)}
          >
            关闭
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}

export function ProbeUsage() {
  const member = useIam().status?.account?.role === "member";
  const read = useSharedRead(probeUsageResource, !member);
  if (member) return null;
  const usage = read.error ? null : read.data;
  return (
    <section
      aria-label="探针用量"
      className="space-y-1 rounded-lg border border-border-subtle bg-surface-floating p-3.5"
    >
      <h3 className="text-body font-medium">探针用量</h3>
      <p role="status" className="text-label text-fg-muted tabular-nums">
        {read.error
          ? "探针用量暂不可读取"
          : !usage
            ? "正在读取…"
            : usage.attempts === 0
              ? "暂无测速请求"
              : `${usage.attempts.toLocaleString("zh-CN")} 次请求 · ${usage.reportedAttempts ? `已报告 ${usage.reportedTokens.toLocaleString("zh-CN")} Token` : "用量未报告"}${usage.attempts > usage.reportedAttempts ? ` · ${usage.attempts - usage.reportedAttempts} 次用量未知` : ""}`}
      </p>
    </section>
  );
}
