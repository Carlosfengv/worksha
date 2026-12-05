import type { ComponentProps } from "react";
import { Table as ZeronTable } from "@/components/ui/table";
import { cn } from "@/lib/utils";
import "./record-table.css";

export {
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/table";

export function Table({
  className,
  ...props
}: ComponentProps<typeof ZeronTable>) {
  return <ZeronTable {...props} className={cn("record-table", className)} />;
}
