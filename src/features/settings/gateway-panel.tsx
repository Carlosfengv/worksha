import { useMemo, useState, useLayoutEffect, useRef, useEffect } from "react";
import type { ColumnDef } from "@tanstack/react-table";
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  DetailList,
  DetailListItem,
  DetailListLabel,
  DetailListValue,
} from "@/components/ui/detail-list";
import { InputCopy } from "@/components/ui/input-copy";
import { providerCosts } from "@/features/providers/usage-display";
import { ClientRequestAudit } from "@/features/observation/components/client-request-audit";
import { useWorkspaceNavigation } from "@/shared/hooks/use-workspace-navigation";
import { Input } from "@/components/ui/input";
import {
  Field,
  FieldDescription,
  FieldGroup,
  FieldLabel,
  Fieldset,
} from "@/components/ui/field";
import {
  InfoItem,
  InfoItemContent,
  InfoItemDescription,
  InfoItemLeading,
  InfoItemTitle,
} from "@/components/ui/info-item";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
} from "@/components/ui/select";
import {
  Combobox,
  ComboboxContent,
  ComboboxEmpty,
  ComboboxInput,
  ComboboxItem,
  ComboboxList,
} from "@/components/ui/combobox";
import { DataTable, useDataTable } from "@/components/ui/data-table";
import {
  Dialog,
  DialogContent,
  DialogTitle,
  DialogDescription,
  DialogFooter,
  DialogHeader,
} from "@/components/ui/dialog";
import { availableProviderModelIds } from "@/features/providers/catalog";
import type { Provider } from "@/features/providers/types";
import { useTablePagination } from "@/shared/hooks/use-table-pagination";
import { dataTablePagination } from "@/shared/ui/data-table-labels";
import { EntityMark } from "@/shared/ui/entity-mark";
import { gatewayStatusResource } from "./queries";
import { useSharedRead } from "@/shared/hooks/use-shared-read";
import type {
  GatewayClient,
  GatewayClientDraft,
  GatewayClientUsage,
} from "./types";
import { useGatewayOperations } from "./use-gateway-operations";
import { GatewayOperationRecovery } from "./components/gateway-operation-recovery";

type Row = GatewayClient & { usage?: GatewayClientUsage; known: boolean };
const gatewayHref = (client: GatewayClient) =>
  `#/lan-gateway/${encodeURIComponent(client.id)}`;
const count = (value: number | null | undefined) =>
  value?.toLocaleString("zh-CN") ?? "未知";

const columns: ColumnDef<Row>[] = [
  {
    accessorKey: "name",
    header: "客户端",
    cell: ({ row: { original: client } }) => (
      <InfoItem className="px-0 py-0.5">
        <InfoItemLeading className="size-7 rounded-md border border-border-subtle bg-surface-raised">
          <EntityMark kind="agent" name={client.agent} size={14} />
        </InfoItemLeading>
        <InfoItemContent>
          <InfoItemTitle>
            <a
              className="font-medium hover:underline"
              href={gatewayHref(client)}
              data-workspace-resource
              data-workspace-title={`密钥 · ${client.name}`}
            >
              {client.name}
            </a>
          </InfoItemTitle>
          <InfoItemDescription className="font-mono">
            {client.id.slice(0, 8)} · {client.usage?.lastPeer ?? "最近 IP 未知"}
          </InfoItemDescription>
        </InfoItemContent>
      </InfoItem>
    ),
  },
  {
    id: "state",
    header: "状态 / 并发",
    cell: ({ row: { original: client } }) => (
      <div className="flex items-center gap-2">
        <Badge size="sm" status={client.enabled ? "success" : "neutral"}>
          {client.enabled ? "已启用" : "已撤销"}
        </Badge>
        <span className="font-mono text-label text-fg-muted tabular-nums">
          · {client.active} / {client.concurrency}
        </span>
      </div>
    ),
  },
  {
    id: "usage",
    header: "近 7 天请求 / Token",
    cell: ({ row: { original: client } }) =>
      client.known
        ? `${count(client.usage?.requests7d ?? 0)} 次 · ${count(client.usage ? client.usage.usage7d.totalTokens : 0)} tok`
        : "未知",
  },
  {
    id: "cost",
    header: "近 7 天费用",
    cell: ({ row: { original: client } }) =>
      client.usage
        ? providerCosts(client.usage.cost7d)
        : client.known
          ? "无请求"
          : "未知",
  },
];

export function GatewayPanel({
  providers,
  storeId,
  selectedId,
}: {
  providers: Provider[];
  storeId?: string;
  selectedId?: string;
}) {
  const resource = useSharedRead(gatewayStatusResource);
  const status = resource.data;
  const selected = status?.clients.find((client) => client.id === selectedId);
  const { setTitle } = useWorkspaceNavigation();
  useEffect(() => {
    if (selected) setTitle(`密钥 · ${selected.name}`);
  }, [selected, setTitle]);
  const [issuing, setIssuing] = useState(false);
  const [receipt, setReceipt] = useState<{
    key: string;
    listen: string;
    agent: GatewayClientDraft["agent"];
    storeId: string;
  } | null>(null);
  const [name, setName] = useState("");
  const [agent, setAgent] = useState<GatewayClientDraft["agent"]>("claude");
  const [providerId, setProviderId] = useState<string | null>(null);
  const [model, setModel] = useState<string | null>(null);
  const [concurrency, setConcurrency] = useState("2");
  const [draftScope, setDraftScope] = useState<string>();
  const [revoking, setRevoking] = useState<{
    client: GatewayClient;
    storeId: string;
  } | null>(null);
  const currentScope =
    !resource.loading && !resource.error && status?.writeProtocol?.version === 1
      ? status.writeProtocol.storeId
      : undefined;
  const formScope = currentScope === storeId ? currentScope : undefined;
  const formIdentity =
    status?.writeProtocol?.storeId === storeId ? storeId : undefined;
  const operations = useGatewayOperations(currentScope, resource.invalidate);
  const { busy, error, notice: message, pending } = operations;
  const ownPending = pending.requests.some(
    (r) => r.request.storeId === currentScope,
  );
  const canWrite =
    !!currentScope &&
    !!status?.persistent &&
    pending.available &&
    !pending.invalid &&
    !pending.atCapacity &&
    !ownPending;
  const fieldsDisabled =
    busy ||
    !canWrite ||
    !formScope ||
    (!!draftScope && draftScope !== formScope);
  const committed = useRef({
    scope: formIdentity,
    draftScope,
    draft: {
      name,
      agent,
      providerId,
      models: model ? [model] : [],
      concurrency: Number(concurrency),
    },
  });
  useLayoutEffect(() => {
    committed.current = {
      scope: formIdentity,
      draftScope,
      draft: {
        name,
        agent,
        providerId,
        models: model ? [model] : [],
        concurrency: Number(concurrency),
      },
    };
  });
  const beginEdit = () => {
    if (fieldsDisabled || !formScope || committed.current.scope !== formScope)
      return false;
    setDraftScope((old) => old ?? formScope);
    return true;
  };
  const resetDraft = () => {
    setName("");
    setAgent("claude");
    setProviderId(null);
    setModel(null);
    setConcurrency("2");
    setDraftScope(undefined);
  };
  const provider = providers.find((p) => p.id === providerId);
  const models = provider ? availableProviderModelIds(provider) : [];
  const rows = useMemo<Row[]>(
    () =>
      (status?.clients ?? []).map((client) => ({
        ...client,
        usage: status?.clientUsage?.[client.id],
        known: status?.clientUsage !== undefined,
      })),
    [status],
  );
  const pagination = useTablePagination(rows.length, 10);
  const { table } = useDataTable({
    data: rows,
    columns,
    getRowId: (row) => row.id,
    autoResetPageIndex: false,
    enableRowSelection: false,
    enableHiding: false,
    state: { pagination: pagination.value },
    onPaginationChange: pagination.onChange,
  });

  return (
    <section className="space-y-3" aria-label="常驻网关与密钥">
      {!selectedId && (
        <div className="flex flex-wrap items-center justify-between gap-3">
          <h2 className="text-title font-medium">常驻网关与密钥</h2>
          {status?.listen && (
            <InputCopy
              label="监听地址"
              value={`http://${status.listen}/v1`}
              className="max-w-72"
            />
          )}
          <div className="flex flex-wrap items-center gap-2">
            <Button
              size="sm"
              disabled={busy || !status?.listen || !formScope || !canWrite}
              onClick={() => setIssuing(true)}
            >
              + 签发客户端密钥
            </Button>
            <Button
              size="sm"
              variant="tertiary"
              disabled={busy || resource.loading}
              onClick={() => void resource.invalidate()}
            >
              刷新状态
            </Button>
          </div>
        </div>
      )}

      {(error || resource.error) && (
        <Alert status="warning" role="alert">
          <AlertDescription>
            {error ?? resource.error}；已有状态可能已过期。
          </AlertDescription>
        </Alert>
      )}
      {message && (
        <Alert role="status">
          <AlertDescription>{message}</AlertDescription>
        </Alert>
      )}
      {status && !formScope && (
        <p role="status" className="text-body text-fg-muted">
          {currentScope
            ? "客户端列表来源已确认，供应商草稿来源尚未确认；新的签发已停用，原操作可显式核查。"
            : "客户端来源或回执协议尚未确认，请重新读取原后台；新的签发与撤销已停用。"}
        </p>
      )}
      <GatewayOperationRecovery
        operations={operations}
        storeId={currentScope}
      />

      {!status ? (
        <p role="status" className="text-body text-fg-muted">
          {resource.error ? "网关状态不可用" : "正在读取网关状态…"}
        </p>
      ) : selectedId ? (
        selected ? (
          <>
            <div className="grid grid-cols-2 gap-3 lg:grid-cols-4">
              {[
                [
                  "近 7 天请求",
                  status.clientUsage
                    ? count(status.clientUsage[selected.id]?.requests7d ?? 0)
                    : "未知",
                ],
                [
                  "近 7 天错误",
                  status.clientUsage
                    ? count(status.clientUsage[selected.id]?.errors7d ?? 0)
                    : "未知",
                ],
                [
                  "近 7 天 429",
                  status.clientUsage
                    ? count(
                        status.clientUsage[selected.id]?.throttled429Count7d ??
                          0,
                      )
                    : "未知",
                ],
                [
                  "近 7 天费用",
                  status.clientUsage?.[selected.id]
                    ? providerCosts(status.clientUsage[selected.id].cost7d)
                    : status.clientUsage
                      ? "无请求"
                      : "未知",
                ],
              ].map(([label, value]) => (
                <div
                  key={label}
                  className="rounded-xl border border-border bg-surface-floating p-3.5 shadow-xs"
                >
                  <p className="text-label text-fg-muted">{label}</p>
                  <p className="mt-1 font-mono text-title font-semibold tabular-nums">
                    {value}
                  </p>
                </div>
              ))}
            </div>
            <div className="flex flex-wrap items-center gap-3 rounded-xl border border-border bg-surface-floating p-3.5 shadow-xs">
              <InputCopy label="客户端 UUID" value={selected.id} />
              <p className="text-body">
                {selected.enabled ? "已启用" : "已撤销"} ·{" "}
                {providers.find((p) => p.id === selected.providerId)?.name ??
                  selected.providerId}{" "}
                · {selected.models.join("、")}
              </p>
              <Button
                variant="secondary"
                size="sm"
                disabled={
                  !selected.enabled || !currentScope || !canWrite || busy
                }
                onClick={() => {
                  if (currentScope)
                    setRevoking({ client: selected, storeId: currentScope });
                }}
              >
                撤销此密钥
              </Button>
            </div>
            <ClientRequestAudit key={selectedId} clientId={selectedId} />
          </>
        ) : (
          <p role="status">找不到此客户端密钥</p>
        )
      ) : (
        <>
          {!status.listen && (
            <p className="text-body text-fg-muted">
              此服务尚未开启局域网共享。
            </p>
          )}
          <DataTable
            table={table}
            paginationProps={{ labels: dataTablePagination }}
            emptyMessage="尚未创建局域网客户端"
          />
        </>
      )}

      <Dialog
        open={issuing}
        onOpenChange={(open) => {
          if (!open && !busy) setIssuing(false);
        }}
      >
        <DialogContent
          size="lg"
          aria-label="签发客户端密钥"
          className="max-h-[calc(100dvh-2rem)] overflow-y-auto"
        >
          <DialogHeader>
            <DialogTitle>签发客户端密钥</DialogTitle>
            <DialogDescription>
              为局域网或远程终端设备分配独立密钥、绑定上游模型与并发配额。后台仅保存密钥的
              SHA-256 摘要。
            </DialogDescription>
          </DialogHeader>
          <form
            className="space-y-4"
            onSubmit={(event) => {
              event.preventDefault();
              if (
                !provider ||
                !model ||
                !models.includes(model) ||
                !draftScope ||
                draftScope !== formScope ||
                !canWrite ||
                busy
              )
                return;
              const draft: GatewayClientDraft = {
                name,
                agent,
                providerId: provider.id,
                models: [model],
                concurrency: Number(concurrency),
              };
              const originalScope = draftScope;
              void operations
                .startCreate(
                  draft,
                  originalScope,
                  (event.nativeEvent as SubmitEvent).submitter?.getAttribute(
                    "value",
                  ) === "file"
                    ? undefined
                    : "receipt",
                )
                .then((saved) => {
                  if (
                    saved &&
                    typeof saved === "object" &&
                    saved.outcome.receipt.storeId === committed.current.scope
                  ) {
                    setReceipt({
                      key: saved.key,
                      listen: saved.outcome.receipt.listen,
                      agent: draft.agent,
                      storeId: originalScope,
                    });
                  }
                  const now = committed.current;
                  if (
                    saved &&
                    now.scope === originalScope &&
                    now.draftScope === originalScope &&
                    JSON.stringify(now.draft) === JSON.stringify(draft)
                  ) {
                    resetDraft();
                    setIssuing(false);
                  }
                });
            }}
          >
            <Fieldset
              disabled={fieldsDisabled}
              className="rounded-xl border border-border-subtle bg-surface-base p-4"
            >
              <FieldGroup className="grid gap-3.5 sm:grid-cols-2">
                <Field>
                  <FieldLabel htmlFor="gateway-client-name">
                    客户端名称
                  </FieldLabel>
                  <Input
                    id="gateway-client-name"
                    value={name}
                    required
                    maxLength={80}
                    onChange={(e) => {
                      if (beginEdit()) setName(e.target.value);
                    }}
                    placeholder="例如：工作室 Mac"
                  />
                </Field>
                <Field>
                  <FieldLabel>Agent</FieldLabel>
                  <Select
                    value={agent}
                    onValueChange={(v) => {
                      if (
                        beginEdit() &&
                        (v === "claude" || v === "opencode" || v === "codex")
                      )
                        setAgent(v);
                    }}
                  >
                    <SelectTrigger aria-label="客户端 Agent" />
                    <SelectContent>
                      <SelectItem value="claude">Claude Code</SelectItem>
                      <SelectItem value="opencode">OpenCode</SelectItem>
                      <SelectItem value="codex">Codex</SelectItem>
                    </SelectContent>
                  </Select>
                </Field>
                <Field>
                  <FieldLabel>Provider</FieldLabel>
                  <Combobox<string>
                    items={providers.map((p) => p.id)}
                    value={providerId}
                    itemToStringLabel={(id) =>
                      providers.find((p) => p.id === id)?.name ?? id
                    }
                    onValueChange={(id) => {
                      if (beginEdit()) {
                        setProviderId(id);
                        setModel(null);
                      }
                    }}
                    limit={200}
                  >
                    <ComboboxInput
                      aria-label="客户端 Provider"
                      placeholder="搜索供应商"
                    />
                    <ComboboxContent>
                      <ComboboxEmpty>没有已保存的供应商</ComboboxEmpty>
                      <ComboboxList>
                        {(id: string) => (
                          <ComboboxItem key={id} value={id}>
                            {providers.find((p) => p.id === id)?.name ?? id}
                          </ComboboxItem>
                        )}
                      </ComboboxList>
                    </ComboboxContent>
                  </Combobox>
                </Field>
                <Field>
                  <FieldLabel>可调用模型</FieldLabel>
                  <Combobox<string>
                    items={models}
                    value={model}
                    onValueChange={(value) => {
                      if (beginEdit()) setModel(value);
                    }}
                    limit={200}
                  >
                    <ComboboxInput
                      aria-label="客户端模型"
                      placeholder="选择一个已启用模型"
                    />
                    <ComboboxContent>
                      <ComboboxEmpty>请先选择供应商及已启用模型</ComboboxEmpty>
                      <ComboboxList>
                        {(id: string) => (
                          <ComboboxItem key={id} value={id}>
                            {id}
                          </ComboboxItem>
                        )}
                      </ComboboxList>
                    </ComboboxContent>
                  </Combobox>
                </Field>
                <Field className="sm:col-span-2">
                  <FieldLabel>客户端并发上限</FieldLabel>
                  <Select
                    value={concurrency}
                    onValueChange={(v) => {
                      if (v && beginEdit()) setConcurrency(v);
                    }}
                  >
                    <SelectTrigger aria-label="客户端并发上限" />
                    <SelectContent>
                      {[1, 2, 4, 8, 16].map((n) => (
                        <SelectItem key={n} value={String(n)}>
                          {n}
                        </SelectItem>
                      ))}
                    </SelectContent>
                  </Select>
                  <FieldDescription>
                    限制此设备可同时进行的网关模型流式请求数。
                  </FieldDescription>
                </Field>
              </FieldGroup>
            </Fieldset>

            {!formScope && (
              <p role="status" className="text-body text-fg-muted">
                {currentScope
                  ? "客户端列表来源已确认，供应商草稿来源尚未确认；新的签发已停用，原操作可显式核查。"
                  : "客户端来源或回执协议尚未确认，请重新读取原后台；新的签发与撤销已停用。"}
              </p>
            )}
            {draftScope && draftScope !== formScope && (
              <p
                role={
                  currentScope && draftScope !== currentScope
                    ? "alert"
                    : "status"
                }
                className="text-body text-fg-muted"
              >
                {currentScope && draftScope !== currentScope
                  ? "客户端草稿属于原后台，未带到当前后台。请返回原后台，或明确放弃这份未发送草稿。"
                  : "客户端来源尚在核对，原草稿已保留，暂不发送新的签发。"}
              </p>
            )}
            {draftScope && (
              <Button
                type="button"
                variant="tertiary"
                size="sm"
                disabled={busy}
                onClick={resetDraft}
              >
                放弃未发送的客户端草稿
              </Button>
            )}
            {error && (
              <Alert status="danger" role="alert">
                <AlertDescription>{error}</AlertDescription>
              </Alert>
            )}
            <DialogFooter>
              <Button
                type="button"
                variant="tertiary"
                disabled={busy}
                onClick={() => setIssuing(false)}
              >
                返回密钥列表
              </Button>
              <Button
                type="submit"
                name="delivery"
                value="file"
                variant="secondary"
                disabled={
                  fieldsDisabled ||
                  !draftScope ||
                  !name.trim() ||
                  !model ||
                  !models.includes(model)
                }
              >
                创建并保存连接文件
              </Button>
              <Button
                type="submit"
                disabled={
                  fieldsDisabled ||
                  !draftScope ||
                  !name.trim() ||
                  !model ||
                  !models.includes(model)
                }
                loading={busy}
              >
                签发密钥
              </Button>
            </DialogFooter>
          </form>
        </DialogContent>
      </Dialog>

      <Dialog
        open={!!receipt && receipt.storeId === formIdentity}
        onOpenChange={(open) => {
          if (!open) setReceipt(null);
        }}
      >
        <DialogContent size="lg">
          <DialogHeader>
            <DialogTitle>客户端密钥已签发</DialogTitle>
            <DialogDescription>
              后台仅保存密钥的 SHA-256 摘要。关闭后无法再次查看明文。
            </DialogDescription>
          </DialogHeader>
          {receipt && receipt.storeId === formIdentity && (
            <div className="space-y-4">
              <Alert status="info">
                <AlertTitle>请立即保存一次性明文密钥</AlertTitle>
                <AlertDescription>
                  复制以下密钥或环境变量配置至目标客户端。
                </AlertDescription>
              </Alert>
              <DetailList>
                <DetailListItem>
                  <DetailListLabel>目标客户端协议</DetailListLabel>
                  <DetailListValue>{receipt.agent}</DetailListValue>
                </DetailListItem>
                <DetailListItem>
                  <DetailListLabel>网关监听地址</DetailListLabel>
                  <DetailListValue className="font-mono">
                    http://{receipt.listen}
                  </DetailListValue>
                </DetailListItem>
              </DetailList>
              <InputCopy label="客户端密钥" value={receipt.key} />
              <InputCopy
                label="终端环境变量"
                value={
                  receipt.agent === "claude"
                    ? `export ANTHROPIC_BASE_URL='http://${receipt.listen}'\nexport ANTHROPIC_AUTH_TOKEN='${receipt.key}'`
                    : `export OPENAI_BASE_URL='http://${receipt.listen}/v1'\nexport OPENAI_API_KEY='${receipt.key}'`
                }
              />
            </div>
          )}
          <DialogFooter>
            <Button onClick={() => setReceipt(null)}>完成</Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>

      <Dialog
        open={revoking !== null}
        onOpenChange={(open) => {
          if (!open && !busy) setRevoking(null);
        }}
      >
        <DialogContent>
          <DialogHeader>
            <DialogTitle>撤销客户端密钥</DialogTitle>
            <DialogDescription>
              撤销“{revoking?.client.name}
              ”后，此设备不能再发起新请求。其他客户端和已有请求继续运行。
            </DialogDescription>
          </DialogHeader>
          <DialogFooter>
            <Button
              variant="tertiary"
              disabled={busy}
              onClick={() => setRevoking(null)}
            >
              取消
            </Button>
            <Button
              variant="destructive"
              disabled={busy || !canWrite || revoking?.storeId !== currentScope}
              onClick={() => {
                const original = revoking;
                if (original)
                  void operations
                    .startRevoke(original.client.id, original.storeId)
                    .then(() => setRevoking(null));
              }}
            >
              确认撤销
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </section>
  );
}
