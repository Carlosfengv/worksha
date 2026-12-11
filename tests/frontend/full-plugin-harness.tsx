import { createRoot } from "react-dom/client";
import { IconProvider } from "@/lib/icon-context";
import { FullPluginManager } from "@/features/plugins/full-manager";
import { fullPluginsApi } from "@/features/plugins/api";
import { domainApi } from "@/features/domain/api";
import manifestJson from "../../sdk/plugins/examples/full-history/package/manifest.json";
import type { Manifest, Status } from "../../contracts/plugins/sources/types";
import "@/styles/globals.css";

const grok = new URLSearchParams(window.location.search).has("grok");
const failFirstGrokConnect = new URLSearchParams(window.location.search).has(
  "grok-connect-fail",
);
let remainingGrokConnectFailures = failFirstGrokConnect ? 1 : 0;
const manifest = {
  ...manifestJson,
  ...(grok ? { id: "dev.grok-build.cli" } : {}),
} as Manifest;
const canPersistWatch = new URLSearchParams(window.location.search).has(
  "watch",
);
let persistWatch = false;
let status: Status = {
  manifest,
  digest: grok
    ? "53307b2d7172a2594f6f8556b160391f86f5eb7330cbb563e1d37ac22695bcb9"
    : "a".repeat(64),
  signingKey: "b".repeat(64),
  enabled: canPersistWatch,
  runtimeActive: canPersistWatch,
  publisherTrusted: true,
  activationEpoch: "1",
  grantRevision: "1",
  sourceAuthorized: canPersistWatch,
  ...(grok ? { grokSupported: true } : {}),
  sourceLabel: canPersistWatch ? "/managed/fixture.jsonl" : null,
  unifiedAuthorized: false,
  persistMetadata: false,
  freshness: "unread",
  factSummary: null,
  problem: null,
};
let installed = canPersistWatch;
const calls: { operation: string; input?: unknown }[] = [];
fullPluginsApi.list = async () => {
  calls.push({ operation: "list" });
  return {
    apiVersion: "1.0.0",
    items: installed ? [structuredClone(status)] : [],
  };
};
fullPluginsApi.inspect = async () => {
  calls.push({ operation: "inspect" });
  return {
    packageRef: "review-one",
    digest: status.digest,
    manifest,
    signingKey: status.signingKey,
    trustedPublisher: false,
    ...(grok ? { grokSupported: true } : {}),
    compressedBytes: "100",
    expandedBytes: "200",
  };
};
fullPluginsApi.install = async (input) => {
  calls.push({ operation: "install", input });
  installed = true;
  return structuredClone(status);
};
fullPluginsApi.change = async (input) => {
  calls.push({ operation: "state", input });
  status = {
    ...status,
    grantRevision: String(BigInt(status.grantRevision) + 1n),
  };
  if (input.action === "enable") status.enabled = status.runtimeActive = true;
  if (input.action === "disable") {
    status.enabled = status.runtimeActive = false;
    status.sourceAuthorized = status.unifiedAuthorized = false;
  }
  if (input.action === "revoke-grants")
    status.sourceAuthorized = status.unifiedAuthorized = false;
  return structuredClone(status);
};
domainApi.connectGrok = async (query) => {
  calls.push({ operation: "connect-grok", input: query });
  if (remainingGrokConnectFailures > 0) {
    remainingGrokConnectFailures -= 1;
    throw new Error(
      "未找到本机 Grok CLI 数据目录（~/.grok），请先运行一次 Grok CLI。",
    );
  }
  status.enabled =
    status.runtimeActive =
    status.sourceAuthorized =
    status.unifiedAuthorized =
    status.grokConnected =
      true;
  return { updated: true };
};
domainApi.authorizeSource = async (query) => {
  calls.push({ operation: "authorize", input: query });
  status.sourceAuthorized = true;
  status.sourceLabel = "/managed/fixture.jsonl";
  status.grantRevision = String(BigInt(status.grantRevision) + 1n);
  return { updated: true };
};
domainApi.refreshSource = async (query) => {
  calls.push({ operation: "refresh", input: query });
  status.freshness = "current";
  return { updated: true };
};
domainApi.prepareConsent = async (query) => ({
  ...query,
  reviewRef: "consent-current",
  resourceLabel: status.sourceLabel,
  sourceAuthorized: status.sourceAuthorized,
  unifiedAuthorized: status.unifiedAuthorized,
  persistMetadata: status.persistMetadata,
  canPersistWatch,
  persistWatch,
});
domainApi.consent = async (input) => {
  calls.push({ operation: "consent", input });
  status.unifiedAuthorized = input.enabled;
  status.persistMetadata = input.persistMetadata;
  persistWatch = input.persistWatch ?? false;
  return { updated: true };
};
declare global {
  interface Window {
    fullPluginFixture: { calls: typeof calls };
  }
}
window.fullPluginFixture = { calls };
createRoot(document.getElementById("root")!).render(
  <IconProvider>
    <main className="h-dvh overflow-y-auto p-4">
      <FullPluginManager />
    </main>
  </IconProvider>,
);
