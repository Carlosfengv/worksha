import { useState, type Dispatch, type SetStateAction } from "react";
import type { ColumnDef } from "@tanstack/react-table";
import { Button } from "@/components/ui/button";
import { useIcon, type IconName } from "@/lib/icon-context";
import { DataTable, useDataTable } from "@/shared/ui/data-table";
import { formatDateTime } from "@/shared/lib/date-time";
import type {
  DeliverableNode,
  DeliverableFileCategory,
  DeliverableNodeKind,
} from "../../../../contracts/plugins/platform/types";

const icons: Partial<Record<DeliverableFileCategory, IconName>> = {
  data: "file-spreadsheet",
  document: "file-text",
  presentation: "presentation",
  media: "file-image",
  "audio-video": "file-video",
  archive: "file-archive",
};
const operations: Record<string, string> = {
  add: "新增",
  edit: "编辑",
  write: "写入",
  delete: "删除",
  rename: "重命名",
  change: "变更",
};
const kinds: Record<DeliverableNodeKind, string> = {
  repository: "Git 仓库",
  commit: "提交",
  "working-tree": "未提交变更",
  "other-writes": "其他写入",
  workspace: "代码工程",
  project: "按会话路径归组",
  task: "同一会话",
  folder: "目录",
  file: "文件",
};

type Entry = {
  node: DeliverableNode;
  depth: number;
  open: boolean;
  flat: boolean;
  more?: string;
  busy?: string;
  activate: () => void;
};

function CopyPath({ path }: { path: string }) {
  const Copy = useIcon("copy");
  const [message, setMessage] = useState("复制路径");
  return (
    <Button
      size="sm"
      variant="tertiary"
      leadingIcon={Copy}
      onClick={async () => {
        try {
          await navigator.clipboard.writeText(path);
          setMessage("已复制");
        } catch {
          setMessage("复制失败，请手动复制");
        }
        window.setTimeout(() => setMessage("复制路径"), 1800);
      }}
    >
      {message}
    </Button>
  );
}

function FileHistory({ node }: { node: DeliverableNode }) {
  const { file, changes = [] } = node;
  if (!file) return null;
  return (
    <div className="mt-2 space-y-2 rounded-lg bg-surface-base p-3 text-label">
      <div className="flex flex-wrap items-center gap-x-2">
        <span className="select-text break-all text-fg-default">
          {file.path}
        </span>
        <CopyPath path={file.path} />
      </div>
      <p>
        {file.diskState === "exists"
          ? `本机存在${file.sizeBytes != null ? ` · ${file.sizeBytes.toLocaleString()} 字节` : ""}`
          : file.diskState === "missing"
            ? "本机已找不到该文件"
            : "本机状态未核验"}
        {file.gitStatus ? ` · 工作区 ${file.gitStatus}（归属未确认）` : ""}
        {file.added != null && ` · +${file.added} 行`}
        {file.removed != null && ` · -${file.removed} 行`}
      </p>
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

function NameCell({ entry }: { entry: Entry }) {
  const { node, open, depth, flat, more, busy, activate } = entry;
  const { file, git } = node;
  const Chevron = useIcon(open ? "chevron-down" : "chevron-right");
  const Icon = useIcon(file ? (icons[file.fileCategory] ?? "file") : "folder");
  if (more)
    return (
      <div
        style={{
          paddingInlineStart: `calc(var(--spacing) * ${4 * Math.min(depth, 8)})`,
        }}
      >
        <Button
          variant="tertiary"
          size="sm"
          disabled={!!busy}
          loading={busy === more}
          onClick={activate}
        >
          加载更多 · {node.name}
        </Button>
      </div>
    );
  return (
    <div className="min-w-48 max-w-[min(48rem,50vw)] whitespace-normal break-words">
      <div
        className="flex items-center gap-1"
        style={{
          paddingInlineStart: `calc(var(--spacing) * ${4 * Math.min(depth, 8)})`,
        }}
      >
        <button
          type="button"
          className="flex min-w-0 flex-1 items-center gap-1.5 rounded-md text-left text-fg-default focus-visible:ring-2 focus-visible:ring-focus-ring"
          aria-expanded={open}
          onClick={activate}
          title={node.path}
          aria-label={file ? file.relativePath || file.path : node.name}
        >
          <Chevron
            className={
              file && !open
                ? "size-3.5 shrink-0 text-fg-subtle"
                : "size-3.5 shrink-0 text-fg-muted"
            }
          />
          <Icon
            className={
              file
                ? "size-4 shrink-0 text-fg-muted"
                : "size-4 shrink-0 text-fg-brand"
            }
          />
          <span className="min-w-0">
            <span className="flex flex-wrap items-baseline gap-x-2">
              <span className={file ? "break-all" : "break-all font-medium"}>
                {node.name}
              </span>
              {!file && (
                <span className="text-label text-fg-muted">
                  {node.fileCount} 个文件
                </span>
              )}
              {!depth && !file && (
                <span className="text-label text-fg-muted">
                  {kinds[node.kind]}
                  {git?.branch ? ` · ${git.branch}` : ""}
                </span>
              )}
              {file?.diskState === "missing" && (
                <span className="text-label text-fg-warning">已缺失</span>
              )}
              {file?.gitStatus && (
                <span className="text-label text-fg-muted">
                  未提交 · {file.gitStatus}
                </span>
              )}
            </span>
            {!depth && (
              <span className="block truncate text-label text-fg-subtle">
                {file
                  ? flat && file.repoName && file.relativePath
                    ? `${file.repoRoot}/${file.relativePath}`
                    : file.parentDir
                  : node.path}
              </span>
            )}
          </span>
        </button>
        {!file && !depth && <CopyPath path={node.path} />}
      </div>
      {open && file && <FileHistory node={node} />}
      {git && open && (
        <details className="mt-1 pl-5 text-label">
          <summary className="cursor-pointer text-fg-muted">
            相关提交 {git.commits?.length ?? 0} 条 · 归属未确认
            {git.gitState !== "ready" ? " · 记录不完整" : ""}
          </summary>
          {git.commits?.map((c) => (
            <details key={c.hash} className="mt-1">
              <summary className="cursor-pointer break-all">
                {c.shortHash} · {c.subject} · {formatDateTime(c.occurredAt)} ·{" "}
                {c.filesChanged} 文件 · +{c.insertions} / -{c.deletions}
              </summary>
              {c.files?.map((path) => (
                <p key={path} className="break-all pl-4">
                  {path}
                </p>
              ))}
            </details>
          ))}
        </details>
      )}
    </div>
  );
}

const columns: ColumnDef<Entry, unknown>[] = [
  {
    id: "name",
    header: "成果与文件",
    cell: ({ row }) => <NameCell entry={row.original} />,
  },
  {
    id: "writes",
    header: "确认写入",
    cell: ({ row }) =>
      row.original.more ? null : (
        <span className="text-label tabular-nums">
          {row.original.node.writeCount} 次
        </span>
      ),
  },
  {
    id: "latest",
    header: "最近写入",
    cell: ({ row }) =>
      row.original.more ? null : (
        <span className="text-label tabular-nums">
          {formatDateTime(row.original.node.occurredAt)}
        </span>
      ),
  },
];

export function DeliverablesTree({
  nodes,
  expansion,
  onExpansion,
  search,
  flat,
  partial,
  busy,
  onMore,
}: {
  nodes: DeliverableNode[];
  expansion: Record<string, boolean>;
  onExpansion: Dispatch<SetStateAction<Record<string, boolean>>>;
  search: boolean;
  flat: boolean;
  partial: boolean;
  busy?: string;
  onMore: (cursor: string, parent: string) => void;
}) {
  const children = new Map<string | null, DeliverableNode[]>();
  for (const node of nodes) {
    const siblings = children.get(node.parentId ?? null) ?? [];
    siblings.push(node);
    children.set(node.parentId ?? null, siblings);
  }
  const rows: Entry[] = [];
  const roots = children.get(null) ?? [];
  function visit(node: DeliverableNode, depth: number, auto: boolean) {
    const open = expansion[node.id] ?? (!node.file && (search || auto));
    const activate = () => onExpansion((old) => ({ ...old, [node.id]: !open }));
    rows.push({ node, depth, open, flat, activate });
    if (!open || node.file) return;
    for (const child of children.get(node.id) ?? [])
      visit(child, depth + 1, auto && node.fileCount <= 20);
    const more = node.childrenCursor;
    if (more)
      rows.push({
        node,
        open: false,
        depth: depth + 1,
        flat,
        more,
        busy,
        activate: () => onMore(more, node.id),
      });
  }
  const first = roots.find((n) => !n.file);
  for (const node of roots) visit(node, 0, node === first);
  const { table } = useDataTable({
    data: rows,
    columns,
    getRowId: (entry) => (entry.more ? `more-${entry.node.id}` : entry.node.id),
    manualPagination: true,
    enableSorting: false,
  });
  return (
    <DataTable
      table={table}
      showPagination={false}
      emptyMessage={
        partial
          ? "当前可读范围内没有匹配的确认写入，部分数据未核验。"
          : "当前筛选范围内没有匹配的确认写入。"
      }
    />
  );
}
