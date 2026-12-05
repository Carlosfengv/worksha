import {
  DataTable as ZeronDataTable,
  type DataTableProps,
} from "@/components/ui/data-table";
import { cn } from "@/lib/utils";
import "./record-table.css";

export {
  DataTableColumnHeader,
  DataTablePagination,
  DataTableViewOptions,
  useDataTable,
} from "@/components/ui/data-table";

export function DataTable<TData>({
  className,
  ...props
}: DataTableProps<TData>) {
  return (
    <ZeronDataTable {...props} className={cn("record-table", className)} />
  );
}
