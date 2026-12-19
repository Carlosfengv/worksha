import type {
  UpstreamRecovery,
  UpstreamRecoveryState,
} from "@/features/providers/types";

export const accountStrategies = [
  "priority",
  "round-robin",
  "weighted",
  "quota-reset",
  "quota-remaining",
  "quota-pace",
] as const;

export interface AccountPool {
  modelId: string;
  accounts: UpstreamAccountRef[];
  strategy?: (typeof accountStrategies)[number];
  affinity?: "off" | "prefer" | "strict";
  weights?: Record<string, number>;
}

export const routingAgents = [
  "claude",
  "opencode",
  "opencode-cli",
  "opencode-desktop",
  "codex",
  "hermes",
] as const;

export interface RouteRule {
  id: string;
  name: string;
  modelId: string;
  agent?: (typeof routingAgents)[number];
  projectId?: string;
  tools?: boolean;
  stream?: boolean;
  minInputTokens?: number;
  intent?: string;
}

export interface IntentClassifier {
  modelId: string;
  account?: UpstreamAccountRef;
}

export interface RoutingPolicy {
  enabled: boolean;
  order: string[];
  disabledModels: string[];
  fallbackOnFailure: boolean;
  fallbackOnRateLimit: boolean;
  fallbackOnAccessDenied?: boolean;
  maxAttempts: number;
  deadlineSeconds: number;
  cooldownSeconds: number;
  accountPools?: AccountPool[];
  fallbackAcrossModels?: boolean;
  rules?: RouteRule[];
  intentClassifier?: IntentClassifier;
  limits: {
    modelId: string;
    maxConcurrent: number;
    requestsPerMinute: number;
  }[];
}
export const defaultRoutingPolicy = (): RoutingPolicy => ({
  enabled: false,
  order: [],
  disabledModels: [],
  fallbackOnFailure: true,
  fallbackOnRateLimit: true,
  maxAttempts: 3,
  deadlineSeconds: 120,
  cooldownSeconds: 30,
  limits: [],
});
import type { Provider, UpstreamAccountRef } from "@/features/providers/types";
export interface AgentConnectionIntent {
  agentId: string;
  serviceId: string;
  storeId: string;
  expectedRevision: string;
  expectedServiceRevision: number;
  sync: boolean;
}
export interface ConnectionApproval {
  intent: AgentConnectionIntent;
  digest: string;
  expiresAt: number;
}
export interface ServiceAvailability {
  state: "healthy" | "degraded" | "unavailable" | "unknown";
  effectiveModelId: string | null;
}

export function serviceAvailabilityText(
  service: ModelService,
  availability?: ServiceAvailability,
) {
  if (!availability) return "";
  if (availability.state === "healthy") return "首选已验证";
  if (availability.state === "unavailable") return "暂时没有通过验证的可用模型";
  const alternative = service.models.find(
    (m) => m.id === availability.effectiveModelId,
  );
  if (availability.state === "degraded" && alternative)
    return `首选暂不可用，优先使用「${alternative.name}」。首选恢复后，符合条件的新轮次会自动切回。`;
  return "可用性待验证";
}

export interface AgentConnectionPlan {
  availability?: ServiceAvailability;
  approval: ConnectionApproval;
  products: string[];
  effect: "unchanged" | "route" | "configure";
  protocol: string;
  capabilities: ModelCapabilities;
  limitedCatalog: boolean;
  bindingId: string | null;
  generation: string | null;
  verification: {
    storeId: string;
    providerId: string;
    expectedRevision: number;
    model: string;
    upstreamAccount?: import("@/features/providers/types").UpstreamAccountRef;
  }[];
  warnings: string[];
}
export type BindingLifecycle =
  | "managed"
  | "referenced"
  | "pending"
  | "archived"
  | "cleanupPending"
  | "needsReview";

export interface ConnectionInventory {
  schemaVersion: 1;
  storeId: string;
  total: number;
  incompleteSources: string[];
  records: {
    key: string;
    source: string;
    agentId: string | null;
    state: BindingLifecycle | "retired" | "needsAuthorization" | "historical";
  }[];
}

export interface ModelCapabilities {
  contextWindow: number;
  maxOutputTokens: number;
  tools: boolean;
  thinking: boolean;
  inputModalities: string[];
}
export interface ChildServiceRef {
  serviceId: string;
  versionId: string;
}
export interface ServiceModel {
  id: string;
  name: string;
  provider: Provider;
  child?: ChildServiceRef;
  capabilities: ModelCapabilities;
}
export interface ModelService {
  id: string;
  versionId: string;
  revision: number;
  name: string;
  defaultModelId: string;
  models: ServiceModel[];
  publishedAt: string;
  routingPolicy?: RoutingPolicy;
}
export interface ModelServiceDraft {
  routingPolicy?: RoutingPolicy;
  id: string;
  revision: number;
  name: string;
  defaultModelId: string;
  models: {
    id: string;
    name: string;
    providerId: string;
    model: string;
    child?: ChildServiceRef;
    capabilities: ModelCapabilities;
  }[];
}
export interface ServiceAttachment {
  lifecycle?: BindingLifecycle | null;
  bindingId: string;
  serviceId: string;
  installed: ModelService;
  catalogMode?: "full" | "single_alias";
  agentId: string;
  localEndpoint: string;
  attached: boolean;
  referenced: boolean;
  configurationUnknown: boolean;
  directorySyncRequired: boolean;
}
export interface ModelServiceRebindResult {
  binding: import("@/features/providers/types").DynamicBinding;
  attachment: ServiceAttachment;
  hotSwitched: boolean;
  directorySyncRequired: boolean;
}
export type ServicePreviewEntry =
  | { kind: "default" }
  | { kind: "specified"; modelId: string }
  | { kind: "rule"; ruleId: string };

export interface ServicePreviewRequest {
  storeId: string;
  draft: ModelServiceDraft;
  entry: ServicePreviewEntry;
}

export interface ServicePreview {
  storeId: string;
  checkedAt: string;
  entryState: string;
  models: PreviewModel[];
}

export interface PreviewModel {
  id: string;
  name: string;
  scope: string;
  source: string | null;
  model: string | null;
  state: string;
  accounts: PreviewAccount[];
  child: {
    name: string;
    versionId: string;
    revision: number;
    models: PreviewModel[];
  } | null;
}

export interface PreviewAccount {
  label: string | null;
  position: number | null;
  state: string;
  verification:
    | import("@/features/providers/types").UpstreamModelVerification["state"]
    | "unverified";
  verifiedAt: string | null;
  verifyOnPublish: boolean;
  cooldownKnown: boolean;
  cooldown: { untilMs: number; reason: string } | null;
  recovery?: Omit<UpstreamRecovery, "model"> | null;
  quota: string | null;
}
export interface ModelServiceCatalog {
  availability?: Record<string, ServiceAvailability>;
  connectionAgents?: string[];
  writeProtocol?: { version: number; storeId: string; receiptLimit: number };
  routingHealth?: {
    serviceId: string;
    modelId: string;
    status: {
      state: "ready" | "cooling" | "unknown" | UpstreamRecoveryState;
      untilMs: number | null;
      reason?: string;
    };
  }[];
  services: ModelService[];
  attachments: ServiceAttachment[];
}
export const defaultCapabilities = (): ModelCapabilities => ({
  contextWindow: 128000,
  maxOutputTokens: 8192,
  tools: true,
  thinking: false,
  inputModalities: ["text"],
});
export const serviceDraft = (service: ModelService): ModelServiceDraft => ({
  id: service.id,
  revision: service.revision,
  name: service.name,
  defaultModelId: service.defaultModelId,
  routingPolicy: service.routingPolicy ?? defaultRoutingPolicy(),
  models: service.models.map((m) => ({
    id: m.id,
    name: m.name,
    providerId: m.child ? "" : m.provider.id,
    model: m.child ? "" : m.provider.model,
    ...(m.child ? { child: { ...m.child } } : {}),
    capabilities: { ...m.capabilities },
  })),
});
// Mirror the published default alias. Child declarations and hot-switch
// checks still need the shared minimum returned by commonCapabilities.
export function defaultContextWindow(service: ModelService) {
  const policy = service.routingPolicy;
  if (!policy?.enabled) return commonCapabilities(service).contextWindow;
  const scoped = policy.accountPools?.length && !policy.fallbackAcrossModels;
  const eligible = service.models.filter(
    ({ id }) =>
      !policy.disabledModels.includes(id) &&
      (!scoped || id === service.defaultModelId),
  );
  return eligible.length
    ? Math.max(...eligible.map((m) => m.capabilities.contextWindow))
    : commonCapabilities(service).contextWindow;
}

export const commonCapabilities = (
  service: ModelService,
): ModelCapabilities => ({
  contextWindow: Math.min(
    ...service.models.map((m) => m.capabilities.contextWindow),
  ),
  maxOutputTokens: Math.min(
    ...service.models.map((m) => m.capabilities.maxOutputTokens),
  ),
  tools: service.models.every((m) => m.capabilities.tools),
  thinking: false,
  inputModalities: ["text"],
});
