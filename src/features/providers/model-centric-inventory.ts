import type { Provider, ProviderUsage } from "./types";

interface AvailableModelChannel {
  id: string;
  vendorName: string;
  ttftP95Ms: number | null;
  ttftSamples: number;
}

export function buildAvailableModelsInventory({
  providers,
  usage,
}: {
  providers: readonly Provider[];
  usage?: ProviderUsage | null;
}) {
  const groups = new Map<string, AvailableModelChannel[]>();
  const samples = new Map(
    (usage?.providerModels ?? []).map((row) => [
      JSON.stringify([row.providerId, row.model]),
      row.totals,
    ]),
  );

  for (const provider of providers) {
    if (!provider.configured) continue;
    const disabled = new Set(
      (provider.disabledModels ?? []).map((model) => model.trim()),
    );
    const declared = new Set(
      [provider.model, ...provider.models].map((model) => model.trim()),
    );
    for (const model of declared) {
      if (!model || disabled.has(model)) continue;
      const timing = samples.get(JSON.stringify([provider.id, model]));
      const ttftSamples = timing?.ttftSamples ?? 0;
      const channels = groups.get(model) ?? [];
      channels.push({
        id: provider.id,
        vendorName: provider.name,
        ttftP95Ms: ttftSamples > 0 ? (timing?.ttftP95Ms ?? null) : null,
        ttftSamples,
      });
      groups.set(model, channels);
    }
  }

  return [...groups.entries()]
    .map(([model, channels]) => {
      channels.sort(
        (a, b) =>
          (a.ttftP95Ms ?? Infinity) - (b.ttftP95Ms ?? Infinity) ||
          a.vendorName.localeCompare(b.vendorName),
      );
      return { model, channels, bestTtftMs: channels[0]?.ttftP95Ms ?? null };
    })
    .sort(
      (a, b) =>
        b.channels.length - a.channels.length || a.model.localeCompare(b.model),
    );
}
