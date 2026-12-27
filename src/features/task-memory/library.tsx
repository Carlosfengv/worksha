import {
  type ReactNode,
  useCallback,
  useEffect,
  useMemo,
  useState,
} from "react";
import type { ColumnDef } from "@tanstack/react-table";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { DataTable, useDataTable } from "@/shared/ui/data-table";
import { dataTablePagination } from "@/shared/ui/data-table-labels";
import { formatDateTime } from "@/shared/lib/date-time";
import { useAgentDirectory } from "@/shared/hooks/use-agent-directory";
import { usePollingResource } from "@/shared/hooks/use-polling-resource";
import { RuleSummary } from "./knowledge";
import { topicIndex, type Topic } from "./topics";
import { Choice } from "./automation";
import { Handoff } from "./handoff";
import { Guides, Receipts } from "./project-sources";
import { memoryApi } from "./api";
import {
  categoryLabels,
  historyLabels,
  reviewLabel,
  reviewLabels,
  assessmentLabels,
  progressLabels,
  type AutomationRule,
  type LocalOverview,
  type Highlight,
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
  verified: "已核验",
  agreement: "当前约定",
  preference: "长期偏好",
  progress: "任务进展",
  topic: "历史归纳",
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
const group = (t: Summary): Filter =>
  t.unavailable
    ? "history"
    : t.group === "review" && t.projectState === "active"
      ? "verified"
      : t.group === "review" && t.projectState === "decision"
        ? "review"
        : t.group === "review" &&
            (t.historical || t.projectState === "background") &&
            t.review === "uncertain"
          ? "topic"
          : t.group === "agreement" && t.category === "preference"
            ? "preference"
            : t.group;
const order = {
  verified: -1,
  agreement: 0,
  preference: 0,
  topic: 1,
  review: 1,
  progress: 2,
  history: 4,
};
const priority = (t: Summary) =>
  !t.unavailable && t.autoUse?.paused ? 3 : order[group(t)];
// This hint only orders candidates. Show a judgement only after the
// current page has rechecked the grant, transcript and source files.
const support = (t: Summary) =>
  group(t) === "topic" ? (t.supportOrder ?? 3) : 0;

function Excerpt({ entry }: { entry: NonNullable<Highlight["excerpt"]> }) {
  return (
    <>
      {entry.explanation ?? entry.text}
      {!entry.explanation && entry.truncated && "…"}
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
  if (
    (group(task) === "topic" ||
      group(task) === "verified" ||
      task.projectState === "decision") &&
    !failed &&
    row?.verified &&
    row.excerpt &&
    !row.previous
  ) {
    const facts = row.assessment;
    const grounded =
      facts?.finding &&
      ["supported", "partial", "conflict"].includes(facts.relation);
    return (
      <div className="min-w-36 max-w-lg space-y-1 whitespace-normal break-words py-1 sm:min-w-48">
        <p className="font-medium">{task.title}</p>
        {group(task) === "verified" && facts?.currentRule ? (
          <p className="line-clamp-3">{facts.currentRule.text}</p>
        ) : (
          grounded && <RuleSummary facts={facts} compact />
        )}
        {!!row.amendmentCount && (
          <p className="text-label text-fg-muted">
            历史变更 · {row.amendmentCount} 处
          </p>
        )}
        {group(task) !== "verified" &&
          (!grounded ||
            row.excerpt.discussion ||
            facts.relation === "conflict") && (
            <p className="line-clamp-2 text-label text-fg-muted">
              {row.excerpt.discussion ? "含未定问题" : "原要求"} ·{" "}
              <Excerpt entry={row.excerpt} />
            </p>
          )}
        {!grounded &&
          row.excerpt.explanation &&
          row.excerpt.text !== row.excerpt.explanation && (
            <p className="text-label text-fg-muted">
              最近原话 · {row.excerpt.text}
              {row.excerpt.truncated && "…"}
            </p>
          )}
      </div>
    );
  }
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
            {group(task) === "review" && (
              <span className="text-fg-muted">新建议 · </span>
            )}
            {row.excerpt.discussion && (
              <span className="text-fg-muted">含未定问题 · </span>
            )}
            <Excerpt entry={row.excerpt} />
          </p>
          {row.assessment?.finding && (
            <p className="text-label text-fg-muted">
              {row.assessment.relation === "conflict" ? "差异" : "文件核验"} ·{" "}
              {row.assessment.finding}
            </p>
          )}
          {task.historical &&
            task.count > 1 &&
            row.excerpt.explanation &&
            row.excerpt.text !== row.excerpt.explanation && (
              <p className="text-label text-fg-muted">
                最近原话 · {row.excerpt.text}
                {row.excerpt.truncated && "…"}
              </p>
            )}
          {!!row.retainedCount && (
            <p className="text-label text-fg-muted">
              可只更新变更字段，保留其余内容
            </p>
          )}
        </>
      )}
      <p className="text-label text-fg-muted">
        {task.historical
          ? "历史主题 · "
          : task.category && categoryLabels[task.category] + " · "}
        {task.title}
      </p>
    </div>
  );
}

function statusLabel(task: Visible) {
  if (task.projectState === "active") return "项目规则";
  if (task.projectState === "decision") return "需要你决定";
  if (task.projectState === "merged") return "已归并";
  if (task.historyReason) return historyLabels[task.historyReason];
  if (task.review === "withdrawn") return reviewLabels.withdrawn;
  if (task.group === "history") return "已过期";
  if (task.group === "progress") return "任务进展";
  if (group(task) === "topic") return "来自历史会话";
  if (task.review) return reviewLabel(task.review, task.savedVia);
  return task.automatic ? "待确认" : "已确认";
}

function stateText(task: Summary, followUp: boolean, rule?: AutomationRule) {
  if (group(task) === "history") return "仅供查阅";
  if (!task.unavailable && task.autoUse?.paused)
    return "已停用自动带入 · 可在详情恢复";
  if (task.projectState === "background" || task.projectState === "merged")
    return "仅供查阅";
  if (task.projectState === "decision") return "暂不带入";
  if (group(task) === "progress" && task.automatic && !task.review)
    return rule?.active &&
      rule.config?.resumeTasks &&
      followUp &&
      !task.unavailable &&
      task.sourceAt &&
      Date.parse(task.sourceAt) > (rule.since ?? Infinity)
      ? "继续任务时使用"
      : "可手动交接";
  if (task.review === "conflict" || task.review === "uncertain")
    return "确认前不会自动带入";
  if (!rule?.active || !rule.config?.recipients.length) return null;
  if (
    task.automatic &&
    rule.config.confirmedOnly &&
    !(rule.config.autoDecisions && task.review === "applied")
  )
    return "确认后可自动使用";
  return group(task) === "progress" &&
    (followUp || task.category === "progress")
    ? "继续任务时使用"
    : "相关时自动使用";
}

export function Library({
  initial,
  add,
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
  initial?: { overview: LocalOverview; content: ReactNode; done: () => void };
  add?: (primary?: boolean) => ReactNode;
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
  const autoFacts = rules.some(
    (r) => r.projectId === projectId && r.active && r.config?.useProjectFacts,
  );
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
  const overviewId = home ? projectId : undefined;
  const load = useCallback(
    () => memoryApi.list(query, scope, overviewId),
    [query, scope, overviewId],
  );
  const list = usePollingResource(
    JSON.stringify([scope, projectId, query, usageRevision, autoFacts]),
    load,
  );
  const awaitingFiles = !!(
    projectId &&
    autoFacts &&
    !list.error &&
    list.data?.data.verificationPending?.includes(projectId)
  );
  const reloadList = list.reload;
  useEffect(() => {
    if (!awaitingFiles) return;
    let cancelled = false;
    let timer: number;
    let attempt = 0;
    // Serialize retries. A project change or a successful read cancels the
    // remaining probes, including any queued by a slow previous response.
    const schedule = () => {
      if (cancelled || attempt >= 15) return;
      window.clearTimeout(timer);
      timer = window.setTimeout(
        () => {
          if (document.visibilityState === "visible") {
            attempt++;
            void reloadList().then(schedule);
          }
        },
        Math.min(1000 * 2 ** attempt, 12000),
      );
    };
    const resume = () => {
      window.clearTimeout(timer);
      if (document.visibilityState === "visible") {
        attempt = 0;
        schedule();
      }
    };
    schedule();
    document.addEventListener("visibilitychange", resume);
    window.addEventListener("focus", resume);
    return () => {
      cancelled = true;
      window.clearTimeout(timer);
      document.removeEventListener("visibilitychange", resume);
      window.removeEventListener("focus", resume);
    };
  }, [awaitingFiles, reloadList]);
  const items = useMemo(
    () =>
      list.error
        ? []
        : (list.data?.data.items ?? [])
            .filter(
              (t) =>
                !projectId ||
                (!t.unavailable && t.sources[0]?.projectId === projectId),
            )
            .map((t) =>
              autoFacts &&
              !t.unavailable &&
              t.group === "review" &&
              t.review === "uncertain" &&
              !t.projectState
                ? { ...t, projectState: "background" as const }
                : t,
            ),
    [list.data, list.error, projectId, autoFacts],
  );
  const [selection, setSelection] = useState<string>();
  const ongoing = useMemo(() => {
    if (!home || !projectId) return [];
    const priority = (t: Visible) =>
      !t.progressState || t.progressState === "unknown" ? 1 : 0;
    return items
      .filter(
        (t): t is Visible =>
          !t.unavailable &&
          !t.autoUse?.paused &&
          t.group === "progress" &&
          t.progressState !== "closed",
      )
      .sort((a, b) => priority(a) - priority(b) || newest(a, b));
  }, [home, items, projectId]);
  const focus = ongoing.find((t) => t.id === selection) ?? ongoing[0];
  const [sectionId, setSectionId] = useState<string>();
  const index = useMemo(() => {
    if (tab === "receipts") return topicIndex([], false);
    if (tab === "overview" && !home) return topicIndex(items, false);
    const selected = items.filter((t) => {
      const key = group(t);
      if (home)
        return (
          !t.unavailable &&
          !t.autoUse?.paused &&
          (key === "verified" ||
            (key === "topic" && !t.projectState) ||
            ((key === "agreement" || key === "preference") &&
              (!t.automatic || t.review === "applied")))
        );
      if (filter) return key === filter;
      return tab === "work"
        ? key === "progress" ||
            key === "history" ||
            (key === "topic" && !!t.projectState)
        : key === "verified" ||
            key === "agreement" ||
            key === "preference" ||
            (key === "topic" && !t.projectState) ||
            key === "review";
    });
    if (!query.trim())
      selected.sort((a, b) =>
        tab === "work"
          ? newest(a, b)
          : priority(a) - priority(b) ||
            support(a) - support(b) ||
            newest(a, b),
      );
    return topicIndex(
      selected,
      !!projectId && (tab === "knowledge" || home) && !query.trim(),
    );
  }, [items, filter, query, tab, home, projectId]);
  const section =
    tab === "knowledge" && sectionId ? index.topics.get(sectionId) : undefined;
  const rows = section
    ? section.members
    : home
      ? index.rows.slice(0, 3)
      : index.rows;
  const header = (item: Summary) =>
    !section ? index.headers.get(item.id) : undefined;
  function showTopic(topic: Topic) {
    if (home) changeTab("knowledge");
    reset();
    setSectionId(topic.id);
  }
  const pageIndex = Math.max(
    0,
    Math.min(page.pageIndex, Math.ceil(rows.length / page.pageSize) - 1),
  );
  const offset = pageIndex * page.pageSize;
  // A long transcript can take longer than the list polling interval. Keep
  // the in-flight read when a poll merely returns another copy of the index.
  const activeRows = [
    ...(focus ? [focus] : []),
    ...rows
      .slice(offset, offset + page.pageSize)
      .filter((item) => !header(item)),
  ].filter((t): t is Visible => !t.unavailable && t.group !== "history");
  const versions = JSON.stringify(
    activeRows.map(({ id, revision }) => ({ id, revision })),
  );
  const evidenceKey = JSON.stringify([
    scope,
    usageRevision,
    awaitingFiles,
    versions,
    activeRows.map((t) => t.sources.map((s) => [s.id, s.updatedAt])),
  ]);
  const fetchPage = useCallback(
    () =>
      memoryApi.highlights(scope, JSON.parse(versions) as Ref[], overviewId),
    [scope, versions, overviewId],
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
  const quality = (t: Visible) => {
    const row = highlight(t);
    if (!row?.verified || !t.historical || t.group === "history") return null;
    if (t.projectState === "active" && row.assessment?.currentRule)
      return "已核验部分";
    return row.assessment
      ? assessmentLabels[row.assessment.relation]
      : "仅有会话依据";
  };
  const columns: ColumnDef<Summary>[] = [
    {
      id: "content",
      header: "记忆内容",
      size: 340,
      cell: ({ row: { original: t } }) => {
        const topic = header(t);
        return topic ? (
          <div className="max-w-lg space-y-1 whitespace-normal break-words py-1">
            <p className="font-medium">{topic.title}</p>
            <p className="line-clamp-3 text-label text-fg-muted">
              {topic.members.map((item) => item.title).join(" / ")}
            </p>
          </div>
        ) : (
          <Content task={t} failed={!!highlights.error} row={highlight(t)} />
        );
      },
    },
    {
      id: "status",
      header: "状态",
      cell: ({ row: { original: t } }) => {
        if (header(t))
          return <span className="text-label text-fg-muted">来自多次对话</span>;
        if (t.unavailable) return "待重新授权或索引";
        const assessment = quality(t);
        const entry = highlight(t);
        const rule = rules.find((r) => r.projectId === t.sources[0]?.projectId);
        const usage =
          t.group !== "history" && (highlights.error || !entry?.verified)
            ? "暂不可用"
            : t.projectState === "active"
              ? rule?.active &&
                rule.config?.useProjectFacts &&
                (entry?.assessment?.relation === "supported" ||
                  !!entry?.assessment?.currentRule)
                ? "相关时自动使用"
                : "暂不可用"
              : (stateText(t, entry?.excerpt?.kind === "followUp", rule) ??
                (!projectId ? "不会自动带入" : null));
        return (
          <div className="min-w-28 space-y-1 whitespace-normal">
            <p>
              {assessment && (
                <span className="block font-medium">{assessment}</span>
              )}
              {!assessment && t.count > 1 && `${t.count} 条 · `}
              {(!assessment || group(t) !== "topic") && statusLabel(t)}
              {!!t.expiredCount &&
                t.expiredCount < t.count &&
                " · " + t.expiredCount + " 条不再使用"}
              {t.share ? " · 已导出" : ""}
            </p>
            {usage && <p className="text-label text-fg-muted">{usage}</p>}
          </div>
        );
      },
    },
    {
      id: "source",
      header: projectId ? "来源与更新" : "项目与来源",
      cell: ({ row: { original: t } }) =>
        header(t) ? (
          <span className="text-label text-fg-muted">
            {
              new Set(
                header(t)?.members.flatMap((item) =>
                  item.sources.map((s) => s.id),
                ),
              ).size
            }{" "}
            个会话
          </span>
        ) : (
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
          )
        ),
    },
    {
      id: "open",
      header: "操作",
      size: 100,
      cell: ({ row: { original: t } }) => (
        <Button
          size="sm"
          disabled={busy}
          variant={group(t) === "review" ? "secondary" : "tertiary"}
          onClick={(e) => {
            e.stopPropagation();
            const topic = header(t);
            if (topic) showTopic(topic);
            else if (t.unavailable) setPending(t);
            else open(scope, t);
          }}
        >
          {header(t)
            ? `查看 ${header(t)?.members.length} 项`
            : t.unavailable
              ? "忘记"
              : group(t) === "review"
                ? "查看建议"
                : "查看详情"}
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
    setSectionId(undefined);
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
  const empty =
    home &&
    !guides &&
    !!list.data &&
    !list.error &&
    !items.length &&
    !data?.receipts.length;
  const refresh = (
    <Button
      size="sm"
      variant="ghost"
      disabled={busy || list.loading}
      onClick={() => {
        void list.reload();
        void highlights.invalidate();
        void workspace.reload();
      }}
    >
      刷新
    </Button>
  );
  const guideButton = showGuides && (
    <Button size="sm" variant="tertiary" onClick={() => setGuides(!guides)}>
      {guides ? "关闭指南" : "读取本地指南"}
    </Button>
  );
  const hasKnowledge = rows.length > 0;
  const history = items.filter(
    (t): t is Visible =>
      !t.unavailable &&
      (group(t) === "history" ||
        group(t) === "progress" ||
        (group(t) === "topic" && !!t.projectState)),
  );
  const reviews = items.filter((t) => group(t) === "review").length;
  // Bridge the directory-to-highlights request without showing an empty
  // overview. Drop prior text immediately if its revision or visibility changed.
  const canPreview =
    initial &&
    home &&
    !list.error &&
    !highlights.error &&
    (!list.data ||
      (activeRows.length > 0 &&
        [initial.overview.progress, ...initial.overview.agreements].every(
          (row) =>
            !row ||
            items.some(
              (t) =>
                !t.unavailable &&
                !t.autoUse?.paused &&
                t.id === row.id &&
                t.revision === row.revision,
            ),
        )));
  // A restored grant changes the list key. Retain a validated preview across
  // that second read, even if the ungranted list finished first.
  const restoring = rules.some((r) => r.projectId === projectId && r.restoring);
  const waiting = canPreview && (!list.data || !highlights.data);
  useEffect(() => {
    if (initial && (!canPreview || (!waiting && !restoring))) initial.done();
  }, [initial, canPreview, waiting, restoring]);
  if (waiting) return initial.content;
  return (
    <section aria-label="记忆内容" className="space-y-3">
      {!empty && (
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
          <div className="flex min-w-0 grow basis-96 flex-wrap items-center justify-end gap-2 md:max-w-md">
            <div className="min-w-40 flex-1">
              <Input
                aria-label="搜索项目记忆"
                placeholder={
                  tab === "receipts" ? "搜索引用或 Agent" : "搜索项目记忆"
                }
                value={query}
                onChange={(e) => {
                  setQuery(e.target.value);
                  reset();
                }}
              />
            </div>
            {refresh}
            {add?.()}
          </div>
        </div>
      )}
      {awaitingFiles && (
        <p role="status" className="text-sm text-muted-foreground">
          等待访问项目文件，授权后自动核验
        </p>
      )}
      {empty &&
        (add ? (
          <section
            className="flex min-h-64 flex-col items-center justify-center gap-4 border-t border-border px-4 py-10 text-center"
            aria-label="开始使用"
          >
            <h3 className="text-title font-medium">记下项目约定和任务进展</h3>
            <div className="flex flex-wrap items-center justify-center gap-2">
              {add(true)}
              {guideButton}
              {refresh}
            </div>
          </section>
        ) : (
          <div className="flex items-center justify-end gap-2">
            {guideButton}
            {refresh}
          </div>
        ))}
      {home && projectId && !!focus && !list.error && (
        <section
          className="space-y-2 border-y border-border py-4"
          aria-label="接着做"
        >
          <div className="flex flex-wrap items-center justify-between gap-2">
            <h3 className="text-label font-medium text-fg-muted">接着做</h3>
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
          {ongoing.length > 1 && (
            <Choice
              inline
              label="切换任务"
              choices={ongoing.map((t) => ({
                id: t.id,
                label: [
                  t.title,
                  t.sources[0].branch,
                  sourceName(t.sources[0].agent),
                ]
                  .filter(Boolean)
                  .join(" · "),
              }))}
              value={focus.id}
              disabled={busy}
              onChange={(id) => {
                setHandoff(false);
                setSelection(id);
              }}
            />
          )}
          {focus && latest?.verified && latest.excerpt ? (
            <>
              {ongoing.length === 1 && (
                <h4 className="break-words text-title font-medium">
                  {focus.title}
                </h4>
              )}
              {latest.progressLines?.length ? (
                <dl className="max-w-3xl space-y-1 text-body">
                  {latest.progressLines.map((row, i) => (
                    <div key={i} className="flex items-baseline gap-3">
                      <dt className="shrink-0 text-label text-fg-muted">
                        {progressLabels[row.kind]}
                      </dt>
                      <dd className="min-w-0 break-words">
                        {row.text}
                        {row.truncated && "…"}
                      </dd>
                    </div>
                  ))}
                </dl>
              ) : (
                <p className="max-w-3xl break-words text-body">
                  {focus.historical
                    ? "历史任务要求，完成情况未知 · "
                    : latest.excerpt.kind !== "followUp"
                      ? "上次目标 · "
                      : null}
                  <Excerpt entry={latest.excerpt} />
                </p>
              )}
              {latest.pendingCheck && (
                <p className="max-w-3xl break-words text-body">
                  <span className="text-label text-fg-muted">
                    Agent 提到的待验证项 ·{" "}
                  </span>
                  {latest.pendingCheck}
                </p>
              )}
              {latest.assessment?.finding && (
                <p className="max-w-3xl break-words text-body">
                  {assessmentLabels[latest.assessment.relation]} ·{" "}
                  {latest.assessment.finding}
                </p>
              )}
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
                {!focus.historical && latest.excerpt.kind !== "followUp" && (
                  <span className="text-label text-fg-muted">
                    完成情况待验证
                  </span>
                )}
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
                : "暂时无法读取任务进展。"}
            </p>
          )}
        </section>
      )}
      {home && !empty && (hasKnowledge || !!reviews) && (
        <div className="flex flex-wrap items-center gap-2 pt-2">
          <h3 className="mr-auto font-medium">
            {hasKnowledge ? "项目知识" : "记忆建议"}
          </h3>
          {!!reviews && (
            <Button
              size="sm"
              variant="ghost"
              onClick={() => {
                navigate("knowledge");
                setFilter("review");
              }}
            >
              {autoFacts ? "需要你决定" : "待确认"} {reviews}
            </Button>
          )}
          {hasKnowledge && index.rows.length > rows.length && (
            <Button
              variant="ghost"
              size="sm"
              onClick={() => navigate("knowledge")}
            >
              查看全部知识
            </Button>
          )}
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
              k === "verified"
                ? tab === "knowledge" &&
                  items.some((t) => group(t) === "verified")
                : k === "review" && autoFacts && !reviews
                  ? false
                  : k === "topic" && autoFacts
                    ? tab === "work"
                    : tab === "work"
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
                {autoFacts && k === "review" ? "需要你决定" : groups[k]}{" "}
                {items.filter((t) => group(t) === k).length}
              </Button>
            ))}
        </div>
      )}
      {section ? (
        <div className="flex flex-wrap items-center gap-2">
          <Button variant="tertiary" size="sm" onClick={reset}>
            返回主题列表
          </Button>
          <h3 className="font-medium">{section.title}</h3>
          <span className="text-label text-fg-muted">
            {section.members.length} 项，分别保留适用范围和来源
          </span>
        </div>
      ) : tab === "knowledge" && index.headers.size > 0 ? (
        <p className="text-label text-fg-muted">
          共 {rows.length} 个主题 ·{" "}
          {rows.length +
            [...index.headers.values()].reduce(
              (sum, topic) => sum + topic.members.length - 1,
              0,
            )}{" "}
          条记录。
        </p>
      ) : null}
      {tab === "receipts" && projectId && (
        <p className="text-label text-fg-muted">
          记录已发送的记忆，是否采用请看 Agent 回答。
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
        ) : home && !hasKnowledge ? (
          !list.data ? (
            <p role="status">正在读取项目记忆…</p>
          ) : !focus && !reviews && items.length ? (
            <div className="flex flex-wrap items-center gap-2">
              <p className="text-body text-fg-muted">
                {history.length
                  ? "还没有可复用的约定。"
                  : "暂无正在使用的记忆。"}
              </p>
              {!!history.length && (
                <Button
                  size="sm"
                  variant="secondary"
                  disabled={busy}
                  onClick={() => navigate("work")}
                >
                  查看 {history.length} 条工作历史
                </Button>
              )}
            </div>
          ) : null
        ) : (
          <DataTable
            table={table}
            role="region"
            aria-label="已保存的任务"
            onRowActivate={({ original: t }) => {
              if (busy || t.unavailable) return;
              const topic = header(t);
              if (topic) showTopic(topic);
              else open(scope, t);
            }}
            isLoading={list.loading && !list.data}
            loadingMessage="正在读取项目记忆…"
            emptyMessage={query ? "没有匹配的记忆" : "此分类暂无记忆。"}
            showPagination={rows.length > 10}
            paginationProps={{ labels: dataTablePagination }}
          />
        ))}
      {showGuides && !empty && (
        <div className="flex flex-wrap items-center gap-2 text-label text-fg-muted">
          {guideButton}
          {guides
            ? data
              ? data.guides.length + " 份指南 · 仅在本机读取"
              : !workspace.error && "正在读取本地指南…"
            : null}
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
      {projectId &&
        ((home && !!data?.receipts.length) || tab === "receipts") && (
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
            {data ? (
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
