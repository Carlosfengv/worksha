import { useState } from "react";
import { Alert, AlertDescription } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import { SegmentedBar } from "@/components/ui/chart-primitives";
import { Field, FieldGroup, FieldLabel, Fieldset } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
} from "@/components/ui/select";
import { useSharedQuery } from "@/shared/hooks/use-shared-read";
import { createReadResourceFamily } from "@/shared/lib/read-resource";
import type { ModelService } from "@/features/model-services/types";
import {
  localConnectionsApi,
  type BudgetAmounts,
  type BudgetOverview,
  type BudgetPolicy,
  type BudgetWindow,
} from "../api";
import { BudgetReviewControls } from "./budget-review";

const resource = createReadResourceFamily(localConnectionsApi.budget);
const names = { session: "会话", daily: "每日", monthly: "每月" };
const kinds: BudgetWindow[] = ["session", "daily", "monthly"];
const usd = new Intl.NumberFormat("zh-CN", {
  style: "currency",
  currency: "USD",
  maximumFractionDigits: 6,
});

function BudgetUsage({ windows }: { windows: BudgetOverview["windows"] }) {
  const latest = new Map<string, BudgetOverview["windows"][number]>();
  for (const window of windows) {
    const key = `${window.tier}-${window.kind}`;
    if (!latest.has(key)) latest.set(key, window);
  }
  if (!latest.size)
    return <p className="text-label text-fg-muted">暂无预算水位记录</p>;
  return (
    <dl className="space-y-2 text-label" aria-label="预算水位">
      {[...latest].map(([key, window]) => (
        <div key={key} className="space-y-0.5">
          <dt className="font-medium" title={window.key}>
            {window.tier === "primary" ? "主池" : "备用池"} ·{" "}
            {window.kind === "session" ? "最近会话" : names[window.kind]}
          </dt>
          {(["tokens", "usdMicros"] as const).map((metric) => {
            const limit = window.limit[metric];
            if (limit === null) return null;
            const { committed, reserved, uncertain } = window.ledger[metric];
            const format = (amount: number) =>
              metric === "tokens"
                ? `${amount.toLocaleString("zh-CN")} Token`
                : usd.format(amount / 1_000_000);
            const label = `已结算 ${format(committed)} / ${format(limit)}${reserved > 0 ? ` · 预留 ${format(reserved)}` : ""}${uncertain > 0 ? ` · 冻结 ${format(uncertain)}` : ""}`;
            return (
              <dd key={metric} className="space-y-1 text-fg-muted tabular-nums">
                <p>{label}</p>
                <SegmentedBar
                  mode="capacity"
                  className="h-1.5"
                  total={limit}
                  valueText={label}
                  segments={[
                    {
                      id: "committed",
                      label: "已结算",
                      value: committed,
                      color: "var(--brand)",
                    },
                    {
                      id: "reserved",
                      label: "预留",
                      value: reserved,
                      color: "var(--chart-2)",
                    },
                    {
                      id: "uncertain",
                      label: "冻结",
                      value: uncertain,
                      color: "var(--warning-strong)",
                    },
                  ]}
                />
              </dd>
            );
          })}
        </div>
      ))}
    </dl>
  );
}

function BudgetEditor({
  bindingId,
  policy,
  storeId,
  services,
  onApplied,
}: {
  bindingId: string;
  policy: BudgetPolicy | null;
  storeId: string;
  services: ModelService[];
  onApplied: () => void;
}) {
  const [draft, setDraft] = useState<BudgetPolicy>(
    policy ?? {
      revision: 0,
      timezone: Intl.DateTimeFormat().resolvedOptions().timeZone || "UTC",
      fallbackServiceId: null,
      warnPercent: 80,
      windows: [],
    },
  );
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const change = (
    kind: BudgetWindow,
    tier: "primary" | "fallback",
    metric: keyof BudgetAmounts,
    raw: string,
  ) => {
    const amount =
      raw === ""
        ? null
        : Math.round(Number(raw) * (metric === "usdMicros" ? 1_000_000 : 1));
    setDraft((current) => {
      const row = current.windows.find((row) => row.kind === kind) ?? {
        kind,
        primary: { tokens: null, usdMicros: null },
        fallback: { tokens: null, usdMicros: null },
      };
      return {
        ...current,
        windows: [
          ...current.windows.filter((row) => row.kind !== kind),
          {
            ...row,
            [tier]: { ...row[tier], [metric]: amount },
          },
        ],
      };
    });
  };
  const save = async () => {
    setBusy(true);
    setError("");
    try {
      const windows = draft.windows
        .filter(
          (row) =>
            row.primary.tokens !== null || row.primary.usdMicros !== null,
        )
        .map((row) =>
          draft.fallbackServiceId
            ? row
            : { ...row, fallback: { tokens: null, usdMicros: null } },
        );
      await localConnectionsApi.saveBudget(bindingId, storeId, {
        ...draft,
        windows,
      });
      onApplied();
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : String(reason));
    } finally {
      setBusy(false);
    }
  };

  return (
    <section
      aria-label="预算设置"
      className="@container space-y-4 rounded-lg border border-border-subtle bg-surface-base p-3.5"
    >
      <Fieldset disabled={busy} className="space-y-4">
        <FieldGroup className="grid gap-3 @xl:grid-cols-3">
          <Field>
            <FieldLabel htmlFor={`budget-tz-${bindingId}`}>计费时区</FieldLabel>
            <Input
              id={`budget-tz-${bindingId}`}
              value={draft.timezone}
              readOnly={policy !== null}
              onChange={(e) => setDraft({ ...draft, timezone: e.target.value })}
            />
          </Field>
          <Field>
            <FieldLabel htmlFor={`budget-warn-${bindingId}`}>
              预警百分比
            </FieldLabel>
            <Input
              id={`budget-warn-${bindingId}`}
              type="number"
              min="1"
              max="100"
              value={draft.warnPercent}
              onChange={(e) =>
                setDraft({ ...draft, warnPercent: Number(e.target.value) })
              }
            />
          </Field>
          <Field>
            <FieldLabel>超额处理</FieldLabel>
            <Select
              value={draft.fallbackServiceId ?? "stop"}
              onValueChange={(value) =>
                setDraft({
                  ...draft,
                  fallbackServiceId: value === "stop" ? null : value,
                })
              }
            >
              <SelectTrigger aria-label="超额处理" />
              <SelectContent>
                <SelectItem value="stop">超额拦截</SelectItem>
                {services.map((service) => (
                  <SelectItem key={service.id} value={service.id}>
                    降级至 {service.name}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
          </Field>
        </FieldGroup>

        <p className="text-label text-fg-muted">
          留空表示该指标没有限额。会话限额需要客户端提供有效会话 ID。
        </p>

        <div className="grid gap-3 lg:grid-cols-3">
          {kinds.map((kind) => (
            <div
              key={kind}
              className="space-y-3 rounded-lg border border-border-subtle bg-surface-floating p-3"
            >
              <p className="text-label font-semibold text-fg-default">
                {names[kind]}窗口限额
              </p>
              <FieldGroup className="space-y-2.5">
                {(["primary", "fallback"] as const)
                  .filter(
                    (tier) => tier === "primary" || draft.fallbackServiceId,
                  )
                  .map((tier) =>
                    (["tokens", "usdMicros"] as const).map((metric) => {
                      const limit = draft.windows.find(
                        (row) => row.kind === kind,
                      )?.[tier][metric];
                      const label = `${names[kind]}${tier === "primary" ? "主池" : "备用池"} ${metric === "tokens" ? "Token" : "USD"} 上限`;
                      return (
                        <Field key={`${tier}-${metric}`}>
                          <FieldLabel>{label}</FieldLabel>
                          <Input
                            type="number"
                            min="0"
                            step={metric === "tokens" ? 1 : 0.000001}
                            placeholder="不限"
                            value={
                              limit == null
                                ? ""
                                : metric === "usdMicros"
                                  ? limit / 1_000_000
                                  : limit
                            }
                            aria-label={label}
                            onChange={(event) =>
                              change(kind, tier, metric, event.target.value)
                            }
                          />
                        </Field>
                      );
                    }),
                  )}
              </FieldGroup>
            </div>
          ))}
        </div>
      </Fieldset>

      <div className="flex items-center justify-end gap-2">
        <Button
          size="sm"
          loading={busy}
          disabled={busy}
          onClick={() => void save()}
        >
          保存预算
        </Button>
      </div>
      {error && (
        <Alert status="danger" role="alert">
          <AlertDescription>{error}</AlertDescription>
        </Alert>
      )}
    </section>
  );
}

export function BindingBudget({
  bindingId,
  services,
  revoked,
}: {
  bindingId: string;
  services: ModelService[];
  revoked: boolean;
}) {
  const data = useSharedQuery(resource, bindingId);
  const [selected, setSelected] = useState<string | null>(null);
  const [editing, setEditing] = useState(false);
  const attempt = data.data?.attempts.find(
    (item) => item.attemptKey === selected,
  );
  if (data.error)
    return (
      <Alert status="danger" role="alert">
        <AlertDescription>{data.error}</AlertDescription>
      </Alert>
    );
  if (!data.data)
    return (
      <p role="status" className="text-label text-fg-muted">
        正在读取预算…
      </p>
    );
  const { policy, storeId, windows, attempts } = data.data;
  return (
    <section aria-label="绑定预算" className="space-y-3">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex items-center gap-2">
          <h3 className="text-body font-semibold text-fg-default">绑定预算</h3>
          {!policy && (
            <span className="text-label text-fg-muted">此绑定未配置预算</span>
          )}
        </div>
        <div className="flex flex-wrap gap-2">
          {!revoked && (
            <Button
              size="sm"
              variant="tertiary"
              onClick={() => setEditing(!editing)}
            >
              {editing ? "关闭预算设置" : "编辑预算"}
            </Button>
          )}
          <Button
            size="sm"
            variant="tertiary"
            onClick={() => void data.invalidate()}
          >
            刷新预算
          </Button>
        </div>
      </div>

      {policy && <BudgetUsage windows={windows} />}

      {windows
        .filter((window) => window.warned)
        .map((window) => (
          <Alert
            key={`${window.tier}-${window.kind}-${window.key}`}
            status="warning"
            role="status"
          >
            <AlertDescription>
              {window.tier === "primary" ? "主池" : "备用池"} ·{" "}
              {names[window.kind]} {window.key} 已达到预警阈值
            </AlertDescription>
          </Alert>
        ))}

      {editing && (
        <BudgetEditor
          key={policy?.revision ?? 0}
          bindingId={bindingId}
          policy={policy}
          storeId={storeId}
          services={services}
          onApplied={() => {
            setEditing(false);
            void data.invalidate();
          }}
        />
      )}

      {attempts.length > 0 && (
        <Field className="max-w-md">
          <FieldLabel>选择待核查预算尝试</FieldLabel>
          <Select value={selected ?? ""} onValueChange={setSelected}>
            <SelectTrigger
              aria-label="选择待核查预算尝试"
              placeholder="选择一条冻结记录进行核查"
            />
            <SelectContent>
              {attempts.map((item) => (
                <SelectItem key={item.attemptKey} value={item.attemptKey}>
                  {item.model} ·{" "}
                  {new Date(item.createdAt).toLocaleString("zh-CN")} ·{" "}
                  {item.attemptKey.slice(0, 8)}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        </Field>
      )}

      {attempt && (
        <BudgetReviewControls
          key={`${attempt.attemptKey}:${attempt.revision}`}
          attempt={attempt}
          storeId={storeId}
          onApplied={() => {
            setSelected(null);
            void data.invalidate();
          }}
        />
      )}
    </section>
  );
}
