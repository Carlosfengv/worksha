import {
  memo,
  useLayoutEffect,
  useMemo,
  useState,
  type PointerEvent,
} from "react";
import { motion, useReducedMotion } from "motion/react";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { useIcon } from "@/lib/icon-context";
import { useAgentDirectory } from "@/shared/hooks/use-agent-directory";
import { EntityMark } from "@/shared/ui/entity-mark";
import {
  activeAt,
  categories,
  collectSpans,
  layoutTimeline,
  series,
  timelineAt,
  windowMs,
  type Span,
} from "../call-timeline";
import { phaseNames } from "../display";
import { useTimelinePlayback } from "../hooks/use-timeline-playback";
import { publishedActivityEvents } from "../published-activities";
import type { Overview, OverviewLinkScope } from "../types";
import type { useCurrentActivities } from "./current-activities";

type Timeline = ReturnType<typeof layoutTimeline>;
type Lane = Timeline["lanes"][number];
const columns =
  "grid grid-cols-[8.5rem_minmax(0,1fr)] gap-x-3 @2xl:grid-cols-[clamp(10rem,22%,15rem)_minmax(0,1fr)_9rem]";
const ticks = [0, 1, 2, 3, 4];
const clock = new Intl.DateTimeFormat("zh-CN", {
  hour: "2-digit",
  minute: "2-digit",
  second: "2-digit",
  hourCycle: "h23",
});
const pct = (ms: number) => `${(ms / windowMs) * 100}%`;
function duration(ms: number) {
  return ms < 1000
    ? `${Math.round(ms)} ms`
    : ms < windowMs
      ? `${(ms / 1000).toFixed(1)} 秒`
      : `${Math.floor(ms / windowMs)} 分 ${Math.floor((ms % windowMs) / 1000)} 秒`;
}

function PlotGrid({ cursor, start }: { cursor: number; start: number }) {
  return (
    <>
      {ticks.map((tick) => (
        <span
          key={tick}
          className="pointer-events-none absolute inset-y-0 w-px bg-border"
          style={{ left: `${tick * 25}%` }}
        />
      ))}
      <span
        className="pointer-events-none absolute inset-y-0 z-10 w-px bg-fg-brand"
        style={{ left: pct(cursor - start) }}
      />
    </>
  );
}

const LoadChart = memo(function LoadChart({
  timeline,
}: {
  timeline: Timeline;
}) {
  const { steps, peak, start } = timeline;
  const max = Math.max(peak, 1);
  return (
    <svg
      className="absolute inset-0 size-full"
      role="img"
      aria-label={`进行中会话，窗口峰值 ${peak}`}
      viewBox="0 0 1000 100"
      preserveAspectRatio="none"
    >
      {[0, 50, 100].map((y) => (
        <line
          key={y}
          x1="0"
          x2="1000"
          y1={y}
          y2={y}
          stroke="var(--border)"
          strokeDasharray={y === 100 ? undefined : "3 4"}
        />
      ))}
      {series.map((kind, i) => {
        let fill = "";
        let line = "";
        for (const [index, { at, heights }] of steps.entries()) {
          const x = ((at - start) / windowMs) * 1000;
          const right =
            (((steps[index + 1]?.at ?? timeline.end) - start) / windowMs) *
            1000;
          const low = heights[i - 1] ?? 0;
          if (heights[i] === low) continue;
          const y = 100 - (heights[i] / max) * 96;
          const edge = `M${x} ${y}H${right}`;
          fill += `${edge}V${100 - (low / max) * 96}H${x}Z`;
          line += edge;
        }
        if (!fill) return null;
        return (
          <g key={kind}>
            <path
              d={fill}
              fill={categories[kind].color}
              fillOpacity={kind === "response" ? 0.6 : 0.32}
              shapeRendering="crispEdges"
            />
            <path
              d={line}
              stroke={categories[kind].color}
              strokeWidth={1.2}
              vectorEffect="non-scaling-stroke"
            />
          </g>
        );
      })}
    </svg>
  );
});

function laneState(lane: Lane, cursor: number) {
  const active = lane.items.filter((s) => activeAt(s, cursor));
  const span =
    active.at(-1) ??
    lane.items.findLast((s) => s.start <= cursor) ??
    lane.items[0];
  const elapsed = duration(Math.min(cursor, span.end ?? cursor) - span.start);
  const status =
    active.length > 1
      ? `${active.length} 项并行`
      : active.length
        ? `${categories[span.kind].label} · ${elapsed}`
        : cursor < span.start
          ? "尚未开始"
          : span.returned
            ? "工具已返回"
            : span.outcome
              ? (phaseNames[span.outcome] ?? "请求结束")
              : "阶段结束";
  return { span, active, status };
}

const TraceBar = memo(function TraceBar({
  span,
  track,
  start,
  end,
}: {
  span: Span;
  track: number;
  start: number;
  end: number;
}) {
  const from = Math.max(start, span.start);
  const to = Math.min(end, span.end ?? end);
  const color = categories[span.kind].color;
  const waiting = ["response", "pending", "approval"].includes(span.kind);
  const tint = `color-mix(in oklab, ${color} ${span.kind === "response" ? 45 : 20}%, var(--card-background))`;
  const title = [
    span.source,
    span.agent,
    span.model,
    categories[span.kind].label,
    span.label,
    clock.format(span.start),
    duration(to - span.start),
  ]
    .filter(Boolean)
    .join(" · ");
  return (
    <span
      title={title}
      className="absolute flex h-5 min-w-px items-center justify-center overflow-hidden rounded-sm border-s-2"
      style={{
        left: pct(from - start),
        width: pct(to - from),
        top: `${track * 1.5}rem`,
        borderColor: color,
        background: waiting
          ? `repeating-linear-gradient(125deg, ${tint} 0 4px, color-mix(in oklab, ${color} 34%, var(--card-background)) 4px 6px)`
          : tint,
      }}
    >
      <span className="truncate px-1">{span.label}</span>
    </span>
  );
});

function Inspector({
  lane,
  cursor,
  close,
}: {
  lane: Lane;
  cursor: number;
  close: () => void;
}) {
  const Close = useIcon("x");
  const { span, active, status } = laneState(lane, cursor);
  const returns = lane.items.filter(
    (s) => s.returned && s.end != null && s.end <= cursor,
  ).length;
  const details = active
    .map((s) =>
      [
        s.model !== span.model && s.model,
        s.kind === "pending" || s.kind === "approval"
          ? categories[s.kind].label
          : null,
        s.label,
        active.length > 1 && duration(cursor - s.start),
      ]
        .filter(Boolean)
        .join(" "),
    )
    .join(" · ");
  return (
    <div className="mt-1 flex min-w-0 items-center gap-2 rounded-md bg-surface-raised px-2 py-1">
      <span className="shrink-0" title={`${span.agent} · ${span.source}`}>
        <EntityMark kind="agent" name={span.agent} size={16} />
      </span>
      <div className="min-w-0 flex-1">
        <p className="truncate font-medium" title={lane.title}>
          {lane.title}
          {span.task && span.task !== lane.title && (
            <span className="font-normal text-fg-muted" title={span.task}>
              {" "}
              · {span.task}
            </span>
          )}
        </p>
        <p className="break-words text-fg-muted">
          {span.model ?? "模型未知"} · {status} {details && ` · ${details}`}
          {returns > 0 && ` · 窗口内已返回 ${returns} 个工具结果`}
        </p>
      </div>
      <Button
        iconOnly
        size="xs"
        variant="ghost"
        aria-label="收起调用详情"
        onClick={close}
      >
        <Close />
      </Button>
    </div>
  );
}

function inSessionOrder(incoming: Lane[], order: string[]) {
  const remaining = new Map(incoming.map((lane) => [lane.id, lane]));
  const kept: Lane[] = [];
  for (const id of order) {
    const lane = remaining.get(id);
    if (lane) {
      kept.push(lane);
      remaining.delete(id);
    }
  }
  return [...kept, ...remaining.values()];
}

function TimelineView({
  spans,
  now,
  partial,
  order,
  onOrderChange,
}: {
  spans: Span[];
  now: number;
  partial: boolean;
  order: string[];
  onOrderChange: (ids: string[]) => void;
}) {
  const Play = useIcon("play");
  const Pause = useIcon("pause");
  const Back = useIcon("chevron-left");
  const Next = useIcon("chevron-right");
  const Latest = useIcon("skip-forward");
  const [selection, select] = useState<string | null>(null);
  const [hover, setHover] = useState<number | null>(null);
  const playback = useTimelinePlayback(spans, now);
  const { end, history, playing, seek } = playback;
  const timeline = useMemo(
    () => layoutTimeline(playback.spans, end),
    [playback.spans, end],
  );
  const { start, peak } = timeline;
  const lanes = useMemo(
    () => inSessionOrder(timeline.lanes, order),
    [timeline.lanes, order],
  );
  useLayoutEffect(() => {
    if (history || !lanes.length) return;
    if (
      lanes.length !== order.length ||
      lanes.some((l, i) => l.id !== order[i])
    )
      onOrderChange(lanes.map((lane) => lane.id));
  }, [history, lanes, order, onOrderChange]);
  const reduceMotion = useReducedMotion();
  const layoutKey = useMemo(
    () => JSON.stringify(lanes.map(({ id, tracks }) => [id, tracks])),
    [lanes],
  );
  const cursor = !playing && hover != null ? start + hover : playback.cursor;
  const { sessions, counts, activities, unlinked } = timelineAt(
    timeline,
    cursor,
  );
  const chosen = lanes.find((l) => l.id === selection);
  const scrubTime = (event: PointerEvent<HTMLDivElement>) => {
    const { left, width } = event.currentTarget.getBoundingClientRect();
    const offset = Math.max(
      0,
      Math.min(
        windowMs,
        Math.round(((event.clientX - left) / width) * windowMs),
      ),
    );
    if (
      event.type === "pointerdown" ||
      event.currentTarget.hasPointerCapture(event.pointerId)
    ) {
      if (event.type === "pointerdown")
        event.currentTarget.setPointerCapture(event.pointerId);
      setHover(null);
      seek(start + offset);
    } else if (!playing) setHover(offset);
  };
  const scrub = {
    onPointerMove: scrubTime,
    onPointerDown: scrubTime,
    onPointerLeave: () => setHover(null),
  };
  const visibleKinds = series.filter(
    (kind) =>
      kind === "model" ||
      kind === "tool" ||
      kind === "response" ||
      kind === "approval" ||
      lanes.some((l) => l.items.some((s) => s.kind === kind)),
  );
  return (
    <>
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex flex-wrap items-center gap-2">
          <h2 className="text-title font-medium">实时调用</h2>
          <Badge size="sm" variant="dot" status={history ? "info" : "success"}>
            {history ? (playing ? "回放中" : "已暂停") : "实时"}
          </Badge>
          <span className="text-fg-muted">
            {clock.format(start)} – {clock.format(end)}
            {partial && " · 部分来源"}
          </span>
        </div>
        <div className="flex items-center gap-1">
          <Button
            size="xs"
            variant="ghost"
            iconOnly
            disabled={!playback.canGoBack}
            aria-label="上一段有活动的时间"
            title="上一段有活动的时间"
            onClick={() => playback.move(true)}
          >
            <Back />
          </Button>
          <Button
            size="xs"
            variant="secondary"
            leadingIcon={playing ? Pause : Play}
            disabled={!spans.length && !history}
            onClick={playback.toggle}
          >
            {playing ? "暂停" : "3× 回放"}
          </Button>
          <Button
            size="xs"
            variant="ghost"
            iconOnly
            disabled={!history}
            aria-label="下一段有活动的时间"
            title="下一段有活动的时间"
            onClick={() => playback.move(false)}
          >
            <Next />
          </Button>
          <Button
            size="xs"
            variant="tertiary"
            leadingIcon={Latest}
            disabled={!history}
            onClick={playback.latest}
          >
            回到实时
          </Button>
        </div>
      </div>
      {!lanes.length ? (
        <div className="flex min-h-14 items-center justify-center gap-2 text-fg-muted">
          {partial
            ? "最近 60 秒未观测到可绘制的调用，部分来源不可用"
            : "最近 60 秒暂无可绘制的调用"}
          {playback.canGoBack && (
            <Button
              size="xs"
              variant="link"
              onClick={() => playback.move(true)}
            >
              查看最近调用
            </Button>
          )}
        </div>
      ) : (
        <>
          <div className={`${columns} mt-2 items-center`}>
            <div className="space-y-0.5 text-fg-muted">
              <p title="同一会话的并行活动只计一次，未关联会话的活动单独列出">
                进行中会话
              </p>
              <p className="flex items-baseline gap-1">
                <strong className="text-display font-medium text-fg-default">
                  {sessions}
                </strong>
                峰值 {peak}
              </p>
              <p>
                {activities} 项活动{unlinked > 0 && ` · ${unlinked} 未关联`}
              </p>
            </div>
            <div
              className="relative h-24 min-w-0 touch-none cursor-crosshair select-none"
              {...scrub}
            >
              <PlotGrid start={start} cursor={cursor} />
              <LoadChart timeline={timeline} />
            </div>
            <div className="col-span-full flex flex-wrap items-center gap-x-3 py-1 @2xl:col-span-1 @2xl:grid @2xl:gap-0 @2xl:py-0">
              {visibleKinds.map((kind) => (
                <div
                  key={kind}
                  className="flex items-center gap-1.5 leading-4 text-fg-muted"
                  title={
                    kind === "approval"
                      ? "仅显示来源明确上报的审批"
                      : kind === "pending"
                        ? "已发出工具请求，执行状态未确认"
                        : undefined
                  }
                >
                  <span
                    className="size-2 rounded-sm"
                    style={{ background: categories[kind].color }}
                  />
                  {categories[kind].label}
                  <span className="ml-auto font-medium text-fg-default">
                    {kind === "approval" && !counts[series.indexOf(kind)]
                      ? "—"
                      : counts[series.indexOf(kind)]}
                  </span>
                </div>
              ))}
            </div>
          </div>
          <div className={`${columns} items-center text-fg-muted`}>
            <span className="font-mono text-fg-brand">
              {clock.format(cursor)}
            </span>
            <label className="relative block min-w-0 cursor-ew-resize rounded focus-within:ring-1 focus-within:ring-focus-ring">
              <input
                type="range"
                min={0}
                max={windowMs}
                step={100}
                aria-label="调用回放时间"
                aria-valuetext={clock.format(cursor)}
                value={playback.cursor - start}
                onChange={(e) => {
                  setHover(null);
                  seek(start + e.currentTarget.valueAsNumber);
                }}
                className="absolute inset-0 z-10 size-full cursor-ew-resize opacity-0"
              />
              <span className="my-1 block h-1 rounded bg-surface-raised" />
              <span
                className="absolute top-0 size-3 -translate-x-1/2 rounded-full border-2 border-card bg-fg-brand"
                style={{ left: pct(cursor - start) }}
              />
              <span className="flex justify-between font-mono" aria-hidden>
                {ticks.map((tick) => (
                  <span
                    key={tick}
                    className={tick % 2 ? "hidden @2xl:inline" : ""}
                  >
                    {tick === 4 && !history
                      ? "现在"
                      : clock.format(start + (tick * windowMs) / 4).slice(3)}
                  </span>
                ))}
              </span>
            </label>
            <span className="hidden @2xl:block">拖动查看 · 点击定位</span>
          </div>
          <motion.div
            layoutScroll
            className="mt-1 max-h-60 overflow-y-auto overscroll-contain border-t border-border"
          >
            {lanes.map((lane) => {
              const { span, active, status } = laneState(lane, cursor);
              const detail =
                span.task && span.task !== lane.title ? span.task : span.label;
              const focused = selection === lane.id;
              const toggle = () => select(focused ? null : lane.id);
              return (
                <motion.div
                  key={lane.id}
                  layout={reduceMotion ? false : "position"}
                  layoutDependency={layoutKey}
                  transition={{
                    layout: { duration: 0.24, ease: [0.25, 1, 0.5, 1] },
                  }}
                  className={`${columns} items-stretch border-b border-border last:border-0 ${focused ? "bg-surface-raised" : ""}`}
                >
                  <button
                    type="button"
                    aria-expanded={focused}
                    aria-label={`${lane.title} · ${span.agent} · ${span.model ?? "模型未知"}`}
                    className="flex min-w-0 cursor-pointer items-center gap-2 rounded py-1.5 text-left hover:text-fg-brand focus-visible:outline-focus-ring"
                    onClick={toggle}
                    title={[lane.title, span.agent, span.model, span.session]
                      .filter(Boolean)
                      .join(" · ")}
                  >
                    <EntityMark kind="agent" name={span.agent} size={16} />
                    <span className="min-w-0">
                      <span className="block truncate font-medium">
                        {lane.title}
                      </span>
                      <span className="block truncate text-fg-muted">
                        {span.model ?? "模型未知"}
                      </span>
                      <span className="block truncate text-fg-muted @2xl:hidden">
                        {status}
                      </span>
                    </span>
                  </button>
                  <div
                    className="relative flex min-w-0 touch-none cursor-crosshair items-center overflow-hidden select-none"
                    {...scrub}
                    onClick={() => select(lane.id)}
                  >
                    <PlotGrid cursor={cursor} start={start} />
                    <div
                      className="relative w-full"
                      style={{ height: `${lane.tracks * 1.5 - 0.25}rem` }}
                    >
                      {lane.bars.map(({ span, track }, i) => (
                        <TraceBar
                          key={i}
                          span={span}
                          track={track}
                          start={start}
                          end={end}
                        />
                      ))}
                    </div>
                  </div>
                  <div className="hidden min-w-0 self-center py-1 @2xl:block">
                    <p
                      className={`truncate ${active.length ? "font-medium" : "text-fg-muted"}`}
                      title={status}
                    >
                      {status}
                    </p>
                    <p className="truncate text-fg-muted" title={detail}>
                      {detail}
                    </p>
                  </div>
                </motion.div>
              );
            })}
          </motion.div>
          {chosen && (
            <Inspector
              lane={chosen}
              cursor={cursor}
              close={() => select(null)}
            />
          )}
        </>
      )}
    </>
  );
}

export function CallTimeline({
  overview,
  activity,
  scope,
  filter,
  sourceAgents,
  publishedPage,
  authorization,
}: {
  overview: Overview | null;
  activity: ReturnType<typeof useCurrentActivities>;
  scope: OverviewLinkScope;
  filter: string;
  sourceAgents: Parameters<typeof publishedActivityEvents>[1];
  publishedPage: Parameters<typeof publishedActivityEvents>[0];
  authorization: string;
}) {
  const { agentNames, agentProducts } = useAgentDirectory();
  // Authorization changes and temporary outages invalidate replay. Retain only
  // the relative order of IDs so the remaining live rows don't reshuffle.
  const [order, setOrder] = useState<string[]>([]);
  const { now, coverageIncomplete, performance } = activity;
  const ready =
    performance.state === "ready" && !!overview && !activity.overviewExpired;
  const spans = useMemo(
    () =>
      ready && overview
        ? collectSpans(
            performance.nativeObservationPaused
              ? { ...overview, nativeActivities: [] }
              : overview,
            publishedActivityEvents(publishedPage, sourceAgents, now),
            { scope, filter, now, products: agentProducts, names: agentNames },
          )
        : [],
    [
      overview,
      performance.nativeObservationPaused,
      ready,
      publishedPage,
      sourceAgents,
      now,
      scope,
      filter,
      agentProducts,
      agentNames,
    ],
  );
  const partial =
    coverageIncomplete ||
    !!publishedPage?.limited ||
    !!publishedPage?.overlapUnknown ||
    (scope !== "native" && overview?.gatewayActivities.some((a) => a.stale)) ||
    (scope !== "gateway" &&
      overview?.nativeActivities.some(
        (a) =>
          a.stale && !["waiting_input", "cancelled", "error"].includes(a.phase),
      ));
  const key = JSON.stringify([
    scope,
    filter,
    authorization,
    performance.nativeObservationPaused,
    sourceAgents.map((a) => a.id).sort(),
    publishedPage?.sourceStates
      .map(({ state }) => [
        state.sourceId,
        state.authorization,
        state.coverage === "unavailable",
      ])
      .sort(),
  ]);
  return (
    <section
      aria-label="调用时间线"
      className="@container min-w-0 rounded-xl border border-border bg-card px-4 py-3 text-label tabular-nums"
    >
      {ready ? (
        <TimelineView
          key={key}
          spans={spans}
          now={now}
          partial={!!partial}
          order={order}
          onOrderChange={setOrder}
        />
      ) : (
        <div className="flex items-center gap-3">
          <h2 className="text-title font-medium">实时调用</h2>
          <span className="text-fg-muted">
            {performance.state === "loading"
              ? "正在读取调用记录…"
              : activity.overviewExpired || performance.state === "stale"
                ? "快照已过期，等待更新"
                : "调用记录暂不可用"}
          </span>
        </div>
      )}
    </section>
  );
}
