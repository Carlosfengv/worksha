import type { ConversationEvent, Usage } from "../../../contracts/domain/types";

const number = (value?: string | null) =>
  value == null ? "未知" : BigInt(value).toLocaleString("zh-CN");

function sample(usage?: Usage | null) {
  if (usage?.inputTokens == null || usage.cachedInputTokens == null)
    return null;
  const input = BigInt(usage.inputTokens);
  const cached = BigInt(usage.cachedInputTokens);
  return input > 0n && cached <= input ? { input, cached } : null;
}

function percent(usage?: Usage | null) {
  const value = sample(usage);
  return value
    ? Number((value.cached * 1000n + value.input / 2n) / value.input) / 10
    : null;
}

export function ResponseUsage({
  usage,
  model,
  previous,
}: {
  usage: Usage;
  model?: string | null;
  previous?: ConversationEvent;
}) {
  const ratio = percent(usage);
  const before = percent(previous?.usage);
  const delta =
    before != null && ratio != null
      ? Math.round((ratio - before) * 10) / 10
      : null;
  const changed = model && previous?.model && model !== previous.model;
  return (
    <div className="flex flex-wrap items-baseline gap-x-3 gap-y-1 text-label text-fg-muted tabular-nums">
      <span className="break-all font-medium text-fg-default">
        {model || "模型未知"}
      </span>
      <span>输入 {number(usage.inputTokens)}</span>
      <span>输出 {number(usage.outputTokens)}</span>
      <span>缓存读取 {number(usage.cachedInputTokens)}</span>
      <span>命中率 {ratio == null ? "未知" : ratio + "%"}</span>
      {changed ? (
        <span>已切换模型</span>
      ) : (
        model &&
        previous?.model === model &&
        delta != null &&
        delta !== 0 && (
          <span>
            较上条回复{delta > 0 ? "提高" : "下降"} {Math.abs(delta)} 个百分点
          </span>
        )
      )}
    </div>
  );
}

export function TurnUsage({
  turnId,
  replies,
}: {
  turnId: string;
  replies: ConversationEvent[];
}) {
  const calls = replies.filter((e) => e.turnId === turnId);
  if (!calls.length) return null;
  const tokens = (field: "totalTokens" | "outputTokens") =>
    calls.every((e) => e.usage?.[field] != null)
      ? calls
          .reduce((total, e) => total + BigInt(e.usage![field]!), 0n)
          .toLocaleString("zh-CN")
      : "未知";
  return (
    <p className="text-label text-fg-muted tabular-nums">
      本轮已记录 {calls.length} 次调用 · 合计 {tokens("totalTokens")} Token ·
      输出 {tokens("outputTokens")} Token
    </p>
  );
}

export function ReplyUsageSummary({ events }: { events: ConversationEvent[] }) {
  const groups = new Map<
    string,
    {
      count: number;
      known: number;
      input: bigint;
      cached: bigint;
      tokens: bigint;
      totals: number;
    }
  >();
  for (const e of events) {
    if (e.role !== "assistant" || !e.usage) continue;
    const key = e.model || "模型未知";
    const group = groups.get(key) ?? {
      count: 0,
      known: 0,
      input: 0n,
      cached: 0n,
      tokens: 0n,
      totals: 0,
    };
    group.count++;
    const value = sample(e.usage);
    if (value) {
      group.known++;
      group.input += value.input;
      group.cached += value.cached;
    }
    if (e.usage.totalTokens != null) {
      group.tokens += BigInt(e.usage.totalTokens);
      group.totals++;
    }
    groups.set(key, group);
  }
  if (!groups.size) return null;
  return (
    <section
      aria-label="本页回复用量"
      className="space-y-2 border-b border-border pb-3 text-label"
    >
      <h4 className="font-medium">本页回复用量</h4>
      <dl className="space-y-1.5">
        {Array.from(groups, ([name, group]) => {
          const ratio = percent({
            inputTokens: String(group.input),
            cachedInputTokens: String(group.cached),
          });
          return (
            <div
              key={name}
              className="flex flex-wrap items-baseline justify-between gap-x-3 gap-y-1"
            >
              <dt className="break-all">{name}</dt>
              <dd className="flex flex-wrap gap-x-3 text-fg-muted tabular-nums">
                <span>{group.count} 条</span>
                <span>
                  {group.totals === group.count
                    ? group.tokens.toLocaleString("zh-CN")
                    : "未知"}{" "}
                  Token
                </span>
                <span>
                  缓存命中 {ratio === null ? "未知" : ratio + "%"}（
                  {group.known}/{group.count}）
                </span>
              </dd>
            </div>
          );
        })}
      </dl>
      <p className="text-fg-subtle">
        仅统计本页带用量的回复。命中率按缓存字段完整的回复加权，括号内为有效样本数和回复数。
      </p>
    </section>
  );
}
