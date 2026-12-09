import { useEffect, useMemo, useState } from "react";
import {
  AgentMessageTraceTimeline,
  type AgentMessageTraceLabels,
} from "@/components/blocks/agent-message-trace-01";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { SegmentedBar } from "@/components/ui/chart-primitives";
import { TabItem, Tabs, TabsList } from "@/components/ui/tabs";
import { useIcon } from "@/lib/icon-context";
import { compactNumber } from "@/shared/lib/format";
import { number } from "../display";
import {
  sliceTurnTraceForPlayhead,
  type SessionTurnSummary,
} from "../turn-model";

const TRACE_BASE_LABELS: Partial<AgentMessageTraceLabels> = {
  spanColumn: "调用步骤",
  expandAll: "全部展开",
  collapseAll: "全部折叠",
  chat: "模型推理",
  agent: "轮次汇总",
  tool: "工具与 MCP",
  running: "执行中",
  success: "已完成",
  error: "失败",
  cancelled: "已取消",
  loading: "正在加载调用轨迹",
  empty: "本轮未记录模型子调用或工具/MCP 轨迹。",
  noMatchingSpans: "当前筛选条件下无匹配调用。",
};

function formatDuration(ms: number | null): string {
  if (ms == null || !Number.isFinite(ms)) return "耗时未知";
  if (ms < 1000) return `${Math.round(ms)} ms`;
  return `${(ms / 1000).toFixed(1)}s`;
}

export function TurnSwitcherStrip({
  turns,
  selectedTurnId,
  onSelect,
}: {
  turns: readonly SessionTurnSummary[];
  selectedTurnId: string | null;
  onSelect: (turnId: string | null) => void;
}) {
  if (turns.length === 0) return null;

  return (
    <div
      role="navigation"
      aria-label="会话轮次切换"
      className="flex shrink-0 items-center gap-1.5 overflow-x-auto border-b border-border bg-card px-4 py-2"
    >
      <button
        type="button"
        onClick={() => onSelect(null)}
        aria-pressed={selectedTurnId === null}
        className={`inline-flex h-7 shrink-0 items-center gap-1.5 rounded-md border px-2.5 text-label transition-colors ${
          selectedTurnId === null
            ? "border-border bg-active font-medium text-fg-default"
            : "border-border-subtle bg-surface-raised text-fg-muted hover:bg-hover hover:text-fg-default"
        }`}
      >
        <span>全部轮次</span>
        <span className="rounded bg-surface-base px-1 font-mono text-label text-fg-subtle tabular-nums">
          {turns.length}
        </span>
      </button>

      <span
        aria-hidden="true"
        className="mx-0.5 h-4 w-px shrink-0 bg-border-subtle"
      />

      {turns.map((turn) => {
        const active = selectedTurnId === turn.turnId;
        return (
          <button
            key={turn.turnId}
            type="button"
            onClick={() => onSelect(turn.turnId)}
            aria-pressed={active}
            title={turn.userPrompt ?? turn.shortTitle}
            className={`inline-flex h-7 shrink-0 items-center gap-1.5 rounded-md border px-2.5 text-label transition-colors ${
              active
                ? "border-info-border bg-info-surface font-medium text-fg-default"
                : "border-border-subtle bg-surface-raised text-fg-muted hover:bg-hover hover:text-fg-default"
            }`}
          >
            <span
              className={`rounded px-1 font-mono text-label tabular-nums ${
                active
                  ? "bg-info-strong text-fg-on-info-strong"
                  : "bg-surface-base text-fg-subtle"
              }`}
            >
              #{turn.index}
            </span>
            <span className="max-w-44 truncate">{turn.shortTitle}</span>
            {turn.timingMode === "measured" && (
              <span className="font-mono text-label text-fg-subtle tabular-nums">
                {turn.totalSec.toFixed(1)}s
              </span>
            )}
            {turn.hasError && (
              <span
                aria-label="含异常或重试"
                className="size-1.5 rounded-full bg-warning-strong"
              />
            )}
          </button>
        );
      })}
    </div>
  );
}

export function TurnReplayPanel({
  turn,
  turnCount,
  onStepTurn,
  onJumpToEvent,
}: {
  turn: SessionTurnSummary;
  turnCount: number;
  onStepTurn?: (delta: -1 | 1) => void;
  onJumpToEvent?: (eventId: string) => void;
}) {
  const Play = useIcon("play");
  const Pause = useIcon("pause");
  const Reset = useIcon("rotate-ccw");
  const Close = useIcon("x");
  const [playSpeed, setPlaySpeed] = useState<number>(1);
  const [playing, setPlaying] = useState(false);
  const [playhead, setPlayhead] = useState(turn.totalSec);
  const [selectedSpanId, setSelectedSpanId] = useState<string | null>(null);

  useEffect(() => {
    setPlaying(false);
    setPlayhead(turn.totalSec);
    setSelectedSpanId(null);
  }, [turn.turnId, turn.totalSec]);

  useEffect(() => {
    if (!playing) return;
    const step =
      turn.timingMode === "measured"
        ? Math.max(0.05, (turn.totalSec / 80) * playSpeed)
        : 0.25 * playSpeed;
    const timer = window.setInterval(() => {
      setPlayhead((current) => {
        const next = Math.min(
          turn.totalSec,
          Number((current + step).toFixed(2)),
        );
        if (next >= turn.totalSec) {
          setPlaying(false);
        }
        return next;
      });
    }, 60);
    return () => window.clearInterval(timer);
  }, [playing, playSpeed, turn.timingMode, turn.totalSec]);

  const isScrubbing = playing || playhead < turn.totalSec - 0.01;
  const traceView = useMemo(
    () => sliceTurnTraceForPlayhead(turn, playhead, isScrubbing),
    [turn, playhead, isScrubbing],
  );

  const traceLabels = useMemo<Partial<AgentMessageTraceLabels>>(
    () => ({
      ...TRACE_BASE_LABELS,
      ariaLabel: `轮次 #${turn.index} 调用瀑布图`,
      operationColumn:
        turn.timingMode === "measured" ? "类型 / 来源" : "顺序 / 来源",
    }),
    [turn.index, turn.timingMode],
  );

  const selectedSpan = useMemo(
    () => turn.spans.find((span) => span.id === selectedSpanId) ?? null,
    [turn.spans, selectedSpanId],
  );

  const togglePlay = () => {
    if (playing) {
      setPlaying(false);
      return;
    }
    if (playhead >= turn.totalSec - 0.05) {
      setPlayhead(0);
    }
    setSelectedSpanId(null);
    setPlaying(true);
  };

  return (
    <section
      aria-label={`轮次 #${turn.index} 执行回放`}
      className="space-y-3 rounded-xl border border-border bg-card p-3.5"
    >
      {/* Prompt & Turn Stepping Bar */}
      <div className="flex flex-wrap items-start justify-between gap-3 border-b border-border-subtle pb-3">
        <div className="min-w-0 flex-1 space-y-1">
          <div className="flex flex-wrap items-center gap-1.5">
            <Badge size="sm" status="info">
              Turn #{turn.index} / {turnCount}
            </Badge>
            <Badge
              size="sm"
              status={turn.timingMode === "measured" ? "success" : "neutral"}
            >
              {turn.timingMode === "measured"
                ? `实测时间轴 · ${turn.totalSec.toFixed(1)}s`
                : "原生历史 · 按步骤顺序（未采集毫秒耗时，每步 1s 占位）"}
            </Badge>
            {isScrubbing && (
              <Badge size="sm" status="info">
                {turn.timingMode === "measured"
                  ? `回放 ${playhead.toFixed(1)}s / ${turn.totalSec.toFixed(1)}s`
                  : `回放 #${Math.min(turn.calls.length, Math.max(1, Math.ceil(playhead)))} / ${turn.calls.length}`}
              </Badge>
            )}
            {turn.hasError && (
              <Badge size="sm" status="warning">
                含失败或重试
              </Badge>
            )}
          </div>
          {turn.userPrompt && (
            <p className="line-clamp-2 text-body text-fg-default">
              {turn.userPrompt}
            </p>
          )}
        </div>

        <div className="flex shrink-0 flex-wrap items-center gap-1.5">
          {onStepTurn && turnCount > 1 && (
            <div className="inline-flex items-center gap-1">
              <Button
                variant="tertiary"
                size="xs"
                disabled={turn.index <= 1}
                onClick={() => onStepTurn(-1)}
              >
                ‹ 上一轮
              </Button>
              <Button
                variant="tertiary"
                size="xs"
                disabled={turn.index >= turnCount}
                onClick={() => onStepTurn(1)}
              >
                下一轮 ›
              </Button>
            </div>
          )}
          {turn.calls.length > 0 && (
            <>
              <Button
                variant="secondary"
                size="xs"
                leadingIcon={playing ? Pause : Play}
                onClick={togglePlay}
              >
                {playing ? "暂停" : "回放"}
              </Button>
              <Button
                variant="ghost"
                size="xs"
                iconOnly
                aria-label="重置回放位置"
                onClick={() => {
                  setPlaying(false);
                  setPlayhead(turn.totalSec);
                  setSelectedSpanId(null);
                }}
              >
                <Reset size={13} aria-hidden="true" />
              </Button>
              <Tabs
                value={String(playSpeed)}
                onValueChange={(value) => setPlaySpeed(Number(value))}
                variant="segment"
                color="default"
              >
                <TabsList aria-label="回放倍速">
                  <TabItem value="0.5" label="0.5x" />
                  <TabItem value="1" label="1x" />
                  <TabItem value="2" label="2x" />
                </TabsList>
              </Tabs>
            </>
          )}
        </div>
      </div>

      {/* Official Zeron UI Agent Message Trace Waterfall */}
      {turn.calls.length > 0 ? (
        <AgentMessageTraceTimeline
          key={turn.turnId}
          className="h-auto"
          data={traceView.data}
          defaultExpandedDepth={2}
          labels={traceLabels}
          locale="zh-CN"
          maxHeight={340}
          nowOffsetMs={traceView.nowOffsetMs}
          onSelectedSpanIdChange={setSelectedSpanId}
          selectedSpanId={selectedSpanId}
        />
      ) : (
        <p className="rounded-lg border border-border-subtle bg-surface-base px-3 py-2 text-label text-fg-muted">
          本轮为纯文本对话，未记录模型子调用或工具/MCP 轨迹。
        </p>
      )}

      {/* Selected Span Inline Inspector */}
      {selectedSpan && (
        <div className="space-y-2 rounded-lg border border-border bg-surface-floating p-3 shadow-raised">
          <div className="flex items-start justify-between gap-2">
            <div className="min-w-0">
              <div className="flex flex-wrap items-center gap-1.5">
                <strong className="truncate text-body font-medium text-fg-default">
                  {selectedSpan.label}
                </strong>
                <Badge
                  size="sm"
                  status={selectedSpan.failed ? "danger" : "neutral"}
                >
                  {selectedSpan.kind} · {selectedSpan.status}
                </Badge>
              </div>
              <p className="mt-0.5 font-mono text-label text-fg-subtle tabular-nums">
                {formatDuration(selectedSpan.durationMs)}
                {selectedSpan.model ? ` · ${selectedSpan.model}` : ""}
                {selectedSpan.server ? ` · MCP ${selectedSpan.server}` : ""}
                {selectedSpan.tokens != null
                  ? ` · ${number(selectedSpan.tokens)} tok`
                  : ""}
              </p>
            </div>
            <div className="flex shrink-0 items-center gap-1">
              {onJumpToEvent && (
                <Button
                  variant="tertiary"
                  size="xs"
                  onClick={() => onJumpToEvent(selectedSpan.eventId)}
                >
                  定位到明细
                </Button>
              )}
              <Button
                variant="ghost"
                size="xs"
                iconOnly
                aria-label="关闭调用详情"
                onClick={() => setSelectedSpanId(null)}
              >
                <Close size={13} aria-hidden="true" />
              </Button>
            </div>
          </div>
          {selectedSpan.failureMessage && (
            <p className="rounded border border-danger-border bg-danger-surface px-2.5 py-1.5 font-mono text-label text-fg-danger">
              {selectedSpan.failureMessage}
            </p>
          )}
          {selectedSpan.inputPreview && (
            <pre className="max-h-24 overflow-auto rounded border border-border-subtle bg-surface-base p-2 font-mono text-label whitespace-pre-wrap text-fg-muted">
              {selectedSpan.inputPreview}
            </pre>
          )}
          {selectedSpan.outputPreview && (
            <pre className="max-h-24 overflow-auto rounded border border-border-subtle bg-surface-base p-2 font-mono text-label whitespace-pre-wrap text-fg-muted">
              {selectedSpan.outputPreview}
            </pre>
          )}
        </div>
      )}

      {/* Per-Turn Telemetry Footer */}
      <div className="flex flex-wrap items-center justify-between gap-3 pt-1 text-label text-fg-muted">
        <div className="flex flex-wrap items-center gap-x-4 gap-y-1 font-mono tabular-nums">
          <span>{turn.calls.length} 次子调用</span>
          {turn.models.length > 0 && (
            <span className="truncate">{turn.models.join(" / ")}</span>
          )}
          {turn.hasUsage && (
            <span>本轮 Token {compactNumber(turn.totalTokens)}</span>
          )}
        </div>
        {turn.hasUsage && (
          <div className="flex min-w-44 items-center gap-2">
            <SegmentedBar
              mode="distribution"
              className="h-1.5 flex-1"
              total={turn.totalTokens}
              valueText={`入 ${compactNumber(turn.inputTokens)} · 缓 ${compactNumber(turn.cachedTokens)} · 出 ${compactNumber(turn.outputTokens)}`}
              segments={[
                {
                  id: "in",
                  label: "输入",
                  value: turn.inputTokens,
                  color: "var(--chart-1)",
                },
                {
                  id: "cache",
                  label: "缓存",
                  value: turn.cachedTokens,
                  color: "var(--chart-4)",
                },
                {
                  id: "out",
                  label: "输出",
                  value: turn.outputTokens,
                  color: "var(--chart-5)",
                },
              ]}
            />
            <span className="font-mono text-label text-fg-subtle tabular-nums">
              入 {compactNumber(turn.inputTokens)} · 缓{" "}
              {compactNumber(turn.cachedTokens)} · 出{" "}
              {compactNumber(turn.outputTokens)}
            </span>
          </div>
        )}
      </div>
    </section>
  );
}
