import { useId, useMemo, useState } from "react";
import type { ColumnDef } from "@tanstack/react-table";
import { Alert, AlertDescription } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import { DataTable, useDataTable } from "@/components/ui/data-table";
import { Field, FieldLabel } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { useSharedRead } from "@/shared/hooks/use-shared-read";
import { useTablePagination } from "@/shared/hooks/use-table-pagination";
import { createReadResource } from "@/shared/lib/read-resource";
import { dataTablePagination } from "@/shared/ui/data-table-labels";
import { field, useIamAction } from "./actions";
import { iamApi } from "./api";
import { IamAgentBinding } from "./agent-binding";
import { QuotaUsage } from "./member-quota";
import type { ClientLogin, IamBindingAgent, RemoteModelService } from "./types";

type BindingChoice = { agentId: IamBindingAgent; service: RemoteModelService };

const utc = new Intl.DateTimeFormat("zh-CN", {
  timeZone: "UTC",
  dateStyle: "medium",
  timeStyle: "short",
});

const columns: ColumnDef<RemoteModelService>[] = [
  { accessorKey: "name", header: "模型服务" },
  {
    id: "capabilities",
    header: "模型能力",
    cell: ({ row }) => {
      const { contextWindow, maxOutputTokens, tools } =
        row.original.capabilities;
      return (
        <span className="text-label">
          上下文 {contextWindow.toLocaleString("zh-CN")} · 输出{" "}
          {maxOutputTokens.toLocaleString("zh-CN")}
          {tools && " · 支持工具"}
        </span>
      );
    },
  },
  {
    id: "dailyQuota",
    header: "今日 Token（UTC）",
    cell: ({ row }) => <QuotaUsage daily={row.original.dailyQuota} />,
  },
  {
    id: "reset",
    header: "重置时间（UTC）",
    cell: ({ row }) => (
      <time dateTime={row.original.dailyQuota.resetsAt}>
        {utc.format(new Date(row.original.dailyQuota.resetsAt))}
      </time>
    ),
  },
];

function CatalogTable({
  services,
  onBind,
}: {
  services: RemoteModelService[];
  onBind: (choice: BindingChoice) => void;
}) {
  const pagination = useTablePagination(services.length, 10);
  const tableColumns = useMemo<ColumnDef<RemoteModelService>[]>(
    () => [
      ...columns,
      {
        id: "bind",
        header: "接入",
        cell: ({ row }) =>
          row.original.bindingTargetId && (
            <div className="flex flex-col items-start gap-1">
              <Button
                size="sm"
                variant="tertiary"
                onClick={() =>
                  onBind({ agentId: "claude", service: row.original })
                }
              >
                绑定 Claude Code
              </Button>
              <Button
                size="sm"
                variant="tertiary"
                onClick={() =>
                  onBind({ agentId: "opencode", service: row.original })
                }
              >
                绑定 OpenCode
              </Button>
            </div>
          ),
      },
    ],
    [onBind],
  );
  const { table } = useDataTable({
    data: services,
    columns: tableColumns,
    getRowId: (service) => service.id,
    enableSorting: false,
    enableRowSelection: false,
    state: { pagination: pagination.value },
    onPaginationChange: pagination.onChange,
  });
  return (
    <DataTable
      table={table}
      aria-label="已授权的远端模型服务"
      emptyMessage="此成员暂无可用的模型服务"
      showPagination={services.length > 10}
      paginationProps={{ labels: dataTablePagination }}
    />
  );
}

function LoginForm({
  initial,
  disabled,
  onLogin,
}: {
  initial?: Pick<ClientLogin, "endpoint" | "username">;
  disabled: boolean;
  onLogin: (values: ClientLogin) => void;
}) {
  const id = useId();
  return (
    <form
      aria-label="登录 IAM 网关"
      className="max-w-md space-y-3"
      onSubmit={(event) => {
        event.preventDefault();
        const form = event.currentTarget;
        const data = new FormData(form);
        const password = form.elements.namedItem("password");
        if (password instanceof HTMLInputElement) password.value = "";
        onLogin({
          endpoint: field(data, "endpoint"),
          username: field(data, "username"),
          password: field(data, "password"),
        });
      }}
    >
      <Field>
        <FieldLabel htmlFor={`${id}-endpoint`}>Host 地址</FieldLabel>
        <Input
          id={`${id}-endpoint`}
          name="endpoint"
          type="url"
          placeholder="https://gateway.example.com"
          defaultValue={initial?.endpoint}
          required
          maxLength={512}
          disabled={disabled}
        />
        <p className="text-label text-fg-muted">
          跨机使用可信 HTTPS 地址或已核验 SSH 转发的本机回环地址。
        </p>
      </Field>
      <Field>
        <FieldLabel htmlFor={`${id}-username`}>成员登录名</FieldLabel>
        <Input
          id={`${id}-username`}
          name="username"
          defaultValue={initial?.username}
          autoComplete="username"
          required
          maxLength={64}
          disabled={disabled}
        />
      </Field>
      <Field>
        <FieldLabel htmlFor={`${id}-password`}>成员密码</FieldLabel>
        <Input
          id={`${id}-password`}
          name="password"
          type="password"
          autoComplete="off"
          required
          maxLength={256}
          disabled={disabled}
        />
      </Field>
      <Button type="submit" disabled={disabled}>
        {disabled ? "正在连接…" : "登录网关"}
      </Button>
    </form>
  );
}

export function IamClientConnection() {
  const [resource] = useState(() =>
    createReadResource(iamApi.clientView, { interval: 15000 }),
  );
  const snapshot = useSharedRead(resource);
  const action = useIamAction();
  const [binding, setBinding] = useState<BindingChoice | null>(null);
  const view = snapshot.error ? null : snapshot.data;
  const readPending = snapshot.loading || action.busy;
  return (
    <section aria-label="IAM 网关账号" className="min-w-0 space-y-3">
      {(snapshot.error || action.error) && (
        <Alert status="danger" role="alert">
          <AlertDescription>{action.error ?? snapshot.error}</AlertDescription>
        </Alert>
      )}
      {snapshot.error && (
        <Button
          size="sm"
          variant="secondary"
          onClick={() => void snapshot.reload()}
          disabled={readPending}
        >
          重新读取
        </Button>
      )}
      {!view && !snapshot.error && (
        <p role="status" className="text-label text-fg-muted">
          正在读取 IAM 网关连接…
        </p>
      )}
      {view?.state === "expired" && (
        <Alert>
          <AlertDescription>远端会话已失效，请重新登录。</AlertDescription>
        </Alert>
      )}
      {(view?.state === "disconnected" || view?.state === "expired") && (
        <LoginForm
          key={view.state}
          initial={view.state === "expired" ? view : undefined}
          disabled={action.busy}
          onLogin={(input) => {
            void action.run(async () => {
              await iamApi.clientLogin(input);
              await snapshot.invalidate();
            });
          }}
        />
      )}
      {(view?.state === "connected" || view?.state === "unavailable") && (
        <>
          <div className="flex flex-wrap items-center justify-between gap-3">
            <div className="min-w-0">
              <h3 className="wrap-anywhere text-body font-medium">
                {view.displayName}
              </h3>
              <p className="wrap-anywhere text-label text-fg-muted">
                {view.endpoint}
              </p>
            </div>
            <div className="flex flex-wrap gap-2">
              <Button
                size="sm"
                variant="secondary"
                onClick={() => void snapshot.reload()}
                disabled={readPending}
              >
                刷新目录
              </Button>
              <Button
                size="sm"
                variant="tertiary"
                disabled={readPending}
                onClick={() => {
                  void action.run(async () => {
                    await iamApi.clientDisconnect();
                    await snapshot.invalidate();
                  });
                }}
              >
                断开连接
              </Button>
            </div>
          </div>
          {view.state === "connected" ? (
            <CatalogTable services={view.services} onBind={setBinding} />
          ) : (
            <Alert status="danger">
              <AlertDescription>
                暂时无法读取远端目录，请检查连接后刷新。
              </AlertDescription>
            </Alert>
          )}
        </>
      )}
      {binding && (
        <IamAgentBinding {...binding} close={() => setBinding(null)} />
      )}
    </section>
  );
}
