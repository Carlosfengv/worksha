import { createRoot } from "react-dom/client";
import { IconProvider } from "@/lib/icon-context";
import { AntigravityOverview } from "@/features/agents/components/antigravity-overview";
import { domainApi } from "@/features/domain/api";
import type { FactPage } from "../../contracts/domain/facts/types";
import {
  TurnUsage,
  ReplyUsageSummary,
  ResponseUsage,
} from "@/features/domain/response-usage";
import { agentOnboardingApi } from "@/features/plugins/api";
import { accountsApi } from "@/features/accounts/api";
import type { AntigravityQuota } from "@/features/plugins/onboarding-types";
import "@/styles/globals.css";

const calls: string[] = [];
Object.assign(window, { cliReads: calls });
const params = new URLSearchParams(window.location.search);
let quota: AntigravityQuota | null = null;
accountsApi.accounts = async () => ({
  accounts: [
    {
      id: "native-antigravity",
      name: "Google · Antigravity CLI",
      providerId: null,
      declaredFor: [],
      sourceRevision: "cli",
      scope: "CLI",
      readable: true,
      officialUrl: null,
      error: null,
      accountType: "subscription",
      state: quota ? "ready" : "not_loaded",
      snapshot: quota
        ? {
            identity: null,
            plan: null,
            accountType: "subscription",
            money: [],
            notes: [],
            resetCredits: {
              accessMode: "unsupported",
              availableCount: null,
              expirations: [],
              detailsComplete: false,
              reason: "",
            },
            source: "Antigravity CLI · agy usage",
            validForSeconds: 300,
            asOf: new Date(quota.observedAtMs).toISOString(),
            windows: quota.buckets.map((b, i) => ({
              id: b.id + "-" + i,
              label: b.id,
              remainingAmount: b.amount,
              disabled: b.disabled,
              remainingPercent: b.remaining == null ? null : b.remaining * 100,
              usedPercent: null,
              durationMins: null,
              resetsAt: b.reset ? Date.parse(b.reset) / 1000 : null,
            })),
          }
        : null,
    },
  ],
  asOf: new Date().toISOString(),
});
agentOnboardingApi.readAntigravityCli = async (kind) => {
  calls.push(kind);
  const observedAtMs = Date.now() - (params.has("stale") ? 1_000_000 : 0);
  if (params.has("denied")) throw new Error("来源授权已经变化，请重新读取。");
  if (kind === "status")
    return {
      observedAtMs,
      usedPercent: 6.9125000000000005,
      runningAgents: 2,
      completedAgents: 3,
      backgroundTasks: 4,
      confirmationPending: true,
      estimatedUsd: 0.118,
    };
  const base = { remaining: null, amount: null, reset: null, disabled: false };
  quota = {
    observedAtMs,
    buckets: [
      {
        ...base,
        id: "gemini-weekly",
        remaining: 0.892,
        reset: new Date(Date.now() + 3600000).toISOString(),
      },
      { ...base, id: "unknown" },
      { ...base, id: "count", amount: 0 },
      {
        ...base,
        id: "expired",
        remaining: 0.9,
        reset: new Date(Date.now() - 1).toISOString(),
      },
      { ...base, id: "disabled", disabled: true },
    ],
  };
  return quota;
};
const events = [
  { inputTokens: "100", cachedInputTokens: "90", totalTokens: "120" },
  { inputTokens: "900", cachedInputTokens: "450", totalTokens: "950" },
  { inputTokens: "50", cachedInputTokens: null, totalTokens: "65" },
  { inputTokens: "0", cachedInputTokens: "0", totalTokens: null },
].map((usage, index) => ({
  usage,
  id: String(index),
  nativeId: String(index),
  turnId: String(index),
  kind: "message",
  role: "assistant",
  status: "recorded",
  model: index < 3 ? "first" : "second",
}));
const productId =
  "net.worksha.antigravity.source:" + (params.get("client") ?? "cli");
const sourceId = "net.worksha.antigravity.source:antigravity";
agentOnboardingApi.readAntigravityHistory = async () => {
  calls.push("history");
  return { ids: ["a", "b", "c"], limited: false, observedAtMs: Date.now() };
};
agentOnboardingApi.previewAntigravityRule = async () => {
  calls.push("preview");
  return { name: "AGENTS.md", text: "<strong>Plain text</strong>" };
};
domainApi.facts = async (query) => {
  if (query.productId !== productId || query.scope.sourceIds[0] !== sourceId)
    throw new Error("错误的客户端范围");
  if (query.cursor && query.snapshotToken !== "test-snapshot")
    throw new Error("快照不一致");
  return {
    asOf: new Date().toISOString(),
    appliedQuery: query,
    snapshotToken: "test-snapshot",
    nextCursor: query.kind === "session" && !query.cursor ? "next" : null,
    sourceStates: [
      {
        sourceId,
        authorization: "authorized",
        coverage: "partial",
        freshness: params.has("stale") ? "stale" : "current",
      },
    ],
    sourceSummaries: [
      {
        sourceId,
        coverage: "partial",
        sessions: { records: "2" },
        responses: { records: "51", usage: { totalTokens: "35000" } },
        projects: "1",
        mcpExecutions: "2",
        successfulWriteReports: null,
      },
    ],
    items:
      query.kind === "session"
        ? [
            {
              value: {
                kind: "session",
                value: { nativeId: query.cursor ? "b" : "a" },
              },
            },
          ]
        : events.slice(0, 2).map((e, i) => ({
            value: {
              kind: "response",
              value: {
                model: "gemini-test",
                usage: e.usage,
                occurredAt: new Date(1700000000000 - i * 60000).toISOString(),
              },
            },
          })),
  } as FactPage;
};
createRoot(document.getElementById("root")!).render(
  <IconProvider>
    <main className="space-y-4 p-4">
      <AntigravityOverview
        fresh
        nativeHistory={params.has("native")}
        sourceId={sourceId}
        productId={productId}
        unified={!params.has("limited")}
      />
      <TurnUsage
        turnId="one"
        replies={events.slice(0, 2).map((e) => ({ ...e, turnId: "one" }))}
      />
      <ReplyUsageSummary events={events} />
      {events.map((event, i) => (
        <ResponseUsage
          key={event.id}
          model={event.model}
          usage={event.usage}
          previous={events[i - 1]}
        />
      ))}
    </main>
  </IconProvider>,
);
