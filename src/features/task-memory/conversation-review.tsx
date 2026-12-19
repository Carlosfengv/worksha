import { useCallback, useState } from "react";
import { Button } from "@/components/ui/button";
import { Textarea } from "@/components/ui/textarea";
import { usePollingResource } from "@/shared/hooks/use-polling-resource";
import { memoryApi } from "./api";
import { citation } from "./session-activity";
import { labels, type Draft, type Ref } from "./types";

export type ReviewTarget = Ref & {
  scope: string;
  mode: "correct" | "withdraw";
};

// Read the complete, versioned record before changing it. A receipt may show
// only a subset of entries, and must never itself become a replacement draft.
export function ConversationReview({
  target,
  busy,
  cancel,
  save,
  withdraw,
}: {
  target: ReviewTarget;
  busy: boolean;
  cancel: () => void;
  save: (draft: Draft) => void;
  withdraw: () => void;
}) {
  const { scope, id, revision, mode } = target;
  const load = useCallback(
    () => memoryApi.read(scope, { id, revision }),
    [id, revision, scope],
  );
  const view = usePollingResource(id, load, true, 0);
  const [edits, setEdits] = useState<Record<string, string>>({});
  const detail = view.data?.data;
  const task = detail?.task;
  const back = (
    <Button
      type="button"
      size="sm"
      variant="secondary"
      disabled={busy}
      onClick={cancel}
    >
      取消
    </Button>
  );
  if (view.loading) return <p role="status">正在核对记忆来源…</p>;
  if (
    view.error ||
    !detail ||
    !task ||
    view.data?.scope !== scope ||
    task.id !== id ||
    task.revision !== revision ||
    task.review === "withdrawn" ||
    !detail.handoff
  )
    return (
      <div className="space-y-2">
        <p role="alert">记忆已变化或来源不可用，请重新核对。</p>
        {back}
      </div>
    );
  const correcting = mode === "correct";
  if (
    correcting &&
    (detail.previous ||
      task.review === "conflict" ||
      detail.expiredKeys?.length)
  )
    return (
      <div className="space-y-2">
        <p>这项记忆涉及旧决定或过期内容，请到项目记忆核对后再修改。</p>
        {back}
      </div>
    );
  const entries = task.entries.map(({ key, kind, text }) => ({
    key,
    kind,
    text: edits[key]?.trim() ?? text,
  }));
  const changed = entries.some(
    (entry, i) => entry.text !== task.entries[i].text,
  );
  const invalid = entries.some(
    (entry) => !entry.text || Array.from(entry.text).length > 480,
  );
  return (
    <form
      className="space-y-3 break-words text-body"
      onSubmit={(event) => {
        event.preventDefault();
        if (busy) return;
        if (!correcting) return withdraw();
        if (changed && !invalid)
          save({
            id,
            revision,
            title: task.title,
            sessionIds: detail.sources.map((s) => s.id),
            entries,
          });
      }}
    >
      <p className="font-medium">
        {task.title} · 共 {entries.length} 条
      </p>
      {task.entries.map((entry, i) => (
        <div key={entry.key} className="space-y-1">
          <div className="flex items-center gap-2 text-label text-fg-muted">
            <span>
              {labels[entry.kind]}
              {entry.corrected && " · 由你更正"}
            </span>
            <a
              className="text-fg-brand hover:underline"
              href={citation(entry.sessionId, entry.eventId)}
            >
              查看来源原文
            </a>
          </div>
          {correcting && entry.author === "用户" ? (
            <Textarea
              rows={2}
              aria-label={"更正记忆内容 " + (i + 1)}
              maxLength={480}
              value={edits[entry.key] ?? entry.text}
              disabled={busy}
              onChange={(e) =>
                setEdits({ ...edits, [entry.key]: e.target.value })
              }
            />
          ) : (
            <p>{entry.text}</p>
          )}
        </div>
      ))}
      <p className="text-label text-fg-muted">
        {correcting
          ? detail.autoUse?.paused
            ? "保存后，本项目仍停用自动带入，原会话不变。"
            : "保存后，将按项目授权使用新内容，原会话不变。"
          : "撤销后，本项目将停止使用整项记忆，原会话仍保留。"}
        旧分享将失效，已发出的内容无法收回。
        {correcting &&
          detail.feedback?.some((item) => item.rating === "irrelevant") &&
          "此版本的单独服务停用设置将清除。"}
      </p>
      {invalid && correcting && (
        <p role="alert">请为每条记忆保留 1 至 480 个字符。</p>
      )}
      <div className="flex flex-wrap gap-2">
        {back}
        <Button
          type="submit"
          size="sm"
          disabled={busy || (correcting && (!changed || invalid))}
        >
          {correcting ? "确认更正" : "确认撤销整项"}
        </Button>
      </div>
    </form>
  );
}
