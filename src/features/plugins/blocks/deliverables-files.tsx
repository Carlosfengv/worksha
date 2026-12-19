import { Fragment, useState } from "react";
import type { ColumnDef } from "@tanstack/react-table";
import {
  Breadcrumb,
  BreadcrumbItem,
  BreadcrumbList,
  BreadcrumbSeparator,
  BreadcrumbPage,
  BreadcrumbLink,
} from "@/components/ui/breadcrumb";
import { Button } from "@/components/ui/button";
import { Badge } from "@/components/ui/badge";
import { useIcon, type IconName } from "@/lib/icon-context";
import { DataTable, useDataTable } from "@/shared/ui/data-table";
import { formatDateTime } from "@/shared/lib/date-time";
import type {
  DeliverableNode,
  DeliverableFileCategory,
  GitCommitDeliverable,
} from "../../../../contracts/plugins/platform/types";
import { PatchButton, type ReadGit } from "./deliverables-git";
import { ClassificationDetails, PurposeLabel } from "./deliverables-purpose";

const icons: Partial<Record<DeliverableFileCategory, IconName>> = {
  data: "file-spreadsheet",
  document: "file-text",
  presentation: "presentation",
  media: "file-image",
  "audio-video": "file-video",
  archive: "file-archive",
};
export const operations: Record<string, string> = {
  add: "新增",
  edit: "编辑",
  write: "写入",
  delete: "删除",
  rename: "重命名",
  shared: "回复中提供",
  exported: "导出",
  change: "变更",
};
export const statusLabels: Record<string, string> = {
  "??": "未跟踪",
  M: "已修改",
  A: "已新增",
  D: "已删除",
  MM: "暂存后又修改",
  AM: "新增后又修改",
  UU: "存在冲突",
};

export function shortenedPath(path: string) {
  const components = path.split("/").filter(Boolean);
  return components.length > 5 ? "…/" + components.slice(-4).join("/") : path;
}

export function CopyValue({
  path,
  compact = false,
  label = "复制路径",
}: {
  path: string;
  compact?: boolean;
  label?: string;
}) {
  const Copy = useIcon("copy");
  const [message, setMessage] = useState(label);
  const iconOnly = compact && message === label;
  return (
    <Button
      size="sm"
      variant={compact ? "ghost" : "tertiary"}
      iconOnly={iconOnly}
      aria-label={message}
      title={message}
      leadingIcon={iconOnly ? undefined : Copy}
      onClick={async () => {
        try {
          await navigator.clipboard.writeText(path);
          setMessage("已复制");
        } catch {
          setMessage("复制失败，请手动复制");
        }
        window.setTimeout(() => setMessage(label), 1800);
      }}
    >
      {iconOnly ? <Copy /> : message}
    </Button>
  );
}

export function FileHistory({ node }: { node: DeliverableNode }) {
  const { file, changes = [] } = node;
  if (!file) return null;
  return (
    <div className="mt-2 space-y-2 rounded-lg bg-surface-base p-3 text-label">
      <div className="flex flex-wrap items-center gap-x-2">
        <span className="select-text break-all text-fg-default">
          {file.path}
        </span>
        <CopyValue path={file.path} />
      </div>
      <p>
        {file.diskState === "exists"
          ? `本机存在${file.sizeBytes != null ? ` · ${file.sizeBytes.toLocaleString()} 字节` : ""}`
          : file.diskState === "missing"
            ? "本机已找不到该文件"
            : "本机未核验"}
        {file.gitStatus
          ? ` · 工作区${statusLabels[file.gitStatus] ?? file.gitStatus}（归属未确认）`
          : ""}
        {!node.commitHash && file.added != null && ` · +${file.added} 行`}
        {!node.commitHash && file.removed != null && ` · -${file.removed} 行`}
      </p>
      <ClassificationDetails file={file} />
      {node.commitHash && <p>同路径写入记录 · 无法据此确认提交归属</p>}
      {node.writeCount > changes.length && (
        <p>仅列出最近 {changes.length} 次写入</p>
      )}
      {changes.map((c, i) => {
        const source = c.sourceId
          ? `?scope=unified&source=${encodeURIComponent(c.sourceId)}`
          : "";
        return (
          <div
            key={i}
            className="flex flex-wrap items-baseline gap-x-2 gap-y-1"
          >
            <span>{formatDateTime(c.occurredAt)}</span>
            <span className="font-medium text-fg-default">{c.agentLabel}</span>
            <span>{operations[c.operation] ?? c.operation}</span>
            <a
              className="break-words text-fg-brand hover:underline focus-visible:ring-2 focus-visible:ring-focus-ring"
              href={`#/sessions/${encodeURIComponent(c.sessionId)}${source}`}
            >
              {c.sessionTitle || "查看会话"}
            </a>
          </div>
        );
      })}
    </div>
  );
}

export function FileIcon({ node }: { node: DeliverableNode }) {
  const Icon = useIcon(
    node.file ? (icons[node.file.fileCategory] ?? "file") : "folder",
  );
  return (
    <Icon
      className={
        node.file
          ? "size-4 shrink-0 text-fg-muted"
          : "size-4 shrink-0 text-fg-brand"
      }
    />
  );
}
export function ActivityTime({
  value,
}: {
  value: DeliverableNode["occurredAt"];
}) {
  const minutes = value
    ? Math.floor((Date.now() - Date.parse(value)) / 60000)
    : -1;
  const label =
    minutes < 0 || minutes >= 10080 || !Number.isFinite(minutes)
      ? formatDateTime(value)
      : minutes === 0
        ? "刚刚"
        : minutes < 60
          ? `${minutes} 分钟前`
          : minutes < 1440
            ? `${Math.floor(minutes / 60)} 小时前`
            : `${Math.floor(minutes / 1440)} 天前`;
  return (
    <time
      dateTime={value ?? undefined}
      className="block text-right text-label tabular-nums text-fg-muted"
      title={formatDateTime(value, "full")}
    >
      {label}
    </time>
  );
}

export type ChildrenByParent = Map<string | null, DeliverableNode[]>;
type FileRow = {
  node: DeliverableNode;
  topLevel: boolean;
  latest?: GitCommitDeliverable;
  open: boolean;
  activate: () => void;
  showCommit?: (hash: string) => void;
  readGit?: ReadGit;
};

function FileName({ row }: { row: FileRow }) {
  const { node, open } = row;
  const { file } = node;
  return (
    <div className="w-[min(34rem,34cqw)] min-w-36 whitespace-normal">
      <div className="flex flex-wrap items-center gap-2">
        <button
          className="flex min-w-0 items-center gap-2 rounded-sm text-left hover:text-fg-brand hover:underline focus-visible:ring-2 focus-visible:ring-focus-ring"
          type="button"
          aria-label={file ? file.relativePath || file.path : node.name}
          aria-expanded={file ? open : undefined}
          title={node.path}
          onClick={row.activate}
        >
          <FileIcon node={node} />
          <span className="truncate">{node.name}</span>
        </button>
        {file && <PurposeLabel file={file} />}
        {file?.gitStatus && (
          <Badge size="sm" status="warning">
            {row.latest && "有未提交变更 · "}
            {statusLabels[file.gitStatus] ?? file.gitStatus}
          </Badge>
        )}
        {file?.diskState === "missing" && (
          <span className="text-label text-fg-warning">已缺失</span>
        )}
      </div>
      {row.topLevel && (
        <div
          className="truncate pl-6 text-label text-fg-muted"
          title={node.path}
        >
          {shortenedPath(file?.parentDir ?? node.path)}
        </div>
      )}
      {file && open && <FileHistory node={node} />}
    </div>
  );
}

function LastChange({ row }: { row: FileRow }) {
  const { latest, node, readGit, showCommit } = row;
  const message =
    latest?.subject ||
    node.file?.sessionTitle ||
    node.overview?.sessionTitle ||
    node.changes?.[0]?.sessionTitle;
  const action = node.file?.operation || node.overview?.operation;
  const fallback = action ? (operations[action] ?? action) : "写入记录";
  return (
    <div className="flex w-[min(36rem,38cqw)] min-w-36 items-center gap-2 whitespace-normal text-label text-fg-muted">
      {latest && showCommit ? (
        <button
          className="min-w-0 flex-1 truncate rounded-sm text-left hover:text-fg-brand hover:underline focus-visible:ring-2 focus-visible:ring-focus-ring"
          title={latest.shortHash + " · " + latest.subject}
          onClick={() => showCommit(latest.hash)}
        >
          {latest.subject}
        </button>
      ) : (
        <span className="min-w-0 flex-1 truncate" title={message || fallback}>
          {!latest && action && message && fallback + " · "}
          {message || fallback}
          {row.topLevel &&
            !latest &&
            node.writeCount > 1 &&
            ` · ${node.writeCount} 次写入`}
        </span>
      )}
      {readGit &&
        node.file &&
        node.file.gitStatus !== "??" &&
        (node.commitHash || node.file.gitStatus) && (
          <PatchButton node={node} readGit={readGit} />
        )}
    </div>
  );
}

const columns: ColumnDef<FileRow, unknown>[] = [
  {
    id: "name",
    header: "名称",
    cell: ({ row }) => <FileName row={row.original} />,
  },
  {
    id: "message",
    header: "最近提交或写入",
    cell: ({ row }) => <LastChange row={row.original} />,
  },
  {
    id: "date",
    header: () => <div className="text-right">更新时间</div>,
    cell: ({ row }) => (
      <ActivityTime
        value={row.original.latest?.occurredAt ?? row.original.node.occurredAt}
      />
    ),
  },
];

// Each commit has separate folder IDs. Join only loaded siblings at the same
// absolute path, keeping all source nodes for their individual continuations.
function siblings(parents: DeliverableNode[], children: ChildrenByParent) {
  const grouped = new Map<string, DeliverableNode[]>();
  for (const parent of parents)
    for (const node of children.get(parent.id) ?? []) {
      const group = grouped.get(node.path) ?? [];
      group.push(node);
      grouped.set(node.path, group);
    }
  return [...grouped.values()];
}

export function FileBrowser({
  root,
  children,
  readGit,
  onMore,
  busy,
  showCommit,
}: {
  root?: DeliverableNode;
  children: ChildrenByParent;
  readGit?: ReadGit;
  onMore: (cursor: string, parent: string) => void;
  busy?: string;
  showCommit?: (hash: string) => void;
}) {
  const [trail, setTrail] = useState<DeliverableNode[]>([]);
  const [expanded, setExpanded] = useState<string>();
  const direct = root ? (children.get(root.id) ?? []) : [];
  const grouped = direct.some(
    (n) =>
      n.kind === "commit" ||
      n.kind === "working-tree" ||
      n.kind === "other-writes",
  );
  const pending: DeliverableNode[] = [];
  let groups: DeliverableNode[][];
  if (root) {
    const parents = grouped ? direct : [root];
    if (grouped && root.childrenCursor) pending.push(root);
    pending.push(...parents.filter((n) => n.childrenCursor));
    groups = siblings(parents, children);
  } else groups = (children.get(null) ?? []).map((n) => [n]);
  for (const step of trail) {
    const parents =
      groups.find((group) => group.some((n) => n.id === step.id)) ?? [];
    pending.push(...parents.filter((n) => n.childrenCursor));
    groups = siblings(parents, children);
  }
  const repo = root ?? trail[0];
  const latestByPath = new Map<string, GitCommitDeliverable>();
  for (const c of repo?.git?.commits ?? []) {
    for (const file of c.files ?? []) {
      const parts = file.split("/");
      let path = repo?.path ?? "";
      for (const part of parts) {
        path += "/" + part;
        if (!latestByPath.has(path)) latestByPath.set(path, c);
      }
    }
  }
  const loadedCommits = new Set(direct.map((n) => n.commitHash));
  const rows = groups.map((group) => {
    const latest =
      latestByPath.get(group[0].path) ?? group[0].git?.commits?.[0];
    const node =
      group.find((n) => n.file?.gitStatus) ??
      group.find((n) => n.commitHash === latest?.hash) ??
      group[0];
    const open = expanded === node.id;
    return {
      node,
      topLevel: !root && !trail.length,
      latest,
      showCommit:
        latest && loadedCommits.has(latest.hash) ? showCommit : undefined,
      open,
      readGit:
        node.commitHash && node.commitHash !== latest?.hash
          ? undefined
          : readGit,
      activate: () => {
        if (node.file) setExpanded(open ? undefined : node.id);
        else {
          setExpanded(undefined);
          setTrail([...trail, node]);
        }
      },
    };
  });
  if (root || trail.length)
    rows.sort(
      (a, b) =>
        Number(!!a.node.file) - Number(!!b.node.file) ||
        a.node.name.localeCompare(b.node.name, "zh-CN", { numeric: true }),
    );
  const { table } = useDataTable({
    data: rows,
    columns,
    getRowId: (r) => r.node.id,
    manualPagination: true,
    enableSorting: false,
  });
  const go = (depth: number) => {
    setExpanded(undefined);
    setTrail(trail.slice(0, depth));
  };
  const Back = useIcon("arrow-left");
  const current = trail.at(-1) ?? root;
  const next = pending[0];
  return (
    <section className="@container min-w-0 space-y-2" aria-label="文件浏览器">
      {trail.length > 0 && (
        <div className="flex items-center gap-2">
          <Button
            variant="ghost"
            size="sm"
            iconOnly
            aria-label="返回上级目录"
            onClick={() => go(trail.length - 1)}
          >
            <Back />
          </Button>
          <Breadcrumb aria-label="文件路径">
            <BreadcrumbList>
              {[root?.name ?? "全部目录", ...trail.map((n) => n.name)].map(
                (label, i) => (
                  <Fragment key={i}>
                    {i > 0 && <BreadcrumbSeparator>/</BreadcrumbSeparator>}
                    <BreadcrumbItem>
                      {i === trail.length ? (
                        <BreadcrumbPage className="break-all font-medium">
                          {label}
                        </BreadcrumbPage>
                      ) : (
                        <BreadcrumbLink
                          className="break-all text-fg-brand hover:underline"
                          render={
                            <button type="button" onClick={() => go(i)} />
                          }
                        >
                          {label}
                        </BreadcrumbLink>
                      )}
                    </BreadcrumbItem>
                  </Fragment>
                ),
              )}
            </BreadcrumbList>
          </Breadcrumb>
          {current && <CopyValue path={current.path} compact />}
        </div>
      )}
      <DataTable
        table={table}
        showPagination={false}
        emptyMessage={
          next ? "此目录的文件尚未加载" : "当前筛选范围内没有可显示的文件。"
        }
      />
      {next?.childrenCursor && (
        <Button
          disabled={!!busy}
          loading={busy === next.childrenCursor}
          variant="tertiary"
          size="sm"
          onClick={() => onMore(next.childrenCursor!, next.id)}
        >
          加载更多 · {next.name}
        </Button>
      )}
    </section>
  );
}
