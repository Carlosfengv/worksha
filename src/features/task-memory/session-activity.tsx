import type { ReactNode } from "react";
import { Button } from "@/components/ui/button";
import { UsageActions, type Rate, type ToggleUse } from "./memory-use";
import { formatDateTime } from "@/shared/lib/date-time";
import { useAgentDirectory } from "@/shared/hooks/use-agent-directory";
import {
  reviewLabel,
  type ActivityChange,
  type AnswerCheck,
  type MatchReason,
  type MemoryUsage,
  type SessionActivity,
} from "./types";

export const explanations: Record<MatchReason, string> = {
  namedField: "问题点名了这项任务，记忆中也有你问到的字段。",
  topicAndAction: "问题中的业务对象和操作与这项任务相符。",
  keywords: "问题中的关键词与这项任务匹配。",
  semantic: "问题的意思与这项任务的内容相近。",
  reranked: "在相关候选中，这项记忆与问题的含义最匹配。",
  priorTopic: "这次追问承接了上一轮提到的任务。",
  projectSidebar: "当前问题涉及侧栏与计数，已按项目代码核对接收组件和传值。",
  projectFact: "问题与当前分支的项目规则匹配。已复核文件，只带入结论。",
  projectLayout:
    "当前问题涉及列表布局，已按项目规范区分独立字段、空态和请求失败。",
  resume: "你在继续这项任务，因此附带了之前的进展。",
};

function pendingSaves(session: SessionActivity) {
  return (
    session.pending ?? (session.command?.retry ? [session.command.retry] : [])
  );
}

function latestFailure(session: SessionActivity) {
  const command = session.command;
  if (!command?.failed) return;
  if (
    command.retry ||
    [session.changes[0], session.usage].every(
      (row) => !row || Date.parse(row.at) <= Date.parse(command.at),
    )
  )
    return command;
}

export function activitySummary(session?: SessionActivity) {
  if (!session || session.temporary) return "";
  const pending = pendingSaves(session);
  if (pending.some((item) => item.retrying))
    return "正在本机自动重试，也可手动补存";
  if (pending.length) return "核对原文后可逐条补存";
  const failure = latestFailure(session);
  if (failure) return failure.status;
  const change = session.changes[0];
  const usage = session.usage;
  const check = usage?.answerCheck;
  if (check?.status === "review") return check.warnings?.[0] ?? "";
  const difference = check?.differences?.[0];
  if (check?.status === "conflict" && difference)
    return `${difference.label} · 项目为 ${difference.expected}，回答为 ${difference.observed}`;
  const latest =
    usage && (!change || Date.parse(usage.at) > Date.parse(change.at))
      ? usage
      : change;
  if (!latest) return session.command?.status ?? "";
  if (change?.review === "withdrawn" && latest === change) return change.title;
  if (latest.autoUse?.paused) return latest.title + " · 已停用自动带入";
  if (latest === usage && check)
    return check.identifier ?? check.lines?.[0] ?? checkSummary(check);
  return latest.text.includes(latest.title)
    ? latest.text
    : latest.title + " · " + latest.text;
}

export function activityLabel(data?: SessionActivity) {
  if (!data) return "项目记忆";
  if (data.temporary) return "临时会话";
  const pending = pendingSaves(data);
  const count = pending.length;
  if (count && pending.every((item) => item.retrying))
    return "记忆 · 自动重试中";
  if (count) return count > 1 ? `记忆 · 待补存 ${count} 条` : "记忆 · 待补存";
  const failure = latestFailure(data);
  if (failure) return failure.retry ? "记忆 · 待补存" : "记忆 · 未处理";
  const change = data.changes[0];
  if (data.usage?.answerCheck?.status === "conflict")
    return "回答与项目事实冲突";
  if (data.usage?.answerCheck?.status === "review") return "回答待核对";
  if (
    data.usage &&
    (!change || Date.parse(data.usage.at) > Date.parse(change.at))
  )
    return data.usage.answerCheck?.lines?.length
      ? "Worksha 核验结论"
      : "记忆 · 已发送";
  if (change) return "记忆 · " + changeLabel(change);
  return data.command ? "记忆 · 操作记录" : "项目记忆";
}

function changeLabel(row: ActivityChange) {
  if (row.review) return reviewLabel(row.review, row.savedVia);
  if (row.automatic) return "已整理";
  return row.revision > 1 ? "已更新" : "已保存";
}

export function citation(sessionId: string, eventId: string) {
  return (
    "#/sessions/" +
    encodeURIComponent(sessionId) +
    "?anchor=" +
    encodeURIComponent(eventId)
  );
}

type ActivityAction = (row: ActivityChange | MemoryUsage) => ReactNode;

function checkSummary(check: AnswerCheck) {
  const count = `已核对 ${check.checked} / ${check.total} 项`;
  switch (check.status) {
    case "review":
      return "回答待核对";
    case "legacy":
      return "旧记录未保留推演摘要，无法核对回答。";
    case "stale":
      return "无法复核当时的问题或项目依据，已隐藏原结论。";
    case "pending":
      return "尚未读到本轮回答。";
    case "unknown":
      return "无法逐项对应回答，请对照下方项目结论。";
    case "partial":
      return count + "，其余内容未能对应。";
    case "matched":
      return count + "，这些项目与回答一致。";
    case "conflict":
      return count + `，发现 ${check.differences?.length} 处冲突。`;
  }
}

function AnswerLinks({
  check,
  sessionId,
}: {
  check: AnswerCheck;
  sessionId: string;
}) {
  return (
    <div className="flex flex-wrap gap-3 text-label">
      {check.questionEventId && (
        <a
          className="text-fg-brand hover:underline"
          href={citation(sessionId, check.questionEventId)}
        >
          查看原问题
        </a>
      )}
      {check.answerEventId && (
        <a
          className="text-fg-brand hover:underline"
          href={citation(sessionId, check.answerEventId)}
        >
          查看 Agent 回答
        </a>
      )}
    </div>
  );
}

function Verification({
  check,
  sessionId,
  reason,
}: {
  check: AnswerCheck;
  sessionId: string;
  reason: MemoryUsage["reason"];
}) {
  const sources = new Map<string, number[]>();
  for (const { path, line } of check.sources ?? []) {
    const numbers = sources.get(path) ?? [];
    numbers.push(line);
    sources.set(path, numbers);
  }
  const conflict = check.status === "conflict";
  if (check.kind === "evidence")
    return (
      <section className="space-y-1.5 break-words" aria-label="回答核对">
        {check.warnings?.length ? (
          <div
            role="alert"
            className="space-y-1 rounded-lg border border-border px-3 py-2"
          >
            <p className="font-medium">回答待核对</p>
            {check.warnings.map((message) => (
              <p key={message}>{message}</p>
            ))}
          </div>
        ) : null}
        {check.identifier && (
          <p className="text-label">
            {check.status === "review" ? "编号原文" : "编号一致"} ·{" "}
            {check.identifier}
          </p>
        )}
        <AnswerLinks check={check} sessionId={sessionId} />
      </section>
    );
  if (!check.lines?.length)
    return <p className="text-fg-muted">{checkSummary(check)}</p>;
  return (
    <section className="space-y-2 break-words" aria-label="Worksha 核验结论">
      {conflict && (
        <div
          role="alert"
          className="space-y-1.5 rounded-lg border border-danger-border/35 bg-alert-danger-surface px-3 py-2"
        >
          <p className="font-medium text-fg-danger">回答与项目事实冲突</p>
          {check.differences?.map((row) => (
            <div key={row.label}>
              <p className="text-label">{row.label}</p>
              <p className="font-medium">项目依据 · {row.expected}</p>
              <p className="text-fg-danger">Agent 回答 · {row.observed}</p>
            </div>
          ))}
        </div>
      )}
      <p className="text-label text-fg-muted">{checkSummary(check)}</p>
      <AnswerLinks check={check} sessionId={sessionId} />
      <p className="border-t border-border pt-2 font-medium">
        Worksha 核验结论
      </p>
      <ul className="space-y-1">
        {check.lines.map((line, i) => (
          <li key={i}>{line}</li>
        ))}
      </ul>
      <details className="space-y-1 text-label text-fg-muted">
        <summary className="cursor-pointer">查看核验依据</summary>
        <p>
          {reason === "projectLayout"
            ? "只比较明确写出的宽屏栏数、列表状态、空态范围和独立字段零值。未运行界面。"
            : "只比较明确写出的接收方、传值和更换次数。传值不能证明界面实际显示的数字。"}
        </p>
        {Array.from(sources, ([path, lines]) => (
          <p key={path} className="break-all">
            {path} ·{" "}
            {Array.from(new Set(lines))
              .sort((a, b) => a - b)
              .map((n) => "L" + n)
              .join("、")}
          </p>
        ))}
      </details>
    </section>
  );
}

function Attachment({
  item,
  sessionId,
  label,
  recipient,
  action,
}: {
  item: MemoryUsage;
  sessionId: string;
  label: string;
  recipient: string;
  action: (item: MemoryUsage) => ReactNode;
}) {
  const { sourceName } = useAgentDirectory();
  const individual =
    item.references.length > 0 && item.references.every((ref) => ref.text);
  const computed = item.answerCheck && item.answerCheck.kind !== "evidence";
  return (
    <div className="space-y-1.5">
      <p className="text-label text-fg-muted">
        {label} · {formatDateTime(item.at)}
      </p>
      <p className="font-medium">{item.title}</p>
      {item.answerCheck && (
        <Verification
          check={item.answerCheck}
          sessionId={sessionId}
          reason={item.reason}
        />
      )}
      {!computed && !individual && <p>{item.text}</p>}
      {item.references.map((ref, index) => (
        <div key={ref.sessionId + ":" + ref.eventId} className="space-y-0.5">
          {individual && <p>{ref.text}</p>}
          <p className="text-label text-fg-muted">
            {ref.corrected && "由你更正 · "}
            <a
              href={citation(ref.sessionId, ref.eventId)}
              className="text-fg-brand hover:underline"
            >
              {sourceName(ref.agent)} 原文
              {item.references.length > 1 ? " " + (index + 1) : ""}
            </a>
          </p>
        </div>
      ))}
      <details className="space-y-1 text-label text-fg-muted">
        <summary className="cursor-pointer">为什么引用这条记忆</summary>
        <p>
          {item.reason && explanations[item.reason]
            ? explanations[item.reason]
            : "未记录引用原因。"}
        </p>
        <p>
          {recipient} ·{" "}
          {computed ? "仅发送计算结果或规则。" : "已发送，不代表模型已采纳。"}
        </p>
      </details>
      {computed ? (
        <details className="space-y-2 text-label">
          <summary className="cursor-pointer">反馈与更正</summary>
          {action(item)}
        </details>
      ) : (
        action(item)
      )}
    </div>
  );
}

export function ActivityDetails({
  session,
  service,
  action,
  busy,
  rate,
  mark,
  toggle,
  retry,
  withdraw,
}: {
  session: SessionActivity;
  service?: string;
  action: ActivityAction;
  busy: boolean;
  rate: Rate;
  mark: (row: MemoryUsage) => void;
  toggle: ToggleUse;
  retry: (token: string) => void;
  withdraw?: (row: MemoryUsage) => ReactNode;
}) {
  const { sourceName } = useAgentDirectory();
  const { command, usage, changes, source, earlier = [] } = session;
  const pending = pendingSaves(session);
  const actions = (row: MemoryUsage) => (
    <UsageActions
      key={row.id + ":" + row.at + ":" + row.feedbackToken}
      usage={row}
      latest={row === usage}
      mark={mark}
      toggle={toggle}
      rate={rate}
      busy={busy}
      correct={action(row)}
      withdraw={withdraw?.(row)}
    />
  );
  if (session.temporary)
    return (
      <p className="text-body">
        临时会话不参与 Worksha 记忆的整理和使用。Agent
        自己的回复和记录仍会保留。
      </p>
    );
  if (
    !pending.length &&
    !command &&
    !usage &&
    !changes.length &&
    !earlier.length
  )
    return (
      <p className="text-body text-fg-muted">本次对话还没使用或保存记忆。</p>
    );
  return (
    <div className="divide-y divide-border break-words text-body">
      {pending.length > 0 && (
        <section aria-label="待补存指令" className="space-y-2 py-2">
          <p className="font-medium">待补存 · {pending.length} 条</p>
          <p className="text-label text-fg-muted">
            未找到保存记录。核对后可补存到「{source.project}」，原会话不变。
          </p>
          <ul className="divide-y divide-border">
            {pending.map((item) => (
              <li className="space-y-2 py-2" key={item.token}>
                {item.at && (
                  <p className="text-label text-fg-muted">
                    {formatDateTime(item.at)}
                    {item.retrying && " · 正在本机自动重试"}
                  </p>
                )}
                <p className="font-medium">{item.text}</p>
                <div className="flex flex-wrap items-center gap-3">
                  <Button
                    size="sm"
                    disabled={busy}
                    onClick={() => retry(item.token)}
                  >
                    一键补存
                  </Button>
                  <a
                    className="text-label text-fg-brand hover:underline"
                    href={citation(source.id, item.eventId)}
                  >
                    核对原文
                  </a>
                </div>
              </li>
            ))}
          </ul>
        </section>
      )}
      {command && !command.retry && (
        <div className="space-y-1 py-2">
          <p className="text-label text-fg-muted">
            本会话最近一次操作 · {formatDateTime(command.at)}
          </p>
          <p role={command.failed ? "alert" : "status"}>{command.status}</p>
        </div>
      )}
      {usage && (
        <div className="space-y-1.5 py-2">
          <Attachment
            item={usage}
            sessionId={source.id}
            label="最近引用"
            recipient={[sourceName(source.agent), service]
              .filter(Boolean)
              .join(" · ")}
            action={actions}
          />
        </div>
      )}
      {earlier.length > 0 && (
        <details className="py-2">
          <summary className="cursor-pointer text-label text-fg-muted">
            更早的引用 · {earlier.length}
            {earlier.some((row) => row.answerCheck?.status === "conflict") && (
              <span className="text-fg-danger"> · 有回答冲突</span>
            )}
          </summary>
          <div className="space-y-3 pt-2">
            {earlier.map((item) => (
              <Attachment
                key={item.id}
                sessionId={source.id}
                item={item}
                action={actions}
                label="此前引用"
                recipient={sourceName(source.agent)}
              />
            ))}
          </div>
        </details>
      )}
      {changes.map((row) => (
        <div key={row.id} className="space-y-1.5 py-2">
          <p className="text-label text-fg-muted">
            {changeLabel(row)} · {formatDateTime(row.at)}
          </p>
          <p className="font-medium">{row.title}</p>
          {row.previous && (
            <p className="text-fg-muted">原决定 · {row.previous}</p>
          )}
          {(row.entries?.length
            ? row.entries
            : [{ text: row.text, eventId: row.eventId, corrected: false }]
          ).map((entry, i) => (
            <div key={entry.eventId}>
              <p>
                {row.review === "conflict" && "新建议 · "}
                {entry.text}
              </p>
              <p className="text-label text-fg-muted">
                {entry.corrected && "由你更正 · "}
                <a
                  href={citation(source.id, entry.eventId)}
                  className="text-fg-brand hover:underline"
                >
                  查看原文{(row.entries?.length ?? 0) > 1 ? " " + (i + 1) : ""}
                </a>
              </p>
            </div>
          ))}
          {row.review === "conflict" && (
            <p className="text-label text-fg-muted">核对前不会替换原决定。</p>
          )}
          {row.review === "withdrawn" && (
            <p className="text-label text-fg-muted">
              已停止自动带入。已发出的内容无法收回。
            </p>
          )}
          {action(row)}
        </div>
      ))}
    </div>
  );
}
