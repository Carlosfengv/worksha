export type OnboardingKind =
  "native" | "antigravity" | "dsh" | "grok" | "external";

export type AntigravityQuota = {
  observedAtMs: number;
  buckets: {
    id: string;
    remaining: number | null;
    amount: number | null;
    reset: string | null;
    disabled: boolean;
  }[];
};

export type AntigravityStatus = {
  observedAtMs: number;
  usedPercent: number | null;
  runningAgents: number | null;
  completedAgents: number | null;
  backgroundTasks: number | null;
  confirmationPending: boolean;
  estimatedUsd: number | null;
};

export type OnboardingInspectInput = {
  kind: OnboardingKind;
  agentId?: string | null;
};

export type OnboardingSurface = {
  id: string;
  name: string;
  found: boolean;
  path: string;
};

export type OnboardingPathStatus =
  "present" | "missing" | "unmanaged_conflict" | "unavailable";

export type OnboardingPathCheck = {
  id: string;
  label: string;
  path: string;
  kind: "read-file" | "read-dir" | "bridge-install" | "export-file" | string;
  status: OnboardingPathStatus | string;
  detail: string | null;
};

export type OnboardingPreview = {
  agentKind: OnboardingKind | string;
  detectedSurfaces: OnboardingSurface[];
  paths: OnboardingPathCheck[];
  canInstallBridge: boolean;
  bridgeAlreadyInstalled: boolean;
  canAuthorizeDefaultSource: boolean;
  defaultSourceReady: boolean;
  canPersistWatch: boolean;
  notes: string[];
};

export type OnboardingApplyInput = {
  pluginId: string;
  digest: string;
  installBridge?: boolean;
  authorizeDefaultSource?: boolean;
  enableUnifiedDisplay?: boolean;
  persistWatch?: boolean;
  persistMetadata?: boolean;
};

export type OnboardingStepResult = {
  id: string;
  label: string;
  status: "done" | "skipped" | "failed" | string;
  detail: string | null;
};

export type OnboardingApplyResult = {
  completed: boolean;
  steps: OnboardingStepResult[];
  error: string | null;
};
