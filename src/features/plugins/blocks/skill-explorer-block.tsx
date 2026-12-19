import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
} from "@/components/ui/select";
import { Tabs, TabsList, TabItem } from "@/components/ui/tabs";
import { useIcon } from "@/lib/icon-context";
import { usePollingResource } from "@/shared/hooks/use-polling-resource";
import { DesktopError } from "@/shared/lib/desktop-command";
import {
  invalidateCapabilityAccess,
  subscribeCapabilityAccess,
} from "@/shared/lib/capability-access";
import { stableSerialize } from "@/shared/lib/read-resource";
import { formatDateTime } from "@/shared/lib/date-time";
import type {
  PlatformContribution,
  PlatformManagement,
  SkillObservation,
  SkillObservationDef,
  SkillRow,
} from "../../../../contracts/plugins/platform/types";
import {
  InsightSummary,
  ratedCount,
  type SaveFeedback,
} from "./skill-feedback";
import { platformPluginsApi } from "../api";
import {
  agentName,
  agentNames,
  resultNames,
  sourceState,
  SkillMatrix,
  SkillHistory,
  SkillDetails,
} from "./skill-records";

import { SkillTasks, type SaveTask } from "./skill-tasks";
import { SkillLabView } from "./skill-lab";
import { verdictNames } from "./skill-comparison";
import type { SaveQuality } from "./skill-assessment";

type Filters = {
  verdict: string;
  benchmark: boolean;
  targetId?: string;
  days: number;
  agent: string;
  result: string;
  query: string;
  calls: boolean;
  tasks: boolean;
  skill?: { id: string; name: string };
};
function queryFields(filter: Filters) {
  return {
    days: filter.days,
    calls: filter.calls,
    ...(filter.tasks ? { tasks: true } : {}),
    ...(filter.benchmark ? { benchmark: true } : {}),
    ...(filter.targetId ? { targetId: filter.targetId } : {}),
    ...(filter.verdict !== "all" ? { verdict: filter.verdict } : {}),
    ...(filter.query ? { query: filter.query } : {}),
    ...(filter.skill ? { skillId: filter.skill.id } : {}),
    ...(filter.agent !== "all" ? { agent: filter.agent } : {}),
    ...(filter.result !== "all" ? { result: filter.result } : {}),
  };
}
function defaults(days: number): Filters {
  return {
    days,
    verdict: "all",
    benchmark: false,
    targetId: undefined,
    agent: "all",
    result: "all",
    query: "",
    calls: false,
    tasks: false,
  };
}

function Summary({
  snapshot,
  agent,
}: {
  snapshot: SkillObservation;
  agent: string;
}) {
  const stats = snapshot.totals;
  const assessed = stats.returned + stats.errors;
  const extra = stats.insights;
  const attempts = stats.attempts - (extra?.observed ?? 0);
  const codex = snapshot.sources.find((source) => source.agent === "codex");
  const tasks = extra?.tasks;
  const metrics = tasks
    ? ([
        ...(attempts ? [["显式调用", attempts]] : []),
        ...(extra.observed ? [["Codex 指令观测", extra.observed]] : []),
        ["有关联成果的任务", tasks.total],
        ...(tasks.shared ? [["多 Skill 参与", tasks.shared]] : []),
        ...(tasks.satisfied + tasks.dissatisfied
          ? [
              ["满意", tasks.satisfied],
              ["不满意", tasks.dissatisfied],
            ]
          : []),
      ] as const)
    : ([
        ...(agent !== "codex" ? [["显式调用", attempts]] : []),
        ...(extra && codex && (agent === "all" || agent === "codex")
          ? [
              [
                "Codex 观测",
                extra.observed ||
                  (codex.readable && codex.status === "ready" ? 0 : "—"),
              ],
            ]
          : []),
        ...(extra ? [["关联回复", extra.replies]] : []),
        ...(stats.files != null ? [["关联文件", stats.files]] : []),
        ...(extra
          ? [
              [
                "产物已评",
                ratedCount(extra.outcomes) + "/" + extra.outcomes.eligible,
              ],
              [
                "贡献已评",
                ratedCount(extra.contributions) +
                  "/" +
                  extra.contributions.eligible,
              ],
            ]
          : []),
      ] as const);
  return (
    <div className="space-y-2 border-y border-border py-3">
      <dl aria-label="全部筛选结果" className="flex flex-wrap gap-x-6 gap-y-2">
        {metrics.map(([label, value]) => (
          <div key={label} className="space-y-0.5">
            <dt className="text-label text-fg-muted">{label}</dt>
            <dd className="text-lg font-semibold tabular-nums">
              {value.toLocaleString()}
            </dd>
          </div>
        ))}
      </dl>
      {tasks && (
        <p className="text-label text-fg-muted">
          {extra.observed > 0 && "Codex 只确认读取或注入了指令。"}
          一轮对话有回复或文件改动时，按一个任务统计。多项 Skill
          可关联同一成果。
        </p>
      )}
      <details className="space-y-2 text-label text-fg-muted">
        <summary className="cursor-pointer">
          {tasks
            ? "执行与 Token 明细"
            : extra
              ? "执行、Token 与反馈明细"
              : "执行明细"}
          {stats.errors > 0 && (
            <span className="text-fg-danger">
              {" "}
              · 工具报错 {stats.errors} 次
            </span>
          )}
        </summary>
        <p className="tabular-nums">
          {stats.sessions} 个会话 · {stats.turns} 个已知回合 · 已返回{" "}
          {stats.returned} · 报错 {stats.errors} · 结果未知 {stats.unknown}
          {attempts > 0 &&
            " · 结果覆盖率 " + ((100 * assessed) / attempts).toFixed(1) + "%"}
          {assessed > 0 &&
            " · 已知结果报错率 " +
              ((100 * stats.errors) / assessed).toFixed(1) +
              "%"}
          {stats.writes != null && " · 关联写入 " + stats.writes}
          {extra && stats.files != null && " · 共享文件 " + extra.sharedFiles}
        </p>
        {extra && (
          <>
            <InsightSummary
              data={extra}
              calls={stats.attempts}
              turns={stats.turns}
            />
            <p>
              触发响应和所在回合有重叠。回合用量包含其他工作，不能累加为 Skill
              成本。{!tasks && "采纳率只统计有明确评价的记录。"}
            </p>
          </>
        )}
      </details>
    </div>
  );
}

type Location = {
  filter: Filters;
  pages: string[];
  search: string;
  top: number;
};
function scrollOwner(element: HTMLElement | null) {
  for (
    let parent = element?.parentElement;
    parent;
    parent = parent.parentElement
  ) {
    if (/(auto|scroll)/.test(getComputedStyle(parent).overflowY)) return parent;
  }
  return document.scrollingElement;
}

type ExplorerProps = {
  plugin: PlatformContribution;
  id: string;
  definition: SkillObservationDef;
};

function useSkillPage(
  { plugin, id }: ExplorerProps,
  filter: Filters,
  access: number,
  cursor?: string,
  afterSave?: () => void,
) {
  const { pluginId, digest, epoch, grantRevision } = plugin;
  const key = stableSerialize([
    pluginId,
    digest,
    id,
    cursor ?? null,
    filter,
    epoch,
    grantRevision,
    access,
  ]);
  const active = useRef<string | null>(null);
  useLayoutEffect(() => {
    active.current = key;
    return () => {
      active.current = null;
    };
  }, [key]);

  const load = useCallback(async () => {
    try {
      const response = await platformPluginsApi.query({
        pluginId,
        digest,
        slotOrViewId: id,
        cursor,
        filter: queryFields(filter),
      });
      if (
        !response.skills ||
        response.epoch !== epoch ||
        response.grantRevision !== grantRevision
      )
        throw Error("扩展权限已变化，请重新打开此页");
      return response;
    } catch (error) {
      if (error instanceof DesktopError && error.code === "stale_snapshot")
        throw Error(error.code);
      throw error;
    }
  }, [pluginId, digest, id, cursor, filter, epoch, grantRevision]);
  const resource = usePollingResource(key, load, true, 15_000);
  const snapshot = resource.error ? null : resource.data?.skills;
  const scope = {
    expectedEpoch: epoch,
    viewId: id,
    cursor: cursor ?? null,
    filter: queryFields(filter),
  };
  async function commit(operation: PlatformManagement) {
    try {
      await platformPluginsApi.manage({
        pluginId,
        digest,
        expectedGrantRevision: grantRevision,
        operation,
      });
    } catch (error) {
      if (
        error instanceof DesktopError &&
        ["grant_revoked", "permission_denied"].includes(error.code)
      ) {
        invalidateCapabilityAccess();
      } else if (
        error instanceof DesktopError &&
        (error.code === "stale_snapshot" || error.outcomeUnknown)
      ) {
        await resource.invalidate();
      }
      throw error;
    }
    if (active.current !== key) return;
    afterSave?.();
    // Filtered cursors include the storage revision. Never reread the old
    // cursor after a successful mutation, even for a sample-only edit.
    if (!(cursor && filter.verdict !== "all")) await resource.invalidate();
  }
  const save: SaveFeedback = (target, rating, reason) =>
    commit({
      kind: "set-skill-feedback",
      change: {
        ...scope,
        targetId: target.targetId,
        expectedVersion: target.feedback?.version ?? null,
        rating,
        reason: reason || null,
      },
    });
  const saveTask: SaveTask = (task, satisfied) =>
    commit({
      kind: "set-skill-task-feedback",
      change: {
        ...scope,
        targetId: task.targetId,
        expectedVersion: task.feedback?.version ?? null,
        satisfied,
      },
    });
  const saveQuality: SaveQuality = async (action) => {
    if (!snapshot?.qualityRevision) throw Error("请刷新评测数据");
    await commit({
      kind: "skill-quality",
      change: { ...scope, revision: snapshot.qualityRevision, action },
    });
  };
  return { resource, snapshot, save, saveQuality, saveTask };
}

// Keep the lab mounted while inspecting a sample outside the current page.
function SampleInspection({
  explorer,
  targetId,
  skill,
  close,
  refresh,
  reports,
}: {
  explorer: ExplorerProps;
  targetId: string;
  skill: NonNullable<Filters["skill"]>;
  close: () => void;
  refresh: () => void;
  reports: number;
}) {
  const filter = useMemo(
    () => ({ ...defaults(0), calls: true, skill, targetId }),
    [skill, targetId],
  );
  const { snapshot, resource, save, saveQuality } = useSkillPage(
    explorer,
    filter,
    0,
    undefined,
    refresh,
  );
  const call = snapshot?.calls.find(
    (row) => row.details?.contribution.targetId === targetId,
  );
  if (call)
    return (
      <SkillDetails
        call={call}
        close={close}
        save={save}
        saveQuality={saveQuality}
        taskMode={!!explorer.definition.taskOutcomes}
        affectedReports={reports}
        includeWrites={!!explorer.definition.includeWrites}
      />
    );
  return (
    <div
      role="status"
      className="flex items-center gap-2 text-body text-fg-muted"
    >
      {resource.loading
        ? "正在读取样本…"
        : "样本已变化或无法读取，请刷新后重试。"}
      <Button size="xs" variant="secondary" onClick={close}>
        关闭
      </Button>
    </div>
  );
}

export function SkillExplorerBlock(props: ExplorerProps) {
  const { definition } = props;
  const taskMode = !!definition.taskOutcomes;
  const [filter, setFilter] = useState(() => defaults(definition.defaultDays));
  const [search, setSearch] = useState("");
  const [access, setAccess] = useState(0);
  const [pages, setPages] = useState<string[]>([]);
  const [selected, setSelected] = useState<string>();
  const [notice, setNotice] = useState("");
  const root = useRef<HTMLElement>(null);
  const matrix = useRef<Location | null>(null);
  const history = useRef<Location | null>(null);
  const restoreTop = useRef<number | null>(null);
  const cursor = pages.at(-1);
  const refreshIcon = useIcon("rotate-ccw");
  const apply = useCallback((patch: Partial<Filters>) => {
    setNotice("");
    setPages([]);
    setSelected(undefined);
    setFilter((previous) => ({ ...previous, ...patch }));
  }, []);
  useEffect(
    () =>
      subscribeCapabilityAccess(() => {
        matrix.current = history.current = null;
        restoreTop.current = null;
        setAccess((value) => value + 1);
        setSearch("");
        apply({ ...defaults(definition.defaultDays), skill: undefined });
      }),
    [apply, definition.defaultDays],
  );
  const resetPage = useCallback((message: string) => {
    setPages([]);
    setSelected(undefined);
    setNotice(message);
  }, []);
  const { resource, snapshot, save, saveQuality, saveTask } = useSkillPage(
    props,
    filter,
    access,
    cursor,
    () => {
      if (cursor && filter.verdict !== "all")
        resetPage(
          "已保存，已按原筛选重新读取第一页。判定变化的记录可能移出列表。",
        );
      else if (filter.verdict !== "all")
        setNotice("已保存，判定变化的记录可能移出当前筛选。");
    },
  );
  const expired = !!cursor && resource.error === "stale_snapshot";
  useEffect(() => {
    if (expired) resetPage("记录已更新，已按原筛选重新读取第一页。");
  }, [expired, resetPage]);
  useLayoutEffect(() => {
    if (snapshot && restoreTop.current !== null) {
      const owner = scrollOwner(root.current);
      if (owner) owner.scrollTop = restoreTop.current;
      restoreTop.current = null;
    }
  }, [snapshot]);
  function location(): Location {
    return {
      filter,
      search,
      pages,
      top: scrollOwner(root.current)?.scrollTop ?? 0,
    };
  }
  function restore(previous: Location | null) {
    if (!previous) return;
    setFilter(previous.filter);
    setPages(previous.pages);
    setSearch(previous.search);
    setSelected(undefined);
    setNotice("");
    restoreTop.current = previous.top;
  }
  function backToMatrix() {
    if (matrix.current) restore(matrix.current);
    else
      apply({ calls: false, tasks: false, skill: undefined, benchmark: false });
    matrix.current = history.current = null;
  }
  const call = snapshot?.calls.find((row) => row.id === selected);
  const next = resource.data?.nextCursor;
  const drill = (row: SkillRow, agent?: string) => {
    matrix.current = location();
    apply({
      calls: true,
      tasks: taskMode && !!row.totals.insights?.tasks?.total,
      skill: { id: row.id, name: row.name ?? "名称未知" },
      ...(agent ? { agent } : {}),
    });
  };
  const available = snapshot?.sources.some(
    (s) =>
      (filter.agent === "all" || filter.agent === s.agent) &&
      s.readable &&
      ["ready", "partial"].includes(s.status),
  );
  const hasData = !!snapshot?.totals.attempts;
  const refresh = () => {
    setSelected(undefined);
    setNotice("");
    if (cursor) setPages([]);
    else void resource.invalidate();
  };
  const skill = filter.skill;
  if (filter.benchmark && skill)
    return (
      <section
        ref={root}
        aria-label="Skill 评测与对照"
        className="min-w-0 space-y-4"
      >
        <div className="flex flex-wrap items-center gap-2">
          <Button size="sm" variant="tertiary" onClick={backToMatrix}>
            {taskMode ? "返回使用概览" : "返回使用矩阵"}
          </Button>
          <h2 className="min-w-0 flex-1 truncate text-lg font-semibold">
            {skill.name} · 评测与对照
          </h2>
          <Button
            size="sm"
            variant="secondary"
            onClick={() => restore(history.current)}
          >
            从调用明细选样
          </Button>
          <Button
            size="sm"
            variant="tertiary"
            onClick={refresh}
            disabled={resource.loading}
            leadingIcon={refreshIcon}
          >
            刷新
          </Button>
        </div>
        {resource.error ? (
          <p role="alert" className="text-body text-fg-danger">
            无法读取评测数据，请检查权限并刷新。
          </p>
        ) : !snapshot ? (
          <p role="status">正在读取评测数据…</p>
        ) : snapshot.lab ? (
          <>
            {selected && (
              <SampleInspection
                key={selected}
                explorer={props}
                targetId={selected}
                skill={skill}
                close={() => setSelected(undefined)}
                refresh={() => void resource.invalidate()}
                reports={
                  snapshot.lab.runs.filter((run) =>
                    run.points.some((point) => point.targetId === selected),
                  ).length
                }
              />
            )}
            <SkillLabView
              key={snapshot.lab.skillId}
              lab={snapshot.lab}
              save={saveQuality}
              includeWrites={!!definition.includeWrites}
              inspect={setSelected}
            />
          </>
        ) : (
          <p role="status" className="text-body text-fg-muted">
            {available
              ? "没有可见的评测记录。"
              : "来源不可用，请检查授权与索引。"}
          </p>
        )}
      </section>
    );
  return (
    <section ref={root} aria-label="Skill 观测" className="min-w-0 space-y-3">
      <div className="flex flex-wrap items-center gap-2">
        <Tabs
          variant="segment"
          value={filter.tasks ? "tasks" : filter.calls ? "calls" : "matrix"}
          onValueChange={(v) => {
            if (v === "matrix") backToMatrix();
            else if (v === "calls" || v === "tasks") {
              if (!filter.calls) matrix.current = location();
              apply({
                calls: true,
                tasks: v === "tasks",
                ...(v === "tasks" ? { result: "all", verdict: "all" } : {}),
              });
            }
          }}
        >
          <TabsList aria-label="Skill 视图">
            <TabItem
              value="matrix"
              label={taskMode ? "使用概览" : "使用矩阵"}
            />
            {taskMode && <TabItem value="tasks" label="任务成果" />}
            <TabItem value="calls" label={taskMode ? "执行明细" : "调用明细"} />
          </TabsList>
        </Tabs>
        {filter.skill ? (
          <div className="flex min-w-72 flex-1 items-center gap-2">
            <span
              className="min-w-0 truncate text-body font-medium"
              title={filter.skill.name}
            >
              {filter.skill.name}
            </span>
            {definition.quality &&
              !filter.tasks &&
              skill &&
              skill.id !== "unknown" && (
                <Button
                  size="sm"
                  variant="secondary"
                  onClick={() => {
                    history.current = location();
                    apply({
                      ...defaults(0),
                      calls: true,
                      skill,
                      benchmark: true,
                    });
                  }}
                >
                  评测与对照
                </Button>
              )}
            <Button
              size="sm"
              variant="ghost"
              onClick={() => apply({ skill: undefined, targetId: undefined })}
            >
              清除限定
            </Button>
          </div>
        ) : (
          <form
            className="flex min-w-48 flex-1 items-center gap-1"
            onSubmit={(event) => {
              event.preventDefault();
              apply({ query: search.trim() });
            }}
          >
            <Input
              aria-label="搜索 Skill"
              placeholder="按 Skill 名称搜索"
              maxLength={200}
              value={search}
              onChange={(event) => setSearch(event.target.value)}
              onKeyDown={(event) => {
                if (event.key === "Escape") {
                  setSearch("");
                  if (filter.query) apply({ query: "" });
                }
              }}
            />
            {filter.query && (
              <Button
                size="sm"
                variant="ghost"
                type="button"
                onClick={() => {
                  setSearch("");
                  apply({ query: "" });
                }}
              >
                清除
              </Button>
            )}
            <Button size="sm" variant="secondary" type="submit">
              搜索
            </Button>
          </form>
        )}
        <Select
          size="sm"
          value={filter.agent}
          onValueChange={(agent) => {
            if (agent) apply({ agent });
          }}
        >
          <SelectTrigger
            aria-label="Agent 来源"
            className="min-w-28"
            contentSized
          />
          <SelectContent>
            <SelectItem value="all">全部 Agent</SelectItem>
            {Object.keys(agentNames)
              .filter(
                (a) =>
                  definition.insights || a === "claude" || a === "opencode",
              )
              .map((a) => (
                <SelectItem key={a} value={a}>
                  {agentName(a)}
                </SelectItem>
              ))}
          </SelectContent>
        </Select>
        {(!taskMode || (filter.calls && !filter.tasks)) && (
          <>
            <Select
              size="sm"
              value={filter.result}
              onValueChange={(result) => {
                if (result) apply({ result });
              }}
            >
              <SelectTrigger
                aria-label="调用结果"
                className="min-w-24"
                contentSized
              />
              <SelectContent>
                <SelectItem value="all">全部结果</SelectItem>
                {Object.entries(resultNames)
                  .filter(
                    ([value]) => definition.insights || value !== "observed",
                  )
                  .map(([value, label]) => (
                    <SelectItem key={value} value={value}>
                      {label}
                    </SelectItem>
                  ))}
              </SelectContent>
            </Select>
            {definition.quality && (
              <Select
                size="sm"
                value={filter.verdict}
                onValueChange={(verdict) => {
                  if (verdict) apply({ verdict });
                }}
              >
                <SelectTrigger
                  aria-label="规则检查"
                  className="min-w-24"
                  contentSized
                />
                <SelectContent>
                  <SelectItem value="all">全部判定</SelectItem>
                  {Object.entries(verdictNames).map(([value, label]) => (
                    <SelectItem key={value} value={value}>
                      {label}
                    </SelectItem>
                  ))}
                </SelectContent>
              </Select>
            )}
          </>
        )}
        <Select
          size="sm"
          value={String(filter.days)}
          onValueChange={(days) => {
            if (days) apply({ days: Number(days) });
          }}
        >
          <SelectTrigger
            aria-label="时间范围"
            className="min-w-24"
            contentSized
          />
          <SelectContent>
            {[1, 7, 30, 0].map((d) => (
              <SelectItem key={d} value={String(d)}>
                {d === 0 ? "全部时间" : d === 1 ? "今天" : `近 ${d} 天`}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
        <Button
          size="sm"
          variant="tertiary"
          leadingIcon={refreshIcon}
          onClick={refresh}
          disabled={resource.loading}
        >
          刷新
        </Button>
      </div>
      {notice && (
        <p role="status" className="text-label text-fg-muted">
          {notice}
        </p>
      )}
      {expired ? (
        <p role="status">列表已更新，正在重新读取…</p>
      ) : resource.error ? (
        <Alert status="warning">
          <AlertTitle>无法读取 Skill 观测</AlertTitle>
          <AlertDescription>
            会话索引或授权可能已变化。
            <Button size="sm" variant="secondary" onClick={refresh}>
              {cursor ? "返回首页重试" : "重新读取"}
            </Button>
          </AlertDescription>
        </Alert>
      ) : !snapshot ? (
        <p role="status" className="text-body text-fg-muted">
          正在读取调用记录…
        </p>
      ) : (
        <>
          <div className="flex flex-wrap items-center gap-x-4 gap-y-1 text-label text-fg-muted">
            {snapshot.sources
              .filter((s) => !s.readable || s.status !== "ready")
              .map((s) => (
                <span key={s.agent} className="text-fg-warning">
                  {agentName(s.agent)} · {sourceState(s)}
                </span>
              ))}
            {snapshot.sources.some(
              (s) => !s.readable || s.status !== "ready",
            ) && (
              <Button size="xs" variant="tertiary" asChild>
                <a href="#/sessions">检查会话来源</a>
              </Button>
            )}
            <span className="ml-auto">
              索引更新于 {formatDateTime(snapshot.asOf, "full")}
            </span>
          </div>
          {hasData && <Summary snapshot={snapshot} agent={filter.agent} />}
          {snapshot.undated > 0 && (
            <p className="text-label text-fg-warning">
              {snapshot.undated} 条记录缺少时间，
              {filter.days ? "切换至全部时间可查看。" : "已包含在统计中。"}
            </p>
          )}
          {filter.tasks && snapshot.total === 0 && hasData ? (
            <div role="status" className="space-y-2 py-6 text-body">
              <p>这些记录还没有可确认的同轮回复或文件成果，暂时无需评价。</p>
              <Button
                size="sm"
                variant="secondary"
                onClick={() => apply({ tasks: false })}
              >
                查看执行明细
              </Button>
            </div>
          ) : hasData ? (
            <div className="space-y-2">
              <div className="flex flex-wrap items-center justify-between gap-1 text-label text-fg-muted">
                <span>
                  {filter.tasks
                    ? "选择任务查看成果和自动分析。只评价最终结果，也可以跳过。"
                    : filter.calls
                      ? "选择调用查看原会话和关联证据"
                      : taskMode
                        ? "选择 Skill 查看关联任务。按名称合并统计，任务数按回合去重。"
                        : "同名 Skill 合并统计，选择行或 Agent 次数查看明细"}
                </span>
                <span className="tabular-nums">
                  {snapshot.offset + 1}–
                  {snapshot.offset +
                    (filter.tasks
                      ? (snapshot.tasks?.length ?? 0)
                      : filter.calls
                        ? snapshot.calls.length
                        : snapshot.rows.length)}{" "}
                  / {snapshot.total}{" "}
                  {filter.tasks ? "个任务" : filter.calls ? "条记录" : "组"}
                </span>
              </div>
              {filter.tasks ? (
                <SkillTasks
                  tasks={snapshot.tasks ?? []}
                  selected={selected}
                  open={setSelected}
                  save={saveTask}
                />
              ) : filter.calls ? (
                <SkillHistory snapshot={snapshot} open={setSelected} />
              ) : (
                <SkillMatrix
                  snapshot={snapshot}
                  agent={filter.agent}
                  drill={drill}
                />
              )}
              {(cursor || next) && (
                <div className="flex justify-end gap-2">
                  <Button
                    size="sm"
                    variant="tertiary"
                    disabled={!cursor}
                    onClick={() => {
                      setNotice("");
                      setPages((p) => p.slice(0, -1));
                    }}
                  >
                    上一页
                  </Button>
                  <Button
                    size="sm"
                    variant="tertiary"
                    disabled={!next}
                    onClick={() => {
                      setNotice("");
                      if (next) setPages((p) => [...p, next]);
                    }}
                  >
                    下一页
                  </Button>
                </div>
              )}
            </div>
          ) : (
            <div
              role="status"
              className="space-y-3 py-8 text-center text-body text-fg-muted"
            >
              <p>
                {available
                  ? "已读取的会话中没有符合条件的 Skill 记录。"
                  : "当前来源没有可用索引，请检查会话来源的授权与读取状态。"}
              </p>
              {available && filter.days > 0 && (
                <Button
                  size="sm"
                  variant="secondary"
                  onClick={() => apply({ days: 0 })}
                >
                  查看全部时间
                </Button>
              )}
            </div>
          )}
          <details className="space-y-1 text-label text-fg-muted">
            <summary className="cursor-pointer">统计口径与来源</summary>
            <p>
              {snapshot.sources
                .filter((s) => s.readable && s.status === "ready")
                .map((s) => agentName(s.agent) + " · " + sourceState(s))
                .join("，")}
            </p>
            {definition.quality && (
              <p>
                {taskMode
                  ? "按已配置的规则核对交付证据。任务评价不参与单个 Skill 的判定。"
                  : "规则只检查已记录的交付条件和本次贡献反馈。"}
                待判定表示证据不足。通过规则不代表内容正确。
              </p>
            )}
            {definition.insights ? (
              <>
                <p>
                  显式调用包括 Claude Code、OpenCode 的 Skill 工具及 Hermes 的
                  skill_view 主文档请求。Codex
                  按同回合、同文档合并指令注入和有成功回执的读取，单列观测，不计入结果覆盖率和报错率。
                </p>
              </>
            ) : (
              <p>
                只统计显式 Skill
                工具调用，已返回表示工具已响应。报错率仅统计结果已知的调用。
              </p>
            )}
            {definition.includeWrites && (
              <p>
                关联文件来自同回合内取得调用回执或观测证据后开始的成功写入。文件按路径去重。
                {taskMode
                  ? "任务只保留最后一条可定位的回复和未被删除的文件记录。"
                  : "反馈按每次写入的文件及原回复去重。"}
              </p>
            )}
            {(snapshot.totals.unnamed > 0 ||
              snapshot.totals.unknownTurns > 0) && (
              <p>
                其中 {snapshot.totals.unnamed} 次名称未知，
                {snapshot.totals.unknownTurns} 次缺少回合标识。
              </p>
            )}
          </details>
          {call && (
            <SkillDetails
              key={call.id}
              taskMode={taskMode}
              call={call}
              save={save}
              saveQuality={saveQuality}
              includeWrites={!!definition.includeWrites}
              close={() => setSelected(undefined)}
            />
          )}
        </>
      )}
    </section>
  );
}
