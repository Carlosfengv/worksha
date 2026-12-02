import { Alert, AlertDescription } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import { DataTable, useDataTable } from "@/components/ui/data-table";
import { useSharedQuery, useSharedRead } from "@/shared/hooks/use-shared-read";
import { useTablePagination } from "@/shared/hooks/use-table-pagination";
import { dataTablePagination } from "@/shared/ui/data-table-labels";
import type { ColumnDef } from "@tanstack/react-table";
import { useIam } from "./context";
import { accountsResource, grantsResource, iamResources } from "./queries";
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

const columns: ColumnDef<Account>[] = [
  { accessorKey: "username", header: "成员账号" },
  {
    id: "role",
    header: "角色",
    cell: ({ row }) => (row.original.role === "owner" ? "Owner" : "Member"),
  },
  {
    id: "services",
    header: "已授权模型服务",
    cell: ({ row }) => <AccountServices id={row.original.id} />,
  },
  { id: "quota", header: "今日配额消耗", cell: () => "待接入" },
  { id: "devices", header: "在线设备", cell: () => "待接入" },
];

export function GatewayMembers() {
  const { status } = useIam();
  const canManage = status?.enabled && status.account?.role === "owner";
  const accounts = useSharedRead(accountsResource, Boolean(canManage));
  const rows = canManage && !accounts.error ? (accounts.data ?? []) : [];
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
          IAM 跨设备模型分发网关 ·
          模型服务授权按成员读取，日配额和在线设备待接入。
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
