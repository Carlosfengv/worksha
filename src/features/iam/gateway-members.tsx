import { Alert, AlertDescription } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import { DataTable, useDataTable } from "@/components/ui/data-table";
import { useSharedQuery, useSharedRead } from "@/shared/hooks/use-shared-read";
import { useTablePagination } from "@/shared/hooks/use-table-pagination";
import { dataTablePagination } from "@/shared/ui/data-table-labels";
import type { ColumnDef } from "@tanstack/react-table";
import { useIam } from "./context";
import {
  accountsResource,
  grantsResource,
  iamResources,
  memberQuotasResource,
} from "./queries";
import { QuotaUsage } from "./member-quota";
import type { Account } from "./types";

function AccountServices({ id }: { id: string }) {
  const grants = useSharedQuery(grantsResource, id);
  const resources = useSharedRead(iamResources);
  if (grants.error || resources.error) return "授权暂不可读取";
  if (!grants.data || !resources.data) return "正在读取授权…";
  return (
    grants.data
      .map(
        (service) =>
          resources.data?.find(({ id }) => id === service)?.name ?? "模型服务",
      )
      .join(" · ") || "暂无授权"
  );
}

function AccountQuota({ id }: { id: string }) {
  const quotas = useSharedQuery(memberQuotasResource, id);
  const resources = useSharedRead(iamResources);
  if (quotas.error) return "额度暂不可读取";
  if (!quotas.data) return "正在读取额度…";
  const configured = quotas.data.quotas.filter(({ daily }) => daily != null);
  if (!configured.length) return "暂无日额度";
  return (
    <ul className="space-y-1 text-label">
      {configured.map(({ serviceId, daily }) => (
        <li key={serviceId} className="wrap-anywhere">
          {resources.data?.find((service) => service.id === serviceId)?.name ??
            "模型服务"}
          {" · "}
          {daily && <QuotaUsage daily={daily} />}
        </li>
      ))}
    </ul>
  );
}

const columns: ColumnDef<Account>[] = [
  { accessorKey: "username", header: "成员账号" },
  {
    id: "services",
    header: "已授权模型服务",
    cell: ({ row }) => <AccountServices id={row.original.id} />,
  },
  {
    id: "quota",
    header: "今日 Token（UTC）",
    cell: ({ row }) => <AccountQuota id={row.original.id} />,
  },
];

export function GatewayMembers() {
  const { status } = useIam();
  const canManage = status?.enabled && status.account?.role === "owner";
  const accounts = useSharedRead(accountsResource, Boolean(canManage));
  const rows =
    canManage && !accounts.error
      ? (accounts.data ?? []).filter(({ role }) => role === "member")
      : [];
  const pagination = useTablePagination(rows.length, 10);
  const { table } = useDataTable({
    data: rows,
    columns,
    getRowId: (account) => account.id,
    enableSorting: false,
    enableRowSelection: false,
    state: { pagination: pagination.value },
    onPaginationChange: pagination.onChange,
  });
  return (
    <section className="space-y-3">
      <Alert>
        <AlertDescription>
          启用本机回环网关后，成员可调用已设置日 Token 上限的授权服务。
        </AlertDescription>
      </Alert>
      {canManage && (
        <Button size="sm" asChild>
          <a href="#/iam">管理成员与授权</a>
        </Button>
      )}
      <DataTable
        table={table}
        aria-label="IAM 网关成员"
        isLoading={Boolean(canManage && accounts.loading && !accounts.data)}
        emptyMessage={
          accounts.error
            ? "成员账号暂不可读取"
            : canManage
              ? "暂无成员"
              : "启用 IAM 并以 Owner 登录后查看成员"
        }
        showPagination={rows.length > 10}
        paginationProps={{ labels: dataTablePagination }}
      />
    </section>
  );
}
