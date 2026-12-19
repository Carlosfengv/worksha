import { agentVersionsApi } from "@/features/agents/api";
import type {
  AgentInstallation,
  AgentRelease,
  InstallationGroup,
} from "@/features/agents/types";

function copy(
  id: string,
  kind: AgentInstallation["kind"],
  version: string | null,
): AgentInstallation {
  return {
    id,
    kind,
    version,
    path: "/fixture/" + id,
    target: "/fixture/" + id,
    aliases: [],
    parent: null,
    channel: kind === "managed" ? "Worksha 受管" : "本机安装",
    evidence: "fixture",
    onPath: kind === "cli",
    executable: true,
    matchedProcesses: null,
    selectable: kind === "managed",
    baseline: null,
    belowBaseline: null,
    bridges: [],
  };
}

function feed(
  source: string,
  latest: string,
  desktop = false,
  managed = !desktop,
): AgentRelease {
  return {
    source,
    label: source,
    major: null,
    desktop,
    managed,
    latest,
    stale: false,
    error: null,
    warnings: [],
    checkedAt: new Date().toISOString(),
  };
}

function group(
  agentId: string,
  installations: AgentInstallation[],
  releases: AgentRelease[],
): InstallationGroup {
  return {
    agentId,
    name: agentId,
    installations,
    releases,
    history: null,
    preferredId: null,
    canChoose: releases.some((r) => r.managed),
    taskCli: agentId === "claude" || agentId === "opencode",
  };
}

export function installAgentInventory(params: URLSearchParams) {
  const events: string[] = [];
  Object.assign(window, { installationEvents: events });
  const mode = params.get("inventory");
  const claude = copy("preferred", "managed", "2.1.300");
  const channel = feed("claude-cli", "2.1.310");
  claude.update = {
    source: channel.source,
    version: "2.1.310",
    status: "update",
  };
  if (mode === "stale" || mode === "offline") {
    channel.stale = true;
    channel.checkedAt = "2020-01-01T00:00:00Z";
  }
  const code = group(
    "claude",
    [copy("old", "cli", "1.0.58"), claude],
    [channel],
  );
  code.preferredId = claude.id;
  const desktop = copy("app", "desktop", "26.1010.0");
  desktop.update = {
    source: "codex-app",
    version: "26.1209.0",
    status: "update",
  };
  const dsh = copy("dsh", "desktop", "0.2.2-rc.5");
  dsh.update = { source: "dsh", version: "0.3.0-rc.1", status: "preview" };
  const groups = [
    code,
    group("claude-desktop", [], [feed("claude-app", "1.1.0", true)]),
    group(
      "codex",
      [desktop, copy("child", "bundled", "0.166.0")],
      [feed("codex-cli", "0.177.4"), feed("codex-app", "26.1209.0", true)],
    ),
    group(
      "opencode",
      [copy("invalid", "cli", null)].map((i) => ({ ...i, executable: false })),
      [feed("opencode", "2.5.1")],
    ),
    group("hermes", [copy("hermes", "cli", null)], []),
    group("dsh", [dsh], [feed("dsh", "0.3.0-rc.1", true, true)]),
    group(
      "antigravity",
      [copy("agy-app", "desktop", "2.40.0")],
      [
        feed("agy-app", "2.40.0", true),
        { ...feed("agy", "1.5.30"), latestOnly: true },
      ],
    ),
  ];
  agentVersionsApi.list = async () => {
    if (mode === "error") throw Error("无法检测本机安装");
    return {
      checkedAt: new Date().toISOString(),
      groups: structuredClone(groups),
    };
  };
  agentVersionsApi.check = async (id) => {
    events.push("check:" + id);
    if (id === "claude") {
      channel.stale = mode === "offline";
      channel.error = channel.stale ? "发布源不可用" : null;
      if (!channel.stale) channel.checkedAt = new Date().toISOString();
    }
    return { updated: true };
  };
  let target = "";
  agentVersionsApi.preview = async (id, expected, version) => {
    events.push("preview:" + id + ":" + expected + ":" + version);
    target = version ?? "";
    return {
      id: "plan",
      action: expected ? "升级" : "安装",
      from: expected ?? "自动选择",
      fromPath: null,
      to: target,
      path: "/fixture/" + target,
      source: "npm",
      size: null,
      integrity: "sha512-test",
      warnings: [],
      expiresAt: new Date(Date.now() + 60000).toISOString(),
    };
  };
  const success = {
    id: "plan",
    status: "succeeded" as const,
    message: "已复核并保存",
    bytes: 0,
    cancellable: false,
  };
  agentVersionsApi.apply = async (id) => {
    events.push("apply:" + id);
    if (id === "claude") {
      claude.version = target;
      if (claude.update) claude.update.status = "current";
    }
    return success;
  };
  agentVersionsApi.status = async () => success;
}
