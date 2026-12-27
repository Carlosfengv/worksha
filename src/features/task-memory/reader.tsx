import { useCallback, useState } from "react";
import { Button } from "@/components/ui/button";
import { Textarea } from "@/components/ui/textarea";
import { checkConditions } from "./conditions";
import { Checkbox } from "@/components/ui/checkbox";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
} from "@/components/ui/select";
import { useIcon } from "@/lib/icon-context";
import { usePollingResource } from "@/shared/hooks/use-polling-resource";
import { useAgentDirectory } from "@/shared/hooks/use-agent-directory";
import { formatDateTime as date } from "@/shared/lib/date-time";
import { backendReadEpoch } from "@/shared/lib/backend-recovery";
import { capabilityAccessEpoch } from "@/shared/lib/capability-access";
import { memoryApi } from "./api";
import { copyVerified } from "./clipboard";
import {
  canAttach,
  citationId,
  knowledgeBrief,
  relatedCitations,
} from "./brief";
import { Amendments, RuleSummary } from "./knowledge";
import { UseControl } from "./memory-use";
import {
  sourceKinds,
  assessmentLabels,
  categoryLabels,
  historyLabels,
  labels,
  reviewLabel,
  type Detail,
  type Ref,
} from "./types";

export function Reader({
  scope,
  taskRef,
  busy,
  run,
  message,
  edit,
  saved,
  forgotten,
}: {
  scope: string;
  taskRef: Ref;
  busy: boolean;
  run: (action: () => Promise<void>) => void;
  message: (note: string) => void;
  edit: (detail: Detail) => void;
  saved: (ref: Ref, note?: string) => void;
  forgotten: () => void;
}) {
  const [included, setIncluded] = useState(new Set<string>());
  const [scenario, setScenario] = useState("");
  const [confirm, setConfirm] = useState(false);
  const [client, setClient] = useState("OpenCode");
  const Copy = useIcon("copy");
  const { sourceName } = useAgentDirectory();
  const load = useCallback(
    () => memoryApi.read(scope, taskRef),
    [scope, taskRef],
  );
  const view = usePollingResource(taskRef.id, load, true, 0);
  if (view.error) return <p role="alert">{view.error}</p>;
  if (!view.data) return <p role="status">正在读取原会话…</p>;
  const detail = view.data.data;
  const {
    task,
    sources,
    handoff,
    share,
    previous,
    preference,
    expiredKeys = [],
  } = detail;
  const allExpired =
    expiredKeys.length > 0 && expiredKeys.length === task.entries.length;
  const applied = task.review === "applied";
  const progress =
    detail.category === "progress" ||
    (task.entries.some((e) => e.kind === "followUp") &&
      !task.entries.some(
        (e) => e.kind === "decision" || e.kind === "constraint",
      ));
  const withdrawn = task.review === "withdrawn";
  const history = detail.historyReason && historyLabels[detail.historyReason];
  const retired = history || "已撤销";
  const onlyDates = Object.values(detail.inactiveReasons ?? {}).every(
    (r) => r === "expired",
  );
  const withdraw = () =>
    run(async () => {
      const next = await memoryApi.withdraw(scope, task);
      saved(
        next,
        previous
          ? "已保留原决定，新建议已撤销。"
          : "已撤销，旧分享已失效。可以重新记住这条内容。",
      );
    });
  const attachable = !withdrawn && !progress && canAttach(detail.projectFacts);
  const related = attachable ? relatedCitations(detail.projectFacts) : [];
  const selectedAll = related.every((id) => included.has(id));
  const partialGroup = !selectedAll && related.some((id) => included.has(id));
  const omittedExceptions = detail.projectFacts?.exceptions?.some(
    ({ source }) => {
      const row = detail.projectFacts?.sources?.[source - 1];
      return row?.kind === "guide" && !included.has(citationId(row));
    },
  );
  const check =
    attachable && selectedAll && detail.projectFacts
      ? checkConditions(
          detail.projectFacts,
          detail.projectFacts.sources ?? [],
          scenario,
        )
      : undefined;
  const preview =
    handoff && knowledgeBrief(handoff, detail.projectFacts, included, scenario);
  const copy = () =>
    run(async () => {
      const before = backendReadEpoch(),
        access = capabilityAccessEpoch();
      // WebKit requires starting a write during the click. Resolve the payload only
      // after verifying the current source authorization and revision again.
      const text = memoryApi.read(scope, taskRef).then(({ data }) => {
        if (
          !data.handoff ||
          before !== backendReadEpoch() ||
          access !== capabilityAccessEpoch()
        )
          throw new Error("授权或会话已变化，请重新核对。");
        const next = knowledgeBrief(
          data.handoff,
          data.projectFacts,
          included,
          scenario,
        );
        if (!next || next !== preview)
          throw new Error("交接内容或项目依据已变化，请重新核对。");
        return next;
      });
      await copyVerified(text);
      message("已复制交接摘要。");
    });
  const grouped =
    task.automatic &&
    task.topic &&
    (task.entries.length > 1 || detail.discussion) &&
    !progress &&
    !withdrawn;
  const decisionActions = (
    <>
      {" "}
      {!withdrawn &&
        (applied ||
          previous ||
          !task.automatic ||
          detail.projectState === "decision") && (
          <Button disabled={busy} variant="secondary" onClick={withdraw}>
            {previous
              ? "保留原决定"
              : detail.projectState === "decision"
                ? "保留现行规范，撤销建议"
                : "撤销记忆"}
          </Button>
        )}
      {!!previous?.retain?.length && (
        <Button
          disabled={busy || !handoff}
          onClick={() =>
            run(async () => {
              const ref = await memoryApi.merge(scope, task, previous);
              saved(ref, "已更新变更字段，保留了其他约定和原文出处。");
            })
          }
        >
          只更新变更字段
        </Button>
      )}
      {!grouped &&
        (!detail.projectState || detail.projectState === "decision") &&
        detail.historyReason !== "taskOnly" &&
        !progress &&
        ((task.automatic && !applied) || withdrawn) && (
          <Button
            variant={previous?.retain?.length ? "secondary" : undefined}
            disabled={busy || !handoff}
            onClick={() =>
              run(async () => {
                const ref = await memoryApi.save(scope, {
                  id: task.id,
                  revision: task.revision,
                  title: task.title,
                  replaces: previous
                    ? { id: previous.id, revision: previous.revision }
                    : undefined,
                  sessionIds: sources.map((s) => s.id),
                  entries: task.entries.map(({ key, kind, text }) => ({
                    key,
                    kind,
                    text,
                  })),
                });
                saved(
                  ref,
                  previous
                    ? "已改用新决定。原记录已撤销，可以在列表中找回。"
                    : undefined,
                );
              })
            }
          >
            {previous?.retain?.length
              ? "整条替换"
              : previous
                ? "替换原决定"
                : withdrawn
                  ? "重新记住"
                  : "确认并记住"}
          </Button>
        )}
    </>
  );
  return (
    <div className="space-y-5">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div className="min-w-0 space-y-1">
          <h2 className="break-words text-title font-medium">{task.title}</h2>
          <p className="text-label text-fg-muted">
            {detail.category && categoryLabels[detail.category] + " · "}
            {sources[0]?.project} · {sources.length} 个会话
            {detail.autoUse?.paused
              ? " · 已停用"
              : applied &&
                !allExpired &&
                " · " + reviewLabel("applied", task.savedVia)}
          </p>
        </div>
        <div className="flex flex-wrap gap-2">
          <Button
            disabled={busy}
            variant="secondary"
            onClick={() => edit(detail)}
          >
            {grouped && !detail.projectState
              ? "选择要记住的原话"
              : "更正与补充"}
          </Button>
          {!previous && decisionActions}
          {share && !withdrawn && !previous && (
            <span className="self-center text-label text-fg-muted">
              撤销记忆会使分享失效
            </span>
          )}
          <Button
            variant="secondary"
            leadingIcon={Copy}
            disabled={busy || !preview}
            onClick={copy}
          >
            复制交接摘要
          </Button>
        </div>
      </div>
      {!!detail.feedback?.length && (
        <section aria-label="已保存的反馈" className="space-y-2">
          <h3 className="text-body font-medium">已保存的反馈</h3>
          <p className="text-label text-fg-muted">
            仅对评价时的服务版本生效。更正或忘记这条记忆时，反馈也会清除。
          </p>
          {detail.feedback.map((item) => (
            <div
              key={item.token}
              className="flex flex-wrap items-center justify-between gap-2"
            >
              <div className="min-w-0 break-words text-body">
                {item.service ?? "原服务版本不可用"} ·{" "}
                {item.rating === "helpful" ? "有帮助" : "此服务版本已停用"}
                <p className="text-label text-fg-muted">{date(item.at)}</p>
              </div>
              <Button
                variant="secondary"
                size="sm"
                disabled={busy}
                onClick={() =>
                  run(async () => {
                    try {
                      await memoryApi.clearFeedback(scope, task, item.token);
                      message("已清除反馈，记忆内容未变。");
                    } finally {
                      await view.invalidate();
                    }
                  })
                }
              >
                {item.rating === "irrelevant" ? "解除服务停用" : "清除反馈"}
              </Button>
            </div>
          ))}
        </section>
      )}
      {preference && (
        <p className="text-body text-fg-muted">
          本项目中，你已把 {preference.count} 项任务的格式更正为{" "}
          {preference.format}。
          {preference.matches
            ? "这条决定与以往更正一致。"
            : "这条决定的格式不同。"}
          仅在本机提示，不会自动修改。
        </p>
      )}
      {!!expiredKeys.length && (
        <p role="status" className="text-body text-fg-muted">
          {!onlyDates
            ? allExpired && history
              ? `${history}，已暂停使用。`
              : `有 ${expiredKeys.length} 条内容不再用于交接和自动带入。`
            : allExpired
              ? "全部内容已过期，已暂停使用。"
              : `有 ${expiredKeys.length} 条内容已过期，交接和自动使用时会跳过。`}
          可以查看原文，或更正后继续使用。
        </p>
      )}
      {previous ? (
        <section className="space-y-3" aria-label="核对新旧决定">
          {!withdrawn && !allExpired && (
            <p className="text-body font-medium">
              原决定仍保留。确认前，新建议不会自动带入对话。
            </p>
          )}
          <div className="grid grid-cols-1 divide-y divide-border rounded-xl border border-border sm:grid-cols-2 sm:divide-x sm:divide-y-0">
            <div className="min-w-0 space-y-2 break-words p-4">
              <h3 className="text-label text-fg-muted">
                原决定 · {previous.title} · 修订 {previous.revision}
              </h3>
              {previous.text.map((text, i) => (
                <p className="text-body" key={i}>
                  {text}
                </p>
              ))}
            </div>
            <div className="min-w-0 space-y-2 break-words p-4">
              <h3 className="text-label text-fg-muted">
                {withdrawn ? retired : "新建议"} · {task.title}
              </h3>
              {task.entries
                .filter((e) => e.author === "用户")
                .map((e) => (
                  <p key={e.key} className="text-body">
                    {e.text}
                  </p>
                ))}
            </div>
          </div>
          {!!previous.retain?.length && (
            <p className="break-words text-body">
              只更新变更字段将保留「{previous.retain.join("」「")}」。
            </p>
          )}
          <div className="flex flex-wrap items-center justify-between gap-3">
            <p className="text-label text-fg-muted">
              {previous.retain?.length
                ? "更新或整条替换都会撤销原记录及旧分享。"
                : "替换会撤销整条原记忆及旧分享。"}
              原记忆可在列表中找回。
            </p>
            <div className="flex flex-wrap gap-2">{decisionActions}</div>
          </div>
        </section>
      ) : (
        !allExpired &&
        ((task.automatic && !applied) || withdrawn) && (
          <p role="status" className="text-body text-fg-muted">
            {withdrawn
              ? `${retired}。不会自动带入，也不会从这段原文再次整理。已发出的内容无法收回。`
              : detail.projectState === "active"
                ? "相关时自动使用核验结论，不带入历史原话。"
                : detail.projectState === "merged"
                  ? "已归并，原对话仅供查阅。"
                  : detail.projectState === "decision"
                    ? "历史要求与现行规范冲突。决定前不会自动使用。"
                    : detail.projectState === "background"
                      ? "仅供查阅，不会自动带入。"
                      : detail.discussion
                        ? "有些问题还没定。请只保留已确定的内容。"
                        : task.topic
                          ? "尚未确认，不会自动带入对话。"
                          : detail.historyReason === "taskOnly"
                            ? "这项要求仅限原任务，留在工作历史中，不会带入新任务。"
                            : progress
                              ? "仅在授权后继续此任务时使用。未设期限的待办保留 30 天。"
                              : task.review === "conflict"
                                ? "有不同说法，请确认该用哪一条。"
                                : task.review === "uncertain"
                                  ? "还不能确定这是长期决定，确认前不会自动带入。"
                                  : "模型建议，确认后会长期保留。"}
          </p>
        )
      )}
      {task.automatic && !!task.concepts?.length && (
        <details className="break-words text-label text-fg-muted">
          <summary className="cursor-pointer">相关词</summary>
          {task.concepts.join(" · ")}
        </details>
      )}
      {handoff &&
        !progress &&
        !withdrawn &&
        !detail.historyReason &&
        !detail.autoUse?.paused &&
        !expiredKeys.length && (
          <>
            {!task.topic &&
              (!task.automatic || applied) &&
              detail.category === "agreement" && (
                <section aria-label="当前规则" className="space-y-1 text-body">
                  <h3 className="font-medium">当前规则</h3>
                  {task.entries
                    .filter(
                      (e) =>
                        e.author === "用户" &&
                        (e.kind === "decision" || e.kind === "constraint"),
                    )
                    .map((e) => (
                      <p className="break-words" key={e.key}>
                        {e.text}
                      </p>
                    ))}
                </section>
              )}
          </>
        )}
      {handoff && detail.projectFacts && (
        <section
          aria-label="项目事实核验"
          className="space-y-2 rounded-lg border border-border bg-surface-subtle p-4 text-body"
        >
          <h3 className="font-medium">
            项目事实核验 · {assessmentLabels[detail.projectFacts.relation]}
          </h3>
          {detail.projectState === "active" &&
            detail.projectFacts.currentRule && (
              <p className="break-words">
                <span className="text-fg-muted">仅带入这部分 · </span>
                {detail.projectFacts.currentRule.text}
                <span className="text-fg-muted">
                  〔{detail.projectFacts.currentRule.refs.join("、")}〕
                </span>
              </p>
            )}
          {detail.projectFacts.relation === "invalid" &&
            detail.projectFacts.linked && (
              <p className="text-label text-fg-muted">下方原文仅供参考。</p>
            )}
          {detail.projectFacts.finding && (
            <>
              {progress ? (
                <p className="break-words">{detail.projectFacts.finding}</p>
              ) : (
                <RuleSummary facts={detail.projectFacts} />
              )}
              <p className="text-label text-fg-muted">
                仅核对项目文件，未运行测试。
              </p>
            </>
          )}
          {related.length > 1 && (
            <div className="flex flex-wrap items-center gap-2">
              <Button
                size="sm"
                variant="secondary"
                disabled={busy}
                onClick={() => {
                  const next = new Set(included);
                  for (const id of related) {
                    if (selectedAll) next.delete(id);
                    else next.add(id);
                  }
                  if (selectedAll) setScenario("");
                  setIncluded(next);
                }}
              >
                {selectedAll
                  ? "取消附上全部依据"
                  : `交接时附上全部依据（${related.length} 条）`}
              </Button>
            </div>
          )}
          {check?.kind === "conflict" && (
            <p role="alert">条件和原文不一致，交接只保留所选原文。</p>
          )}
          {(check?.kind === "sidebar" || check?.kind === "layout") && (
            <div className="space-y-2">
              <label className="block space-y-1">
                <span className="text-label font-medium">
                  推演本次任务（可选）
                </span>
                <Textarea
                  value={scenario}
                  maxLength={600}
                  disabled={busy}
                  placeholder={
                    check.kind === "sidebar"
                      ? "手机折叠，3 条未读告警。切到桌面，然后展开并设为已读。"
                      : "甲有独立字段，列表为空。乙只有筛选和列值。"
                  }
                  onChange={(event) => setScenario(event.target.value)}
                />
              </label>
              <p className="text-label text-fg-muted">
                {check.kind === "sidebar"
                  ? "按顺序描述设备、开合、数量和已读状态。可在步骤末尾写「预期 组件.属性=数值」核对结论。"
                  : "用甲、乙分别说明有无独立字段和列表请求状态。"}
                支持中英文，仅在本机计算。输入不会保存，推演结果会附到交接。
              </p>
              {scenario.trim() && (
                <p role="status" className="whitespace-pre-wrap text-label">
                  {check.summary}
                </p>
              )}
            </div>
          )}
          {partialGroup && (
            <p className="text-label text-fg-muted">
              仅选附了部分关联原文。依赖缺失原文的判断不会带入。
            </p>
          )}
          {attachable && included.size > 0 && omittedExceptions && (
            <p role="status" className="text-label text-fg-muted">
              还有例外条款未选附。交接前请核对适用范围。
            </p>
          )}
          {detail.projectFacts.sources?.map((s, index) => (
            <div
              key={citationId(s)}
              className="flex flex-wrap items-start gap-2"
            >
              <details className="min-w-36 flex-1 break-words">
                <summary className="cursor-pointer text-label text-fg-muted">
                  {!progress && <>〔{index + 1}〕</>}
                  {s.neighbor && "同一节待办 · "}
                  {s.nextPhase && "相邻阶段的待办 · "}
                  {s.relatedRule && "同节补充规则 · "}
                  {s.supplemental && "关联原文 · "}
                  {sourceKinds[s.kind]}
                  {s.kind === "guide" &&
                    s.guideSubject &&
                    " · " + s.guideSubject}
                  {s.phase && " · Phase " + s.phase} · {s.path}#L{s.line}
                </summary>
                <p className="pt-1 text-body">{s.text}</p>
              </details>
              {attachable && (s.kind === "guide" || s.kind === "code") && (
                <label className="flex items-center gap-2 text-label">
                  <Checkbox
                    aria-label={`附到交接 · 依据 ${index + 1}`}
                    disabled={busy}
                    checked={included.has(citationId(s))}
                    onCheckedChange={(checked) => {
                      const next = new Set(included);
                      if (checked) next.add(citationId(s));
                      else {
                        next.delete(citationId(s));
                        if (related.includes(citationId(s))) setScenario("");
                      }
                      setIncluded(next);
                    }}
                  />
                  附到交接
                </label>
              )}
            </div>
          ))}
        </section>
      )}
      {handoff &&
        !withdrawn &&
        !detail.autoUse?.paused &&
        !expiredKeys.length && <Amendments detail={detail} />}
      {handoff &&
        task.topic?.headline &&
        !detail.discussion &&
        task.automatic &&
        !detail.autoUse?.paused &&
        !withdrawn &&
        expiredKeys.length === 0 &&
        !detail.historyReason && (
          <section aria-label="历史归纳" className="space-y-1">
            <h3 className="text-body font-medium">历史会话摘要</h3>
            <p className="break-words text-body">{task.topic.headline}</p>
          </section>
        )}
      {handoff ? (
        <details className="space-y-2 text-body" open={included.size > 0}>
          <summary className="cursor-pointer font-medium">
            {withdrawn
              ? retired + "的内容"
              : progress
                ? "原任务摘要"
                : detail.projectState
                  ? "历史原话与交接预览"
                  : task.automatic && !applied
                    ? "交接预览 · 待确认"
                    : "交接预览"}
          </summary>
          <section
            aria-label="交接预览"
            className="rounded-xl border border-border p-4"
          >
            {included.size > 0 && (
              <p className="mb-2 text-label text-fg-muted">
                {preview
                  ? `本次复制附带 ${included.size} 条项目原文，不影响自动带入或 MCP 分享。`
                  : "项目依据已变化，请重新核对。"}
              </p>
            )}
            <p className="whitespace-pre-wrap break-words text-body">
              {preview}
            </p>
          </section>
        </details>
      ) : allExpired ? null : (
        <p role="alert">
          部分证据已变化或无法核对，暂停复制和导出。请重新整理。
        </p>
      )}
      <section className="space-y-2">
        <h3 className="text-body font-medium">记忆来源</h3>
        {task.entries.map((entry) => {
          const inactive = detail.inactiveReasons?.[entry.key];
          const note =
            handoff &&
            !inactive &&
            !withdrawn &&
            !detail.autoUse?.paused &&
            task.topic?.notes[entry.key];
          return (
            <div
              key={entry.key}
              className="flex flex-wrap items-center gap-2 border-b border-border py-2"
            >
              <span className="text-label text-fg-muted">
                {detail.historyReason === "taskOnly"
                  ? "原任务要求"
                  : detail.discussion && entry.author === "用户"
                    ? "讨论原话"
                    : labels[entry.kind]}
                {entry.corrected && " · 由你更正"}
                {inactive && inactive !== "expired"
                  ? " · " + historyLabels[inactive]
                  : expiredKeys.includes(entry.key)
                    ? entry.validThrough
                      ? ` · 已过期（有效至 ${entry.validThrough}）`
                      : entry.kind === "followUp"
                        ? " · 已满 30 天"
                        : " · 已过期"
                    : entry.validThrough
                      ? ` · 有效至 ${entry.validThrough}`
                      : ""}
              </span>
              <span className="min-w-48 flex-1 break-words text-body">
                {note && (
                  <>
                    <span className="block font-medium">
                      {note.field} · {note.summary}
                    </span>
                    <span className="text-label text-fg-muted">依据 · </span>
                  </>
                )}
                {entry.text}
              </span>
              <Button size="sm" variant="tertiary" asChild>
                <a
                  href={`#/sessions/${encodeURIComponent(entry.sessionId)}?anchor=${encodeURIComponent(entry.eventId)}`}
                >
                  {sourceName(
                    sources.find((s) => s.id === entry.sessionId)?.agent ?? "",
                  )}{" "}
                  · {date(entry.at)} · 原文
                </a>
              </Button>
            </div>
          );
        })}
      </section>
      {!withdrawn && !allExpired && detail.autoUse && (
        <UseControl
          row={{ ...task, autoUse: detail.autoUse }}
          busy={busy}
          toggle={(row) =>
            run(async () => {
              try {
                const updated = await memoryApi.toggleAutomaticUse(scope, row);
                message(
                  updated.paused
                    ? "本项目已停用这项记忆的自动带入。"
                    : "已恢复按项目授权和相关性匹配。",
                );
              } finally {
                await view.invalidate();
              }
            })
          }
        />
      )}
      <details open={!!share} className="space-y-2">
        <summary className="cursor-pointer text-body font-medium">
          只读 MCP 交接{share ? " · 已分享" : ""}
        </summary>
        <p className="text-body text-fg-muted">
          只分享当前版本的摘要。持有连接文件的客户端均可读取，内容可能随对话发给远程模型。连接最长有效
          8
          小时。重新导出、修改任务、停用插件、变更来源授权、隐藏项目或服务重启都会使旧连接失效。
        </p>
        {share && (
          <div className="flex flex-wrap items-center gap-3">
            <span className="text-body">
              已导出给 {share.client} · 工具查询 {share.reads} 次
              {share.lastRead ? ` · 最近 ${date(share.lastRead)}` : ""}
            </span>
            <Button
              disabled={busy}
              variant="secondary"
              onClick={() =>
                run(async () => {
                  await memoryApi.revoke(scope, taskRef);
                  await view.invalidate();
                  message("已撤销连接，已复制的内容无法收回。");
                })
              }
            >
              撤销连接
            </Button>
            <Button
              disabled={busy}
              variant="ghost"
              onClick={() => void view.invalidate()}
            >
              核对状态
            </Button>
          </div>
        )}
        <div className="flex flex-wrap items-center gap-2">
          <div className="w-48">
            <Select
              value={client}
              onValueChange={(v) => {
                if (v) setClient(v);
              }}
              disabled={busy}
            >
              <SelectTrigger aria-label="目标客户端" />
              <SelectContent>
                {[
                  "OpenCode",
                  "Claude Code",
                  "Codex",
                  "Hermes",
                  "Antigravity",
                ].map((item) => (
                  <SelectItem key={item} value={item}>
                    {item}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
          </div>
          <Button
            disabled={busy || !handoff}
            variant="secondary"
            onClick={() =>
              run(async () => {
                try {
                  if (await memoryApi.export(scope, taskRef, client))
                    message("连接文件已保存，尚未核验目标端连接。");
                } finally {
                  await view.invalidate();
                }
              })
            }
          >
            {share ? "替换并导出连接" : "授权并导出连接"}
          </Button>
        </div>
        <p className="text-label text-fg-muted">
          导出的 JSON 仅供手动合并到可信客户端的本机配置。
          {client === "Antigravity" &&
            "仅将 worksha_memory 项合并到 Antigravity 本机 mcp_config.json 的 mcpServers，保留已有服务。连接使用 Streamable HTTP。"}
          {client === "Codex"
            ? "需转换为 TOML。"
            : client === "Hermes"
              ? "需转换为 YAML。"
              : ""}
          请勿放进版本库。Worksha 不会改写 Agent 设置。
        </p>
      </details>
      <div className="flex flex-wrap items-center gap-2">
        {confirm ? (
          <>
            <p className="text-body">
              删除本地记忆并撤销连接？这些原文片段不会再自动整理。原会话和已发出的内容仍然保留。此操作无法撤销。
            </p>
            <Button
              disabled={busy}
              variant="secondary"
              onClick={() => setConfirm(false)}
            >
              取消
            </Button>
            <Button
              disabled={busy}
              variant="destructive"
              onClick={() =>
                run(async () => {
                  await memoryApi.forget(scope, taskRef);
                  forgotten();
                })
              }
            >
              确认忘记
            </Button>
          </>
        ) : (
          <Button
            disabled={busy}
            variant="ghost"
            onClick={() => setConfirm(true)}
          >
            忘记此任务
          </Button>
        )}
      </div>
    </div>
  );
}
