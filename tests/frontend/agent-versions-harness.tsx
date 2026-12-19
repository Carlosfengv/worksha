import { createRoot } from "react-dom/client";
import { IconProvider } from "@/lib/icon-context";
import { AgentVersions } from "@/features/agents/components/agent-versions";
import { agentVersionsApi } from "@/features/agents/api";
import type {
  AgentInstallation,
  InstallationGroup,
} from "@/features/agents/types";
import { domainApi } from "@/features/domain/api";
import { SourceAccessControls } from "@/features/plugins/source-access-controls";
import { sourceCatalogEntries } from "@/features/plugins/bundled-sources";
import "@/styles/globals.css";

const params = new URLSearchParams(location.search);
const make = (
  version: string,
  kind: AgentInstallation["kind"],
): AgentInstallation => ({
  id: kind,
  kind,
  path: "/Users/test/bin/" + kind,
  target: "/Users/test/bin/" + kind,
  aliases: [],
  version,
  channel: "本机安装",
  parent: null,
  evidence: "测试夹具",
  onPath: kind === "cli",
  executable: true,
  matchedProcesses: null,
  selectable: kind !== "desktop",
  baseline: null,
  belowBaseline: null,
  bridges: [],
});
const group: InstallationGroup = {
  agentId: "opencode",
  name: "OpenCode",
  history: null,
  canChoose: true,
  preferredId: params.has("missing") ? "missing" : null,
  installations: [
    make("1.18.13", "cli"),
    make("2.4.5", "desktop"),
    { ...make("2.4.5", "bundled"), parent: "/Applications/OpenCode.app" },
  ],
};
const events: string[] = [];
Object.assign(window, { versionEvents: events });
if (params.has("updates")) {
  group.preferredId = "cli";
  group.rollback = "Worksha 受管 · 1.16.1";
  group.releases = [1, 2].map((major) => ({
    major,
    source:
      major === 1 ? "opencode-darwin-arm64" : "@opencode/cli-darwin-arm64",
    label: "CLI " + major + ".x · npm",
    managed: true,
    desktop: false,
    latest: null,
    checkedAt: null,
    stale: false,
    error: null,
    warnings: [],
  }));
  const vendor = params.get("agent");
  const latest =
    vendor === "codex" ? "0.177.4" : vendor === "dsh" ? "0.3.0-rc.1" : "1.5.30";
  const kind = vendor === "dsh" ? "managedDesktop" : "managed";
  if (vendor) {
    group.agentId = vendor;
    group.name = vendor;
    group.taskCli = false;
    group.preferredId = null;
    group.rollback = null;
    group.installations = [];
    group.releases = [
      {
        ...group.releases[0],
        major: null,
        desktop: vendor === "dsh",
        source: vendor,
        latestOnly: vendor !== "codex",
        label: vendor === "dsh" ? "桌面应用" : "独立 CLI",
      },
    ];
    if (vendor !== "dsh")
      group.releases.push({
        ...group.releases[0],
        source: vendor + "-desktop",
        label: "桌面应用",
        desktop: true,
        managed: false,
      });
    agentVersionsApi.reveal = async (agent, id) => {
      events.push("reveal:" + agent + ":" + id);
    };
  }
  agentVersionsApi.check = async () => {
    events.push("check");
    for (const release of group.releases ?? []) {
      release.latest = vendor
        ? latest
        : release.major === 1
          ? "1.19.6"
          : "2.5.1";
      release.checkedAt = "2026-10-30T00:00:00Z";
      if (params.has("offline")) {
        release.stale = true;
        release.error = "发布源暂不可用";
      }
    }
    return { updated: true };
  };
  let to = "";
  agentVersionsApi.preview = async (_id, expected, version) => {
    if (expected !== group.preferredId) throw Error("旧选择不匹配");
    events.push("preview:" + (version ?? "rollback"));
    to = version ?? "1.16.1";
    return {
      id: "fixture",
      action: vendor
        ? "指定版本安装"
        : version === null
          ? "回滚"
          : version.startsWith("2.")
            ? "跨主版本升级"
            : "降级",
      from: "1.18.13",
      fromPath: "/fixture/bin/opencode",
      to,
      path: "/fixture/managed/" + to + "/opencode",
      source: "registry.npmjs.org",
      integrity: "sha512-fixture",
      size: version ? 9000000 : null,
      warnings: ["请核对项目兼容性"],
      expiresAt: "2026-10-30T00:05:00Z",
    };
  };
  let cancelled = false;
  const progress = {
    id: "fixture",
    message: "正在下载",
    status: "running" as const,
    bytes: 2097152,
    cancellable: true,
  };
  agentVersionsApi.apply = async () => {
    events.push("apply");
    if (params.has("expired")) throw Error("预览已过期");
    return progress;
  };
  agentVersionsApi.status = async () => {
    if (cancelled)
      return {
        ...progress,
        cancellable: false,
        status: "cancelled",
        message: "操作已取消",
      };
    if (params.has("slow")) return progress;
    if (!group.installations.some((item) => item.kind === kind))
      group.installations.push({
        ...make(to, kind),
        channel: "Worksha 受管",
      });
    group.preferredId = kind;
    return {
      ...progress,
      cancellable: false,
      status: "succeeded",
      message: "已复核并保存",
    };
  };
  agentVersionsApi.cancel = async () => {
    events.push("cancel");
    cancelled = true;
    return { ...progress, cancellable: false, status: "cancelling" };
  };
}
agentVersionsApi.list = async () => ({
  groups: [group],
  checkedAt: new Date().toISOString(),
});
agentVersionsApi.select = async ({ agentId, expectedId, installationId }) => {
  if (
    params.has("stale") ||
    agentId !== group.agentId ||
    expectedId !== group.preferredId
  )
    throw Error("目标已变化");
  group.preferredId = installationId;
  return { updated: true };
};
const calls: string[] = [];
Object.assign(window, { nativeCalls: calls });
domainApi.connectNativeHistory = async (query) => {
  calls.push(query.pluginId);
};
const statuses = sourceCatalogEntries([]);
createRoot(document.getElementById("root")!).render(
  <IconProvider>
    <main className="space-y-4 p-4">
      <AgentVersions />
      {statuses.map((status) => (
        <section key={status.digest} aria-label={status.manifest.id}>
          <SourceAccessControls
            status={
              params.has("foreign")
                ? { ...status, digest: "f".repeat(64) }
                : status
            }
            busy={false}
            run={(op) => void op()}
            onConsentChanged={() => {}}
          />
        </section>
      ))}
    </main>
  </IconProvider>,
);
