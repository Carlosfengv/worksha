import { useCallback, useEffect, useState } from "react";
import { Button } from "@/components/ui/button";
import {
  Popover,
  PopoverContent,
  PopoverTitle,
  PopoverTrigger,
} from "@/components/ui/popover";
import { usePollingResource } from "@/shared/hooks/use-polling-resource";
import { subscribeBackendRecovery } from "@/shared/lib/backend-recovery";
import { subscribeCapabilityAccess } from "@/shared/lib/capability-access";
import { memoryApi } from "./api";
import { UseControl, type ToggleUse } from "./memory-use";
import {
  ActivityDetails,
  activityLabel,
  activitySummary,
} from "./session-activity";
import { ConversationReview, type ReviewTarget } from "./conversation-review";
import type { Ref } from "./types";

export function ConversationMemory({ sessionId }: { sessionId: string }) {
  const [epoch, setEpoch] = useState(0);
  useEffect(() => {
    const reset = () => setEpoch((v) => v + 1);
    const off = subscribeCapabilityAccess(reset);
    const end = subscribeBackendRecovery(reset);
    return () => {
      off();
      end();
    };
  }, []);
  return (
    <ActivityPopover key={epoch + ":" + sessionId} sessionId={sessionId} />
  );
}

function ActivityPopover({ sessionId }: { sessionId: string }) {
  const [open, setOpen] = useState(false);
  // Jumping to an event in this same session keeps the reader mounted.
  useEffect(() => {
    if (!open) return;
    const close = () => setOpen(false);
    window.addEventListener("hashchange", close);
    return () => window.removeEventListener("hashchange", close);
  }, [open]);
  const [target, setTarget] = useState<ReviewTarget | null>(null);
  const [busy, setBusy] = useState(false);
  const [notice, setNotice] = useState("");
  const [failed, setFailed] = useState("");
  const load = useCallback(() => memoryApi.activity(sessionId), [sessionId]);
  const view = usePollingResource(sessionId, load, true, 12000);
  const result =
    !view.error && view.data?.data.source.id === sessionId ? view.data : null;
  const data = result?.data;
  const summary = !open && activitySummary(data);
  const current =
    target &&
    result?.scope === target.scope &&
    data &&
    !data.temporary &&
    [data.usage, ...(data.earlier ?? []), ...data.changes].some(
      (row) => row?.id === target.id && row.revision === target.revision,
    );
  function review(row: Ref, mode: ReviewTarget["mode"]) {
    if (!result || busy) return;
    setNotice("");
    setFailed("");
    setTarget({
      id: row.id,
      revision: row.revision,
      scope: result.scope,
      mode,
    });
  }
  async function change(
    work: () => Promise<unknown>,
    success: string,
    error: string,
  ) {
    if (!result || busy) return;
    setBusy(true);
    setFailed("");
    setNotice("");
    try {
      await work();
      setNotice(success);
    } catch {
      setFailed(error);
    } finally {
      setTarget(null);
      await view.invalidate();
      setBusy(false);
    }
  }
  function withdraw(ref: Ref) {
    if (!result) return;
    return change(
      () => memoryApi.withdraw(result.scope, ref),
      "已撤销这条记忆，旧分享已失效。已发出的内容无法收回。",
      "未能确认撤销结果，请核对最新记录。",
    );
  }
  const toggle: ToggleUse = (row) => {
    if (result)
      void change(
        () => memoryApi.toggleAutomaticUse(result.scope, row),
        row.autoUse?.paused ? "已恢复按项目授权和相关性匹配。" : "",
        "未能更改使用范围，请核对最新状态。",
      );
  };
  const withdrawal = (row: Ref & { canWithdraw: boolean }) => (
    <Button
      size="sm"
      variant="tertiary"
      disabled={busy}
      onClick={() =>
        row.canWithdraw ? void withdraw(row) : review(row, "withdraw")
      }
    >
      {row.canWithdraw ? "撤销这条记忆" : "撤销整项"}
    </Button>
  );
  return (
    <Popover
      open={open}
      onOpenChange={(next) => {
        setOpen(next);
        if (next) void view.reload();
        if (!next) {
          setTarget(null);
          setNotice("");
          setFailed("");
        }
      }}
    >
      <PopoverTrigger
        render={
          <Button
            variant="tertiary"
            size="sm"
            aria-label={activityLabel(data)}
            aria-description={summary || undefined}
            className="max-w-full"
            labelClassName="flex items-center gap-2"
          >
            <span
              className={
                data?.usage?.answerCheck?.status === "conflict"
                  ? "shrink-0 text-fg-danger"
                  : "shrink-0"
              }
              aria-live="polite"
            >
              {activityLabel(data)}
            </span>
            {summary && (
              <span className="min-w-0 truncate text-fg-muted">{summary}</span>
            )}
          </Button>
        }
      />
      <PopoverContent
        align="start"
        className="w-96 max-w-[calc(100vw-2rem)] space-y-2"
      >
        <PopoverTitle>
          {target
            ? target.mode === "correct"
              ? "更正项目记忆"
              : "撤销项目记忆"
            : "本会话的项目记忆"}
        </PopoverTitle>
        <div
          key={target?.mode ?? "activity"}
          className="max-h-[55vh] overflow-y-auto"
        >
          {failed && (
            <p role="alert" className="text-body">
              {failed}
            </p>
          )}
          {notice && (
            <p role="status" className="text-body">
              {notice}
            </p>
          )}
          {view.loading && !busy ? (
            <p role="status" className="text-body">
              正在核对记忆…
            </p>
          ) : target ? (
            current ? (
              <ConversationReview
                target={target}
                busy={busy}
                cancel={() => setTarget(null)}
                withdraw={() => void withdraw(target)}
                save={(draft) =>
                  void change(
                    () => memoryApi.save(target.scope, draft),
                    "已更正项目记忆，原会话不变。项目停用设置会保留。",
                    "未能确认更正结果，请核对最新记录。",
                  )
                }
              />
            ) : (
              <div className="space-y-2">
                <p role="alert">这条记忆已变化，请核对最新记录。</p>
                <Button
                  size="sm"
                  variant="secondary"
                  onClick={() => setTarget(null)}
                >
                  返回记录
                </Button>
              </div>
            )
          ) : data ? (
            <ActivityDetails
              session={data}
              retry={(token) => {
                if (result)
                  void change(
                    () =>
                      memoryApi.retryRemember(result.scope, sessionId, token),
                    "",
                    "未能确认补存结果，请核对最新记录后重试。",
                  );
              }}
              busy={busy}
              toggle={toggle}
              withdraw={withdrawal}
              mark={(usage) => {
                if (result)
                  void change(
                    () =>
                      memoryApi.markUnrelated(result.scope, sessionId, usage),
                    "",
                    "未能标记这次引用，请核对最新记录。",
                  );
              }}
              rate={(usage, rating) => {
                if (result)
                  void change(
                    () =>
                      memoryApi.feedback(
                        result.scope,
                        sessionId,
                        usage,
                        rating,
                      ),
                    "",
                    "未能保存反馈，请核对最新记录。",
                  );
              }}
              action={(row) => {
                if (
                  "review" in row &&
                  (row.review === "withdrawn" || row.review === "conflict")
                )
                  return null;
                const correct = (
                  <Button
                    size="sm"
                    variant="secondary"
                    disabled={busy}
                    onClick={() => review(row, "correct")}
                  >
                    {"references" in row ? "这条记忆错了" : "更正"}
                  </Button>
                );
                if ("references" in row) return correct;
                return (
                  <UseControl row={row} busy={busy} toggle={toggle}>
                    {correct}
                    {withdrawal(row)}
                  </UseControl>
                );
              }}
            />
          ) : (
            <div role="alert" className="space-y-2 text-body">
              <p>暂时无法核对本会话的记忆。</p>
              <Button
                variant="secondary"
                size="sm"
                onClick={() => void view.reload()}
              >
                重试
              </Button>
            </div>
          )}
        </div>
        <div className="space-y-2 border-t border-border pt-2">
          {!target &&
            data &&
            !data.temporary &&
            data.changes.some((row) => row.canWithdraw) && (
              <p className="text-label text-fg-muted">
                撤销后，Worksha 将停止向整个项目提供这条记忆，旧分享也会失效。
              </p>
            )}
          <Button variant="tertiary" size="sm" asChild>
            <a href={"#/task-memory?from=" + encodeURIComponent(sessionId)}>
              管理项目记忆
            </a>
          </Button>
        </div>
      </PopoverContent>
    </Popover>
  );
}
