import { availableProviderModelIds } from "@/features/providers/catalog";
import type {
  Provider,
  ProviderVerification,
  UpstreamAccountRef,
} from "@/features/providers/types";
import type { ModelService, ModelServiceDraft } from "./types";

export interface ServiceVerificationWarning {
  modelId: string;
  modelName: string;
  message: string;
}

export interface ServiceVerificationSummary {
  total: number;
  passed: number;
  warnings: ServiceVerificationWarning[];
}

type VerificationStep =
  | {
      kind: "missing";
      modelId: string;
      label: string;
    }
  | {
      kind: "probe";
      index: number;
      modelId: string;
      label: string;
      accountSuffix: string;
      sourceId: string;
      sourceRevision: number;
      model: string;
      account?: UpstreamAccountRef;
    };

function collectVerificationSteps(
  draft: ModelServiceDraft,
  providers: Provider[],
  previous?: ModelService | null,
): VerificationStep[] {
  const checked = new Set<string>();
  const steps: VerificationStep[] = [];
  for (const [index, model] of draft.models.entries()) {
    if (model.child) continue;
    const label = model.name || model.model || "模型";
    const source = providers.find(
      (p) => p.id === model.providerId && p.configured,
    );
    if (!source || !availableProviderModelIds(source).includes(model.model)) {
      steps.push({ kind: "missing", modelId: model.id, label });
      continue;
    }
    const old = previous?.models.find((m) => m.id === model.id);
    const unchanged =
      old &&
      !old.child &&
      old.provider.id === source.id &&
      old.provider.revision === source.revision &&
      old.provider.model === model.model &&
      JSON.stringify(old.capabilities) === JSON.stringify(model.capabilities);
    const pool = draft.routingPolicy?.accountPools?.find(
      (p) => p.modelId === model.id,
    );
    const previousPool = previous?.routingPolicy?.accountPools?.find(
      (p) => p.modelId === model.id,
    );
    const accounts = pool?.accounts.length ? pool.accounts : [undefined];
    for (const [accountIndex, account] of accounts.entries()) {
      if (
        unchanged &&
        (account
          ? previousPool?.accounts.some(
              (a) => a.id === account.id && a.revision === account.revision,
            )
          : !previousPool?.accounts.length)
      )
        continue;
      const key = JSON.stringify([
        source.id,
        source.revision,
        model.model,
        account,
      ]);
      if (checked.has(key)) continue;
      checked.add(key);
      steps.push({
        kind: "probe",
        index,
        modelId: model.id,
        label,
        accountSuffix: account
          ? ` · 账号 ${accountIndex + 1}/${accounts.length}`
          : "",
        sourceId: source.id,
        sourceRevision: source.revision,
        model: model.model,
        account,
      });
    }
  }
  return steps;
}

export async function probeServiceModels(
  draft: ModelServiceDraft,
  providers: Provider[],
  progress: (message: string) => void,
  verify: (
    id: string,
    revision: number,
    model: string,
    account?: UpstreamAccountRef,
  ) => Promise<ProviderVerification>,
  previous?: ModelService | null,
  isCurrent: () => boolean = () => true,
): Promise<ServiceVerificationSummary> {
  const warnings: ServiceVerificationWarning[] = [];
  let total = 0;
  let passed = 0;
  for (const step of collectVerificationSteps(draft, providers, previous)) {
    if (!isCurrent()) throw new Error("验证已取消。");
    total += 1;
    if (step.kind === "missing") {
      warnings.push({
        modelId: step.modelId,
        modelName: step.label,
        message: "来源不存在或模型未启用",
      });
      continue;
    }
    progress(
      `正在验证 ${step.index + 1}/${draft.models.length} · ${step.label}${step.accountSuffix}`,
    );
    try {
      const result = await verify(
        step.sourceId,
        step.sourceRevision,
        step.model,
        step.account,
      );
      if (!isCurrent()) throw new Error("验证已取消。");
      if (result.state === "verified") {
        passed += 1;
      } else {
        warnings.push({
          modelId: step.modelId,
          modelName: `${step.label}${step.accountSuffix}`,
          message: result.message || "验证未通过",
        });
      }
    } catch (error) {
      if (!isCurrent()) throw error;
      warnings.push({
        modelId: step.modelId,
        modelName: `${step.label}${step.accountSuffix}`,
        message: error instanceof Error ? error.message : String(error),
      });
    }
  }
  return { total, passed, warnings };
}

export async function verifyServiceModels(
  draft: ModelServiceDraft,
  providers: Provider[],
  progress: (message: string) => void,
  verify: (
    id: string,
    revision: number,
    model: string,
    account?: UpstreamAccountRef,
  ) => Promise<ProviderVerification>,
  previous?: ModelService | null,
  isCurrent: () => boolean = () => true,
) {
  for (const step of collectVerificationSteps(draft, providers, previous)) {
    if (!isCurrent()) throw new Error("验证已取消，未提交模型服务。");
    if (step.kind === "missing") {
      throw new Error(`${step.label}：来源不存在或模型未启用`);
    }
    progress(
      `正在验证 ${step.index + 1}/${draft.models.length} · ${step.label}${step.accountSuffix}`,
    );
    const result = await verify(
      step.sourceId,
      step.sourceRevision,
      step.model,
      step.account,
    );
    if (!isCurrent()) throw new Error("验证已取消，未提交模型服务。");
    if (result.state !== "verified")
      throw new Error(`${step.label}：${result.message}`);
  }
}
