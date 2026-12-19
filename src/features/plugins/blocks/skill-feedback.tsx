import { useState } from "react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
} from "@/components/ui/select";
import type {
  SkillEvaluation,
  SkillRating,
  SkillRatingCounts,
  SkillMetrics,
  SkillSignal,
} from "../../../../contracts/plugins/platform/types";

export const signalNames: Record<SkillSignal, string> = {
  tool: "显式工具调用",
  "skill-view": "skill_view 主文档",
  injection: "指令注入",
  "document-read": "主文档读取",
  "injection-and-read": "指令注入及读取",
};
export const ratings: Record<SkillRating, string> = {
  direct: "直接采纳",
  modified: "修改后采纳",
  rejected: "未采纳",
  unsure: "不确定",
};
export function tokenCount(n?: string | null) {
  return n == null ? "未知" : BigInt(n).toLocaleString();
}
export function ratedCount(counts: SkillRatingCounts) {
  return counts.direct + counts.modified + counts.rejected + counts.unsure;
}
function adoption(counts: SkillRatingCounts) {
  const assessed = counts.direct + counts.modified + counts.rejected;
  return assessed
    ? ((100 * counts.direct) / assessed).toFixed(1) + "% · " + assessed + " 份"
    : "暂无明确反馈";
}
function ReviewTotals({
  label,
  counts,
}: {
  label: string;
  counts: SkillRatingCounts;
}) {
  const rated = ratedCount(counts);
  return (
    <div className="space-y-1">
      <dt className="text-label text-fg-muted">
        {label} · 已评 {rated}/{counts.eligible} · 未评{" "}
        {counts.eligible - rated}
      </dt>
      <dd className="text-body font-medium">
        {rated > counts.unsure && "直接采纳率 "}
        {adoption(counts)}
      </dd>
      {rated > 0 && (
        <dd className="text-label text-fg-muted">
          直接 {counts.direct} · 修改 {counts.modified} · 未采纳{" "}
          {counts.rejected} · 不确定 {counts.unsure}
        </dd>
      )}
    </div>
  );
}
export function InsightSummary({
  data,
  calls,
  turns,
}: {
  data: SkillMetrics;
  calls: number;
  turns: number;
}) {
  return (
    <dl
      className="grid grid-cols-2 gap-3 border-b border-border pb-3 tabular-nums xl:grid-cols-4"
      aria-label="Token 与使用反馈"
    >
      <div className="space-y-1">
        <dt className="text-label text-fg-muted">触发响应 Token</dt>
        <dd className="text-body font-medium">
          {tokenCount(data.responseTokens)}
        </dd>
        <dd className="text-label text-fg-muted">
          覆盖 {data.coveredCalls}/{calls} 条 · 去重 {data.responseCount} 个响应
        </dd>
      </div>
      <div className="space-y-1">
        <dt className="text-label text-fg-muted">所在回合 Token</dt>
        <dd className="text-body font-medium">{tokenCount(data.turnTokens)}</dd>
        <dd className="text-label text-fg-muted">
          覆盖 {data.coveredTurns}/{turns} 回合 · {data.measuredResponses}/
          {data.turnResponses} 个响应有用量
        </dd>
      </div>
      {!data.tasks && (
        <>
          <ReviewTotals label="产物反馈" counts={data.outcomes} />
          <ReviewTotals label="Skill 贡献反馈" counts={data.contributions} />
        </>
      )}
    </dl>
  );
}
export type SaveFeedback = (
  target: SkillEvaluation,
  rating: SkillRating | null,
  reason?: string,
) => Promise<void>;

export function Feedback({
  label,
  target,
  save,
}: {
  label: string;
  target: SkillEvaluation;
  save: SaveFeedback;
}) {
  return (
    <Editor
      key={target.targetId + "-" + (target.feedback?.version ?? "new")}
      label={label}
      target={target}
      save={save}
    />
  );
}
function Editor({
  label,
  target,
  save,
}: {
  label: string;
  target: SkillEvaluation;
  save: SaveFeedback;
}) {
  const previous = target.feedback;
  const [editing, setEditing] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState(false);
  const [rating, setRating] = useState<SkillRating | null>(
    previous?.rating ?? null,
  );
  const [reason, setReason] = useState(previous?.reason ?? "");
  const submit = async (next: SkillRating | null) => {
    setBusy(true);
    setError(false);
    try {
      await save(target, next, next ? reason.trim() : undefined);
      setEditing(false);
    } catch {
      setError(true);
    } finally {
      setBusy(false);
    }
  };
  if (!editing)
    return (
      <div className="flex flex-wrap items-center gap-2 text-label">
        <span className="text-fg-muted">{label}</span>
        {previous && (
          <span className="wrap-anywhere">
            {ratings[previous.rating]}
            {previous.reason && " · " + previous.reason}
          </span>
        )}
        <Button
          size="xs"
          variant="secondary"
          aria-label={(previous ? "修改" : "添加") + label}
          onClick={() => setEditing(true)}
        >
          {previous ? "修改评价" : "评价"}
        </Button>
      </div>
    );
  return (
    <form
      aria-label={label}
      className="space-y-2 rounded-md bg-surface-subtle p-3"
      onSubmit={(event) => {
        event.preventDefault();
        if (rating && !busy) void submit(rating);
      }}
    >
      <p className="text-label font-medium">{label}</p>
      <div className="flex flex-wrap items-center gap-2">
        <Select
          size="sm"
          value={rating ?? ""}
          onValueChange={(value) => {
            if (value && Object.hasOwn(ratings, value))
              setRating(value as SkillRating);
          }}
          disabled={busy}
        >
          <SelectTrigger
            aria-label="采纳情况"
            contentSized
            placeholder="选择采纳情况"
          />
          <SelectContent>
            {Object.entries(ratings).map(([value, name]) => (
              <SelectItem key={value} value={value}>
                {name}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
        <div className="min-w-40 flex-1">
          <Input
            aria-label="反馈原因"
            placeholder="原因（选填，最多 200 字）"
            value={reason}
            maxLength={200}
            disabled={busy}
            onChange={(e) => setReason(e.target.value)}
          />
        </div>
      </div>
      <div className="flex items-center justify-end gap-1">
        {previous && (
          <Button
            type="button"
            size="xs"
            variant="tertiary"
            disabled={busy}
            onClick={() => void submit(null)}
          >
            清除评价
          </Button>
        )}
        <Button
          type="button"
          size="xs"
          variant="ghost"
          disabled={busy}
          onClick={() => {
            setEditing(false);
            setRating(previous?.rating ?? null);
            setReason(previous?.reason ?? "");
            setError(false);
          }}
        >
          取消
        </Button>
        <Button size="xs" type="submit" disabled={busy || !rating}>
          保存评价
        </Button>
      </div>
      {error && (
        <p role="alert" className="text-label text-fg-danger">
          未能保存评价。请核对当前权限或稍后重试。
        </p>
      )}
    </form>
  );
}
