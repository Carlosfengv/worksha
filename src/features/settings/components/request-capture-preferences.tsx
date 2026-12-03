import { useId, useRef, useState, type FormEvent } from "react";
import { Button } from "@/components/ui/button";
import { Field, FieldGroup, FieldLabel } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { Switch } from "@/components/ui/switch";
import { bytes } from "@/features/sessions/display";
import { useBackendReadEpoch } from "@/shared/hooks/use-backend-read-epoch";
import { useSharedRead } from "@/shared/hooks/use-shared-read";
import { backendReadEpoch } from "@/shared/lib/backend-recovery";
import { createReadResource } from "@/shared/lib/read-resource";
import { settingsApi } from "../api";
import type { RequestCaptureStatus } from "../types";

const captureSettings = createReadResource(
  () => settingsApi.requestCaptureSettings(),
  { interval: 30_000 },
);
const mib = { min: 1, max: 256 };
const requests = { min: 1, max: 5000 };

type Fields = {
  enabled: boolean;
  maxMib: string;
  maxRequests: string;
};

export function RequestCapturePreferences() {
  const id = useId();
  const epoch = useBackendReadEpoch();
  const { data, error, loading, reload } = useSharedRead(captureSettings);
  const [saved, setSaved] = useState<{
    epoch: symbol;
    status: RequestCaptureStatus;
  }>();
  const [draft, setDraft] = useState<{
    storeId: string;
    revision: number;
    epoch: symbol;
    fields: Fields;
  }>();
  const [message, setMessage] = useState<{ text: string; failed: boolean }>();
  const [saving, setSaving] = useState(false);
  const locked = useRef(false);
  const current =
    saved?.epoch === epoch &&
    saved.status.storeId === data?.storeId &&
    saved.status.revision > data.revision
      ? saved.status
      : data;
  const fields =
    draft?.fields ??
    (current && {
      enabled: current.value.enabled,
      maxMib: String(current.value.maxMib),
      maxRequests: String(current.value.maxRequests),
    });
  const conflict =
    draft &&
    (draft.epoch !== epoch ||
      draft.storeId !== current?.storeId ||
      draft.revision !== current?.revision);
  const value = fields && {
    enabled: fields.enabled,
    maxMib: Number(fields.maxMib),
    maxRequests: Number(fields.maxRequests),
  };
  const dirty =
    !!draft &&
    !!value &&
    (value.enabled !== current?.value.enabled ||
      value.maxMib !== current?.value.maxMib ||
      value.maxRequests !== current?.value.maxRequests);
  const update = (patch: Partial<Fields>) => {
    if (!fields || !current || conflict) return;
    setDraft({
      storeId: current.storeId,
      revision: current.revision,
      epoch,
      fields: { ...fields, ...patch },
    });
    setMessage(undefined);
  };
  const reset = () => {
    setDraft(undefined);
    setMessage(undefined);
    void reload();
  };

  async function save(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (
      locked.current ||
      !dirty ||
      conflict ||
      !current ||
      error ||
      !value ||
      !Number.isInteger(value.maxMib) ||
      value.maxMib < mib.min ||
      value.maxMib > mib.max ||
      !Number.isInteger(value.maxRequests) ||
      value.maxRequests < requests.min ||
      value.maxRequests > requests.max
    )
      return;
    locked.current = true;
    setSaving(true);
    setMessage(undefined);
    try {
      const status = await settingsApi.saveRequestCaptureSettings({
        storeId: current.storeId,
        expectedRevision: current.revision,
        value,
      });
      if (backendReadEpoch() !== epoch) return;
      setSaved({ epoch, status });
      setDraft(undefined);
      setMessage({ text: "正文采集与留存设置已保存。", failed: false });
      void reload();
    } catch (reason) {
      if (backendReadEpoch() === epoch) {
        setMessage({
          text: reason instanceof Error ? reason.message : String(reason),
          failed: true,
        });
        void reload();
      }
    } finally {
      locked.current = false;
      setSaving(false);
    }
  }

  return (
    <section
      aria-labelledby={id}
      className="max-w-3xl space-y-4 rounded-xl border border-border bg-surface-base p-4"
    >
      <div className="space-y-1">
        <h2 id={id} className="text-title font-medium">
          网关正文采集与留存
        </h2>
        <p className="text-body text-fg-muted">
          请求与响应正文先脱敏再保存在本机，最长保留 24 小时。
          达到容量或条数上限时，从最旧的请求开始回收正文。
        </p>
      </div>
      {!fields && !error && (
        <p role="status" className="text-label text-fg-muted">
          正在读取正文留存设置…
        </p>
      )}
      {error && (
        <div className="flex flex-wrap items-center gap-2">
          <p role="alert" className="text-label text-fg-danger">
            {error}
          </p>
          <Button size="sm" variant="secondary" onClick={() => void reload()}>
            重新读取
          </Button>
        </div>
      )}
      {current && fields && (
        <form className="space-y-3" onSubmit={(event) => void save(event)}>
          <Switch
            label="默认采集网关正文"
            checked={fields.enabled}
            disabled={saving || !!conflict || !!error}
            onCheckedChange={(enabled) => update({ enabled })}
          />
          <FieldGroup className="max-w-lg grid-cols-1 sm:grid-cols-2">
            <Field>
              <FieldLabel htmlFor={`${id}-size`}>
                正文容量上限（MiB）
              </FieldLabel>
              <Input
                id={`${id}-size`}
                type="number"
                size="sm"
                {...mib}
                step={1}
                required
                disabled={saving || !!conflict || !!error}
                value={fields.maxMib}
                onChange={(event) => update({ maxMib: event.target.value })}
              />
            </Field>
            <Field>
              <FieldLabel htmlFor={`${id}-count`}>最多保留请求数</FieldLabel>
              <Input
                id={`${id}-count`}
                type="number"
                size="sm"
                {...requests}
                step={1}
                required
                disabled={saving || !!conflict || !!error}
                value={fields.maxRequests}
                onChange={(event) =>
                  update({ maxRequests: event.target.value })
                }
              />
            </Field>
          </FieldGroup>
          <p className="text-label text-fg-muted tabular-nums">
            已保存正文 {bytes(current.usedBytes)} / {current.value.maxMib} MiB
            {" · "}
            {current.usedRequests.toLocaleString("zh-CN")} /{" "}
            {current.value.maxRequests.toLocaleString("zh-CN")} 条请求
          </p>
          <div className="flex flex-wrap items-center gap-2">
            <Button
              type="submit"
              size="sm"
              disabled={!dirty || !!conflict || !!error || loading}
              loading={saving}
            >
              保存正文设置
            </Button>
            {draft && (
              <Button
                type="button"
                size="sm"
                variant="tertiary"
                onClick={reset}
                disabled={saving}
              >
                {conflict ? "读取当前设置" : "撤销正文设置修改"}
              </Button>
            )}
          </div>
          {conflict && (
            <p role="alert" className="text-label text-fg-danger">
              正文设置已变化。请读取当前设置后再编辑。
            </p>
          )}
          {message && !conflict && (
            <p
              role={message.failed ? "alert" : "status"}
              className={
                message.failed
                  ? "text-label text-fg-danger"
                  : "text-label text-fg-muted"
              }
            >
              {message.text}
            </p>
          )}
        </form>
      )}
    </section>
  );
}
