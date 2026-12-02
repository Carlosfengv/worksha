import { useId, useState } from "react";
import { Alert, AlertDescription } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import { Field, FieldLabel } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { iamApi } from "./api";
import { useIamAction } from "./actions";
import type { MemberDailyQuota, MemberQuota } from "./types";

export function QuotaUsage({ daily }: { daily: MemberDailyQuota }) {
  const format = (amount: number) => amount.toLocaleString("zh-CN");
  return (
    <span className="tabular-nums">
      已用 {format(daily.used)} / {format(daily.limit)} Token · 可用{" "}
      {format(daily.remaining)}
      {daily.reserved > 0 && ` · 预留 ${format(daily.reserved)}`}
      {daily.uncertain > 0 && ` · 待确认 ${format(daily.uncertain)}`}
    </span>
  );
}

export function MemberQuotaEditor({
  accountId,
  quota,
  storeId,
  onSaved,
}: {
  accountId: string;
  quota: MemberQuota;
  storeId: string;
  onSaved: () => Promise<void>;
}) {
  const id = useId();
  const action = useIamAction();
  const [amount, setAmount] = useState(String(quota.daily?.limit ?? ""));
  const tokens = Number(amount);
  const valid = /^\d+$/.test(amount) && tokens > 0 && tokens <= 1e15;
  return (
    <form
      className="space-y-2"
      onSubmit={(event) => {
        event.preventDefault();
        if (!valid || action.busy || tokens === quota.daily?.limit) return;
        void action.run(async () => {
          await iamApi.setMemberQuota({
            accountId,
            storeId,
            serviceId: quota.serviceId,
            expectedRevision: quota.revision,
            dailyTokens: tokens,
          });
          await onSaved();
        });
      }}
    >
      <div className="flex flex-wrap items-end gap-2">
        <Field className="w-44">
          <FieldLabel htmlFor={id}>日 Token 上限（UTC）</FieldLabel>
          <Input
            id={id}
            type="number"
            min={1}
            max={1e15}
            step={1}
            size="sm"
            value={amount}
            onChange={(event) => setAmount(event.target.value)}
            disabled={action.busy}
          />
        </Field>
        <Button
          type="submit"
          size="sm"
          disabled={!valid || action.busy || tokens === quota.daily?.limit}
        >
          保存日额度
        </Button>
      </div>
      <p className="text-label text-fg-muted">
        {quota.daily ? (
          <QuotaUsage daily={quota.daily} />
        ) : (
          "成员调用前需要设置日额度并启用本机回环网关。"
        )}
      </p>
      {action.error && (
        <Alert status="danger" role="alert">
          <AlertDescription>{action.error}</AlertDescription>
        </Alert>
      )}
    </form>
  );
}
