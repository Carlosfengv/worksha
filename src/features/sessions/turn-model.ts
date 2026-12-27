import type {
  AgentMessageTraceData,
  AgentMessageTraceKind,
  AgentMessageTraceSpan,
  AgentMessageTraceStatus,
} from "@/components/blocks/agent-message-trace-01";
import type { ConversationEvent } from "./types";
import { isConversationCall } from "./components/conversation-entry";

// The user may explicitly copy this editable excerpt, never a tool trace or reasoning event.
export function handoffExcerpt(items: ConversationEvent[]) {
  const lines: string[] = [];
  let remaining = 12_000;
  for (let i = items.length - 1; i >= 0 && lines.length < 4; i--) {
    const item = items[i];
    if (
      !item.text?.trim() ||
      item.truncated ||
      item.failure ||
      !(
        (item.role === "user" && item.kind === "message") ||
        (item.role === "assistant" &&
          (item.kind === "message" || item.kind === "model"))
      )
    )
      continue;
    const line =
      (item.role === "user" ? "用户" : "助手") + "\n" + item.text.trim();
    remaining -= new TextEncoder().encode(line).length;
    if (remaining < 0) break;
    lines.unshift(line);
  }
  return lines.length
    ? "以下是原会话摘录，仅供参考。\n\n" +
        lines.join("\n\n") +
        "\n\n我的新问题\n"
    : "";
}

export type TurnTimingMode = "measured" | "sequential";

export interface TurnSpan {
  id: string;
  eventId: string;
  label: string;
  kind: ConversationEvent["kind"];
  status: string;
  failed: boolean;
  startSec: number;
  endSec: number;
  durationMs: number | null;
  model: string | null;
  server: string | null;
  tokens: number | null;
  inputPreview: string | null;
  outputPreview: string | null;
  failureMessage: string | null;
}

export interface TurnLane {
  id: string;
  name: string;
  subtitle: string;
  colorVar: string;
  spans: TurnSpan[];
}

export interface SessionTurnSummary {
  turnId: string;
  index: number;
  shortTitle: string;
  userPrompt: string | null;
  startedAt: string | null;
  events: ConversationEvent[];
  calls: ConversationEvent[];
  hasError: boolean;
  timingMode: TurnTimingMode;
  totalSec: number;
  models: string[];
  inputTokens: number;
  cachedTokens: number;
  outputTokens: number;
  totalTokens: number;
  hasUsage: boolean;
  lanes: TurnLane[];
  spans: TurnSpan[];
  traceData: AgentMessageTraceData;
}

const LANE_COLORS = [
  "var(--chart-1)",
  "var(--chart-2)",
  "var(--chart-3)",
  "var(--chart-4)",
  "var(--chart-5)",
] as const;

function parseMs(value: string | null): number | null {
  if (!value) return null;
  const parsed = Date.parse(value);
  return Number.isFinite(parsed) ? parsed : null;
}

function summarizePrompt(text: string | null, index: number): string {
  const clean = text?.replace(/\s+/g, " ").trim();
  if (!clean) return `轮次 #${index}`;
  return clean.length > 26 ? `${clean.slice(0, 26)}…` : clean;
}

function isInjectedContextText(text: string): boolean {
  const trimmed = text.trimStart();
  return (
    trimmed.startsWith("# AGENTS.md") ||
    trimmed.startsWith("<environment_context>") ||
    trimmed.startsWith("<INSTRUCTIONS>") ||
    trimmed.startsWith("<permissions instructions>")
  );
}

function pickTurnUserMessage(
  turnEvents: readonly ConversationEvent[],
): ConversationEvent | undefined {
  return (
    turnEvents.find(
      (item) =>
        item.kind === "message" &&
        item.role === "user" &&
        Boolean(item.text?.trim()) &&
        !isInjectedContextText(item.text ?? ""),
    ) ??
    turnEvents.find(
      (item) =>
        item.kind === "message" &&
        item.role === "user" &&
        Boolean(item.text?.trim()),
    ) ??
    turnEvents.find(
      (item) =>
        item.kind !== "event" &&
        item.role === "user" &&
        Boolean(item.text?.trim()) &&
        !isInjectedContextText(item.text ?? ""),
    )
  );
}

function isFailedEvent(event: ConversationEvent): boolean {
  return (
    event.failure !== null ||
    event.status === "error" ||
    event.status === "failed"
  );
}

function toTraceKind(kind: ConversationEvent["kind"]): AgentMessageTraceKind {
  if (kind === "model") return "chat";
  if (kind === "tool" || kind === "mcp" || kind === "skill") return "tool";
  return "agent";
}

function toTraceStatus(event: ConversationEvent): AgentMessageTraceStatus {
  if (isFailedEvent(event)) return "error";
  const normalized = event.status.toLowerCase();
  if (
    normalized === "running" ||
    normalized === "in_progress" ||
    normalized === "pending"
  ) {
    return "running";
  }
  if (normalized === "cancelled" || normalized === "canceled") {
    return "cancelled";
  }
  return "success";
}

function traceOperationLabel(
  call: ConversationEvent,
  stepIndex: number,
  timingMode: TurnTimingMode,
): string {
  const base =
    call.kind === "model"
      ? call.provider
        ? `模型推理 · ${call.provider}`
        : "模型推理"
      : call.kind === "mcp"
        ? `MCP · ${call.server ?? "Server"}`
        : call.kind === "skill"
          ? "Skill"
          : call.kind === "tool"
            ? "本机工具"
            : "诊断事件";
  return timingMode === "sequential" ? `#${stepIndex} · ${base}` : base;
}

function laneDescriptor(event: ConversationEvent): {
  id: string;
  name: string;
  subtitle: string;
} {
  if (event.kind === "model") {
    return {
      id: "lane:model",
      name: "模型推理",
      subtitle: event.model ?? "Model",
    };
  }
  if (event.kind === "mcp") {
    const server = event.server ?? "MCP";
    return {
      id: `lane:mcp:${server}`,
      name: server,
      subtitle: "MCP Server",
    };
  }
  if (event.kind === "skill") {
    return {
      id: "lane:skill",
      name: "Skill",
      subtitle: "扩展技能",
    };
  }
  if (event.kind === "tool") {
    return {
      id: "lane:tool",
      name: "本机工具",
      subtitle: "Local Tool",
    };
  }
  return {
    id: "lane:other",
    name: "诊断与事件",
    subtitle: event.kind,
  };
}

export function buildSessionTurns(
  events: readonly ConversationEvent[],
): SessionTurnSummary[] {
  if (events.length === 0) return [];

  const buckets = new Map<string, ConversationEvent[]>();
  const order: string[] = [];

  for (const event of events) {
    const key = event.turnId || `single:${event.id}`;
    let list = buckets.get(key);
    if (!list) {
      list = [];
      buckets.set(key, list);
      order.push(key);
    }
    list.push(event);
  }

  return order.map((turnId, idx) => {
    const turnEvents = buckets.get(turnId) ?? [];
    const userMessage = pickTurnUserMessage(turnEvents);
    const calls = turnEvents.filter(isConversationCall);
    const models = [
      ...new Set(
        turnEvents
          .map((item) => item.model)
          .filter((model): model is string => Boolean(model)),
      ),
    ];

    let inputTokens = 0;
    let cachedTokens = 0;
    let outputTokens = 0;
    let totalTokens = 0;
    let hasUsage = false;

    for (const item of turnEvents) {
      if (!item.usage) continue;
      const rawIn = item.usage.inputTokens ?? 0;
      const cached = item.usage.cachedInputTokens ?? 0;
      const out = item.usage.outputTokens ?? 0;
      const tot = item.usage.totalTokens ?? rawIn + out;
      if (tot > 0 || rawIn > 0 || out > 0) {
        inputTokens += Math.max(0, rawIn - cached);
        cachedTokens += cached;
        outputTokens += out;
        totalTokens += tot;
        hasUsage = true;
      }
    }

    const timedCalls = calls
      .map((call) => {
        const start = parseMs(call.timestamp);
        const endFromField = parseMs(call.endTime);
        const dur =
          call.durationMs != null && Number.isFinite(call.durationMs)
            ? Math.max(0, call.durationMs)
            : start != null && endFromField != null && endFromField >= start
              ? endFromField - start
              : null;
        return { call, start, dur };
      })
      .filter((entry) => entry.start != null && entry.dur != null);

    const timingMode: TurnTimingMode =
      calls.length > 0 && timedCalls.length === calls.length
        ? "measured"
        : "sequential";

    const originMs =
      timingMode === "measured"
        ? Math.min(...timedCalls.map((entry) => entry.start!))
        : 0;

    const laneMap = new Map<string, TurnLane>();
    const laneOrder: string[] = [];
    const orderedSpans: TurnSpan[] = [];

    calls.forEach((call, callIdx) => {
      const desc = laneDescriptor(call);
      let lane = laneMap.get(desc.id);
      if (!lane) {
        lane = {
          id: desc.id,
          name: desc.name,
          subtitle: desc.subtitle,
          colorVar: LANE_COLORS[laneOrder.length % LANE_COLORS.length],
          spans: [],
        };
        laneMap.set(desc.id, lane);
        laneOrder.push(desc.id);
      }

      let startSec = callIdx;
      let endSec = callIdx + 1;
      if (timingMode === "measured") {
        const start = parseMs(call.timestamp) ?? originMs;
        const endFromField = parseMs(call.endTime);
        const durMs =
          call.durationMs != null && Number.isFinite(call.durationMs)
            ? Math.max(50, call.durationMs)
            : endFromField != null && endFromField > start
              ? endFromField - start
              : 100;
        startSec = Math.max(0, (start - originMs) / 1000);
        endSec = startSec + durMs / 1000;
      }

      const span: TurnSpan = {
        id: `span:${call.id}`,
        eventId: call.id,
        label: call.name,
        kind: call.kind,
        status: call.status,
        failed: isFailedEvent(call),
        startSec,
        endSec,
        durationMs: call.durationMs,
        model: call.model,
        server: call.server,
        tokens: call.usage?.totalTokens ?? null,
        inputPreview: call.input?.slice(0, 260) ?? null,
        outputPreview: call.output?.slice(0, 260) ?? null,
        failureMessage: call.failure?.message ?? null,
      };
      lane.spans.push(span);
      orderedSpans.push(span);
    });

    const lanes = laneOrder.map((laneId) => laneMap.get(laneId)!);
    const maxEndSec = lanes.reduce(
      (max, lane) =>
        lane.spans.reduce((inner, span) => Math.max(inner, span.endSec), max),
      0,
    );
    const totalSec =
      timingMode === "measured"
        ? Math.max(0.5, Number(maxEndSec.toFixed(2)))
        : Math.max(1, calls.length);

    const shortTitle = summarizePrompt(userMessage?.text ?? null, idx + 1);
    const hasError = turnEvents.some(isFailedEvent);
    const traceSpans: AgentMessageTraceSpan[] = [];

    if (calls.length > 0) {
      const rootId = `turn-root:${turnId}`;
      const hasRunning = calls.some(
        (call) => toTraceStatus(call) === "running",
      );
      traceSpans.push({
        id: rootId,
        parentId: null,
        kind: "agent",
        name: shortTitle,
        operation:
          timingMode === "sequential"
            ? `本轮汇总 · ${calls.length} 步`
            : `本轮汇总 · ${calls.length} 次调用`,
        startOffsetMs: 0,
        durationMs: Math.max(1, Math.round(totalSec * 1000)),
        status: hasRunning ? "running" : "success",
      });

      let activeModelSpanId: string | null = null;
      calls.forEach((call, callIdx) => {
        const spanMeta = orderedSpans[callIdx];
        const traceKind = toTraceKind(call.kind);
        const startOffsetMs = Math.max(0, Math.round(spanMeta.startSec * 1000));
        const durationMs = Math.max(
          1,
          Math.round((spanMeta.endSec - spanMeta.startSec) * 1000),
        );
        const parentId =
          call.kind === "model" ? rootId : (activeModelSpanId ?? rootId);
        const spanName =
          call.kind === "model" ? (call.model ?? call.name) : call.name;

        traceSpans.push({
          id: spanMeta.id,
          parentId,
          kind: traceKind,
          name: spanName,
          operation: traceOperationLabel(call, callIdx + 1, timingMode),
          model: call.model ?? undefined,
          provider: call.provider ?? undefined,
          toolName:
            call.kind === "tool" || call.kind === "mcp" || call.kind === "skill"
              ? call.name
              : undefined,
          startOffsetMs,
          durationMs,
          status: toTraceStatus(call),
          input: call.input ?? undefined,
          output: call.output ?? undefined,
          error: call.failure
            ? {
                message: call.failure.message ?? call.failure.category,
                code: call.failure.code ?? undefined,
              }
            : undefined,
          usage: call.usage
            ? {
                inputTokens: call.usage.inputTokens ?? undefined,
                outputTokens: call.usage.outputTokens ?? undefined,
              }
            : undefined,
        });

        if (call.kind === "model") {
          activeModelSpanId = spanMeta.id;
        }
      });
    }

    const traceData: AgentMessageTraceData = {
      id: `turn-trace:${turnId}`,
      messageId: userMessage?.id,
      startedAt:
        userMessage?.timestamp ?? turnEvents[0]?.timestamp ?? undefined,
      spans: traceSpans,
    };

    return {
      turnId,
      index: idx + 1,
      shortTitle,
      userPrompt: userMessage?.text ?? null,
      startedAt: userMessage?.timestamp ?? turnEvents[0]?.timestamp ?? null,
      events: turnEvents,
      calls,
      hasError,
      timingMode,
      totalSec,
      models,
      inputTokens,
      cachedTokens,
      outputTokens,
      totalTokens,
      hasUsage,
      lanes,
      spans: orderedSpans,
      traceData,
    };
  });
}

export function sliceTurnTraceForPlayhead(
  turn: SessionTurnSummary,
  playheadSec: number,
  isScrubbing: boolean,
): { data: AgentMessageTraceData; nowOffsetMs?: number } {
  if (!isScrubbing || playheadSec >= turn.totalSec - 0.01) {
    return { data: turn.traceData };
  }
  const nowOffsetMs = Math.max(0, Math.round(playheadSec * 1000));
  const spans = turn.traceData.spans
    .filter(
      (span) => span.parentId === null || span.startOffsetMs <= nowOffsetMs,
    )
    .map((span) => {
      if (span.parentId === null) {
        return {
          ...span,
          status: "running" as const,
          durationMs: undefined,
        };
      }
      const endMs = span.startOffsetMs + (span.durationMs ?? 0);
      if (endMs <= nowOffsetMs) return span;
      return {
        ...span,
        status: "running" as const,
        durationMs: undefined,
      };
    });
  return {
    data: {
      ...turn.traceData,
      spans,
    },
    nowOffsetMs,
  };
}
