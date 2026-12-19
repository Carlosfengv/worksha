import { useId, useRef, useState } from "react";
import { Button } from "@/components/ui/button";
import { Switch } from "@/components/ui/switch";
import { Field, FieldGroup, FieldLabel } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { bytes } from "@/features/sessions/display";
import { useSharedRead } from "@/shared/hooks/use-shared-read";
import { createReadResource } from "@/shared/lib/read-resource";
import { backendReadEpoch } from "@/shared/lib/backend-recovery";
import { useBackendReadEpoch } from "@/shared/hooks/use-backend-read-epoch";
import { settingsApi } from "../api";
import type { NativeStorageStatus, NativeStorageSettings } from "../types";

const resource = createReadResource(settingsApi.nativeStorage, {
  interval: 15000,
});
const time = (stamp: string | null) =>
  stamp ? new Date(stamp).toLocaleString() : "暂无记录";

export function NativeStorage() {
  const { data, loading, error, reload } = useSharedRead(resource);
  return (
    <section aria-label="原生会话与数仓" className="max-w-3xl space-y-4">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <h2 className="text-title font-medium">原生会话与数仓</h2>
        <Button
          size="sm"
          variant="secondary"
          disabled={loading}
          onClick={() => void reload()}
        >
          刷新状态
        </Button>
      </div>
      {error && (
        <p role="alert" className="text-label text-fg-danger">
          {error}
        </p>
      )}
      {data ? (
        <StorageForm
          key={data.storeId}
          status={data}
          reload={reload}
          stale={!!error}
        />
      ) : (
        !error && (
          <p role="status" className="text-body text-fg-muted">
            正在读取存储设置…
          </p>
        )
      )}
    </section>
  );
}
type Intent = "save" | "rebuild" | "clear";
function StorageForm({
  status,
  reload,
  stale,
}: {
  status: NativeStorageStatus;
  reload: () => Promise<unknown>;
  stale: boolean;
}) {
  const id = useId();
  const epoch = useBackendReadEpoch();
  const [draft, setDraft] = useState<{
    value: NativeStorageSettings;
    revision: number;
    epoch: symbol;
  }>();
  const [saved, setSaved] = useState<NativeStorageStatus>();
  const current = saved && saved.revision > status.revision ? saved : status;
  const [password, setPassword] = useState("");
  const [confirmation, setConfirmation] = useState<{
    intent: Intent;
    revision: number;
    epoch: symbol;
  }>();
  const pending = confirmation?.intent;
  const confirm = (intent: Intent) =>
    setConfirmation({ intent, revision: current.revision, epoch });
  const expired =
    !!confirmation &&
    (confirmation.revision !== current.revision ||
      confirmation.epoch !== epoch);
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState("");
  const [notice, setNotice] = useState("");
  const lock = useRef(false);
  const value = draft?.value ?? current.value;
  const conflict =
    !!draft && (draft.revision !== current.revision || draft.epoch !== epoch);
  const disabled = busy || conflict || stale || expired;
  const remote = value.clickhouse;
  const update = (patch: Partial<NativeStorageSettings>) => {
    setNotice("");
    setProblem("");
    setDraft({
      value: { ...value, ...patch },
      revision: current.revision,
      epoch,
    });
  };
  const reset = () => {
    setPassword("");
    setDraft(undefined);
    setProblem("");
    setNotice("");
    setConfirmation(undefined);
  };
  async function choose() {
    if (lock.current) return;
    lock.current = true;
    setBusy(true);
    try {
      const directory = await settingsApi.chooseNativeStorageDirectory();
      if (directory && backendReadEpoch() === epoch) update({ directory });
    } catch (reason) {
      setProblem(reason instanceof Error ? reason.message : "没有选择目录");
    } finally {
      lock.current = false;
      setBusy(false);
    }
  }
  async function commit(intent: Intent) {
    if (disabled || lock.current) return;
    lock.current = true;
    setBusy(true);
    setProblem("");
    setNotice("");
    const next =
      intent === "clear" ? { ...current.value, enabled: false } : value;
    try {
      const response = await settingsApi.saveNativeStorage({
        storeId: current.storeId,
        revision: current.revision,
        value: next.enabled
          ? next
          : { ...next, bodies: false, localWarehouse: false, clickhouse: null },
        password:
          next.enabled && next.clickhouse && password ? password : undefined,
        rebuild: intent === "rebuild",
      });
      if (backendReadEpoch() !== epoch) return;
      setSaved(response);
      reset();
      setNotice(
        response.value.enabled
          ? "设置已保存，后台将检查已授权的来源。"
          : "会话缓存已关闭，本地索引和数仓已清理。",
      );
    } catch (reason) {
      setProblem(reason instanceof Error ? reason.message : "存储操作未完成");
    } finally {
      setConfirmation(undefined);
      lock.current = false;
      setBusy(false);
      void reload();
    }
  }
  const askExternal =
    !!remote &&
    JSON.stringify(remote) !== JSON.stringify(current.value.clickhouse);
  const needsConfirm = current.value.enabled || value.bodies || askExternal;
  const selected = pending === "clear" || !value.enabled;
  return (
    <form
      className="space-y-4 rounded-xl border border-border bg-surface-base p-4"
      onSubmit={(event) => {
        event.preventDefault();
        if (needsConfirm) confirm("save");
        else void commit("save");
      }}
    >
      <div className="flex flex-wrap items-center justify-between gap-3">
        <Switch
          label="持久化原生会话索引"
          checked={value.enabled}
          disabled={disabled}
          onCheckedChange={(enabled) => update({ enabled })}
        />
        <span className="text-label tabular-nums text-fg-muted">
          已用 {bytes(current.bytes)} · 上限 {current.value.maxMib} MiB
        </span>
      </div>
      <p className="text-label text-fg-muted">
        重启时复用未变化的会话。索引包含标题、项目路径和调用摘要，标题可能来自首条消息。模型用量缓存也计入容量。
      </p>
      {current.error && (
        <p role="alert" className="text-label text-fg-danger">
          {current.error}
        </p>
      )}
      {current.value.enabled && (
        <div className="space-y-1 text-label text-fg-muted" role="status">
          <p className="tabular-nums">
            已缓存 {current.count?.toLocaleString() ?? "未知"} 个会话 · 本次恢复{" "}
            {current.restored.toLocaleString()} 个 · 已淘汰{" "}
            {current.evicted?.toLocaleString() ?? "未知"} 个
          </p>
          <p>最近检查 {time(current.lastScan)}</p>
          <p className="break-all">{current.path}</p>
        </div>
      )}
      {value.enabled && (
        <>
          <div className="space-y-2 border-t border-border-subtle pt-4">
            <h3 className="text-body font-medium">本地存储位置</h3>
            <div className="flex flex-wrap items-center gap-2">
              <span className="min-w-0 flex-1 break-all text-label text-fg-muted">
                {value.directory ?? "应用数据目录"}
              </span>
              <Button
                size="sm"
                type="button"
                variant="secondary"
                disabled={disabled}
                onClick={() => void choose()}
              >
                选择目录
              </Button>
              {value.directory && (
                <Button
                  size="sm"
                  type="button"
                  variant="secondary"
                  disabled={disabled}
                  onClick={() => update({ directory: null })}
                >
                  使用默认目录
                </Button>
              )}
            </div>
          </div>
          <FieldGroup className="grid-cols-1 sm:grid-cols-3">
            <Field>
              <FieldLabel htmlFor={id + "-count"}>最多缓存会话数</FieldLabel>
              <Input
                id={id + "-count"}
                type="number"
                size="sm"
                required
                min={1}
                max={1000000}
                disabled={disabled}
                value={value.maxSessions || ""}
                onChange={(e) =>
                  update({ maxSessions: Number(e.target.value) })
                }
              />
            </Field>
            <Field>
              <FieldLabel htmlFor={id + "-size"}>容量上限（MiB）</FieldLabel>
              <Input
                id={id + "-size"}
                type="number"
                size="sm"
                required
                min={16}
                max={102400}
                disabled={disabled}
                value={value.maxMib || ""}
                onChange={(e) => update({ maxMib: Number(e.target.value) })}
              />
            </Field>
            <Field>
              <FieldLabel htmlFor={id + "-days"}>保留天数</FieldLabel>
              <Input
                id={id + "-days"}
                type="number"
                size="sm"
                placeholder="不限"
                min={1}
                max={36500}
                disabled={disabled}
                value={value.retentionDays ?? ""}
                onChange={(e) =>
                  update({
                    retentionDays: e.target.value
                      ? Number(e.target.value)
                      : null,
                  })
                }
              />
            </Field>
          </FieldGroup>
          <p className="text-label text-fg-muted">
            数量上限适用于会话索引。索引、数仓和同步队列共用容量。超限时优先回收旧索引并保留文件指纹，重启后可能只显示部分历史。提高上限或重建可重新读取原文件。
          </p>
          <Switch
            label="索引会话标题、项目和分支"
            checked={value.search}
            disabled={disabled}
            onCheckedChange={(search) =>
              update({ search, bodies: search && value.bodies })
            }
          />
          <Switch
            label="额外保存并搜索对话正文"
            checked={value.bodies}
            disabled={disabled || !value.search}
            onCheckedChange={(bodies) => update({ bodies })}
          />
          {value.bodies && (
            <p className="text-label text-fg-muted">
              用户和助手消息会以明文保存在所选目录，可能包含敏感信息。单个会话正文超过
              16 MiB 时只索引摘要。工具参数与输出不参与全文索引。
            </p>
          )}
          <div className="space-y-3 border-t border-border-subtle pt-4">
            <Switch
              label="本地轻量数仓"
              checked={value.localWarehouse}
              disabled={disabled}
              onCheckedChange={(localWarehouse) => update({ localWarehouse })}
            />
            <p className="text-label text-fg-muted">
              复用 SQLite，按 UTC
              日期、来源和模型汇总用量，与会话索引共用容量上限。
            </p>
            {current.value.localWarehouse && value.localWarehouse && (
              <div className="space-y-1 text-label tabular-nums">
                {current.daily.length === 0 ? (
                  <p className="text-fg-muted">暂无每日统计</p>
                ) : (
                  current.daily.map((day) => (
                    <div key={day.day} className="grid grid-cols-3 gap-2">
                      <span>
                        {day.day === "unknown" ? "时间未知" : day.day}
                      </span>
                      <span className="text-right">
                        {day.calls.toLocaleString()} 次调用
                      </span>
                      <span className="text-right">
                        {day.tokens?.toLocaleString() ?? "未知"} Token
                      </span>
                    </div>
                  ))
                )}
              </div>
            )}
            <Switch
              label="同步到外部 ClickHouse"
              checked={!!remote}
              disabled={disabled}
              onCheckedChange={(enabled) => {
                setPassword("");
                update({
                  clickhouse: enabled
                    ? { url: "", database: "default", user: "default" }
                    : null,
                });
              }}
            />
            {remote && (
              <>
                <p className="text-label text-fg-muted">
                  发送去标识化的会话编号、来源、模型、日期和用量。密码保存在系统钥匙串。关闭同步会清空待发送记录，已发送的数据由目标端保留。
                </p>
                <Field>
                  <FieldLabel htmlFor={id + "-url"}>
                    ClickHouse HTTP 接口
                  </FieldLabel>
                  <Input
                    id={id + "-url"}
                    type="url"
                    required
                    size="sm"
                    placeholder="https://warehouse.example.com:8443"
                    disabled={disabled}
                    value={remote.url}
                    onChange={(e) => {
                      setPassword("");
                      update({
                        clickhouse: { ...remote, url: e.target.value },
                      });
                    }}
                  />
                </Field>
                <FieldGroup className="grid-cols-1 sm:grid-cols-3">
                  <Field>
                    <FieldLabel htmlFor={id + "-db"}>数据库</FieldLabel>
                    <Input
                      id={id + "-db"}
                      required
                      size="sm"
                      disabled={disabled}
                      value={remote.database}
                      onChange={(e) => {
                        setPassword("");
                        update({
                          clickhouse: { ...remote, database: e.target.value },
                        });
                      }}
                    />
                  </Field>
                  <Field>
                    <FieldLabel htmlFor={id + "-user"}>用户名</FieldLabel>
                    <Input
                      id={id + "-user"}
                      required
                      size="sm"
                      disabled={disabled}
                      value={remote.user}
                      onChange={(e) => {
                        setPassword("");
                        update({
                          clickhouse: { ...remote, user: e.target.value },
                        });
                      }}
                    />
                  </Field>
                  <Field>
                    <FieldLabel htmlFor={id + "-key"}>密码</FieldLabel>
                    <Input
                      id={id + "-key"}
                      type="password"
                      autoComplete="new-password"
                      size="sm"
                      placeholder={
                        current.credentialSaved && !askExternal
                          ? "留空沿用钥匙串"
                          : "可选"
                      }
                      disabled={disabled}
                      value={password}
                      onChange={(e) => {
                        setPassword(e.target.value);
                        update({});
                      }}
                    />
                  </Field>
                </FieldGroup>
                {current.value.clickhouse && (
                  <p className="text-label text-fg-muted">
                    待同步 {current.pending ?? "未知"} 条 · 最近成功{" "}
                    {time(current.lastSync)}
                  </p>
                )}
                {current.syncError && (
                  <p role="alert" className="text-label text-fg-danger">
                    {current.syncError}
                  </p>
                )}
              </>
            )}
          </div>
        </>
      )}
      {conflict && (
        <p role="alert" className="text-label text-fg-danger">
          后台或设置已变化，请放弃草稿后重新编辑。
        </p>
      )}
      {problem && (
        <p role="alert" className="text-label text-fg-danger">
          {problem}
        </p>
      )}
      {notice && (
        <p role="status" className="text-label text-fg-muted">
          {notice}
        </p>
      )}
      {(draft || current.value.enabled) && (
        <div className="flex flex-wrap gap-2">
          <Button size="sm" type="submit" disabled={disabled || !draft}>
            {busy ? "处理中…" : "保存设置"}
          </Button>
          {draft ? (
            <Button
              size="sm"
              type="button"
              variant="secondary"
              disabled={busy}
              onClick={reset}
            >
              放弃草稿
            </Button>
          ) : (
            <>
              <Button
                size="sm"
                variant="secondary"
                type="button"
                disabled={disabled}
                onClick={() => confirm("rebuild")}
              >
                重建索引
              </Button>
              <Button
                size="sm"
                variant="secondary"
                type="button"
                disabled={disabled}
                onClick={() => confirm("clear")}
              >
                清理并关闭
              </Button>
            </>
          )}
        </div>
      )}
      <Dialog
        open={!!pending}
        onOpenChange={(open) => {
          if (!open && !busy) setConfirmation(undefined);
        }}
      >
        <DialogContent>
          <DialogHeader>
            <DialogTitle>
              {selected
                ? "清理并关闭会话缓存？"
                : pending === "rebuild"
                  ? "重建会话索引？"
                  : "确认存储设置"}
            </DialogTitle>
            <DialogDescription>
              {selected
                ? "清除本地会话索引、正文、统计数仓及待同步记录，保留原生文件与独立模型用量缓存。"
                : pending === "rebuild"
                  ? "从已授权的原生来源重新读取。本地统计和待同步记录会根据可读取的历史重新生成。"
                  : "更换位置或重建时会清理旧缓存，并从仍可读取的会话重新生成统计和同步记录。降低留存上限会回收较早的数据。"}
              {!selected && value.bodies && " 将在所选目录保存对话正文。"}
              {!selected &&
                remote &&
                ` 将以 ${remote.user} 向 ${remote.url} 的 ${remote.database} 数据库发送会话用量统计。`}
            </DialogDescription>
          </DialogHeader>
          {expired && (
            <p role="alert" className="text-label text-fg-danger">
              后台或存储设置已变化，请取消并重新确认。
            </p>
          )}
          <DialogFooter>
            <Button
              variant="secondary"
              disabled={busy}
              onClick={() => setConfirmation(undefined)}
            >
              取消
            </Button>
            <Button
              disabled={disabled}
              onClick={() => {
                if (pending) void commit(pending);
              }}
            >
              确认
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </form>
  );
}
