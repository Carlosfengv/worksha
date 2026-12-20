import { createRoot } from "react-dom/client";
import { useEffect, useState } from "react";
import { IconProvider } from "@/lib/icon-context";
import { SidebarQuotaCard } from "@/app/sidebar-quota-card";
import { accountsApi } from "@/features/accounts/api";
import { accountsResource } from "@/features/accounts/queries";
import { useSubscriptionRefresh } from "@/features/accounts/use-subscription-refresh";
import { useSharedRead } from "@/shared/hooks/use-shared-read";
import { providersApi } from "@/features/providers/api";
import { ProvidersPage } from "@/features/providers/page";
import type { Snapshot } from "@/app/types";
import type { BillingAccount } from "@/features/accounts/types";
import type {
  ProviderUsage,
  ProviderUsageTotals,
  UpstreamAccount,
} from "@/features/providers/types";
import { pluginsApi } from "@/features/plugins/api";
import { observationApi } from "@/features/observation/api";
import { requestDashboard } from "./request-fixture";
import "@/styles/globals.css";

const params = new URLSearchParams(location.search);
const mode = params.get("mode");
const upstreamQuota = mode === "upstream-quota";
const multiSubscription = params.has("subscriptionUsage");
const accountDirectoryId = "upstream-quota-a";
const subscriptionFailure =
  mode === "subscription-authorization" || mode === "subscription-unconfirmed";
const now = Date.now();
const provider = {
  id: "api-a",
  name: subscriptionFailure ? "MiniMax M Plan 验收" : "MyDeepSeek",
  vendor:
    subscriptionFailure || multiSubscription ? "minimax-plan" : "deepseek",
  endpoint: "https://api.deepseek.com",
  protocol: "chat-completions" as const,
  configured: true,
  credentialRef: null,
  credentialLabel: "测试关联账户",
  models: ["deepseek-v4-pro"],
  model: "deepseek-v4-pro",
  revision: 1,
  category: "cloud" as const,
};
const other = { ...provider, id: "api-b", name: "另一个计费连接" };
const apiAccount: BillingAccount = {
  id: "account-a",
  name: provider.name,
  accountType: "api",
  scope: "连接 A 的独立测试账户",
  providerId: provider.id,
  declaredFor: [],
  sourceRevision: "a",
  readable: true,
  officialUrl: null,
  state: mode === "stale" ? "stale" : "ready",
  error: null,
  snapshot: {
    accountType: "api",
    identity: null,
    plan: null,
    windows: [],
    money: [
      {
        label: "余额",
        kind: "balance",
        amount: "8.52",
        currency: "CNY",
        period: null,
        resetsAt: null,
      },
    ],
    asOf: new Date(now).toISOString(),
    validForSeconds: 300,
    source: "隔离夹具",
    notes: [],
    resetCredits: {
      availableCount: null,
      detailsComplete: false,
      expirations: [],
      accessMode: "official",
      reason: "未知",
    },
  },
};
const subscription: BillingAccount = {
  ...structuredClone(apiAccount),
  id: "native-codex",
  name: "Codex 订阅",
  accountType: "subscription",
  providerId: null,
  scope: "本机订阅 · 没有 API 连接归属",
  snapshot: {
    ...structuredClone(apiAccount.snapshot!),
    accountType: "subscription",
    plan: "Pro",
    money: [],
    windows: [
      {
        id: "five",
        label: "5 小时窗口",
        usedPercent: 80,
        remainingPercent: 20,
        resetsAt: now / 1000 + 180 * 60,
        durationMins: 300,
      },
      {
        id: "seven",
        label: "7 天窗口",
        usedPercent: 0,
        remainingPercent: 100,
        resetsAt: now / 1000 + 3 * 86400,
        durationMins: 10080,
      },
    ],
  },
};
const otherAccount = {
  ...structuredClone(apiAccount),
  id: "account-b",
  name: other.name,
  providerId: other.id,
};
otherAccount.snapshot!.money[0] = {
  ...otherAccount.snapshot!.money[0],
  amount: "12.34",
  currency: "USD",
};
if (mode === "unsupported") {
  otherAccount.state = "unsupported";
  otherAccount.readable = false;
  otherAccount.snapshot = null;
  otherAccount.error = "此连接没有已接入的账户查询接口";
}
if (mode === "unread") {
  apiAccount.snapshot = null;
  apiAccount.state = "not_loaded";
  subscription.snapshot = null;
  subscription.state = "not_loaded";
}
if (subscriptionFailure) {
  const denied = mode === "subscription-authorization";
  apiAccount.accountType = "subscription";
  apiAccount.upstreamAccount = { id: "mini-fixture", revision: 1 };
  apiAccount.state = denied
    ? "subscription_authorization_failed"
    : "subscription_unconfirmed";
  apiAccount.error = denied
    ? "MiniMax 未授权读取 M Plan 额度。"
    : "请核对订阅状态后稍后刷新。";
  apiAccount.officialUrl = "https://platform.minimax.io/console/plan";
  apiAccount.snapshot = null;
}
if (mode === "expires") subscription.snapshot!.validForSeconds = 2;
if (mode === "quota-history") {
  subscription.quotaHistory = {
    state: "ready",
    samples: [1, 2, 3].map((index) => ({
      windowId: "five",
      windowLabel: "5 小时窗口",
      observedAt: new Date(now - (4 - index) * 3600000).toISOString(),
      resetsAt: now / 1000 + 3600,
      usedPercent: 20 * index,
      remainingPercent: 100 - 20 * index,
      plan: "Pro",
      identityVerified: true,
      scope: "account",
      segment: index === 3 ? 2 : 1,
    })),
  };
}
if (mode === "quota-unknown") {
  subscription.snapshot!.windows[0].remainingPercent = null;
  subscription.snapshot!.windows[0].resetsAt = null;
  subscription.snapshot!.windows[1].remainingPercent = 0;
  subscription.snapshot!.windows[1].resetsAt = now / 1000 - 1;
}
if (params.has("dark")) document.documentElement.classList.add("dark");
declare global {
  interface Window {
    providerOverviewFixture: {
      refreshes: number;
      directoryFailed: boolean;
      usageFailed: boolean;
      usageQueries: ProviderUsage["query"][];
      finishAccounts: (() => void) | null;
      finishUsage: (() => void) | null;
      upstreamRevision: number;
      quotaDirectoryRevision: number;
      quotaReads: [string, string][];
    };
  }
}
const fixture = (window.providerOverviewFixture = {
  refreshes: 0,
  directoryFailed: false,
  usageFailed: false,
  usageQueries: [] as ProviderUsage["query"][],
  finishAccounts: null as (() => void) | null,
  finishUsage: null as (() => void) | null,
  upstreamRevision: 1,
  quotaDirectoryRevision: 1,
  quotaReads: [] as [string, string][],
});
function billingRows(): BillingAccount[] {
  if (mode === "automatic") return [structuredClone(subscription)];
  if (mode === "google") {
    const w = {
      durationMins: null,
      resetsAt: null,
      usedPercent: null,
      remainingPercent: null,
    };
    return [
      {
        ...subscription,
        id: "native-antigravity",
        name: "Google · Antigravity CLI",
        snapshot: {
          ...subscription.snapshot!,
          source: "Antigravity CLI · 状态栏",
          windows: [
            {
              ...w,
              id: "gemini-0",
              label: "gemini",
              usedPercent: 23,
              remainingPercent: 77,
            },
            { ...w, id: "count-1", label: "count", remainingAmount: 0 },
            { ...w, id: "disabled-2", label: "disabled", disabled: true },
          ],
        },
      },
    ];
  }
  const rows = [apiAccount, otherAccount, subscription];
  if (multiSubscription) {
    return ["A", "B"].map((id) => ({
      ...subscription,
      id: `subscription-${id}`,
      name: `订阅账户 ${id}`,
      providerId: provider.id,
    }));
  }
  if (!upstreamQuota) return rows;
  const revision = fixture.quotaDirectoryRevision;
  const ready =
    revision === 1 ||
    fixture.quotaReads.some(([, rev]) => rev === `quota-${revision}`);
  const scoped: BillingAccount = {
    ...structuredClone(subscription),
    id: accountDirectoryId,
    name: "当前订阅账号",
    providerId: provider.id,
    upstreamAccount: { id: "quota-a", revision },
    sourceRevision: `quota-${revision}`,
    snapshot: ready ? structuredClone(subscription.snapshot) : null,
    state: ready ? "ready" : "not_loaded",
  };
  if (scoped.snapshot)
    scoped.snapshot.windows[0].label =
      revision === 1 ? "原版本 5 小时窗口" : "当前版本 5 小时窗口";
  return [
    ...rows,
    scoped,
    {
      ...scoped,
      id: "foreign-quota",
      providerId: other.id,
      name: "其他供应商额度",
    },
  ];
}
if (mode === "automatic") {
  subscription.codexRead = { authorized: true, historical: false };
  accountsApi.setSubscriptionRefresh = async (id, rev, enabled) => {
    if (id !== subscription.id || rev !== subscription.sourceRevision)
      throw Error("unexpected account");
    subscription.automatic = enabled ? "grant" : null;
  };
  accountsApi.refreshSubscription = async (id, rev, key) => {
    if (
      id !== subscription.id ||
      rev !== subscription.sourceRevision ||
      key !== subscription.automatic
    )
      throw Error("unexpected grant");
    fixture.refreshes++;
    const window = subscription.snapshot!.windows[0];
    window.remainingPercent = 55;
    window.usedPercent = 45;
    subscription.snapshot!.asOf = new Date().toISOString();
    window.resetsAt = Date.now() / 1000 + 60;
  };
}
accountsApi.accounts = async () => {
  if (mode === "loading")
    await new Promise<void>((resolve) => {
      fixture.finishAccounts = resolve;
    });
  if (fixture.directoryFailed) throw Error("账户目录读取失败");
  return {
    accounts: billingRows(),
    asOf: new Date().toISOString(),
  };
};
accountsApi.refreshAccount = async (id, revision) => {
  fixture.refreshes++;
  if (upstreamQuota) {
    fixture.quotaReads.push([id, revision]);
    return { accounts: billingRows(), asOf: new Date().toISOString() };
  }
  if (id === apiAccount.id) {
    apiAccount.state = "ready";
    apiAccount.snapshot = structuredClone(otherAccount.snapshot);
  }
  return {
    accounts: [apiAccount, otherAccount, subscription],
    asOf: new Date().toISOString(),
  };
};
providersApi.providerStatus = async () => ({
  configs: [],
  transactions: [],
  verifications: [],
  runtimes: [],
  backupProtection: "测试",
});
const recoveryStore = "fixture-recovery";
if (upstreamQuota) {
  providersApi.upstreamAccount = async () => ({
    storeId: recoveryStore,
    accounts: [
      {
        id: "quota-a",
        label: "额度主账号",
        providerId: provider.id,
        state: "enabled",
        revision: fixture.upstreamRevision,
      },
      {
        id: "quota-b",
        label: "未接入账号",
        providerId: provider.id,
        state: "enabled",
        revision: 1,
      },
    ],
  });
}
if (mode === "routing-recovery") {
  const accounts: UpstreamAccount[] = [
    {
      id: "waiting-account",
      providerId: provider.id,
      label: "等待账号",
      revision: 1,
      state: "enabled",
      cooldowns: [],
      recoveries: [
        {
          model: null,
          state: "waitingForProbe",
          untilMs: now - 1000,
          reason: "upstream_rate_limit",
        },
      ],
    },
    {
      id: "probing-account",
      providerId: provider.id,
      label: "探测账号",
      revision: 1,
      state: "enabled",
      cooldowns: [],
      recoveries: [
        {
          model: provider.model,
          state: "probing",
          untilMs: now - 1000,
          reason: "upstream_failure",
        },
      ],
    },
  ];
  providersApi.upstreamAccount = async () => ({
    storeId: recoveryStore,
    accounts,
  });
}
function usageTotals(b: boolean): ProviderUsageTotals {
  const totals: ProviderUsageTotals = {
    calls: b ? 1 : 291,
    errors: b ? 0 : 15,
    inProgress: 0,
    unknownOutcomes: 0,
    usage: {
      inputTokens: 11425171,
      outputTokens: 94967,
      totalTokens: 11520138,
      cachedInputTokens: null,
      cacheWriteInputTokens: null,
      reasoningOutputTokens: null,
    },
    reported: {
      inputTokens: 273,
      outputTokens: 273,
      totalTokens: 273,
      cachedInputTokens: 0,
      cacheWriteInputTokens: 0,
      reasoningOutputTokens: 0,
    },
    lastSeen: new Date(now).toISOString(),
    latencyP95Ms: null,
    latencySamples: 0,
    ttftP95Ms: null,
    ttftSamples: 0,
    cost: b
      ? {
          actual: [{ amount: 0, calls: 1, currency: "USD" }],
          estimated: [],
          unknownCalls: 0,
        }
      : {
          actual: [],
          estimated: [
            {
              amount: 11.93452178,
              calls: 273,
              currency: mode === "mismatch" ? "USD" : "CNY",
            },
          ],
          unknownCalls: mode === "mismatch" ? 0 : 18,
        },
    unknownCostReasons: b
      ? {}
      : {
          missing_usage_upstream_rejected: 13,
          missing_usage_unsupported_content: 2,
          missing_usage_client_cancelled: 3,
        },
  };
  if (b) {
    totals.usage.inputTokens = 4;
    totals.usage.outputTokens = 6;
    totals.usage.totalTokens = 10;
    totals.reported.inputTokens = 1;
    totals.reported.outputTokens = 1;
    totals.reported.totalTokens = 1;
  }
  if (mode === "no-calls") {
    totals.calls = 0;
    totals.errors = 0;
    totals.cost = { actual: [], estimated: [], unknownCalls: 0 };
    totals.unknownCostReasons = {};
  }
  return totals;
}
providersApi.providerUsage = async (query) => {
  fixture.usageQueries.push(structuredClone(query));
  if (mode === "usage-loading" && query.providerId == null)
    await new Promise<void>((resolve) => {
      fixture.finishUsage = resolve;
    });
  if (fixture.usageFailed) throw Error("调用统计读取失败");
  const totals = usageTotals(query.providerId === "api-b");
  const tokenTotals = (tokens: number, calls: number) => ({
    calls,
    usage: { ...totals.usage, totalTokens: tokens },
    reported: { totalTokens: calls },
  });
  const proof = params.get("subscriptionUsage");
  return {
    query:
      mode === "wrong-scope" && query.providerId == null
        ? { ...query, model: "filtered-model" }
        : query,
    asOf: new Date().toISOString(),
    sourceAsOf: new Date().toISOString(),
    sourceState: mode === "source-partial" ? "partial" : "ready",
    summary: totals,
    providers: [
      { providerId: provider.id, totals: usageTotals(false) },
      { providerId: other.id, totals: usageTotals(true) },
    ],
    unattributed: totals,
    selected: query.providerId ? totals : null,
    modelOptions: [],
    models: [],
    calls: [],
    totalCalls: 291,
    nextCursor: "page-2",
    missingTime: 0,
    ...(query.subscriptionUsage &&
      multiSubscription && {
        subscriptionUsage: {
          connections: [
            { providerId: provider.id, totals: tokenTotals(100, 2) },
          ],
          accounts: [
            ["A", 10],
            ["B", 90],
          ].flatMap(([id, tokens]) =>
            proof === "both" || (proof === "partial" && id === "A")
              ? [
                  {
                    accountId: `subscription-${id}`,
                    providerId: provider.id,
                    totals: tokenTotals(Number(tokens), 1),
                  },
                ]
              : [],
          ),
        },
      }),
  };
};
observationApi.requestDashboard = async (query) => {
  if (query.agent !== "codex" || query.source !== "native")
    throw Error("Expected native family scope");
  const dashboard = requestDashboard(query, []);
  dashboard.summary.usage.totalTokens = 37;
  dashboard.sourceReport = {
    gateway: dashboard.summary,
    native: dashboard.summary,
    linked: dashboard.summary,
    matchedNative: 0,
    unlinkedNative: 1,
    ambiguousNative: 0,
    usageConflicts: 0,
    nativeMissingTime: 0,
    collectors: [
      {
        agentId: "codex",
        enabled: true,
        status: "ready",
        asOf: dashboard.asOf,
        error: null,
        skippedFiles: 0,
      },
    ],
    sourceAsOf: dashboard.asOf,
    scope: "fixture-historical-gateway",
  };
  return dashboard;
};
pluginsApi.list = async () => ({
  items: [],
  apiVersion: "1.0.0",
  runtime: "fixture",
  developmentMode: false,
  contributions: { schemaVersion: 1, items: [] },
});
const data: Snapshot = {
  version: "fixture",
  databasePath: "temporary",
  gatewayStatus: "ready",
  agents: [],
  providers: [provider, other],
  providerWriteProtocol:
    mode === "routing-recovery" || upstreamQuota
      ? {
          version: 1,
          storeId: recoveryStore,
          sequence: 0,
          receiptLimit: 32,
          receiptBytes: 1024,
          pendingLimit: 4,
          pendingOperationIds: [],
        }
      : undefined,
  settings: { captureContent: false, retentionDays: 30 },
  sessionSources: [],
  observationBindings: [],
};
function Harness() {
  const directory = useSharedRead(accountsResource, mode === "automatic");
  useSubscriptionRefresh(directory.error ? null : directory.data);
  const [hash, setHash] = useState(location.hash);
  useEffect(() => {
    const update = () => setHash(location.hash);
    window.addEventListener("hashchange", update);
    return () => window.removeEventListener("hashchange", update);
  }, []);
  const routeSearch = hash.split("?")[1] ?? "";
  const selectedId = params.has("detail") ? provider.id : undefined;
  const selectedTab =
    new URLSearchParams(routeSearch).get("tab") ??
    (selectedId ? undefined : "quotas");
  if (mode === "sidebar") {
    const claude = structuredClone(subscription);
    claude.id = "native-claude";
    claude.name = "最近一次 Claude Code 会话额度";
    claude.snapshot!.windows[0].resetsAt = now / 1000 - 1;
    claude.snapshot!.windows[1].remainingPercent = 77;
    claude.snapshot!.windows[1].usedPercent = 23;
    return (
      <div className="flex w-52 flex-col">
        <SidebarQuotaCard
          data={data}
          accounts={[
            {
              ...subscription,
              codexRead: { authorized: false, historical: true },
            },
            claude,
          ]}
          onOpen={(href) => {
            location.hash = href;
          }}
        />
      </div>
    );
  }
  return (
    <IconProvider>
      <main className="min-w-0 p-4">
        <ProvidersPage
          data={data}
          refresh={async () => undefined}
          selectedId={selectedId}
          selectedTab={selectedTab}
          routeSearch={routeSearch}
        />
      </main>
    </IconProvider>
  );
}
createRoot(document.getElementById("root")!).render(<Harness />);
