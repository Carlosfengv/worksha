import type { ModelCapabilities } from "@/features/model-services/types";

export const IAM_PLUGIN_ID = "builtin.iam";

export type Role = "owner" | "member";
export interface Account {
  id: string;
  username: string;
  displayName: string;
  role: Role;
  enabled: boolean;
  revision: number;
}
export interface IamStatus {
  enabled: boolean;
  available: boolean;
  account: Account | null;
}
export interface SetupPermit {
  operationId: string;
  recoveryCode: string;
}
export interface Resource {
  id: string;
  name: string;
}
export interface ResourceDetail extends Resource {
  models: string[];
  creator: string;
  tenantId: string;
}
export interface MemberDailyQuota {
  limit: number;
  used: number;
  reserved: number;
  uncertain: number;
  remaining: number;
  resetsAt: string;
}
export type IamBindingAgent = "claude" | "opencode";

export interface RemoteModelService extends Resource {
  model: string;
  bindingTargetId?: string;
  capabilities: ModelCapabilities;
  dailyQuota: MemberDailyQuota;
}
export type ClientConnection =
  | { state: "disconnected" }
  | { state: "expired"; endpoint: string; username: string }
  | { state: "unavailable"; endpoint: string; displayName: string }
  | {
      state: "connected";
      endpoint: string;
      displayName: string;
      services: RemoteModelService[];
    };
export interface ClientLogin {
  endpoint: string;
  username: string;
  password: string;
}
export interface MemberQuota {
  serviceId: string;
  revision: number;
  daily: MemberDailyQuota | null;
}
export interface MemberQuotas {
  storeId: string;
  quotas: MemberQuota[];
}
export interface SetMemberQuota {
  storeId: string;
  accountId: string;
  serviceId: string;
  expectedRevision: number;
  dailyTokens: number;
}
export interface AccountInput {
  username: string;
  displayName: string;
  password: string;
}
export type AccountEdit = Pick<
  Account,
  "displayName" | "role" | "enabled" | "revision"
>;

export interface ChangePassword {
  accountId: string;
  revision: number;
  password: string;
  currentPassword?: string;
}
