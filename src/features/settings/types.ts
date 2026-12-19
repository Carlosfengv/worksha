import type { Usage } from "@/shared/types/usage";
import type { ProviderCostTotals } from "@/features/providers/types";

export interface Settings {
  captureContent: boolean;
  retentionDays: 7 | 30 | 90;
}

export interface RequestCaptureSettings {
  enabled: boolean;
  maxMib: number;
  maxRequests: number;
}

export interface NativeStorageSettings {
  enabled: boolean;
  directory: string | null;
  maxSessions: number;
  maxMib: number;
  retentionDays: number | null;
  search: boolean;
  bodies: boolean;
  localWarehouse: boolean;
  clickhouse: { url: string; database: string; user: string } | null;
}

export interface NativeStorageStatus {
  storeId: string;
  revision: number;
  value: NativeStorageSettings;
  credentialSaved: boolean;
  path: string;
  bytes: number;
  count: number | null;
  evicted: number | null;
  restored: number;
  facts: number | null;
  pending: number | null;
  daily: { day: string; calls: number; tokens: number | null }[];
  error: string | null;
  lastScan: string | null;
  lastSync: string | null;
  syncError: string | null;
}

export interface NativeStorageUpdate {
  storeId: string;
  revision: number;
  value: NativeStorageSettings;
  password?: string;
  rebuild: boolean;
}

export interface RequestCaptureStatus {
  storeId: string;
  revision: number;
  value: RequestCaptureSettings;
  usedBytes: number;
  usedRequests: number;
}

export interface RequestCaptureUpdate {
  storeId: string;
  expectedRevision: number;
  value: RequestCaptureSettings;
}

export interface SettingsUpdate {
  storeId: string;
  value: Settings;
  expectedRevision: number;
  operationId: string;
}

export interface SettingsSaved {
  value: Settings;
  revision: number;
  operationId: string;
}

export interface ScopedSettingsSaved extends SettingsSaved {
  storeId: string;
}
export interface SettingsWriteProtocol {
  version: number;
  storeId: string;
  receiptLimit: number;
}

export interface GatewayClient {
  id: string;
  name: string;
  agent: string;
  providerId: string;
  models: string[];
  concurrency: number;
  active: number;
  enabled: boolean;
  createdAt: string;
}
export interface GatewayClientUsage {
  requests7d: number;
  errors7d: number;
  throttled429Count7d: number;
  usage7d: Usage;
  cost7d: ProviderCostTotals;
  lastPeer?: string | null;
  lastActiveAt?: string | null;
}
export interface GatewayStatus {
  listen: string | null;
  persistent: boolean;
  concurrency: number | null;
  active: number | null;
  clients: GatewayClient[];
  clientUsage?: Record<string, GatewayClientUsage>;
  writeProtocol?: {
    version: 1;
    storeId: string;
    maxClients: number;
    secretReplay: false;
  };
}
export interface GatewayClientDraft {
  name: string;
  agent: "claude" | "codex" | "opencode";
  providerId: string;
  models: string[];
  concurrency: number;
}

export type GatewayClientFileResult =
  | { status: "cancelled" }
  | {
      status: "saved";
      id: string;
      fileName: string;
      sourceInstanceId?: string;
      sourceCurrent?: boolean;
    };

export type GatewayOperationRequest = {
  storeId: string;
  operationId: string;
  action:
    | { kind: "create"; draft: GatewayClientDraft }
    | { kind: "revoke"; clientId: string };
};
export type GatewayOperationOutcome = {
  request: GatewayOperationRequest;
  receipt: {
    apiVersion: 1;
    storeId: string;
    operationId: string;
    action: "create" | "revoke";
    clientId: string;
    listen: string;
    completedAt: string;
  };
};
export type PendingGatewayOperation = {
  request: GatewayOperationRequest;
  compensationOperationId?: string;
};
export type GatewayOperationFileResult =
  | { status: "cancelled" }
  | { status: "notIssued"; reason: string }
  | ({
      sourceInstanceId: string;
      sourceCurrent: boolean;
      outcome: GatewayOperationOutcome;
    } & (
      | { status: "saved"; fileName: string }
      | { status: "issued" }
      | { status: "receipt"; key: string }
      | {
          status: "revoked";
          compensation: GatewayRevocation;
          reason: string;
        }
    ));
export type GatewayRevocation =
  | { status: "committed"; outcome: GatewayOperationOutcome }
  | { status: "alreadyRevoked"; request: GatewayOperationRequest };
