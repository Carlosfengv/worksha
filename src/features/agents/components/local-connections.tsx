import { useState } from "react";
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  DetailList,
  DetailListItem,
  DetailListLabel,
  DetailListValue,
} from "@/components/ui/detail-list";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Field, FieldGroup, FieldLabel } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { InputCopy } from "@/components/ui/input-copy";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
} from "@/components/ui/select";
import { useIcon } from "@/lib/icon-context";
import { useSharedRead } from "@/shared/hooks/use-shared-read";
import { createReadResource } from "@/shared/lib/read-resource";
import { modelServicesResource } from "@/features/model-services/queries";
import { localConnectionsApi, type LocalBinding } from "../api";
import { BindingBudget } from "./binding-budget";

const connectionsResource = createReadResource(localConnectionsApi.list, {
  interval: false,
});
const bindingsResource = createReadResource(localConnectionsApi.budgets, {
  interval: false,
});

function Connections({ onClose }: { onClose?: () => void }) {
  const Close = useIcon("x");
  const connections = useSharedRead(connectionsResource);
  const bindings = useSharedRead(bindingsResource);
  const services = useSharedRead(modelServicesResource).data?.services ?? [];
  const [name, setName] = useState("");
  const [serviceId, setService] = useState<string | null>(null);
  const [bindingId, setBinding] = useState<string | null>(null);
  const [showArchive, setShowArchive] = useState(false);
  const items = bindings.data?.items ?? [];
  const archived = items.filter((item) => item.lifecycle === "archived");
  const available = items.filter((item) => item.lifecycle !== "archived");
  const selected = items.find((item) => item.bindingId === bindingId);
  const [confirm, setConfirm] = useState<{
    entry: LocalBinding;
    kind: "rotate" | "revoke";
  } | null>(null);
  const [status, setStatus] = useState("");
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const storeId = connections.data?.storeId;
  const entry = connections.data?.items.find(
    (item) => item.bindingId === bindingId,
  );
  const service = services.find((service) => service.id === serviceId);
  const op = () => ({ storeId: storeId!, operationId: crypto.randomUUID() });
  const write = async (
    input: Parameters<typeof localConnectionsApi.write>[0],
  ) => {
    setBusy(true);
    setError("");
    setStatus("");
    try {
      const result = await localConnectionsApi.write(input);
      if (result.saveError) setError(result.saveError);
      else if (result.cancelled) setStatus("已取消文件选择。");
      else if (result.receipt) {
        const receipt = result.receipt;
        setStatus(
          {
            active: "已保存并激活本机连接。",
            pending: "连接待激活，请核对原连接文件。",
            revoked: "连接已撤销。",
            cancelled: "待激活操作已取消。",
          }[receipt.state],
        );
        if (receipt.state === "active") setBinding(receipt.bindingId);
      }
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : String(reason));
    } finally {
      await Promise.all([connections.invalidate(), bindings.invalidate()]);
      setBusy(false);
      setConfirm(null);
    }
  };
  const choose = (kind: "rotate" | "revoke", entry: LocalBinding) =>
    setConfirm({ kind, entry });

  return (
    <section
      aria-label="本机连接与绑定预算管理"
      className="space-y-4 rounded-xl border border-border bg-surface-floating p-4 shadow-xs"
    >
      <div className="flex items-start justify-between gap-3 border-b border-border-subtle pb-3">
        <div>
          <h3 className="text-body font-semibold text-fg-default">
            本机通用连接与绑定预算
          </h3>
          <p className="mt-0.5 text-label text-fg-muted">
            为任意支持 OpenAI Chat Completions
            的本机脚本或工具签发独立连接文件（Base URL +
            Key），并配置会话/日/月预算上限。
          </p>
        </div>
        {onClose && (
          <Button
            variant="ghost"
            size="xs"
            iconOnly
            aria-label="关闭本机连接面板"
            onClick={onClose}
          >
            <Close aria-hidden="true" />
          </Button>
        )}
      </div>

      {(connections.error || bindings.error || error) && (
        <Alert status="danger" role="alert">
          <AlertTitle>本机连接操作提示</AlertTitle>
          <AlertDescription>
            {error || connections.error || bindings.error}
          </AlertDescription>
        </Alert>
      )}
      {status && (
        <Alert role="status">
          <AlertDescription>{status}</AlertDescription>
        </Alert>
      )}

      <section
        aria-label="添加本机连接"
        className="rounded-lg border border-border-subtle bg-surface-base p-3.5"
      >
        <FieldGroup className="grid items-end gap-3 md:grid-cols-[minmax(0,1fr)_minmax(0,1fr)_auto]">
          <Field>
            <FieldLabel>本机连接名称</FieldLabel>
            <Input
              aria-label="本机连接名称"
              placeholder="例如：本地评估脚本"
              value={name}
              maxLength={80}
              onChange={(e) => setName(e.target.value)}
            />
          </Field>
          <Field>
            <FieldLabel>本机连接模型服务</FieldLabel>
            <Select value={serviceId ?? ""} onValueChange={setService}>
              <SelectTrigger
                aria-label="本机连接模型服务"
                placeholder="选择已发布模型服务"
              />
              <SelectContent>
                {services.map((service) => (
                  <SelectItem key={service.id} value={service.id}>
                    {service.name}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
          </Field>
          <Button
            disabled={busy || !storeId || !service || !name.trim()}
            onClick={() => {
              if (service)
                void write({
                  kind: "create",
                  query: op(),
                  name,
                  serviceId: service.id,
                  serviceVersion: service.versionId,
                });
            }}
          >
            保存连接文件并激活
          </Button>
        </FieldGroup>
        <p className="mt-2 text-label text-fg-muted">
          Chat Completions 协议 ·
          连接文件仅写入你选择的本机路径，后台只保存密钥摘要。
        </p>
      </section>

      {!!connections.data?.pending.length && (
        <Alert status="warning" aria-label="待激活连接">
          <AlertTitle>待激活连接</AlertTitle>
          <AlertDescription className="space-y-2">
            {connections.data.pending.map((receipt) => (
              <div
                key={receipt.operationId}
                className="flex flex-wrap items-center gap-2"
              >
                <span className="font-mono text-label">
                  {receipt.bindingId} · Key v{receipt.keyVersion}
                </span>
                <Button
                  size="sm"
                  disabled={busy}
                  onClick={() =>
                    void write({
                      kind: "resume",
                      query: {
                        storeId: storeId!,
                        operationId: receipt.operationId,
                      },
                    })
                  }
                >
                  核对原文件并激活
                </Button>
                <Button
                  size="sm"
                  disabled={busy}
                  variant="tertiary"
                  onClick={() =>
                    void write({
                      kind: "cancel",
                      query: {
                        storeId: storeId!,
                        operationId: receipt.operationId,
                      },
                    })
                  }
                >
                  取消待激活操作
                </Button>
              </div>
            ))}
          </AlertDescription>
        </Alert>
      )}

      {!!bindings.data?.items.length && (
        <Field className="max-w-md">
          <FieldLabel>选择本机绑定详情</FieldLabel>
          {archived.length > 0 && (
            <Button
              size="sm"
              variant="tertiary"
              aria-pressed={showArchive}
              onClick={() => {
                if (showArchive && selected?.lifecycle === "archived")
                  setBinding(null);
                setShowArchive(!showArchive);
              }}
            >
              {showArchive ? "隐藏" : "显示"}已归档绑定（{archived.length}）
            </Button>
          )}
          <Select value={bindingId ?? ""} onValueChange={setBinding}>
            <SelectTrigger
              aria-label="选择本机绑定详情"
              placeholder="选择已创建的连接绑定"
            />
            <SelectContent>
              {(showArchive ? [...available, ...archived] : available).map(
                (item) => {
                  const entryName = connections.data?.items.find(
                    (entry) => entry.bindingId === item.bindingId,
                  )?.name;
                  return (
                    <SelectItem key={item.bindingId} value={item.bindingId}>
                      {item.lifecycle === "archived" && "已归档 · "}
                      {item.lifecycle === "needsReview" && "待核查 · "}
                      {item.lifecycle === "referenced" && "目录引用 · "}
                      {item.lifecycle === "pending" && "待应用 · "}
                      {item.lifecycle === "cleanupPending" && "待回收 · "}
                      {entryName ??
                        `${item.agentId} · ${item.model} · ${item.bindingId.slice(0, 8)}`}
                    </SelectItem>
                  );
                },
              )}
            </SelectContent>
          </Select>
        </Field>
      )}

      {entry && (
        <section
          aria-label="本机连接详情"
          className="space-y-3 rounded-lg border border-border-subtle bg-surface-base p-3.5"
        >
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div className="flex items-center gap-2">
              <h4 className="text-body font-semibold text-fg-default">
                {entry.name}
              </h4>
              <Badge size="sm" status={entry.revoked ? "neutral" : "success"}>
                Key v{entry.keyVersion} · {entry.revoked ? "已撤销" : "已激活"}
              </Badge>
            </div>
            {!entry.revoked && (
              <div className="flex flex-wrap gap-2">
                <Button
                  size="sm"
                  disabled={busy}
                  variant="tertiary"
                  onClick={() => choose("rotate", entry)}
                >
                  轮换 Key
                </Button>
                <Button
                  size="sm"
                  disabled={busy}
                  variant="destructive"
                  onClick={() => choose("revoke", entry)}
                >
                  撤销绑定
                </Button>
              </div>
            )}
          </div>
          <DetailList>
            <DetailListItem>
              <DetailListLabel>本机入口地址</DetailListLabel>
              <DetailListValue className="min-w-0">
                <InputCopy value={entry.baseUrl} label="本机连接 Base URL" />
              </DetailListValue>
            </DetailListItem>
          </DetailList>
        </section>
      )}

      {bindingId && (
        <BindingBudget
          key={bindingId}
          bindingId={bindingId}
          services={services.filter(
            (service) => service.id !== entry?.serviceId,
          )}
          revoked={
            selected?.lifecycle === "archived" ||
            selected?.lifecycle === "cleanupPending" ||
            (entry?.revoked ?? selected?.revoked ?? false)
          }
        />
      )}

      <Dialog
        open={confirm !== null}
        onOpenChange={(open) => {
          if (!open && !busy) setConfirm(null);
        }}
      >
        <DialogContent>
          <DialogHeader>
            <DialogTitle>
              {confirm?.kind === "rotate" ? "轮换 Key" : "撤销绑定"}
            </DialogTitle>
            <DialogDescription>
              {confirm?.kind === "rotate"
                ? "保存新的连接文件后，旧 Key 立即失效。"
                : "现有 Key 将失效，已记录的账本与历史仍可查询。"}
            </DialogDescription>
          </DialogHeader>
          <DialogFooter>
            <Button
              variant="tertiary"
              disabled={busy}
              onClick={() => setConfirm(null)}
            >
              取消
            </Button>
            <Button
              variant={confirm?.kind === "revoke" ? "destructive" : "primary"}
              disabled={busy}
              onClick={() => {
                if (confirm)
                  void write({
                    kind: confirm.kind,
                    query: op(),
                    bindingId: confirm.entry.bindingId,
                    expectedKeyVersion: confirm.entry.keyVersion,
                  });
              }}
            >
              确认
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </section>
  );
}

export function LocalConnectionsPanel({ onClose }: { onClose?: () => void }) {
  return <Connections onClose={onClose} />;
}

export function LocalConnections() {
  const [open, setOpen] = useState(false);
  const Plus = useIcon("plus");
  return (
    <section aria-label="本机连接" className="space-y-3">
      <Button
        variant="tertiary"
        size="sm"
        leadingIcon={open ? undefined : Plus}
        aria-expanded={open}
        onClick={() => setOpen(!open)}
      >
        {open ? "收起本机连接与预算" : "添加本机通用连接"}
      </Button>
      {open && <Connections onClose={() => setOpen(false)} />}
    </section>
  );
}
