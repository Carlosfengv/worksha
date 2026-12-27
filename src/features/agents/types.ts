import type { CostTotals } from "@/shared/types/cost";
import type { Usage } from "@/shared/types/usage";

export interface AgentInstallation {
  id: string;
  path: string;
  target: string;
  aliases: string[];
  kind: "cli" | "desktop" | "bundled" | "managed" | "managedDesktop";
  update?: {
    version: string;
    source: string;
    status: "current" | "update" | "ahead" | "stale" | "preview";
  } | null;
  parent: string | null;
  channel: string;
  version: string | null;
  evidence: string;
  onPath: boolean;
  executable: boolean;
  matchedProcesses: number | null;
  selectable: boolean;
  baseline: string | null;
  belowBaseline: boolean | null;
  bridges: {
    name: string;
    version: string;
    requirement: string;
    matches: boolean | null;
  }[];
}

export interface InstallationGroup {
  agentId: string;
  name: string;
  history: "dsh" | "antigravity" | null;
  installations: AgentInstallation[];
  preferredId: string | null;
  canChoose: boolean;
  taskCli?: boolean;
  releases?: AgentRelease[];
  rollback?: string | null;
  operations?: {
    id: string;
    at: string;
    action: string;
    from: string;
    to: string;
    result: "pending" | "interrupted" | "failed" | "cancelled" | "succeeded";
    message: string;
  }[];
  activeOperation?: string | null;
}

export interface AgentRelease {
  source: string;
  label: string;
  managed: boolean;
  latestOnly?: boolean;
  desktop: boolean;
  major: number | null;
  latest: string | null;
  checkedAt: string | null;
  stale: boolean;
  error: string | null;
  warnings: string[];
}

export interface VersionPreview {
  id: string;
  action: string;
  from: string;
  fromPath: string | null;
  to: string;
  path: string | null;
  source: string;
  integrity: string | null;
  size: number | null;
  warnings: string[];
  expiresAt: string;
}

export interface VersionProgress {
  id: string;
  status: "running" | "cancelling" | "succeeded" | "failed" | "cancelled";
  message: string;
  bytes: number;
  cancellable: boolean;
}

export interface InstallationInventory {
  checkedAt: string;
  groups: InstallationGroup[];
}

export interface MemoryFile {
  id: string;
  name: string;
  path: string;
  scope: string;
  project: string | null;
  sizeBytes: number;
  modifiedAt: string | null;
}
export interface MemorySnapshot {
  agentId: string;
  sharedAgents: string[];
  files: MemoryFile[];
  selected: { id: string; text: string; truncated: boolean } | null;
  asOf: string;
  limited: boolean;
  warnings: string[];
}

export interface AgentUsageQuery {
  agent: string;
  source: "native" | "gateway" | "unified";
  days?: number;
  window?: string;
  provider?: string;
  model?: string;
  cursor?: string;
}

export interface ModelUsageTotals {
  cost?: CostTotals;
  attempts: number;
  missingUsage: number;
  usage: Usage;
  reported: Record<keyof Usage, number>;
}

export interface AgentUsage {
  query: AgentUsageQuery;
  asOf: string;
  sourceAsOf: string;
  sourceState: string;
  nativeSourceState?: string;
  nativeSourceError?: string | null;
  summary: ModelUsageTotals;
  providers: {
    id: string;
    name: string | null;
    endpoint: string | null;
    routeRevision: number | null;
  }[];
  items: {
    source?: "native" | "gateway";
    providerId: string;
    routeRevision: number | null;
    provider: string | null;
    endpoint: string | null;
    model: string | null;
    totals: ModelUsageTotals;
    lastSeen: string | null;
    sessionId: string | null;
    requestId: string | null;
  }[];
  total: number;
  nextCursor: string | null;
  missingTime: number;
}
