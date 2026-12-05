import builtinPresets from "../../../resources/provider-catalog.json" with { type: "json" };
import type { Provider } from "@/features/providers/types";

export function providerModelIds(provider: Provider): string[] {
  return [
    ...new Set([provider.model, ...provider.models].filter(Boolean)),
  ].sort((a, b) =>
    a === b
      ? 0
      : a === provider.model
        ? -1
        : b === provider.model
          ? 1
          : a.localeCompare(b),
  );
}

export function availableProviderModelIds(provider: Provider): string[] {
  const disabled = new Set(provider.disabledModels ?? []);
  return providerModelIds(provider).filter((id) => !disabled.has(id));
}

export interface ProviderPreset {
  name: string;
  protocol: Provider["protocol"];
  endpoints: Partial<Record<Provider["protocol"], string>>;
  documents?: string;
  model?: string;
}

// Compiled-in contributions share the same metadata as the Rust host.
export function registerProviderPresets(
  contributions: readonly (readonly [string, ProviderPreset])[],
): Readonly<Record<string, ProviderPreset>> {
  const presets: Record<string, ProviderPreset> = Object.create(null);
  for (const [id, preset] of contributions) {
    if (
      !id ||
      presets[id] ||
      !preset.name ||
      !["messages", "responses", "chat-completions"].includes(preset.protocol)
    ) {
      throw new Error("供应商目录贡献无效或重复");
    }
    presets[id] = Object.freeze({
      ...preset,
      endpoints: Object.freeze({ ...preset.endpoints }),
    });
  }
  return Object.freeze(presets);
}
export const providerCatalog = registerProviderPresets(
  builtinPresets.map(
    ({ id, ...preset }) => [id, preset as ProviderPreset] as const,
  ),
);

export function providerVendor(provider: Provider): string {
  return (
    provider.vendor || (providerCatalog[provider.id] ? provider.id : "custom")
  );
}

export function defaultEndpoint(provider: Provider): string | undefined {
  return providerCatalog[providerVendor(provider)]?.endpoints[
    provider.protocol
  ];
}

export function usesDefaultEndpoint(provider: Provider): boolean {
  const endpoint = defaultEndpoint(provider);
  return (
    !!endpoint &&
    provider.endpoint.replace(/\/+$/, "") === endpoint.replace(/\/+$/, "")
  );
}

export type ProviderKeyPolicy = "required" | "optional" | "omit";

export function providerKeyPolicy({
  endpoint,
  vendor,
}: Pick<Provider, "endpoint" | "vendor">): ProviderKeyPolicy {
  try {
    const { hostname, protocol } = new URL(endpoint);
    if (protocol !== "http:" && protocol !== "https:") return "required";
    if (
      hostname === "localhost" ||
      hostname === "[::1]" ||
      /^127(?:\.\d{1,3}){3}$/.test(hostname)
    )
      return "optional";
    const privateAddress =
      /^(?:10\.\d{1,3}|172\.(?:1[6-9]|2\d|3[01])|192\.168)(?:\.\d{1,3}){2}$/.test(
        hostname,
      ) || /^\[f[cd][0-9a-f]{2}:/.test(hostname);
    if (vendor === "ollama" && privateAddress)
      return protocol === "http:" ? "omit" : "optional";
    return "required";
  } catch {
    return "required";
  }
}
