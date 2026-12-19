import bundledPackages from "../../../sdk/plugins/bundled-sources.json";
import type { Review, Status } from "../../../contracts/plugins/sources/types";
import { bundledAntigravityManifest } from "./bundled-antigravity";
import { bundledDshManifest } from "./bundled-dsh";

export const GROK_PLUGIN_ID = "dev.grok-build.cli";
export const ANTIGRAVITY_PLUGIN_ID = bundledAntigravityManifest.id;

export function isGrokSource(
  status: Pick<Status, "grokSupported"> | Pick<Review, "grokSupported">,
) {
  return status.grokSupported === true;
}

const bundled = [
  {
    manifest: bundledDshManifest as Status["manifest"],
    ...bundledPackages["net.worksha.dsh-desktop"],
  },
  {
    manifest: bundledAntigravityManifest as Status["manifest"],
    ...bundledPackages["net.worksha.antigravity.source"],
  },
] satisfies Pick<Status, "manifest" | "digest" | "signingKey">[];

export function nativeHistoryKind(pluginId: string, digest: string) {
  const exact = bundled.some(
    (source) => source.digest === digest && source.manifest.id === pluginId,
  );
  if (!exact) return null;
  return pluginId === ANTIGRAVITY_PLUGIN_ID ? "antigravity" : "dsh";
}

export function historyScope(kind: "dsh" | "antigravity") {
  return kind === "dsh"
    ? "~/.dsh/sessions 下的会话日志"
    : "~/.gemini/antigravity 和 antigravity-cli 的 brain 目录内的对话日志";
}

export function matchesBundledSource(
  status: Pick<Status, "manifest" | "signingKey">,
) {
  return bundled.some(
    ({ manifest, signingKey }) =>
      manifest.id === status.manifest.id &&
      manifest.publisher === status.manifest.publisher &&
      signingKey === status.signingKey,
  );
}

export function sourcePluginName(
  status: Pick<Status, "manifest" | "signingKey">,
) {
  const { manifest } = status;
  if (matchesBundledSource(status)) {
    const products = manifest.source?.products ?? [];
    return products.length === 1
      ? products[0].displayName
      : manifest.displayName;
  }
  return manifest.id === "net.worksha.hermes.agent"
    ? "Hermes Agent · JSONL 归档"
    : manifest.displayName;
}

export type SourceCatalogEntry = Status & { installed: boolean; name: string };

export function sourceCatalogEntries(
  items: readonly Status[],
): SourceCatalogEntry[] {
  const installed = items.map((item) => ({
    ...item,
    installed: true,
    name: sourcePluginName(item),
  }));
  const installedBundledIds = new Set(
    items.filter(matchesBundledSource).map(({ manifest }) => manifest.id),
  );
  const available = bundled
    .filter(({ manifest }) => !installedBundledIds.has(manifest.id))
    .map(({ manifest, digest, signingKey }): SourceCatalogEntry => ({
      manifest,
      digest,
      signingKey,
      name: sourcePluginName({ manifest, signingKey }),
      installed: false,
      enabled: false,
      runtimeActive: false,
      publisherTrusted: false,
      activationEpoch: "0",
      grantRevision: "0",
      sourceAuthorized: false,
      unifiedAuthorized: false,
      persistMetadata: false,
      freshness: "unread",
    }));
  return [...installed, ...available];
}

export function bundledSourceAgentHref(manifest: Status["manifest"]) {
  const product = manifest.source?.products[0];
  return product
    ? `#/agents/${encodeURIComponent(`${manifest.id}:${product.id}`)}?tab=connection`
    : "#/agents";
}
