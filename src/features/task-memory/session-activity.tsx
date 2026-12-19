import type { ReactNode } from "react";
import { Button } from "@/components/ui/button";
import { UsageActions, type Rate, type ToggleUse } from "./memory-use";
import { formatDateTime } from "@/shared/lib/date-time";
import { useAgentDirectory } from "@/shared/hooks/use-agent-directory";
import {
  reviewLabel,
  type ActivityChange,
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
  const latest =
    usage && (!change || Date.parse(usage.at) > Date.parse(change.at))
      ? usage
      : change;
  if (!latest) return session.command?.status ?? "";
  if (change?.review === "withdrawn" && latest === change) return change.title;
  if (latest.autoUse?.paused) return latest.title + " · 已停用自动带入";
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
  if (
    data.usage &&
    (!change || Date.parse(data.usage.at) > Date.parse(change.at))
  )
    return "记忆 · 已附带";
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

function Attachment({
  item,
  label,
  recipient,
  action,
}: {
  item: MemoryUsage;
  label: string;
  recipient: string;
  action: (item: MemoryUsage) => ReactNode;
}) {
  const { sourceName } = useAgentDirectory();
  const individual =
    item.references.length > 0 && item.references.every((ref) => ref.text);
  return (
    <div className="space-y-1.5">
      <p className="text-label text-fg-muted">
        {label} · {formatDateTime(item.at)}
      </p>
      <p className="font-medium">{item.title}</p>
      {!individual && <p>{item.text}</p>}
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
      <p className="text-label">
        {item.reason && explanations[item.reason]
          ? "为什么附带 · " + explanations[item.reason]
          : "这次附带没有可核对的匹配原因。"}
      </p>
      <p className="text-label text-fg-muted">
        {recipient} · 已附带给模型，不代表模型已采纳。
      </p>
      {action(item)}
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
      <p className="text-body text-fg-muted">
        本会话暂无可核对的记忆记录。请以 Worksha 的记录为准。
      </p>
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
            label="最近一次附带记忆"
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
            更早附带的记忆 · {earlier.length}
          </summary>
          <div className="space-y-3 pt-2">
            {earlier.map((item) => (
              <Attachment
                key={item.id}
                item={item}
                action={actions}
                label="此前附带"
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
