import bundledPackages from "../../../sdk/plugins/bundled-sources.json";
import type { Status } from "../../../contracts/plugins/sources/types";
import { bundledDshManifest } from "./bundled-dsh";

export function isGrokSource(status: Pick<Status, "manifest" | "digest">) {
  return (
    status.manifest.id === "dev.grok-build.cli" &&
    status.digest ===
      "53307b2d7172a2594f6f8556b160391f86f5eb7330cbb563e1d37ac22695bcb9"
  );
}

const bundled = [
  {
    manifest: bundledDshManifest as Status["manifest"],
    ...bundledPackages["net.worksha.dsh-desktop"],
  },
] satisfies Pick<Status, "manifest" | "digest" | "signingKey">[];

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
    return bundledDshManifest.source.products[0].displayName;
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
