import { recordAgentKey, type AgentProduct } from "../../shared/types/agent.ts";
import { isNativeActive, latestNativeBySession } from "./activity-group.ts";
import { nativeMessageTime } from "./message-groups.ts";
import type { PublishedActivityRow } from "./published-activities";
import { activityWindowSeconds } from "./session-activities.ts";
import type {
  GatewayActivity,
  NativeActivity,
  Overview,
  OverviewLinkScope,
} from "./types";

export const windowMs = 60_000;
export const historyMs = activityWindowSeconds * 1000;
export const categories = {
  model: { label: "模型生成", color: "var(--chart-1)" },
  tool: { label: "工具执行", color: "var(--chart-4)" },
  response: { label: "等待响应", color: "var(--chart-6)" },
  pending: { label: "待工具返回", color: "var(--chart-5)" },
  approval: { label: "等待审批", color: "var(--chart-3)" },
  other: { label: "其他处理", color: "var(--chart-2)" },
};
export type Category = keyof typeof categories;
export const series = Object.keys(categories) as Category[];

interface Identity {
  lane: string;
  agent: string;
  sessionTitle?: string;
  model: string | null;
  task: string;
  session: string | null;
  source: string;
}
export interface Span extends Identity {
  start: number;
  end: number | null;
  kind: Category;
  label: string;
  returned?: boolean;
  outcome?: string;
}
const phases: Record<string, [Category, string]> = {
  waiting_first: ["response", "等待首个输出"],
  tool_arguments: ["model", "生成工具参数"],
  streaming: ["model", "输出正文"],
  generating: ["model", "模型生成"],
  public_reasoning: ["model", "思考"],
  thinking: ["model", "思考"],
  tool_requested: ["pending", "待工具返回"],
  tool_returned: ["other", "等待下一步"],
  tool_running: ["tool", "工具执行"],
  tool: ["tool", "工具执行"],
  waiting_approval: ["approval", "等待审批"],
  processing: ["other", "Agent 处理"],
  running: ["other", "Agent 处理"],
  request: ["other", "模型请求"],
};

function gatewaySpans(row: GatewayActivity, identity: Identity): Span[] {
  const r = row.request;
  const start = Date.parse(r.startedAt);
  const live = r.status === "in_progress";
  const end = live
    ? null
    : r.endedAt
      ? Date.parse(r.endedAt)
      : start + (r.durationMs ?? NaN);
  if (
    !Number.isFinite(start) ||
    (end !== null && (!Number.isFinite(end) || end < start))
  )
    return [];
  const marks = row.phases?.slice() ?? [];
  // Restored requests retain first output timing, but do not retain a full phase trace.
  if (!marks.length) {
    if (r.ttftMs != null && r.ttftMs >= 0 && !r.timingIssue) {
      marks.push(
        { offsetMs: 0, phase: "waiting_first" },
        { offsetMs: r.ttftMs, phase: live ? row.phase : "generating" },
      );
    } else {
      marks.push({ offsetMs: 0, phase: live ? row.phase : "request" });
    }
  } else if (marks[0].offsetMs > 0) {
    marks.unshift({ offsetMs: 0, phase: "request" });
  }
  const spans: Span[] = [];
  for (const [i, mark] of marks.entries()) {
    const from = start + mark.offsetMs;
    const next = marks[i + 1];
    const to = next ? Math.min(start + next.offsetMs, end ?? Infinity) : end;
    if (from < start || (to === null && row.stale) || (to != null && to < from))
      continue;
    if (next && to === from) continue;
    const [kind, label] = phases[mark.phase] ?? phases.request;
    spans.push({
      ...identity,
      kind,
      label,
      start: from,
      end: to,
      outcome: to === end && !live ? r.status : undefined,
    });
  }
  return spans;
}

function nativeSpans(
  row: NativeActivity,
  identity: Identity,
  now: number,
  current: boolean,
): Span[] {
  const at = Date.parse(row.eventAt);
  const live = current && isNativeActive(row, now);
  const finished =
    !live &&
    ["waiting_input", "cancelled", "error", "reply_recorded"].includes(
      row.phase,
    );
  const spans = row.spans?.slice() ?? [];
  if (
    live &&
    !spans.some((s) => s.endMs === null) &&
    Object.hasOwn(phases, row.phase)
  ) {
    spans.push({
      startMs: at,
      endMs: null,
      phase: row.phase,
      tool:
        row.phase === "tool_returned"
          ? null
          : row.toolNames?.join("、") || null,
      returned: false,
    });
  }
  const trace: Span[] = [];
  for (const { startMs: start, endMs, phase, tool, returned } of spans) {
    if (!Object.hasOwn(phases, phase) || !Number.isFinite(start) || start > now)
      continue;
    const end = finished ? Math.min(endMs ?? at, at) : endMs;
    if (
      end === null
        ? !live && !(current && phase === "waiting_approval")
        : !Number.isFinite(end) || end < start
    )
      continue;
    const [kind, label] = phases[phase];
    trace.push({
      ...identity,
      source: kind === "approval" ? "工作台" : identity.source,
      start,
      end,
      kind,
      label: tool || label,
      returned,
    });
  }
  // Only bridge intervals within this observed user turn. In particular, a
  // result and the next model request need not have identical timestamps.
  trace.sort((a, b) => a.start - b.start);
  const message = nativeMessageTime(row);
  const start = Math.min(
    message ? Date.parse(message) : Infinity,
    trace[0]?.start ?? Infinity,
  );
  if ((live || finished) && start < at && at <= now) {
    const turn: Span = {
      ...identity,
      start,
      end: at,
      kind: "other",
      label: "Agent 处理",
    };
    trace.push(...uncovered(turn, trace));
  }
  return trace;
}

// Subtract sorted intervals without collapsing parallel tools or requests.
function uncovered(span: Span, occupied: Span[]): Span[] {
  const pieces: Span[] = [];
  let at = span.start;
  for (const item of occupied) {
    if (item.start >= (span.end ?? Infinity)) break;
    if ((item.end ?? Infinity) <= at) continue;
    if (at < item.start) pieces.push({ ...span, start: at, end: item.start });
    at = item.end ?? Infinity;
    if (at >= (span.end ?? Infinity)) return pieces;
  }
  pieces.push({ ...span, start: at });
  return pieces;
}

export function collectSpans(
  overview: Pick<Overview, "gatewayActivities" | "nativeActivities">,
  reported: PublishedActivityRow[],
  {
    scope,
    filter,
    now,
    products,
    names,
  }: {
    scope: OverviewLinkScope;
    filter: string;
    now: number;
    products: readonly AgentProduct[];
    names: Record<string, string>;
  },
) {
  const selected = (key: string) =>
    filter === "all" ||
    (filter === "unknown" ? key.endsWith("-unknown") : filter === key);
  const spans: Span[] = [];
  const requests = new Map<string, Span[]>();
  // A gateway request can cover every native span. Keep the session name
  // independently of which source provides the visible bars.
  const titles = new Map<string, string>();
  const latest = latestNativeBySession(overview.nativeActivities);
  const native = overview.nativeActivities.map((row) => {
    const key = recordAgentKey(row, products);
    // A shared native session can move between clients. Product attribution
    // controls filtering and labels, never the session's identity.
    const lane = JSON.stringify([row.agentId, row.sessionId, null]);
    const title = row.title?.trim();
    if (title && !titles.has(lane)) titles.set(lane, title);
    return { row, key, lane };
  });
  if (scope !== "native") {
    const unique = new Map(
      overview.gatewayActivities.map((r) => [r.request.id, r]),
    );
    // A successful tool proposal can outlive its HTTP request. When no
    // native trace covers it, use the next request in that exact turn as
    // the boundary. A different user turn does not prove a continuous wait.
    const following = new Map<string, GatewayActivity["request"]>();
    const newestFirst = [...unique.values()].sort(
      (a, b) =>
        Date.parse(b.request.startedAt) - Date.parse(a.request.startedAt),
    );
    for (const row of newestFirst) {
      const r = row.request;
      const key = recordAgentKey(r, products);
      const next = r.sessionId ? following.get(r.sessionId) : undefined;
      if (r.sessionId) following.set(r.sessionId, r);
      if (!selected(key)) continue;
      const lane = JSON.stringify([
        r.agentId,
        r.sessionId ?? null,
        r.sessionId ? null : r.id,
      ]);
      const identity: Identity = {
        lane,
        agent: names[key] ?? key,
        sessionTitle:
          titles.get(lane) ||
          row.userInput?.text.trim() ||
          (r.sessionId
            ? `会话 · ${r.sessionId.slice(-8)}`
            : `模型请求 · ${r.id.slice(0, 8)}`),
        model: r.model,
        session: r.sessionId,
        task:
          row.userInput?.text || r.client?.name || r.provider || "未关联任务",
        source: "网关",
      };
      const trace = gatewaySpans(row, identity);
      spans.push(...trace);
      if (r.sessionId) {
        const list = requests.get(lane) ?? [];
        list.push(...trace);
        requests.set(lane, list);
        const nativeRow = latest.get(r.sessionId);
        const start = trace.at(-1)?.end;
        if (
          start == null ||
          row.stale ||
          r.status !== "success" ||
          r.timingIssue ||
          !row.toolNames?.length ||
          (nativeRow && scope !== "gateway")
        )
          continue;
        const end = next ? Date.parse(next.startedAt) : null;
        if (
          next &&
          (!r.activityMessage ||
            r.activityMessage.id !== next.activityMessage?.id)
        )
          continue;
        if (!next && nativeRow && !isNativeActive(nativeRow, now)) continue;
        if (end === null || end > start)
          spans.push({
            ...identity,
            start,
            end,
            kind: "pending",
            label: row.toolNames.join("、"),
          });
      }
    }
    for (const list of requests.values())
      list.sort((a, b) => a.start - b.start);
  }
  if (scope !== "gateway") {
    for (const { row, key, lane } of native) {
      if (!selected(key)) continue;
      const trace = nativeSpans(
        row,
        {
          lane,
          agent: names[key] ?? key,
          sessionTitle: titles.get(lane) || row.userInput?.text.trim(),
          model: row.model,
          session: row.sessionId,
          task: row.userInput?.text || row.title,
          source: "原生会话",
        },
        now,
        latest.get(row.sessionId) === row,
      );
      for (const span of trace) {
        if (span.kind === "model" || span.kind === "other")
          spans.push(...uncovered(span, requests.get(lane) ?? []));
        else spans.push(span);
      }
    }
  }
  if (scope === "all") {
    for (const row of reported) {
      const e = row.event;
      const eventAt = Date.parse(row.time);
      if (
        !selected(row.agentKey ?? "source-unknown") ||
        !Number.isFinite(eventAt)
      )
        continue;
      const history =
        e.state === "historical" && e.historicalDurationMs != null;
      if (!history && (!row.active || !Object.hasOwn(phases, e.phase)))
        continue;
      // A source-reported message duration does not identify individual tool boundaries.
      const [kind, label] = history ? phases.running : phases[e.phase];
      spans.push({
        lane: JSON.stringify([
          "source",
          e.sourceId,
          row.sessionId,
          row.sessionId ? null : row.id,
        ]),
        agent: row.agentName,
        sessionTitle: row.title,
        model: row.model,
        session: row.sessionId,
        task: row.title,
        source: row.source,
        start: history ? eventAt - Number(e.historicalDurationMs) : eventAt,
        end: history ? eventAt : null,
        kind,
        label: kind === "tool" ? e.toolNames.join("、") || label : label,
      });
    }
  }
  return spans.filter(
    (s) =>
      Number.isFinite(s.start) &&
      s.start <= now &&
      (s.end === null ||
        (Number.isFinite(s.end) &&
          s.end >= s.start &&
          s.end >= now - historyMs)),
  );
}

export function activeAt(span: Span, cursor: number) {
  return span.start <= cursor && (span.end === null || span.end > cursor);
}

// One color per session. Keep an approval visible even when a sibling tool
// continues running. The lane itself still shows every simultaneous activity.
const priority = (
  ["approval", "tool", "pending", "model", "response", "other"] as const
).map((kind) => series.indexOf(kind));

export function layoutTimeline(spans: Span[], end: number) {
  const start = end - windowMs;
  const grouped = new Map<string, Span[]>();
  type Edge = { lane: string | null; kind: number; delta: number };
  const edges = new Map<number, Edge[]>();
  function edge(t: number, span: Span, delta: number) {
    const changes = edges.get(t) ?? [];
    changes.push({
      lane: span.session ? span.lane : null,
      kind: series.indexOf(span.kind),
      delta,
    });
    edges.set(t, changes);
  }
  for (const span of spans) {
    if (span.start > end || (span.end !== null && span.end < start)) continue;
    const list = grouped.get(span.lane) ?? [];
    list.push(span);
    grouped.set(span.lane, list);
    edge(Math.max(span.start, start), span, 1);
    if (span.end != null && span.end <= end) edge(span.end, span, -1);
  }
  // Apply all starts and ends at a timestamp before sampling the peak.
  // Unlinked requests remain inspectable but cannot establish a session.
  const active = new Map<string, number[]>();
  const counts = series.map(() => 0);
  let activities = 0;
  let unlinked = 0;
  let peak = 0;
  const steps = [...edges]
    .sort(([a], [b]) => a - b)
    .map(([at, changes]) => {
      for (const { lane, kind, delta } of changes) {
        activities += delta;
        if (lane === null) {
          unlinked += delta;
          continue;
        }
        const phases = active.get(lane) ?? series.map(() => 0);
        const before = priority.find((i) => phases[i] > 0);
        phases[kind] += delta;
        const after = priority.find((i) => phases[i] > 0);
        if (before !== undefined) counts[before]--;
        if (after !== undefined) counts[after]++;
        active.set(lane, phases);
      }
      let total = 0;
      const heights = counts.map((n) => (total += n));
      peak = Math.max(peak, total);
      return { at, heights, activities, unlinked };
    });
  const lanes = [...grouped]
    .map(([id, items]) => {
      items.sort((a, b) => a.start - b.start);
      const ends: number[] = [];
      const bars = items.map((span) => {
        let track = ends.findIndex((time) => time <= span.start);
        if (track === -1) track = ends.length;
        ends[track] = span.end ?? Infinity;
        return { span, track };
      });
      const title =
        items.findLast((s) => s.sessionTitle)?.sessionTitle || "未命名会话";
      return {
        id,
        title,
        items,
        bars,
        tracks: ends.length,
        last: Math.max(...ends),
      };
    })
    .sort((a, b) => b.last - a.last || a.id.localeCompare(b.id));
  return { steps, peak, lanes, start, end };
}

export function timelineAt(
  timeline: ReturnType<typeof layoutTimeline>,
  cursor: number,
) {
  const step = timeline.steps.findLast(({ at }) => at <= cursor);
  const heights = step?.heights ?? series.map(() => 0);
  return {
    sessions: heights.at(-1) ?? 0,
    counts: heights.map((n, i) => n - (heights[i - 1] ?? 0)),
    activities: step?.activities ?? 0,
    unlinked: step?.unlinked ?? 0,
  };
}
