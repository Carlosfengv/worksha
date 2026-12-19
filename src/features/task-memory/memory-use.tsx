import { useState, type ReactNode } from "react";
import { Button } from "@/components/ui/button";
import type { MemoryFeedback, MemoryUsage, UseTarget } from "./types";

export type ToggleUse = (row: UseTarget) => void;
export type Rate = (usage: MemoryUsage, rating: MemoryFeedback) => void;

// Bind the confirmation to the state the user actually saw. A background
// refresh must not turn an outstanding pause into a resume, or vice versa.
export function UseControl({
  row,
  busy,
  toggle,
  stopService,
  children,
  footer,
}: {
  row: UseTarget;
  busy: boolean;
  toggle: ToggleUse;
  stopService?: () => void;
  children?: ReactNode;
  footer?: ReactNode;
}) {
  const [confirm, setConfirm] = useState<string>();
  if (!row.autoUse)
    return (
      <>
        {children}
        {footer}
      </>
    );
  const { paused, stamp } = row.autoUse;
  const target = JSON.stringify([row.id, row.revision, stamp]);
  if (confirm === target)
    return (
      <div
        role="group"
        aria-label="确认记忆使用范围"
        className="space-y-2 text-body"
      >
        <p className="font-medium break-words">
          {paused ? "恢复" : "停用"}「{row.title}」的自动带入？
        </p>
        <p className="text-label text-fg-muted">
          {paused
            ? "恢复后仍需符合项目授权、服务设置和匹配条件。单独停用的服务版本仍保持停用。"
            : "停用后，本项目的所有 Agent 都不会再自动收到整项记忆。原文和已有分享保留，你仍可手动查看或恢复使用。"}
        </p>
        <div className="flex flex-wrap gap-2">
          <Button
            size="sm"
            variant="secondary"
            disabled={busy}
            onClick={() => setConfirm(undefined)}
          >
            取消
          </Button>
          <Button
            size="sm"
            disabled={busy}
            onClick={() => {
              setConfirm(undefined);
              toggle(row);
            }}
          >
            {paused ? "确认恢复" : "在本项目停用此项"}
          </Button>
        </div>
        {stopService && !paused && (
          <div className="space-y-1">
            <p className="text-label text-fg-muted">
              如果只想限制这次使用的服务，可单独停用。更正记忆或切换服务版本后，该限制不再生效。
            </p>
            <Button
              size="sm"
              variant="tertiary"
              disabled={busy}
              onClick={() => {
                setConfirm(undefined);
                stopService();
              }}
            >
              只停用当前服务版本
            </Button>
          </div>
        )}
      </div>
    );
  return (
    <div className="space-y-1.5">
      {paused && (
        <p className="text-label text-fg-muted">
          本项目已停用这项记忆的自动带入。
        </p>
      )}
      <div className="flex flex-wrap gap-1.5">
        {children}
        <Button
          size="sm"
          variant="secondary"
          disabled={busy}
          onClick={() => setConfirm(target)}
        >
          {paused ? "恢复自动使用" : "以后不要使用"}
        </Button>
      </div>
      {footer}
    </div>
  );
}

export function UsageActions({
  usage,
  latest,
  busy,
  mark,
  toggle,
  rate,
  correct,
  withdraw,
}: {
  usage: MemoryUsage;
  latest: boolean;
  busy: boolean;
  mark: (usage: MemoryUsage) => void;
  toggle: ToggleUse;
  rate: Rate;
  correct: ReactNode;
  withdraw?: ReactNode;
}) {
  const blocked = usage.feedback === "irrelevant";
  const helpful = usage.feedback === "helpful";
  const footer = (
    <>
      {usage.unrelated && (
        <p role="status" className="text-label text-fg-muted">
          只标记了这次引用，不影响以后的匹配。{latest && "再次点击可取消。"}
        </p>
      )}
      {blocked && (
        <div className="space-y-1 text-label text-fg-muted">
          <p>
            此服务版本已停用这条记忆。{!usage.feedbackToken && "来自旧版反馈。"}
          </p>
          {latest && (
            <Button
              disabled={busy}
              size="sm"
              variant="tertiary"
              onClick={() => rate(usage, "neutral")}
            >
              解除服务停用
            </Button>
          )}
        </div>
      )}
      <div className="flex flex-wrap items-center gap-2">
        {latest && usage.feedback && !blocked && (
          <Button
            size="sm"
            disabled={busy}
            variant={helpful ? "primary" : "tertiary"}
            aria-pressed={helpful}
            onClick={() => rate(usage, helpful ? "neutral" : "helpful")}
          >
            有帮助
          </Button>
        )}
        {withdraw && (
          <details className="text-label text-fg-muted">
            <summary className="cursor-pointer">更多操作</summary>
            <p className="py-1">
              撤销整项记忆后，旧分享失效，已发出的内容无法收回。
            </p>
            {withdraw}
          </details>
        )}
      </div>
      {latest && helpful && (
        <p className="text-label text-fg-muted">
          相近匹配时优先考虑这条记忆。再次点击可取消。
        </p>
      )}
    </>
  );
  return (
    <div
      className="space-y-1.5"
      role="group"
      aria-label={latest ? "评价这条记忆" : "更早引用的使用设置"}
    >
      <UseControl
        row={usage}
        footer={footer}
        busy={busy}
        toggle={toggle}
        stopService={
          latest && usage.feedback && !blocked
            ? () => rate(usage, "irrelevant")
            : undefined
        }
      >
        {latest && (
          <Button
            disabled={busy}
            size="sm"
            variant={usage.unrelated ? "primary" : "secondary"}
            aria-pressed={Boolean(usage.unrelated)}
            onClick={() => mark(usage)}
          >
            这次不相关
          </Button>
        )}
        {correct}
      </UseControl>
    </div>
  );
}
