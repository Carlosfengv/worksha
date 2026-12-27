import type { Detail, Highlight } from "./types";
import { guideRoles, guideUsage } from "./brief";

export function RuleSummary({
  facts,
  compact = false,
}: {
  facts: NonNullable<Highlight["assessment"]>;
  compact?: boolean;
}) {
  const supported =
    facts.relation === "supported" || facts.relation === "partial";
  // For rules with a verified subject or an exhaustive branch table,
  // a second, free-form interpretation can reverse the same decision.
  const resolved =
    facts.linked?.kind === "variants"
      ? !!facts.linked.cases?.length
      : facts.linked?.kind === "guide"
        ? !!facts.linked.subject && !!facts.linked.usage?.length
        : facts.linked?.cases?.some((item) => item.sources.length > 1);
  if (!facts.finding || (!supported && facts.relation !== "conflict"))
    return null;
  return (
    <dl className="space-y-1 break-words">
      {facts.boundaries?.map((text) => (
        <div
          key={text}
          className={compact ? "line-clamp-2 text-label" : "text-label"}
        >
          <dt className="inline text-fg-muted">用户原话 · </dt>
          <dd className="inline">{text}</dd>
        </div>
      ))}
      {supported && facts.linked && (
        <div
          className={
            compact && !facts.linked.cases?.length ? "line-clamp-2" : undefined
          }
        >
          <dt
            className={
              compact && facts.linked.kind === "guide" && !facts.linked.subject
                ? "sr-only"
                : "inline text-fg-muted"
            }
          >
            {facts.linked.kind === "variants"
              ? "布局与数据状态"
              : facts.linked.kind === "guide"
                ? facts.linked.subject
                  ? `${facts.linked.subject} · 定义与用法`
                  : "同一指南"
                : facts.linked.cases?.length
                  ? "条件与结果"
                  : "分支共用值"}{" "}
            ·{" "}
          </dt>
          <dd className="inline">
            {facts.linked.kind === "variants" && (
              <span className="block text-fg-muted">
                先看有无独立字段，再看列表是否有数据。
              </span>
            )}
            {facts.linked.cases?.length
              ? facts.linked.cases.map((item) => (
                  <span className="block" key={item.when + item.result}>
                    {item.when} →{" "}
                    <strong className="font-medium">{item.result}</strong>
                    {!compact && (
                      <span className="text-fg-muted">
                        〔{item.sources.join("、")}〕
                      </span>
                    )}
                  </span>
                ))
              : facts.linked.kind === "guide" &&
                  facts.linked.subject &&
                  !compact
                ? guideRoles(facts.linked.text, facts.linked.subject).join("，")
                : facts.linked.text}
            {!compact &&
              facts.linked.usage
                ?.flatMap(
                  facts.linked.kind === "guide" && facts.linked.subject
                    ? guideUsage
                    : (text) => [text],
                )
                .map((text, i) => (
                  <span className="block" key={i}>
                    {facts.linked?.subject && `${facts.linked.subject} · `}
                    {text}
                  </span>
                ))}
            {!compact && (
              <span className="text-fg-muted">
                〔{facts.linked.sources.join("、")}〕
              </span>
            )}
          </dd>
        </div>
      )}
      {supported && facts.linked ? (
        !compact &&
        !resolved && (
          <div>
            <dt className="sr-only">模型解读</dt>
            <dd>
              <details>
                <summary className="cursor-pointer text-label text-fg-muted">
                  查看模型解读
                </summary>
                <p className="pt-1">{facts.finding}</p>
              </details>
            </dd>
          </div>
        )
      ) : (
        <div className={compact ? "line-clamp-3" : undefined}>
          <dt className="inline text-fg-muted">
            {supported ? "模型解读" : "与文件冲突"} ·{" "}
          </dt>
          <dd className="inline">{facts.finding}</dd>
        </div>
      )}
      {supported &&
        (["conditions", "exceptions"] as const).map((key) => {
          const rows = facts[key] ?? [];
          if (compact && !rows.length) return null;
          const visible = compact ? rows.slice(0, 1) : rows;
          const restrictions =
            rows.length > 0 &&
            rows.every(({ text }) =>
              /^(禁止|不得|不允许|不可|must not|do not)/i.test(text),
            );
          return (
            <div
              key={key}
              className={compact ? "line-clamp-2 text-label" : "text-label"}
            >
              <dt className="inline text-fg-muted">
                {key === "conditions"
                  ? "适用条件"
                  : restrictions
                    ? "例外限制"
                    : "例外"}
                {compact && rows.length > 1 && `（${rows.length} 条）`} ·{" "}
              </dt>
              <dd className="inline">
                {rows.length
                  ? visible.map((row, i) => (
                      <span
                        key={row.source + row.text}
                        className={!compact && i > 0 ? "block" : undefined}
                      >
                        {row.local && (
                          <span className="text-fg-muted">原文补充 · </span>
                        )}
                        {row.text}
                        {!compact && (
                          <span className="text-fg-muted">
                            〔{row.source}〕
                          </span>
                        )}
                      </span>
                    ))
                  : "暂无明确依据"}
              </dd>
            </div>
          );
        })}
    </dl>
  );
}

export function Amendments({ detail }: { detail: Detail }) {
  if (!detail.amendments?.length) return null;
  const entries = new Map(detail.task.entries.map((e) => [e.key, e]));
  const pairs = detail.amendments.flatMap(([before, after]) => {
    const old = entries.get(before);
    const next = entries.get(after);
    return old && next ? [{ old, next }] : [];
  });
  if (!pairs.length) return null;
  return (
    <section
      aria-label="历史变更"
      className="space-y-2 rounded-lg border border-border p-4 text-body"
    >
      <h3 className="font-medium">历史变更</h3>
      <p className="text-label text-fg-muted">
        按原会话顺序对照。只有明确改动的部分被替代，其他要求仍需核对。
      </p>
      {pairs
        .slice()
        .reverse()
        .map(({ old, next }) => (
          <dl key={old.key} className="space-y-1 break-words">
            <div className="text-fg-muted">
              <dt className="inline">此前 · </dt>
              <dd className="inline">{old.text}</dd>
            </div>
            <div>
              <dt className="inline">
                {pairs.some((pair) => pair.old.key === next.key)
                  ? "中间调整"
                  : "后来"}{" "}
                ·{" "}
              </dt>
              <dd className="inline">{next.text}</dd>
            </div>
          </dl>
        ))}
    </section>
  );
}
