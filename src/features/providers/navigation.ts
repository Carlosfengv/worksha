import { availableProviderModelIds } from "./catalog";
import type { Provider } from "./types";

export const providerConnectionsHref = "#/providers?tab=connections";
const modelPrefix = "_model:";

export function modelDirectoryId(resourceId?: string) {
  return resourceId?.startsWith(modelPrefix)
    ? resourceId.slice(modelPrefix.length)
    : undefined;
}

export function modelDirectoryHref(
  model: string,
  catalogSources: Provider[],
  storeId?: string,
) {
  const path = `#/providers/${encodeURIComponent(modelPrefix + model)}`;
  if (!storeId || !catalogSources.length) return path;
  const search = new URLSearchParams({ providerStore: storeId });
  for (const provider of catalogSources)
    search.append("directory", `${provider.revision}:${provider.id}`);
  return `${path}?${search}`;
}

export function directorySourceRevisions(search: string, storeId?: string) {
  const references = new Map<string, number>();
  const params = new URLSearchParams(search);
  if (!storeId || params.get("providerStore") !== storeId) return references;
  for (const value of params.getAll("directory")) {
    const match = /^(\d+):(.+)$/.exec(value);
    if (match && Number.isSafeInteger(Number(match[1])))
      references.set(match[2], Number(match[1]));
  }
  return references;
}

export function providerModelsHref(providerId: string, model?: string) {
  const search = new URLSearchParams({ tab: "models" });
  if (model) search.set("model", model);
  return `#/providers/${encodeURIComponent(providerId)}?${search}`;
}

export type ProviderModelSelection = {
  providerId: string;
  model: string;
  revision: number;
  storeId: string;
};

export function providerModelSearch(selection: ProviderModelSelection) {
  return new URLSearchParams({
    providerId: selection.providerId,
    model: selection.model,
    providerRevision: String(selection.revision),
    providerStore: selection.storeId,
  });
}

export function readProviderModelSelection(
  search: string,
): ProviderModelSelection | undefined {
  const params = new URLSearchParams(search);
  const providerId = params.get("providerId");
  const model = params.get("model");
  const revisionText = params.get("providerRevision");
  const storeId = params.get("providerStore");
  if (
    !providerId ||
    !model ||
    model.length > 200 ||
    !revisionText ||
    !/^\d+$/.test(revisionText) ||
    !storeId
  )
    return undefined;
  const revision = Number(revisionText);
  return Number.isSafeInteger(revision)
    ? { providerId, model, revision, storeId }
    : undefined;
}

export function providerBindingHref(
  agentId: string,
  selection: ProviderModelSelection,
) {
  const search = providerModelSearch(selection);
  search.set("tab", "connection");
  return `#/agents/${encodeURIComponent(agentId)}?${search}`;
}

export function selectedProviderModel(
  providers: Provider[],
  storeId: string | undefined,
  selection: ProviderModelSelection | undefined,
) {
  if (!selection || storeId !== selection.storeId) return undefined;
  return providers.find(
    (provider) =>
      provider.id === selection.providerId &&
      provider.configured &&
      provider.revision === selection.revision &&
      availableProviderModelIds(provider).includes(selection.model),
  );
}
