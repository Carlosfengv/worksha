import { sessionsApi } from "@/features/sessions/api";
import type {
  CallKind,
  NativeCall,
  NativePage,
} from "@/features/sessions/types";
import { observationApi } from "./api";
import type { RequestRecord } from "./request-types";

export type InvocationKind = Exclude<CallKind, "diagnostic">;
export type InvocationSource = "unified" | "native" | "gateway";
export type Invocation = { id: string; time: string | null } & (
  | { kind: "model"; request: RequestRecord; snapshot: string }
  | { kind: InvocationKind; call: NativeCall }
);
type Query = {
  kind: "all" | InvocationKind;
  agent?: string;
  session?: string;
  project?: string;
  search?: string;
  source?: InvocationSource;
  readNative: boolean;
};
type Position = { offset: number; cursor?: string; snapshot?: string };
type Cursor = {
  models?: Position | null;
  native?: Position | null;
  partial?: boolean;
  total?: number;
};
type SourcePage = {
  items: Invocation[];
  total: number;
  pageStart: Position;
  nextCursor: string | null;
  asOf: string;
  partial: boolean;
};

const first = { offset: 0 };
const pageSize = 40;

function time(row: Invocation) {
  const value = Date.parse(row.time ?? "");
  return Number.isFinite(value) ? value : Number.NEGATIVE_INFINITY;
}

export async function readInvocations(
  query: Query,
  cursor?: string,
): Promise<NativePage<Invocation>> {
  const source = query.source ?? "unified";
  const needsNative = source !== "gateway";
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
        partial: needsNative && !query.readNative,
      };
  const modelPosition = prior.models;
  const nativePosition = prior.native;
  const [models, native] = await Promise.allSettled([
    modelPosition &&
      observationApi
        .requestDashboard({
          source: query.readNative ? source : "gateway",
          agent: query.agent,
          session: query.session,
          project: query.project,
          search: query.search,
          snapshot: modelPosition.snapshot,
          cursor: modelPosition.cursor,
          sort: "time",
        })
        .then((page): SourcePage => ({
          items: page.items.map((request) => ({
            id: `model:${request.id}`,
            kind: "model",
            request,
            time: request.startedAt,
            snapshot: page.snapshot,
          })),
          total: page.total,
          asOf: page.asOf,
          nextCursor: page.nextCursor,
          pageStart: { ...modelPosition, snapshot: page.snapshot },
          partial: Boolean(page.sourceError) || page.coverage === "partial",
        })),
    nativePosition &&
      sessionsApi
        .calls({
          agent: query.agent,
          sessionId: query.session,
          project: query.project,
          query: query.search,
          kind: query.kind === "all" ? undefined : query.kind,
          excludeModels: query.kind === "all" || undefined,
          cursor: nativePosition.cursor,
        })
        .then((page): SourcePage => ({
          items: page.items.map((call) => ({
            id: `native:${call.id}`,
            kind: call.kind === "diagnostic" ? "model" : call.kind,
            time: call.timestamp,
            call,
          })),
          total: page.total,
          asOf: page.asOf,
          nextCursor: page.nextCursor,
          pageStart: {
            ...nativePosition,
            cursor: nativePosition.cursor ?? page.firstCursor,
          },
          partial:
            page.coverage === "partial" || page.coverage === "not_connected",
        })),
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
  return {
    items,
    total,
    summary: null,
    missingCounts: 0,
    asOf: m?.asOf ?? n?.asOf ?? new Date().toISOString(),
    coverage: partial
      ? "partial"
      : source === "native" || n
        ? "native_history"
        : "gateway_history",
    nextCursor:
      nextModels || nextNative
        ? JSON.stringify({
            models: nextModels,
            native: nextNative,
            partial,
            total,
          })
        : null,
  };
}
