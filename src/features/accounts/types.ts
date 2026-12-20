export interface AccountSnapshot {
  identity: string | null;
  plan: string | null;
  accountType: "subscription" | "api";
  windows: {
    id: string;
    label: string;
    usedPercent: number | null;
    remainingPercent: number | null;
    resetsAt: number | null;
    durationMins: number | null;
    remainingAmount?: number | null;
    disabled?: boolean;
  }[];
  money: {
    label: string;
    amount: string | null;
    currency: string;
    kind: string;
    period: string | null;
    resetsAt: string | null;
  }[];
  resetCredits: {
    availableCount: number | null;
    detailsComplete: boolean;
    expirations: (number | null)[];
    accessMode: string;
    reason: string;
  };
  asOf: string;
  validForSeconds: number;
  source: string;
  notes: string[];
}

export type RoutingQuotaStatus =
  | "exhausted"
  | "recovery"
  | "recovering"
  | "recoveryCooling"
  | "recovered"
  | "unknown";

export interface BillingAccount {
  quotaHistory?: {
    state: "ready" | "empty" | "unavailable";
    samples: {
      windowId: string;
      windowLabel: string;
      resetsAt: number | null;
      observedAt: string;
      usedPercent: number | null;
      remainingPercent: number | null;
      plan: string | null;
      identityVerified: boolean;
      scope: "account" | "credential" | "source";
      segment: number | null;
    }[];
  };
  id: string;
  name: string;
  accountType: "subscription" | "api";
  scope: string;
  providerId: string | null;
  upstreamAccount?: { id: string; revision: number };
  routingQuota?: RoutingQuotaStatus;
  declaredFor: string[];
  sourceRevision: string;
  codexRead?: { authorized: boolean; historical: boolean };
  automatic?: string | null;
  automaticPaused?: boolean;
  retryAt?: number;
  readable: boolean;
  officialUrl: string | null;
  state: string;
  error: string | null;
  snapshot: AccountSnapshot | null;
}

export interface Accounts {
  accounts: BillingAccount[];
  asOf: string;
}

export interface ClaudeStatusLineStatus {
  config: {
    configPath: string;
    revision: string;
    state: "installed" | "disabled" | "custom" | "replaced";
    pending: string | null;
  };
  received: boolean;
}

export interface ClaudeStatusLinePreview {
  reviewId: string;
  configPath: string;
  enabled: boolean;
  statusLine: { command: string; type: "command" } | null;
}
