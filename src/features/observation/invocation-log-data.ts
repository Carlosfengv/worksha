import { sessionsApi } from "@/features/sessions/api";
import type {
  CallKind,
  NativeCall,
  NativePage,
} from "@/features/sessions/types";
import { observationApi } from "./api";
import { calendarRange } from "./request-display";
import type {
  RequestDashboard,
  RequestRecord,
  RequestSummary,
} from "./request-types";

export type InvocationKind = Exclude<CallKind, "diagnostic">;
export type InvocationSource = "unified" | "native" | "gateway" | "linked";
export type InvocationRange = "all" | "today" | "7" | "30" | "custom";
export type Invocation = { id: string; time: string | null } & (
  | { kind: "model"; request: RequestRecord; snapshot: string }
  | { kind: InvocationKind; call: NativeCall }
);
export type InvocationPage = NativePage<Invocation, RequestSummary> & {
  modelSnapshot?: string;
  modelTotal?: number;
  providers?: RequestDashboard["providers"];
};

type Query = {
  kind: "all" | InvocationKind;
  agent?: string;
  session?: string;
  project?: string;
  search?: string;
  source?: InvocationSource;
  range?: InvocationRange;
  start?: string;
  end?: string;
  result?: string;
  provider?: string;
  model?: string;
  issue?: string;
  client?: string;
  clientScope?: "local" | "lan";
  readNative: boolean;
};

type Position = { offset: number; cursor?: string; snapshot?: string };
type Cursor = {
  models?: Position | null;
  native?: Position | null;
  partial?: boolean;
  total?: number;
  modelSnapshot?: string;
  modelTotal?: number;
  bounds: ReturnType<typeof resolveRangeBounds>;
};
type SourcePage = {
  items: Invocation[];
  total: number;
  pageStart: Position;
  nextCursor: string | null;
  asOf: string;
  partial: boolean;
  snapshot?: string;
  summary?: RequestSummary;
  providers?: RequestDashboard["providers"];
};

const first = { offset: 0 };
const pageSize = 40;

function time(row: Invocation) {
  const value = Date.parse(row.time ?? "");
  return Number.isFinite(value) ? value : Number.NEGATIVE_INFINITY;
}

function resolveRangeBounds(query: Query): {
  start?: string;
  end?: string;
  nativeDays?: number;
} {
  const range = query.range ?? "all";
  if (range === "all") return {};
  if (range === "custom") {
    const startMs = query.start ? Date.parse(query.start) : Number.NaN;
    const nativeDays = Number.isFinite(startMs)
      ? Math.max(1, Math.ceil((Date.now() - startMs) / 86_400_000))
      : undefined;
    return { start: query.start, end: query.end, nativeDays };
  }
  const bounds = calendarRange(range);
  const nativeDays = range === "today" ? 1 : range === "7" ? 7 : 30;
  return { ...bounds, nativeDays };
}

function withinBounds(
  timestamp: string | null,
  start?: string,
  end?: string,
): boolean {
  if (!start && !end) return true;
  if (!timestamp) return false;
  const ts = Date.parse(timestamp);
  if (!Number.isFinite(ts)) return false;
  if (start) {
    const startMs = Date.parse(start);
    if (Number.isFinite(startMs) && ts < startMs) return false;
  }
  if (end) {
    const endMs = Date.parse(end);
    if (Number.isFinite(endMs) && ts > endMs) return false;
  }
  return true;
}

export async function readInvocations(
  query: Query,
  cursor?: string,
): Promise<InvocationPage> {
  const source = query.source ?? "unified";
  const hasModelOnlyFilters = Boolean(
    query.provider ||
    query.model ||
    query.issue ||
    query.client ||
    query.clientScope ||
    source === "linked" ||
    (query.result && !["success", "failed"].includes(query.result)),
  );
  const needsNative =
    source !== "gateway" &&
    source !== "linked" &&
    !hasModelOnlyFilters &&
    // External project facts belong to the dashboard, not the native call index.
    !query.project?.startsWith("domain:");
  const prior: Cursor = cursor
    ? JSON.parse(cursor)
    : {
        models:
          (query.kind === "all" || query.kind === "model") &&
          (source !== "native" || query.readNative)
            ? first
            : undefined,
        native:
          needsNative && query.readNative && query.kind !== "model"
            ? first
            : undefined,
        partial:
          source !== "gateway" && source !== "linked" && !query.readNative,
        bounds: resolveRangeBounds(query),
      };
  const bounds = prior.bounds;
  const modelPosition = prior.models;
  const modelReadPosition =
    modelPosition ??
    (prior.modelSnapshot ? { offset: 0, snapshot: prior.modelSnapshot } : null);
  const nativePosition = prior.native;
  const modelSource = query.readNative
    ? source
    : source === "linked"
      ? "linked"
      : "gateway";
  const [models, native] = await Promise.allSettled([
    modelReadPosition &&
      observationApi
        .requestDashboard({
          source: modelSource,
          start: bounds.start,
          end: bounds.end,
          agent: query.agent,
          session: query.session,
          project: query.project,
          search: query.search,
          result: query.result,
          provider: query.provider,
          model: query.model,
          issue: query.issue,
          client: query.client,
          clientScope: query.clientScope,
          snapshot: modelReadPosition.snapshot,
          cursor: modelReadPosition.cursor,
          sort: "time",
        })
        .then((page): SourcePage => ({
          items: modelPosition
            ? page.items.map((request) => ({
                id: `model:${request.id}`,
                kind: "model",
                request,
                time: request.startedAt,
                snapshot: page.snapshot,
              }))
            : [],
          total: page.total,
          asOf: page.asOf,
          nextCursor: modelPosition ? page.nextCursor : null,
          pageStart: { ...modelReadPosition, snapshot: page.snapshot },
          partial: Boolean(page.sourceError) || page.coverage === "partial",
          snapshot: page.snapshot,
          summary: page.summary,
          providers: page.providers,
        })),
    nativePosition &&
      sessionsApi
        .calls({
          agent: query.agent,
          sessionId: query.session,
          project: query.project,
          query: query.search,
          days: bounds.nativeDays,
          status:
            query.result === "failed"
              ? "error"
              : query.result === "success"
                ? "ok"
                : undefined,
          kind: query.kind === "all" ? undefined : query.kind,
          excludeModels: query.kind === "all" || undefined,
          cursor: nativePosition.cursor,
        })
        .then((page): SourcePage => {
          const filtered =
            bounds.start || bounds.end
              ? page.items.filter((call) =>
                  withinBounds(call.timestamp, bounds.start, bounds.end),
                )
              : page.items;
          return {
            items: filtered.map((call) => ({
              id: `native:${call.id}`,
              kind: call.kind === "diagnostic" ? "model" : call.kind,
              time: call.timestamp,
              call,
            })),
            total:
              bounds.start || bounds.end
                ? Math.min(
                    page.total,
                    filtered.length + (page.nextCursor ? page.total : 0),
                  )
                : page.total,
            asOf: page.asOf,
            nextCursor: page.nextCursor,
            pageStart: {
              ...nativePosition,
              cursor: nativePosition.cursor ?? page.firstCursor,
            },
            partial:
              page.coverage === "partial" || page.coverage === "not_connected",
          };
        }),
  ]);
  if (
    cursor ||
    ((models.status !== "fulfilled" || !models.value) &&
      (native.status !== "fulfilled" || !native.value))
  ) {
    if (models.status === "rejected") throw models.reason;
    if (native.status === "rejected") throw native.reason;
  }
  const m = models.status === "fulfilled" ? models.value : undefined;
  const n = native.status === "fulfilled" ? native.value : undefined;
  const partial = Boolean(
    prior.partial ||
    m?.partial ||
    n?.partial ||
    models.status === "rejected" ||
    native.status === "rejected",
  );
  let mi = modelPosition?.offset ?? 0;
  let ni = nativePosition?.offset ?? 0;
  const items: Invocation[] = [];
  // Stop at a source-page boundary when that source still has an unread
  // successor. Its next timestamp is required to compare with the other source.
  while (items.length < pageSize) {
    const nextModel = m?.items[mi];
    const nextNative = n?.items[ni];
    if (
      (!nextModel && (!nextNative || m?.nextCursor)) ||
      (!nextNative && n?.nextCursor)
    )
      break;
    if (nextModel && (!nextNative || time(nextModel) >= time(nextNative))) {
      items.push(nextModel);
      mi += 1;
    } else if (nextNative) {
      items.push(nextNative);
      ni += 1;
    }
  }
  function advance(page: SourcePage | null | undefined, index: number) {
    if (!page) return null;
    if (index < page.items.length) return { ...page.pageStart, offset: index };
    return page.nextCursor
      ? {
          offset: 0,
          cursor: page.nextCursor,
          snapshot: page.pageStart.snapshot,
        }
      : null;
  }
  const nextModels = advance(m, mi);
  const nextNative = advance(n, ni);
  const total = prior.total ?? (m?.total ?? 0) + (n?.total ?? 0);
  const modelSnapshot = prior.modelSnapshot ?? m?.snapshot;
  const modelTotal = prior.modelTotal ?? m?.total;
  const scope = { partial, total, modelSnapshot, modelTotal, bounds };
  return {
    items,
    total,
    summary: m?.summary ?? null,
    missingCounts: 0,
    asOf: m?.asOf ?? n?.asOf ?? new Date().toISOString(),
    coverage: partial
      ? "partial"
      : source === "native" || n
        ? "native_history"
        : "gateway_history",
    modelSnapshot,
    modelTotal,
    providers: m?.providers,
    firstCursor:
      !cursor && (m || n)
        ? JSON.stringify({
            ...scope,
            models: m?.pageStart,
            native: n?.pageStart,
          })
        : undefined,
    nextCursor:
      nextModels || nextNative
        ? JSON.stringify({
            models: nextModels,
            native: nextNative,
            ...scope,
          })
        : null,
  };
}
