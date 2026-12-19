import {
  useState,
  useRef,
  useLayoutEffect,
  type Dispatch,
  type SetStateAction,
} from "react";
import { HugeiconsIcon } from "@hugeicons/react";
import {
  GitCommitHorizontalIcon,
  GitPullRequestIcon,
  GitMergeIcon,
  GitBranchIcon,
  RepositoryIcon,
  FileDiffIcon,
} from "@hugeicons/core-free-icons";
import type { ColumnDef } from "@tanstack/react-table";
import { Button } from "@/components/ui/button";
import { Badge } from "@/components/ui/badge";
import { DeliveryShortcut, PurposeLabel } from "./deliverables-purpose";
import { Tabs, TabsList, TabItem } from "@/components/ui/tabs";
import { useIcon } from "@/lib/icon-context";
import { DataTable, useDataTable } from "@/shared/ui/data-table";
import {
  FileBrowser,
  FileHistory,
  shortenedPath,
  FileIcon,
  CopyValue,
  ActivityTime,
  operations,
  statusLabels,
  type ChildrenByParent,
} from "./deliverables-files";
import {
  groupReviews,
  ReviewInfo,
  ReviewLookup,
  PatchButton,
  reviewState,
  type ReadGit,
} from "./deliverables-git";
import type {
  DeliverableGitDetail,
  DeliverableReview,
  GitCommitDeliverable,
  DeliverableNode,
  DeliverableFileCategory,
  DeliverableNodeKind,
} from "../../../../contracts/plugins/platform/types";

const kinds: Record<DeliverableNodeKind, string> = {
  repository: "Git 仓库",
  commit: "提交",
  "working-tree": "未提交变更",
  "other-writes": "其他写入",
  workspace: "代码工程",
  project: "项目",
  task: "任务",
  folder: "目录",
  file: "文件",
};

type Entry = {
  node: DeliverableNode;
  depth: number;
  open: boolean;
  outcome?: boolean;
  commit?: GitCommitDeliverable;
  review?: DeliverableReview;
  readGit?: ReadGit;
  more?: string;
  busy?: string;
  activate: () => void;
};

function ItemIcon({ entry }: { entry: Entry }) {
  const { review, commit, node } = entry;
  const icon = review
    ? review.state === "merged"
      ? GitMergeIcon
      : GitPullRequestIcon
    : commit
      ? GitCommitHorizontalIcon
      : node.kind === "working-tree"
        ? FileDiffIcon
        : undefined;
  return icon ? (
    <HugeiconsIcon
      icon={icon}
      size={16}
      aria-hidden="true"
      className="size-4 shrink-0 text-fg-muted"
    />
  ) : (
    <FileIcon node={node} />
  );
}
function NameCell({ entry }: { entry: Entry }) {
  const { node, open, depth, more, busy, activate } = entry;
  const { file } = node;
  const Chevron = useIcon(open ? "chevron-down" : "chevron-right");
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
    <div className="min-w-40 w-[min(42rem,42cqw)] @max-2xl:w-[38cqw] whitespace-normal break-words">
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
          data-commit={entry.commit?.hash}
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
          <ItemIcon entry={entry} />
          <span className="min-w-0">
            <span className="flex flex-wrap items-baseline gap-x-2">
              <span className={file ? "break-all" : "break-all font-medium"}>
                <span className="hover:text-fg-brand hover:underline">
                  {node.name}
                </span>
              </span>
              {!file && !entry.review && !entry.commit && (
                <span className="text-label text-fg-muted">
                  {node.fileCount} 个文件
                </span>
              )}
              {!depth && !entry.outcome && !file && (
                <span className="text-label text-fg-muted">
                  {kinds[node.kind]}
                </span>
              )}
              {file && <PurposeLabel file={file} />}
              {file?.diskState === "missing" && (
                <span className="text-label text-fg-warning">已缺失</span>
              )}
              {file?.gitStatus && (
                <span className="text-label text-fg-muted">
                  未提交 · {statusLabels[file.gitStatus] ?? file.gitStatus}
                </span>
              )}
            </span>
            {!depth && !entry.outcome && (
              <span
                className="block truncate text-label text-fg-subtle"
                title={node.path}
              >
                {shortenedPath(file?.parentDir ?? node.path)}
              </span>
            )}
            {!depth &&
              !entry.outcome &&
              node.kind !== "task" &&
              node.overview?.sessionTitle &&
              node.overview.sessionTitle !== "未命名会话" &&
              node.overview.sessionTitle !== node.name && (
                <span
                  className="block truncate text-label text-fg-muted"
                  title={node.overview.sessionTitle}
                >
                  最近会话 · {node.overview.sessionTitle}
                </span>
              )}
          </span>
        </button>
        {!file && !depth && !entry.outcome && (
          <CopyValue path={node.path} compact />
        )}
      </div>
      {open && file && <FileHistory node={node} />}
      {entry.review && open && <ReviewInfo review={entry.review} />}
    </div>
  );
}
const typeNames: Record<DeliverableFileCategory, string> = {
  code: "代码",
  document: "文档",
  presentation: "演示稿",
  data: "表格与数据",
  media: "图片与设计",
  "audio-video": "音视频",
  config: "配置",
  archive: "归档",
  other: "其他",
};

function ChangeSummary({ entry }: { entry: Entry }) {
  const { node, depth } = entry;
  const { overview, file } = node;
  if (entry.more) return null;
  const { review, commit } = entry;

  if (review)
    return (
      <div className="space-y-1 whitespace-normal text-label">
        <div className="flex flex-wrap items-center gap-1">
          <Badge
            size="sm"
            color={
              review.state === "merged"
                ? "purple"
                : review.state === "open"
                  ? "green"
                  : review.state === "closed"
                    ? "red"
                    : "gray"
            }
          >
            {reviewState[review.state] ?? "状态未知"}
          </Badge>
          <span> · {review.commits.length} 条提交</span>
          <span className="text-fg-muted"> · {node.fileCount} 个文件</span>
        </div>
        {review.sourceBranch && review.targetBranch && (
          <div className="break-all font-mono text-fg-muted">
            {review.sourceBranch} → {review.targetBranch}
          </div>
        )}
      </div>
    );
  if (commit)
    return (
      <div className="flex flex-wrap items-center gap-2 text-label">
        <span>{node.fileCount} 个文件</span>
        <span className="font-mono text-fg-success">+{commit.insertions}</span>
        <span className="font-mono text-fg-danger">−{commit.deletions}</span>
      </div>
    );
  if (
    file &&
    entry.outcome &&
    entry.readGit &&
    (node.commitHash || file.gitStatus)
  )
    return (
      <div className="flex flex-wrap items-center gap-2 whitespace-normal text-label">
        <span>{typeNames[file.fileCategory]}</span>
        <PatchButton node={node} readGit={entry.readGit} />
      </div>
    );
  if (file) {
    const title = file.sessionTitle || node.changes?.[0]?.sessionTitle;
    const lines = [
      file.added != null && `+${file.added}`,
      file.removed != null && `−${file.removed}`,
    ]
      .filter(Boolean)
      .join(" / ");
    return (
      <div className="max-w-[min(34rem,30cqw)] whitespace-normal text-label">
        <span>
          {node.writeCount > 1 && "最近"}
          {operations[file.operation] ?? file.operation} ·{" "}
          {typeNames[file.fileCategory]}
          {lines && ` · ${node.writeCount > 1 ? "累计 " : ""}${lines} 行`}
        </span>
        {!depth && title && title !== "未命名会话" && (
          <span className="block truncate text-fg-muted" title={title}>
            会话 · {title}
          </span>
        )}
      </div>
    );
  }
  if (!overview) return <span className="text-fg-muted">暂无改动明细</span>;
  const summary = Object.entries(overview.categoryCounts)
    .sort(([, a], [, b]) => b - a)
    .map(
      ([type, count]) =>
        `${typeNames[type as DeliverableFileCategory] ?? type} ${count}`,
    )
    .join(" · ");
  return (
    <div className="max-w-[min(34rem,30cqw)] whitespace-normal text-label">
      {overview.primaryFile && (
        <div
          className="truncate font-medium text-fg-brand"
          title={overview.primaryFile}
        >
          {overview.primaryFile}
          {(overview.purposes?.delivery ?? 0) > 1 &&
            ` 等 ${overview.purposes?.delivery} 份交付文件`}
        </div>
      )}
      <div>{summary}</div>
      <div
        className={
          entry.outcome
            ? "truncate text-fg-muted"
            : "line-clamp-3 break-words text-fg-muted"
        }
        title={overview.latestPath}
      >
        {node.occurredAt && "最近"}
        {operations[overview.operation] ?? overview.operation}{" "}
        {overview.latestPath}
      </div>
    </div>
  );
}

function columns(history: boolean): ColumnDef<Entry, unknown>[] {
  return [
    {
      id: "name",
      header: history ? "提交与合并请求" : "成果与文件",
      cell: ({ row }) => <NameCell entry={row.original} />,
    },
    {
      id: "change",
      header: history ? "文件变更" : "改动概览",
      cell: ({ row }) => (
        <div className="w-[min(30cqw,32rem)] min-w-32 @max-2xl:w-[24cqw]">
          <ChangeSummary entry={row.original} />
        </div>
      ),
    },
    {
      id: "latest",
      header: () => (
        <div className="text-right">{history ? "版本与时间" : "最近活动"}</div>
      ),
      cell: ({ row }) => {
        const { node, more, commit } = row.original;
        if (more) return null;
        return (
          <div className="flex flex-col items-end gap-0.5 text-label">
            {commit && (
              <div className="flex items-center gap-1">
                <span
                  className="select-text rounded-md border border-border bg-surface-base px-2 py-0.5 font-mono"
                  title={commit.hash}
                >
                  {commit.shortHash}
                </span>
                <CopyValue compact label="复制完整 SHA" path={commit.hash} />
              </div>
            )}
            <ActivityTime value={node.occurredAt} />
            {!history && node.writeCount > 1 && (
              <span className="text-fg-muted">共写入 {node.writeCount} 次</span>
            )}
          </div>
        );
      },
    },
  ];
}
const generalColumns = columns(false);
const historyColumns = columns(true);

type TreeProps = {
  childrenByParent: ChildrenByParent;
  expansion: Record<string, boolean>;
  onExpansion: Dispatch<SetStateAction<Record<string, boolean>>>;
  search: boolean;
  partial: boolean;
  busy?: string;
  onMore: (cursor: string, parent: string) => void;
  flat: boolean;
  readGit: ReadGit;
};
type History = {
  root: DeliverableNode;
  reviews: Map<string, DeliverableReview>;
};
function Records({
  roots,
  history,
  options,
}: {
  roots: DeliverableNode[];
  history?: History;
  options: TreeProps;
}) {
  const {
    childrenByParent: children,
    expansion,
    onExpansion,
    search,
    onMore,
    busy,
    partial,
    readGit,
  } = options;
  const rows: Entry[] = [];
  function moreRow(node: DeliverableNode, depth: number) {
    const more = node.childrenCursor;
    if (more)
      rows.push({
        node,
        open: false,
        depth,
        more,
        busy,
        activate: () => onMore(more, node.id),
      });
  }
  function visit(node: DeliverableNode, depth: number, auto: boolean) {
    // Compress only complete, unbranched directories. Keep the last node's
    // identity so that continuation requests stay attached to their parent.
    while (depth && node.kind === "folder" && !node.childrenCursor) {
      const nested = children.get(node.id);
      if (nested?.length !== 1 || nested[0].kind !== "folder") break;
      node = { ...nested[0], name: `${node.name}/${nested[0].name}` };
    }
    const open = expansion[node.id] ?? (!node.file && (search || auto));
    const activate = () => onExpansion((old) => ({ ...old, [node.id]: !open }));

    rows.push({
      node,
      depth,
      open,
      activate,
      readGit,
      outcome: !!history,
      commit:
        node.kind === "commit" && node.commitHash
          ? history?.root.git?.commits?.find((c) => c.hash === node.commitHash)
          : undefined,
      review: history?.reviews.get(node.id),
    });
    if (!open || node.file) return;
    for (const child of children.get(node.id) ?? [])
      visit(child, depth + 1, auto && node.fileCount <= 8);
    moreRow(node, depth + 1);
  }
  const first =
    history || children.get(null)?.some((n) => n.git)
      ? undefined
      : roots.find((n) => !n.file);
  for (const node of roots) visit(node, 0, node === first);
  if (history) moreRow(history.root, 0);
  const { table } = useDataTable({
    data: rows,
    columns: history ? historyColumns : generalColumns,
    getRowId: (entry) => (entry.more ? `more-${entry.node.id}` : entry.node.id),
    manualPagination: true,
    enableSorting: false,
  });
  return (
    <DataTable
      className="@container"
      table={table}
      showPagination={false}
      emptyMessage={
        partial
          ? "部分来源或目录尚未核验，可刷新后重试。"
          : "当前筛选范围内没有匹配的文件。"
      }
    />
  );
}

function Repository({
  node,
  options,
  first,
}: {
  node: DeliverableNode;
  options: TreeProps;
  first: boolean;
}) {
  const {
    childrenByParent,
    search,
    readGit,
    expansion,
    onExpansion,
    busy,
    onMore,
  } = options;
  const [result, setResult] = useState<DeliverableGitDetail>();
  const [tab, setTab] = useState("history");
  const section = useRef<HTMLElement>(null);
  const jump = useRef<string | null>(null);
  useLayoutEffect(() => {
    if (tab !== "history" || !jump.current) return;
    const target = section.current?.querySelector<HTMLButtonElement>(
      `[data-commit="${CSS.escape(jump.current)}"]`,
    );
    jump.current = null;
    target?.focus({ preventScroll: true });
    target?.scrollIntoView({ block: "nearest" });
  }, [tab]);
  const git = node.git!;
  const open = expansion[node.id] ?? (first || search);
  const Chevron = useIcon(open ? "chevron-down" : "chevron-right");
  const Folder = useIcon("folder");
  const historyChildren = new Map(childrenByParent);
  const reviews = groupReviews(
    historyChildren,
    result ? { [node.id]: result } : {},
  );
  const visible = historyChildren.get(node.id) ?? [];
  const title =
    visible[0]?.name ??
    git.commits?.[0]?.subject ??
    node.overview?.primaryFile ??
    node.overview?.latestPath;
  const showCommit = (hash: string) => {
    const parent = visible.find(
      (n) => n.commitHash === hash || reviews.get(n.id)?.commits.includes(hash),
    );
    if (!parent) return;
    const match =
      parent.commitHash === hash
        ? parent
        : historyChildren.get(parent.id)?.find((n) => n.commitHash === hash);
    if (!match) return;
    onExpansion((old) => ({ ...old, [parent.id]: true, [match.id]: true }));
    jump.current = hash;
    setTab("history");
  };
  const remote = git.remote?.split("/").slice(1).join("/");
  return (
    <section
      className="@container min-w-0 space-y-2"
      ref={section}
      aria-label={node.name + " 仓库"}
    >
      <div className="flex min-w-0 flex-wrap items-center gap-x-2 gap-y-1">
        <button
          type="button"
          title={node.path}
          aria-expanded={open}
          aria-label={node.name}
          onClick={() => onExpansion((old) => ({ ...old, [node.id]: !open }))}
          className="flex min-w-0 items-center gap-2 rounded-md text-left focus-visible:ring-2 focus-visible:ring-focus-ring"
        >
          <Chevron className="size-4 shrink-0 text-fg-muted" />
          <HugeiconsIcon
            icon={RepositoryIcon}
            aria-hidden="true"
            size={18}
            className="shrink-0 text-fg-muted"
          />
          <span className="truncate text-title font-semibold text-fg-brand hover:underline">
            {node.name}
          </span>
        </button>
        {git.branch && (
          <Badge
            size="md"
            leadingIcon={
              <HugeiconsIcon
                icon={GitBranchIcon}
                size={14}
                aria-hidden="true"
              />
            }
          >
            <span className="truncate font-mono">{git.branch}</span>
          </Badge>
        )}
        {remote && (
          <span
            className="truncate text-label text-fg-muted"
            title={git.remote ?? ""}
          >
            {remote}
          </span>
        )}
        <CopyValue path={node.path} compact />
        {!!node.overview?.purposes?.delivery && (
          <DeliveryShortcut
            path={node.path}
            name={node.overview.primaryFile}
            count={node.overview.purposes.delivery}
          />
        )}
        <div className="ml-auto flex items-center gap-3">
          {git.remote && !!git.commits?.length && (
            <span className="text-label text-fg-muted">
              {git.remote.startsWith("github.com/") ? "PR" : "MR"}
              {!result ? " 未查询" : ` · 已关联 ${result.reviews.length} 个`}
            </span>
          )}
          {open ? (
            <ReviewLookup
              node={node}
              readGit={readGit}
              complete={setResult}
              detail={result}
            />
          ) : (
            <span className="text-label text-fg-muted">
              {git.commits?.length ?? 0} 条提交 · {node.fileCount} 个文件
            </span>
          )}
          {!open && <ActivityTime value={node.occurredAt} />}
        </div>
      </div>
      {!open && (
        <div
          className="truncate pl-6 text-body text-fg-muted"
          title={node.path}
        >
          {title || node.path}
        </div>
      )}
      {open && (
        <Tabs
          className="space-y-2"
          variant="underline"
          value={tab}
          onValueChange={(v) => setTab(v)}
        >
          <div className="flex flex-wrap items-center justify-between gap-x-2 gap-y-1">
            <TabsList aria-label={node.name + " 仓库视图"}>
              <TabItem
                value="history"
                label="提交与变更"
                leading={
                  <HugeiconsIcon
                    icon={GitCommitHorizontalIcon}
                    size={16}
                    aria-hidden="true"
                  />
                }
                badge={git.commits?.length ?? 0}
              />
              <TabItem
                value="files"
                label="文件"
                icon={Folder}
                badge={node.fileCount}
              />
            </TabsList>
            <span className="text-label text-fg-muted">
              按文件路径关联，归属未确认
              {git.gitState !== "ready" ? " · 记录不完整" : ""}
            </span>
          </div>
          {tab === "files" ? (
            <FileBrowser
              root={node}
              children={childrenByParent}
              readGit={readGit}
              busy={busy}
              onMore={onMore}
              showCommit={showCommit}
            />
          ) : (
            <Records
              options={{ ...options, childrenByParent: historyChildren }}
              roots={visible}
              history={{ root: node, reviews }}
            />
          )}
        </Tabs>
      )}
    </section>
  );
}

export function DeliverablesTree({
  nodes,
  outcome,
  ...props
}: Omit<TreeProps, "childrenByParent"> & {
  nodes: DeliverableNode[];
  outcome: boolean;
}) {
  const childrenByParent: ChildrenByParent = new Map();
  for (const node of nodes) {
    const siblings = childrenByParent.get(node.parentId ?? null) ?? [];
    siblings.push(node);
    childrenByParent.set(node.parentId ?? null, siblings);
  }
  const roots = childrenByParent.get(null) ?? [];
  if (!outcome && roots.length && (props.flat || !props.search))
    return (
      <FileBrowser
        children={childrenByParent}
        busy={props.busy}
        onMore={props.onMore}
      />
    );
  const options = { ...props, childrenByParent };
  const repos = outcome ? roots.filter((n) => n.git) : [];
  const remaining = outcome ? roots.filter((n) => !n.git) : roots;
  return (
    <div className="min-w-0 space-y-5">
      {repos.map((repo, i) => (
        <Repository
          key={repo.id}
          node={repo}
          first={i === 0}
          options={options}
        />
      ))}
      {(remaining.length > 0 || !repos.length) && (
        <Records roots={remaining} options={options} />
      )}
    </div>
  );
}
