import { useCallback, useMemo, useState } from "react";
import type { ColumnDef } from "@tanstack/react-table";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { DataTable, useDataTable } from "@/shared/ui/data-table";
import { dataTablePagination } from "@/shared/ui/data-table-labels";
import { formatDateTime } from "@/shared/lib/date-time";
import { useAgentDirectory } from "@/shared/hooks/use-agent-directory";
import { usePollingResource } from "@/shared/hooks/use-polling-resource";
import { Handoff } from "./handoff";
import { Guides, Receipts } from "./project-sources";
import { memoryApi } from "./api";
import {
  categoryLabels,
  historyLabels,
  labels,
  reviewLabel,
  reviewLabels,
  type AutomationRule,
  type Highlight,
  type MemoryGroup,
  type Ref,
  type Summary,
} from "./types";

const tabs = {
  overview: "概览",
  knowledge: "项目知识",
  work: "工作历史",
  receipts: "引用记录",
};
export type Tab = keyof typeof tabs;
const groups = {
  agreement: "当前约定",
  preference: "长期偏好",
  progress: "任务进展",
  review: "等你确认",
  history: "历史",
};
type Filter = keyof typeof groups;
type Visible = Extract<Summary, { title: string }>;
function newest(a: Summary, b: Summary) {
  const when = (t: Summary) =>
    t.unavailable ? 0 : Date.parse(t.sourceAt ?? t.updatedAt) || 0;
  return when(b) - when(a);
}
const group = (t: Summary): MemoryGroup | "preference" =>
  t.unavailable
    ? "history"
    : t.group === "agreement" && t.category === "preference"
      ? "preference"
      : t.group;
const order = {
  agreement: 0,
  preference: 0,
  review: 1,
  progress: 2,
  history: 4,
};
const priority = (t: Summary) =>
  !t.unavailable && t.autoUse?.paused ? 3 : order[group(t)];

function Excerpt({ entry }: { entry: NonNullable<Highlight["excerpt"]> }) {
  return (
    <>
      {entry.text}
      {entry.truncated && "…"}
      {entry.validThrough && (
        <span className="text-label text-fg-muted">
          {" "}
          · 有效至 {entry.validThrough}
        </span>
      )}
      {entry.additional?.map((other) => (
        <span className="block" key={other.text}>
          <Excerpt entry={other} />
        </span>
      ))}
    </>
  );
}

function Content({
  task,
  row,
  failed,
}: {
  task: Summary;
  row?: Highlight;
  failed: boolean;
}) {
  if (task.unavailable) return <>来源不可用 · {task.id.slice(0, 8)}</>;
  if (task.group === "history")
    return (
      <span className="block max-w-lg whitespace-normal break-words font-medium">
        {task.title}
      </span>
    );
  return (
    <div className="min-w-36 max-w-lg space-y-1 whitespace-normal break-words py-1 sm:min-w-48">
      {failed ? (
        <p>摘要读取失败</p>
      ) : !row ? (
        <p>正在读取摘录…</p>
      ) : !row.verified ? (
        <p>来源无法核对，已隐藏摘要</p>
      ) : !row.excerpt ? (
        <p>暂无可展示的用户约定或进展</p>
      ) : (
        <>
          {row.previous && (
            <p className="font-medium">
              <span className="text-fg-muted">当前 · </span>
              <Excerpt entry={row.previous} />
            </p>
          )}
          {!row.previous && task.review === "conflict" && (
            <p className="text-label text-fg-muted">
              未能核对唯一的原决定，请查看来源
            </p>
          )}
          <p className={row.previous ? undefined : "font-medium"}>
            {task.group === "review" && (
              <span className="text-fg-muted">新建议 · </span>
            )}
            <Excerpt entry={row.excerpt} />
          </p>
          {!!row.retainedCount && (
            <p className="text-label text-fg-muted">
              可只更新变更字段，保留其余内容
            </p>
          )}
        </>
      )}
      <p className="text-label text-fg-muted">
        {task.category && categoryLabels[task.category] + " · "}
        {task.title}
        {!failed &&
          row?.verified &&
          row.excerpt &&
          (row.excerpt.additional?.length
            ? " · 约定摘录"
            : " · " + labels[row.excerpt.kind] + "摘录")}
      </p>
    </div>
  );
}

function stateText(task: Summary, followUp: boolean, rule?: AutomationRule) {
  if (group(task) === "history") return "仅供查阅";
  if (!task.unavailable && task.autoUse?.paused)
    return "已停用自动带入 · 可在详情恢复";
  if (group(task) === "progress" && task.automatic && !task.review)
    return rule?.active &&
      rule.config?.resumeTasks &&
      followUp &&
      !task.unavailable &&
      task.sourceAt &&
      Date.parse(task.sourceAt) > (rule.since ?? Infinity)
      ? "明确续做时按授权匹配"
      : "可手动交接";
  if (task.review === "conflict" || task.review === "uncertain")
    return "确认前不会自动带入";
  if (!rule?.active || !rule.config?.recipients.length) return "不会自动带入";
  if (
    task.automatic &&
    rule.config.confirmedOnly &&
    !(rule.config.autoDecisions && task.review === "applied")
  )
    return "需手动确认才能自动带入";
  return group(task) === "progress" &&
    (followUp || task.category === "progress")
    ? "续做时按授权匹配"
    : "按项目授权和相关性匹配";
}

export function Library({
  tab,
  changeTab,
  guides,
  setGuides,
  projectId,
  usageRevision,
  scope,
  rules,
  busy,
  open,
  forget,
}: {
  busy: boolean;
  scope: string;
  tab: Tab;
  changeTab: (next: Tab) => void;
  guides: boolean;
  setGuides: (on: boolean) => void;
  rules: AutomationRule[];
  projectId?: string;
  usageRevision: number;
  open: (scope: string, ref: Ref) => void;
  forget: (scope: string, ref: Ref, reload: () => Promise<void>) => void;
}) {
  const { sourceName } = useAgentDirectory();
  const [query, setQuery] = useState("");
  const [filter, setFilter] = useState<Filter>();
  const [handoff, setHandoff] = useState(false);
  const home = tab === "overview" && !query.trim();
  const readProject = useCallback(
    () => memoryApi.project(scope, projectId ?? "", guides),
    [scope, projectId, guides],
  );
  const workspace = usePollingResource(
    JSON.stringify([scope, projectId, guides, usageRevision]),
    readProject,
    !!projectId,
    guides ? 0 : 20000,
  );
  const data = workspace.error ? null : workspace.data?.data;
  const showGuides = !!projectId && (tab === "knowledge" || tab === "overview");
  const [pending, setPending] = useState<Ref | null>(null);
  const [page, setPage] = useState({ pageIndex: 0, pageSize: 10 });
  const load = useCallback(() => memoryApi.list(query, scope), [query, scope]);
  const list = usePollingResource(JSON.stringify([query, usageRevision]), load);
  const items = useMemo(
    () =>
      list.error
        ? []
        : (list.data?.data.items ?? []).filter(
            (t) =>
              !projectId ||
              (!t.unavailable && t.sources[0]?.projectId === projectId),
          ),
    [list.data, list.error, projectId],
  );
  const focus = useMemo(
    () =>
      home && projectId
        ? items
            .filter(
              (t): t is Visible =>
                !t.unavailable && !t.autoUse?.paused && t.group === "progress",
            )
            .sort(newest)[0]
        : undefined,
    [home, items, projectId],
  );
  const rows = useMemo(() => {
    if (tab === "receipts") return [];
    if (tab === "overview" && !home) return items;
    const selected = items.filter((t) => {
      const key = group(t);
      if (home)
        return (
          !t.unavailable &&
          !t.autoUse?.paused &&
          (key === "agreement" || key === "preference") &&
          (!t.automatic || t.review === "applied")
        );
      if (filter) return key === filter;
      return tab === "work"
        ? key === "progress" || key === "history"
        : key === "agreement" || key === "preference" || key === "review";
    });
    if (!query.trim())
      selected.sort((a, b) =>
        tab === "work"
          ? newest(a, b)
          : priority(a) - priority(b) || newest(a, b),
      );
    return home ? selected.slice(0, 3) : selected;
  }, [items, filter, query, tab, home]);
  const pageIndex = Math.max(
    0,
    Math.min(page.pageIndex, Math.ceil(rows.length / page.pageSize) - 1),
  );
  const offset = pageIndex * page.pageSize;
  // A long transcript can take longer than the list polling interval. Keep
  // the in-flight read when a poll merely returns another copy of the index.
  const activeRows = [
    ...(focus ? [focus] : []),
    ...rows.slice(offset, offset + page.pageSize),
  ].filter((t): t is Visible => !t.unavailable && t.group !== "history");
  const versions = JSON.stringify(
    activeRows.map(({ id, revision }) => ({ id, revision })),
  );
  const evidenceKey = JSON.stringify([
    scope,
    usageRevision,
    versions,
    activeRows.map((t) => t.sources.map((s) => [s.id, s.updatedAt])),
  ]);
  const fetchPage = useCallback(
    () => memoryApi.highlights(scope, JSON.parse(versions) as Ref[]),
    [scope, versions],
  );
  const highlights = usePollingResource(
    evidenceKey,
    fetchPage,
    !!activeRows.length,
    60000,
  );
  const highlightsById = new Map(
    highlights.error
      ? []
      : highlights.data?.data.items.map((row) => [row.id, row] as const),
  );
  const highlight = (task: Summary) => {
    const row = highlightsById.get(task.id);
    return row?.revision === task.revision ? row : undefined;
  };
  const columns: ColumnDef<Summary>[] = [
    {
      id: "content",
      header: "记忆内容",
      cell: ({ row: { original: t } }) => (
        <Content task={t} failed={!!highlights.error} row={highlight(t)} />
      ),
    },
    {
      id: "status",
      header: "状态",
      cell: ({ row: { original: t } }) =>
        t.unavailable ? (
          "待重新授权或索引"
        ) : (
          <div className="min-w-24 space-y-1 whitespace-normal">
            <p>
              {t.count} 条 ·{" "}
              {t.historyReason
                ? historyLabels[t.historyReason]
                : t.review === "withdrawn"
                  ? reviewLabels.withdrawn
                  : t.group === "history"
                    ? "已过期"
                    : t.group === "progress"
                      ? "任务进展"
                      : t.review
                        ? reviewLabel(t.review, t.savedVia)
                        : t.automatic
                          ? "待确认"
                          : "已确认"}
              {!!t.expiredCount &&
                t.expiredCount < t.count &&
                " · " + t.expiredCount + " 条不再使用"}
              {t.share ? " · 已导出" : ""}
            </p>
            <p className="text-label text-fg-muted">
              {t.group !== "history" &&
              (highlights.error || highlight(t)?.verified !== true)
                ? "暂不可用"
                : stateText(
                    t,
                    highlight(t)?.excerpt?.kind === "followUp",
                    rules.find((r) => r.projectId === t.sources[0]?.projectId),
                  )}
            </p>
          </div>
        ),
    },
    {
      id: "source",
      header: projectId ? "来源与更新" : "项目与来源",
      cell: ({ row: { original: t } }) =>
        !t.unavailable && (
          <div className="max-w-48 space-y-1 whitespace-normal break-words">
            {!projectId && <p>{t.project}</p>}
            <p>
              {[...new Set(t.sources.map((s) => sourceName(s.agent)))].join(
                "、",
              )}
            </p>
            <p className="text-label text-fg-muted">
              {formatDateTime(t.sourceAt ?? t.updatedAt)}
            </p>
          </div>
        ),
    },
    {
      id: "open",
      header: "操作",
      cell: ({ row: { original: t } }) => (
        <Button
          size="sm"
          disabled={busy}
          variant={group(t) === "review" ? "secondary" : "tertiary"}
          onClick={(e) => {
            e.stopPropagation();
            if (t.unavailable) setPending(t);
            else open(scope, t);
          }}
        >
          {t.unavailable ? "忘记" : t.group === "review" ? "核对" : "查看来源"}
        </Button>
      ),
    },
  ];
  const { table } = useDataTable({
    data: rows,
    columns,
    getRowId: (t) => t.id,
    enableRowSelection: false,
    autoResetPageIndex: false,
    state: { pagination: { pageIndex, pageSize: page.pageSize } },
    onPaginationChange: setPage,
  });
  function reset() {
    setPage({ ...page, pageIndex: 0 });
    setPending(null);
  }
  function navigate(next: Tab) {
    changeTab(next);
    setFilter(undefined);
    setQuery("");
    setHandoff(false);
    reset();
  }
  const latest = focus && highlight(focus);
  const reviews = items.filter((t) => group(t) === "review").length;
  return (
    <section aria-label="记忆内容" className="space-y-3">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div
          className="flex flex-wrap gap-1"
          role="group"
          aria-label="记忆分类"
        >
          {(Object.keys(tabs) as Tab[]).map((key) => (
            <Button
              key={key}
              size="sm"
              variant={key === tab ? "secondary" : "ghost"}
              aria-pressed={key === tab}
              onClick={() => navigate(key)}
            >
              {tabs[key]}
            </Button>
          ))}
        </div>
        <div className="flex min-w-48 flex-1 items-center gap-2 sm:max-w-sm">
          <Input
            aria-label="搜索项目记忆"
            placeholder={
              tab === "receipts" ? "搜索引用或 Agent" : "搜索记忆、任务或指南"
            }
            value={query}
            onChange={(e) => {
              setQuery(e.target.value);
              reset();
            }}
          />
          <Button
            variant="secondary"
            disabled={busy || list.loading}
            onClick={() => {
              void list.reload();
              void highlights.invalidate();
              void workspace.reload();
            }}
          >
            刷新
          </Button>
        </div>
      </div>
      {home && projectId && !list.error && (
        <section
          className="space-y-3 rounded-xl border border-border bg-info-surface p-5"
          aria-label="接着做"
        >
          <div className="flex flex-wrap items-center justify-between gap-2">
            <h3 className="font-medium text-fg-brand">接着做</h3>
            {focus && (
              <span className="text-label text-fg-muted">
                {[
                  ...new Set(focus.sources.map((s) => sourceName(s.agent))),
                ].join("、")}{" "}
                {focus.sources[0].branch && " · " + focus.sources[0].branch} ·{" "}
                {formatDateTime(focus.sourceAt ?? focus.updatedAt)}
              </span>
            )}
          </div>
          {focus && latest?.verified && latest.excerpt ? (
            <>
              <h4 className="break-words text-title font-medium">
                {focus.title}
              </h4>
              <p className="max-w-3xl break-words text-body">
                {latest.excerpt.kind === "followUp"
                  ? "上次留下的待办"
                  : "上次的任务目标"}{" "}
                · <Excerpt entry={latest.excerpt} />
              </p>
              <div className="flex flex-wrap items-center gap-2">
                <Button
                  disabled={busy}
                  size="sm"
                  onClick={() => setHandoff(!handoff)}
                  aria-expanded={handoff}
                >
                  准备交接
                </Button>
                <Button
                  disabled={busy}
                  variant="ghost"
                  size="sm"
                  onClick={() => open(scope, focus)}
                >
                  查看进展
                </Button>
                <span className="text-label text-fg-muted">完成情况待验证</span>
              </div>
              {handoff && (
                <Handoff
                  key={JSON.stringify([focus.id, focus.revision, guides])}
                  task={focus}
                  agent={focus.sources[0].agent}
                  scope={scope}
                  projectId={projectId}
                  guides={guides}
                  close={() => setHandoff(false)}
                />
              )}
            </>
          ) : (
            <p className="text-body">
              {!list.data || (focus && !latest && !highlights.error)
                ? "正在读取上次任务…"
                : "当前进度未知。可以从工作历史查看原任务，或手动整理一段会话。"}
            </p>
          )}
        </section>
      )}
      {home && (
        <div className="flex flex-wrap items-center gap-2 pt-2">
          <h3 className="mr-auto font-medium">项目知识</h3>
          {!!reviews && (
            <Button
              size="sm"
              variant="ghost"
              onClick={() => {
                navigate("knowledge");
                setFilter("review");
              }}
            >
              查看建议 {reviews}
            </Button>
          )}
          <Button
            variant="ghost"
            size="sm"
            onClick={() => navigate("knowledge")}
          >
            查看全部知识
          </Button>
        </div>
      )}
      {(tab === "knowledge" || tab === "work") && (
        <div className="flex flex-wrap gap-1">
          <Button
            variant={!filter ? "secondary" : "ghost"}
            size="sm"
            onClick={() => {
              setFilter(undefined);
              reset();
            }}
          >
            全部
          </Button>
          {(Object.keys(groups) as Filter[])
            .filter((k) =>
              tab === "work"
                ? k === "history" || k === "progress"
                : k !== "history" && k !== "progress",
            )
            .map((k) => (
              <Button
                key={k}
                size="sm"
                variant={filter === k ? "secondary" : "ghost"}
                onClick={() => {
                  setFilter(k);
                  reset();
                }}
              >
                {groups[k]} {items.filter((t) => group(t) === k).length}
              </Button>
            ))}
        </div>
      )}
      {tab === "work" && (
        <p className="text-label text-fg-muted">
          按原会话时间排列。单次安排和未明确后续动作的请求只留在原任务。
        </p>
      )}
      {tab === "receipts" && projectId && (
        <p className="text-label text-fg-muted">
          以下记录说明网关发送了哪些记忆。打开接收会话可以核对原文，实际采用情况请看
          Agent 回复。
        </p>
      )}
      {filter === "preference" && (
        <p className="text-label text-fg-muted">
          只在对应项目中使用你明确表达的长期偏好。临时要求不会保存为偏好。
        </p>
      )}
      {highlights.error && (
        <p role="alert">摘要暂不可用，请刷新。{highlights.error}</p>
      )}
      {tab !== "receipts" &&
        (list.error ? (
          <p role="alert">{list.error}</p>
        ) : home && !rows.length ? (
          <p className="text-body text-fg-muted">
            {list.data
              ? "还没有可复用的约定。单次要求留在工作历史里。"
              : "正在读取项目知识…"}
          </p>
        ) : (
          <DataTable
            table={table}
            role="region"
            aria-label="已保存的任务"
            onRowActivate={({ original: t }) => {
              if (!busy && !t.unavailable) open(scope, t);
            }}
            isLoading={list.loading && !list.data}
            loadingMessage="正在读取项目记忆…"
            emptyMessage={query ? "没有匹配的记忆" : "此分类暂无记忆。"}
            showPagination={rows.length > 10}
            paginationProps={{ labels: dataTablePagination }}
          />
        ))}
      {showGuides && (
        <div className="flex flex-wrap items-center gap-2 text-label text-fg-muted">
          <Button
            size="sm"
            variant="tertiary"
            onClick={() => setGuides(!guides)}
          >
            {guides ? "关闭指南" : "读取本地指南"}
          </Button>
          {guides
            ? data
              ? "当前工作树 · " + data.guides.length + " 份指南"
              : !workspace.error && "正在读取本地指南…"
            : "仅在本机读取当前工作树的项目约定和开发指南，不上传。"}
        </div>
      )}
      {workspace.error && (showGuides || tab === "receipts") && (
        <p role="alert">
          {guides ? "读取失败，请检查 Git 工作树或关闭指南。" : ""}
          {workspace.error}
        </p>
      )}
      {showGuides && guides && data && (
        <Guides
          docs={data.guides}
          query={query}
          compact={home}
          partial={data.partial}
        />
      )}
      {projectId && (home || tab === "receipts") && (
        <>
          <div className="flex items-center justify-between gap-2 pt-2">
            <h3 className="font-medium">{home ? "最近引用" : "引用记录"}</h3>
            {home && (
              <Button
                variant="ghost"
                size="sm"
                onClick={() => navigate("receipts")}
              >
                查看全部引用
              </Button>
            )}
          </div>
          {home && data && !data.receipts.length ? (
            <p className="text-body text-fg-muted">
              还没有可追溯的引用。网关发送记忆后，这里会显示接收会话和引用原因。
            </p>
          ) : data ? (
            <Receipts items={data.receipts} query={query} compact={home} />
          ) : (
            !workspace.error && <p role="status">正在读取引用…</p>
          )}
        </>
      )}
      {!projectId && tab === "receipts" && <p>请选择具体项目查看引用记录。</p>}
      {pending &&
        !list.error &&
        rows.some(
          (t) =>
            t.unavailable &&
            t.id === pending.id &&
            t.revision === pending.revision,
        ) && (
          <div className="flex flex-wrap items-center gap-2">
            <p>
              忘记任务 {pending.id.slice(0, 8)}{" "}
              的本地记忆并撤销分享？此操作无法撤回。
            </p>
            <Button
              disabled={busy}
              variant="secondary"
              onClick={() => setPending(null)}
            >
              取消
            </Button>
            <Button
              disabled={busy}
              variant="destructive"
              onClick={() => {
                forget(scope, pending, list.invalidate);
                setPending(null);
              }}
            >
              确认忘记
            </Button>
          </div>
        )}
    </section>
  );
}
