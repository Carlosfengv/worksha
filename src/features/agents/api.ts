import { command } from "@/shared/lib/desktop-command";
import { invalidateCapabilityAccess } from "@/shared/lib/capability-access";
import type {
  AgentUsage,
  AgentUsageQuery,
  InstallationInventory,
  VersionPreview,
  VersionProgress,
  MemorySnapshot,
} from "@/features/agents/types";

type MaintenanceRequest =
  | { action: "check"; agentId: string }
  | {
      action: "preview";
      agentId: string;
      expectedId: string | null;
      version: string | null;
      rollback: boolean;
    }
  | { action: "apply" | "status" | "cancel"; agentId: string; id: string };
function manage<T>(input: MaintenanceRequest) {
  return command<T>("manage_agent_version", { input });
}

export const agentVersionsApi = {
  reveal: (agentId: string, id: string) =>
    command<void>("reveal_managed_agent", { agentId, id }),
  check: (agentId: string) =>
    manage<{ updated: boolean }>({ action: "check", agentId }),
  preview: (
    agentId: string,
    expectedId: string | null,
    version: string | null,
  ) =>
    manage<VersionPreview>({
      action: "preview",
      agentId,
      expectedId,
      version,
      rollback: version === null,
    }),
  apply: (agentId: string, id: string) =>
    manage<VersionProgress>({ action: "apply", agentId, id }),
  status: (agentId: string, id: string) =>
    manage<VersionProgress>({ action: "status", agentId, id }),
  cancel: (agentId: string, id: string) =>
    manage<VersionProgress>({ action: "cancel", agentId, id }),
  list: () => command<InstallationInventory>("list_agent_installations"),
  select: (input: {
    agentId: string;
    expectedId: string | null;
    installationId: string | null;
  }) => command<{ updated: boolean }>("select_agent_installation", { input }),
};

export type TelemetryAgent = "codex" | "claude" | "opencode";

export type CodexTelemetryConfig = {
  configPath: string;
  revision: string;
  state: "disabled" | "installed" | "custom" | "replaced" | "invalid";
  hasExistingOtel: boolean;
};

export type TelemetryStatus = {
  revision: number;
  enabled: boolean;
  state:
    | "disabled"
    | "waiting"
    | "receiving"
    | "idle"
    | "unavailable"
    | "paused"
    | "streaming"
    | "source_paused";
  lastReceivedMs: number | null;
  config?: CodexTelemetryConfig | null;
  configUpdated?: boolean;
  configRemoved?: boolean;
  needsRestart?: boolean;
};

export const agentsApi = {
  nativeTelemetry(agentId: TelemetryAgent): Promise<TelemetryStatus> {
    if (agentId === "opencode") return command("get_opencode_event_status", {});
    return command("get_native_telemetry", { agentId });
  },
  async setCodexManagedTelemetry(
    enabled: boolean,
    expectedRevision: number,
    expectedConfigRevision?: string | null,
  ) {
    if (!enabled) invalidateCapabilityAccess();
    try {
      return await command<TelemetryStatus>("set_codex_managed_telemetry", {
        enabled,
        expectedRevision,
        expectedConfigRevision: expectedConfigRevision ?? null,
      });
    } finally {
      invalidateCapabilityAccess();
    }
  },
  async changeNativeTelemetry(
    agentId: TelemetryAgent,
    enabled: boolean,
    expectedRevision: number,
  ) {
    if (!enabled) invalidateCapabilityAccess();
    try {
      if (agentId === "opencode") {
        return await command<TelemetryStatus>("set_opencode_events", {
          enabled,
          revision: expectedRevision,
        });
      }
      if (enabled) {
        return await command<TelemetryStatus | { cancelled: true }>(
          "enable_native_telemetry",
          { agentId, expectedRevision },
        );
      }
      return await command<TelemetryStatus>("revoke_native_telemetry", {
        agentId,
        expectedRevision,
      });
    } finally {
      invalidateCapabilityAccess();
    }
  },
  memory(agentId: string, fileId?: string): Promise<MemorySnapshot> {
    return command("query_agent_memory", { agentId, fileId: fileId ?? null });
  },
  agentUsage(query: AgentUsageQuery): Promise<AgentUsage> {
    return command("query_agent_usage", { query });
  },
};

export type ConnectionTarget =
  | { kind: "provider"; id: string; model: string; expectedRevision?: number }
  | { kind: "service"; id: string; expectedRevision?: number };

type Selection = {
  provider: string;
  model: string;
  reasoningEffort?: string | null;
};
export type AgentConnectionRecovery = {
  reviewId: string;
  before: Selection;
  kind?: "account";
};
export type PendingAgentConnection = Omit<AgentConnectionRecovery, "before"> & {
  before: Selection | null;
  operation: "apply" | "restore";
};
export type DshAccountCatalog = {
  signedIn: boolean;
  models: { id: string; name: string }[];
};
export type AgentConnectionStatus =
  | {
      state: "authorization-required";
      bridgePresent?: boolean;
      canRemember?: boolean;
    }
  | {
      state: "authorized";
      selected: Selection | null;
      configured: boolean;
      selectedTarget: boolean;
      remembered?: boolean;
      bindingId?: string;
      readError?: string;
      currentTarget?: {
        kind: "provider" | "service" | "account";
        name: string;
        model: string;
      };
      recovery?: AgentConnectionRecovery;
      pending?: PendingAgentConnection;
    };

export type AgentConnectionReview = {
  reviewId: string;
  before: Selection | null;
  targetName: string;
  models: string[];
  scope: "new-sessions";
};

type StatusAction =
  | { kind: "status" | "revoke" }
  | { kind: "authorize"; remember?: boolean }
  | { kind: "apply" | "check" | "restore"; reviewId: string };

function connectionCommand<T>(
  agentId: string,
  action:
    | StatusAction
    | { kind: "preview"; target: ConnectionTarget }
    | { kind: "account-models" }
    | { kind: "preview-account"; model: string },
) {
  return command<T>("perform_agent_model_connection", {
    input: { agentId, action },
  });
}

export const agentConnectionApi = {
  status(agentId: string, action: StatusAction = { kind: "status" }) {
    return connectionCommand<AgentConnectionStatus>(agentId, action);
  },
  preview(agentId: string, target: ConnectionTarget) {
    return connectionCommand<AgentConnectionReview>(agentId, {
      kind: "preview",
      target,
    });
  },
  accountModels(agentId: string) {
    return connectionCommand<DshAccountCatalog>(agentId, {
      kind: "account-models",
    });
  },
  previewAccount(agentId: string, model: string) {
    return connectionCommand<AgentConnectionReview>(agentId, {
      kind: "preview-account",
      model,
    });
  },
};

export type LocalBinding = {
  bindingId: string;
  name: string;
  serviceId: string;
  baseUrl: string;
  keyVersion: number;
  revoked: boolean;
};
export type LocalBindingReceipt = {
  bindingId: string;
  operationId: string;
  keyVersion: number;
  state: "pending" | "active" | "cancelled" | "revoked";
};
type LocalOperation = { storeId: string; operationId: string };
export type BudgetWindow = "session" | "daily" | "monthly";
export type BudgetAmounts = { tokens: number | null; usdMicros: number | null };
export type BudgetPolicy = {
  revision: number;
  timezone: string;
  fallbackServiceId: string | null;
  warnPercent: number;
  windows: {
    kind: BudgetWindow;
    primary: BudgetAmounts;
    fallback: BudgetAmounts;
  }[];
};
type Counter = { committed: number; reserved: number; uncertain: number };
export type BudgetAttempt = {
  attemptKey: string;
  observationId: string;
  bindingId: string;
  revision: number;
  createdAt: string;
  model: string;
  providerId: string;
  upstreamRequestId: string | null;
  tier: "primary" | "fallback";
  frozen: BudgetAmounts;
  windows: { kind: BudgetWindow; key: string; reserved: BudgetAmounts }[];
};
export type BudgetOverview = {
  storeId: string;
  policy: BudgetPolicy | null;
  attempts: BudgetAttempt[];
  windows: {
    kind: BudgetWindow;
    key: string;
    tier: "primary" | "fallback";
    limit: BudgetAmounts;
    ledger: { tokens: Counter; usdMicros: Counter };
    warned: boolean;
  }[];
};
type ReviewMetric =
  { kind: "settle"; amount: number } | { kind: "release" } | null;
export type BudgetReview = LocalOperation & {
  bindingId: string;
  attemptKey: string;
  expectedRevision: number;
  upstreamRequestId: string;
  source: string;
  tokens: ReviewMetric;
  usdMicros: ReviewMetric;
};
type ChatInput =
  | { kind: "list" | "budgetBindings" | "budgetWarnings" }
  | {
      kind: "create";
      query: LocalOperation;
      name: string;
      serviceId: string;
      serviceVersion: string;
    }
  | {
      kind: "rotate" | "revoke";
      query: LocalOperation;
      bindingId: string;
      expectedKeyVersion: number;
    }
  | { kind: "resume" | "cancel"; query: LocalOperation }
  | { kind: "readBudget"; bindingId: string }
  | {
      kind: "saveBudget";
      bindingId: string;
      storeId: string;
      policy: BudgetPolicy;
    }
  | { kind: "reviewBudget"; review: BudgetReview }
  | { kind: "requestBudget"; requestId: string };

function localConnection<T>(input: ChatInput) {
  return command<T>("local_chat_connection", { input });
}

export const localConnectionsApi = {
  warnings: () =>
    localConnection<{
      warnings: { id: string; bindingId: string; createdAt: string }[];
    }>({ kind: "budgetWarnings" }),
  list: () =>
    localConnection<{
      storeId: string;
      items: LocalBinding[];
      pending: LocalBindingReceipt[];
    }>({ kind: "list" }),
  write: (input: Exclude<ChatInput, { kind: "list" | "budgetBindings" }>) =>
    localConnection<{
      receipt?: LocalBindingReceipt;
      baseUrl?: string;
      cancelled?: boolean;
      saveError?: string;
    }>(input),
  budgets: () =>
    localConnection<{
      storeId: string;
      items: {
        bindingId: string;
        agentId: string;
        model: string;
        lifecycle?:
          import("@/features/model-services/types").BindingLifecycle | null;
        revoked: boolean;
      }[];
    }>({ kind: "budgetBindings" }),
  budget: (bindingId: string) =>
    localConnection<BudgetOverview>({ kind: "readBudget", bindingId }),
  saveBudget: (bindingId: string, storeId: string, policy: BudgetPolicy) =>
    localConnection<BudgetPolicy>({
      kind: "saveBudget",
      bindingId,
      storeId,
      policy,
    }),
  review: (review: BudgetReview) =>
    localConnection<{ attempt: BudgetAttempt }>({
      kind: "reviewBudget",
      review,
    }),
  attempt: (requestId: string) =>
    localConnection<{ storeId: string; attempt: BudgetAttempt | null }>({
      kind: "requestBudget",
      requestId,
    }),
};
