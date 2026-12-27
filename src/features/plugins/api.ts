import { invalidateCapabilityAccess } from "@/shared/lib/capability-access";
import { invalidateBackendReads } from "@/shared/lib/backend-recovery";
import policyReviewSchema from "../../../contracts/plugins/routing/review.schema.json";
import type { PluginUploadReview } from "./types";
import type {
  CompositionChange,
  CompositionOperation,
} from "../../../contracts/plugins/builtin/types";
import {
  builtinCatalog,
  builtinChange,
  builtinReply,
} from "./builtin-contract";

export const builtinPluginsApi = {
  async catalog() {
    return builtinCatalog(await command<unknown>("get_builtin_plugins"));
  },
  async change(input: CompositionChange) {
    const request = builtinChange(input);
    invalidateCapabilityAccess();
    const reply = builtinReply(
      await command<unknown>("configure_builtin_plugins", {
        input: request,
      }).finally(() => {
        invalidateCapabilityAccess();
        invalidateBackendReads();
      }),
      request,
    );
    if (!reply.receipt) throw Error("插件变更结果尚未确认，请查询原操作回执。");
    return reply;
  },
  async operation(query: CompositionOperation) {
    const reply = builtinReply(
      await command<unknown>("get_builtin_plugin_operation", { query }),
      query,
    );
    if (reply.receipt) invalidateBackendReads();
    return reply;
  },
};
import objectContributionReplySchema from "../../../contracts/plugins/objects/object-contribution-reply.schema.json";
import type {
  ObjectContributionAction,
  ObjectContributionReply,
} from "../../../contracts/plugins/objects/types";
import { command } from "@/shared/lib/desktop-command";
import type { State as ProviderCatalogState } from "../../../contracts/domain/provider-access/types";
import providerCatalogStateSchema from "../../../contracts/domain/provider-access/state.schema.json";
import { parseDiagnostics } from "./diagnostics";
import { parseContributions } from "./contributions";
import { object, parseContract, parseSchema } from "./contract";
function parsePluginUploadReview(value: unknown): PluginUploadReview | null {
  if (value === null) return null;
  if (
    !object(value) ||
    Object.keys(value).some((key) => key !== "kind" && key !== "review")
  )
    throw Error("插件准入检查响应无效，请重新上传。");
  if (value.kind === "plugin")
    return { kind: "plugin", review: parseContract("review", value.review) };
  if (value.kind === "source")
    return {
      kind: "source",
      review: parseSchema(fullReviewSchema, value.review),
    };
  if (value.kind === "policy")
    return {
      kind: "policy",
      review: parseSchema(policyReviewSchema, value.review),
    };
  throw Error("当前应用不支持此插件，请检查插件标准与宿主版本。");
}
export type PluginAuthoringKit = {
  appVersion: string;
  hostApiVersion: string;
  witAbi: string;
  docsDir: string;
  playbookPath: string;
  contractsDir: string;
  templatesDir: string;
  serviceBinaryPath: string;
};

function parsePluginAuthoringKit(value: unknown): PluginAuthoringKit {
  if (!object(value))
    throw Error("插件开发资料路径响应无效，请重新打开应用后再试。");
  const keys = [
    "appVersion",
    "hostApiVersion",
    "witAbi",
    "docsDir",
    "playbookPath",
    "contractsDir",
    "templatesDir",
    "serviceBinaryPath",
  ] as const;
  for (const key of keys) {
    const field = value[key];
    if (typeof field !== "string" || field.trim() === "")
      throw Error("插件开发资料路径不完整，请重新安装应用后再试。");
  }
  return {
    appVersion: value.appVersion as string,
    hostApiVersion: value.hostApiVersion as string,
    witAbi: value.witAbi as string,
    docsDir: value.docsDir as string,
    playbookPath: value.playbookPath as string,
    contractsDir: value.contractsDir as string,
    templatesDir: value.templatesDir as string,
    serviceBinaryPath: value.serviceBinaryPath as string,
  };
}

export const pluginUploadsApi = {
  async inspect() {
    return parsePluginUploadReview(
      await command<unknown>("inspect_plugin_upload"),
    );
  },
};

export const pluginAuthoringApi = {
  async kit() {
    return parsePluginAuthoringKit(
      await command<unknown>("get_plugin_authoring_kit"),
    );
  },
};
export function parseProviderCatalogState(value: unknown) {
  return parseSchema<ProviderCatalogState>(providerCatalogStateSchema, value);
}
export const objectContributionsApi = {
  async perform(
    input: ObjectContributionAction,
  ): Promise<ObjectContributionReply> {
    if (input.kind === "grant" || input.kind === "revoke")
      invalidateCapabilityAccess();
    const reply = parseSchema<ObjectContributionReply>(
      objectContributionReplySchema,
      await command<unknown>("perform_object_contribution", { input }).finally(
        () => {
          if (input.kind === "grant" || input.kind === "revoke")
            invalidateCapabilityAccess();
        },
      ),
    );
    const invalid = () => {
      throw new Error("对象扩展响应与当前请求不一致，请重新读取。");
    };
    if (input.kind === "catalog") {
      if (reply.kind !== "catalog" || reply.catalog.schemaVersion !== 1)
        invalid();
    } else if (input.kind === "grant" || input.kind === "revoke") {
      if (
        reply.kind !== "status" ||
        reply.status.pluginId !== input.request.slot.pluginId ||
        reply.status.digest !== input.request.slot.digest
      )
        invalid();
    } else if (input.kind === "issue") {
      if (
        reply.kind !== "reference" ||
        reply.reference.contextIdentity !==
          input.request.expectedContextIdentity ||
        reply.reference.slot.pluginId !== input.request.slot.pluginId ||
        reply.reference.slot.digest !== input.request.slot.digest ||
        reply.reference.slot.slotId !== input.request.slot.slotId ||
        reply.reference.target !== input.request.object.target
      )
        invalid();
    } else if (input.kind === "read") {
      if (reply.kind !== "summary" || reply.objectRef !== input.query.objectRef)
        invalid();
    } else if (
      reply.kind !== "released" ||
      reply.objectRef !== input.query.objectRef
    )
      invalid();
    return reply;
  },
};
import policySchema from "../../../contracts/plugins/extensions/policy.schema.json";
import fullCatalogSchema from "../../../contracts/plugins/sources/catalog.schema.json";
import fullReviewSchema from "../../../contracts/plugins/sources/review.schema.json";
import fullStatusSchema from "../../../contracts/plugins/sources/status.schema.json";
import type {
  Catalog as FullCatalog,
  Review as FullReview,
  Install as FullInstall,
  Status as FullStatus,
  StateChange as FullStateChange,
} from "../../../contracts/plugins/sources/types";

import type {
  AntigravityQuota,
  AntigravityStatus,
  OnboardingApplyInput,
  OnboardingApplyResult,
  OnboardingInspectInput,
  OnboardingPreview,
} from "./onboarding-types";

type CliResults = {
  quota: AntigravityQuota;
  status: AntigravityStatus;
  history: { ids: string[]; limited: boolean; observedAtMs: number };
};
function readCli<K extends keyof CliResults>(kind: K) {
  return command<CliResults[K]>("read_antigravity_cli", { kind });
}

export const agentOnboardingApi = {
  async previewAntigravityRule() {
    return command<{ name: string; text: string } | null>(
      "preview_antigravity_rule",
    );
  },
  readAntigravityHistory: () => readCli("history"),
  readAntigravityCli: (kind: "quota" | "status") => readCli(kind),
  async inspect(input: OnboardingInspectInput): Promise<OnboardingPreview> {
    return command<OnboardingPreview>("inspect_agent_onboarding", { input });
  },
  async apply(input: OnboardingApplyInput): Promise<OnboardingApplyResult> {
    invalidateCapabilityAccess();
    return command<OnboardingApplyResult>("apply_agent_onboarding", {
      input,
    }).finally(() => {
      invalidateCapabilityAccess();
      invalidateBackendReads();
    });
  },
};

export const fullPluginsApi = {
  async openDshBridges() {
    await command<void>("open_bundled_dsh_bridges");
  },
  async openAntigravityBridge() {
    await command<void>("open_bundled_antigravity_bridge");
  },
  async list() {
    return parseSchema<FullCatalog>(
      fullCatalogSchema,
      await command<unknown>("list_full_plugins"),
    );
  },
  async inspect() {
    const value = await command<unknown>("inspect_full_plugin_package");
    return value === null
      ? null
      : parseSchema<FullReview>(fullReviewSchema, value);
  },
  async install(input: FullInstall) {
    invalidateCapabilityAccess();
    return parseSchema<FullStatus>(
      fullStatusSchema,
      await command<unknown>("install_full_plugin_package", { input }),
    );
  },
  async change(input: FullStateChange) {
    invalidateCapabilityAccess();
    return parseSchema<FullStatus>(
      fullStatusSchema,
      await command<unknown>("change_full_plugin_state", { input }).finally(
        () => {
          invalidateCapabilityAccess();
          invalidateBackendReads();
        },
      ),
    );
  },
};
import type {
  ExtensionQuery,
  ExtensionRequest,
  ExtensionStatus,
  ExtensionPlan,
  ExtensionHistory,
  PlanCapacity,
} from "./advanced-types";
import type {
  ActionRequest,
  InstallRequest,
  PackageReview,
  PluginList,
  PluginStatus,
  PluginView,
  StateRequest,
  ViewQuery,
} from "./types";

const status = (value: unknown) => parseContract<PluginStatus>("status", value);
const queryExtension = (query: ExtensionQuery) =>
  command<unknown>("query_plugin_extension", { query });
function view(value: unknown): PluginView {
  if (!object(value) || typeof value.confirmedEmpty !== "boolean")
    throw new Error("插件视图响应无效。");
  parseContract("view", value.view);
  status(value.status);
  if (value.items !== undefined) {
    if (!Array.isArray(value.items)) throw new Error("插件记录响应无效。");
    for (const item of value.items) {
      if (!object(item) || typeof item.sessionId !== "string")
        throw new Error("插件记录身份无效。");
      parseContract("session", item.record);
    }
  }
  if (value.quota) parseContract("quota", value.quota);
  if (value.report) parseContract("report", value.report);
  if (
    value.snapshot !== undefined &&
    value.snapshot !== null &&
    typeof value.snapshot !== "string"
  )
    throw new Error("插件快照无效。");
  for (const key of ["quotaExpired", "reportExpired", "needsRefresh"])
    if (value[key] !== undefined && typeof value[key] !== "boolean")
      throw new Error("插件状态响应无效。");
  if (value.summary !== undefined) {
    const summary = value.summary;
    if (
      !object(summary) ||
      ![
        "knownUsageRecords",
        "inputTokens",
        "outputTokens",
        "totalTokens",
      ].every(
        (key) =>
          typeof summary[key] === "string" &&
          /^(0|[1-9][0-9]*)$/.test(summary[key] as string),
      )
    )
      throw new Error("插件汇总响应无效。");
  }
  if (
    value.total !== undefined &&
    (!Number.isSafeInteger(value.total) || Number(value.total) < 0)
  )
    throw new Error("插件分页响应无效。");
  if (
    value.nextCursor !== undefined &&
    value.nextCursor !== null &&
    typeof value.nextCursor !== "string"
  )
    throw new Error("插件游标响应无效。");
  return value as unknown as PluginView;
}
export function parsePluginList(value: unknown): PluginList {
  if (
    !object(value) ||
    !Array.isArray(value.items) ||
    typeof value.developmentMode !== "boolean" ||
    value.apiVersion !== "1.0.0" ||
    typeof value.runtime !== "string"
  )
    throw new Error("插件目录响应无效。");
  let diagnostics: PluginList["diagnostics"] = null;
  const items = value.items.map(status);
  let contributions: PluginList["contributions"] = null;
  let contributionsError: string | undefined;
  if (value.contributions !== undefined) {
    try {
      contributions = parseContributions(value.contributions, items);
    } catch (reason) {
      contributionsError =
        reason instanceof Error ? reason.message : "插件详情声明暂不可用。";
    }
  }
  let diagnosticsError: string | undefined;
  if (value.diagnostics !== undefined) {
    try {
      diagnostics = parseDiagnostics(value.diagnostics);
    } catch (reason) {
      diagnosticsError =
        reason instanceof Error ? reason.message : "运行诊断暂不可用。";
    }
  }
  return {
    diagnostics,
    contributions,
    contributionsError,
    diagnosticsError,
    items,
    developmentMode: value.developmentMode,
    apiVersion: value.apiVersion,
    runtime: value.runtime,
  };
}
export const pluginsApi = {
  async extensionStatus(query: ExtensionQuery): Promise<ExtensionStatus> {
    const v = await queryExtension(query);
    if (
      !object(v) ||
      v.apiVersion !== "1.0.0" ||
      !Array.isArray(v.plans) ||
      !Array.isArray(v.calls) ||
      !Array.isArray(v.protocolBindings) ||
      typeof v.resourceAuthorized !== "boolean" ||
      (v.resourceTarget !== null && typeof v.resourceTarget !== "string") ||
      (v.resourceLabel !== null && typeof v.resourceLabel !== "string")
    )
      throw new Error("高级扩展状态无效。");
    parseSchema(policySchema, v.policy);
    parsePlans(v.plans);
    parsePlanCapacity(v.planCapacity);
    if (
      v.calls.some(
        (c) =>
          !object(c) ||
          typeof c.identity !== "string" ||
          typeof c.tool !== "string" ||
          typeof c.status !== "string" ||
          (c.durationMs !== null && typeof c.durationMs !== "number"),
      )
    )
      throw new Error("MCP 观测记录无效。");
    if (
      v.connector !== null &&
      (!object(v.connector) ||
        typeof v.connector.observationEnabled !== "boolean" ||
        typeof v.connector.transportConnected !== "boolean")
    )
      throw new Error("MCP 连接状态无效。");
    if (object(v.connector)) {
      const { observationIncomplete, unconfirmedCalls } = v.connector;
      if (
        (observationIncomplete !== undefined &&
          typeof observationIncomplete !== "boolean") ||
        (unconfirmedCalls !== undefined &&
          (!Number.isSafeInteger(unconfirmedCalls) ||
            Number(unconfirmedCalls) < 0)) ||
        (observationIncomplete !== undefined &&
          unconfirmedCalls !== undefined &&
          observationIncomplete !== Number(unconfirmedCalls) > 0)
      )
        throw new Error("MCP 观测完整性状态无效。");
    }
    return v as unknown as ExtensionStatus;
  },
  async extensionHistory(): Promise<ExtensionHistory> {
    const query = { pluginId: "", digest: "" };
    const v = await queryExtension(query);
    if (!object(v) || !Array.isArray(v.plans))
      throw new Error("配置恢复记录无效。");
    return {
      plans: parsePlans(v.plans),
      planCapacity: parsePlanCapacity(v.planCapacity),
    };
  },
  async extensionAction(input: ExtensionRequest) {
    return command<unknown>("perform_plugin_extension", { input });
  },
  async authorizeResource(query: ExtensionQuery) {
    invalidateCapabilityAccess();
    return command<unknown>("authorize_plugin_resource", { query });
  },
  async exportConnector(query: ExtensionQuery) {
    return command<unknown>("export_plugin_connector", { query });
  },
  async list(): Promise<PluginList> {
    return parsePluginList(await command<unknown>("list_plugins"));
  },
  async inspect(): Promise<PackageReview | null> {
    const value = await command<unknown>("inspect_plugin_package");
    return value === null
      ? null
      : parseContract<PackageReview>("review", value);
  },
  async install(input: InstallRequest) {
    invalidateCapabilityAccess();
    return status(await command<unknown>("install_plugin_package", { input }));
  },
  async change(input: StateRequest) {
    invalidateCapabilityAccess();
    return status(
      await command<unknown>("change_plugin_state", { input }).finally(() => {
        invalidateCapabilityAccess();
        invalidateBackendReads();
      }),
    );
  },
  async authorizeSource(pluginId: string, digest: string) {
    invalidateCapabilityAccess();
    const value = await command<unknown>("authorize_plugin_source", {
      pluginId,
      digest,
    }).finally(invalidateCapabilityAccess);
    return value === null ? null : status(value);
  },
  async query(query: ViewQuery) {
    return view(await command<unknown>("query_plugin_view", { query }));
  },
  async action(input: ActionRequest) {
    return command<unknown>("perform_plugin_action", { input });
  },
};
function parsePlans(v: unknown[]): ExtensionPlan[] {
  if (
    v.some(
      (p) =>
        !object(p) ||
        ![
          "planId",
          "pluginId",
          "digest",
          "path",
          "revision",
          "providerId",
          "providerName",
          "state",
          "createdAt",
        ].every((k) => typeof p[k] === "string") ||
        !Array.isArray(p.edits) ||
        typeof p.backupAvailable !== "boolean" ||
        (p.canDiscard !== undefined && typeof p.canDiscard !== "boolean") ||
        (p.canDiscard === true &&
          (p.state !== "prepared" || p.backupAvailable !== false)),
    )
  )
    throw new Error("配置计划记录无效。");
  return v as ExtensionPlan[];
}

function parsePlanCapacity(value: unknown): PlanCapacity | undefined {
  if (value === undefined) return undefined;
  if (
    !object(value) ||
    ![value.used, value.limit, value.remaining].every(
      (n) => typeof n === "number" && Number.isSafeInteger(n) && n >= 0,
    ) ||
    Number(value.limit) === 0 ||
    Number(value.remaining) !==
      Math.max(0, Number(value.limit) - Number(value.used))
  ) {
    throw new Error("配置计划容量信息无效。");
  }
  return value as unknown as PlanCapacity;
}

import { submitPlatformAction } from "./platform-operation";
import platformCatalogSchema from "../../../contracts/plugins/platform/contributions.schema.json";
import platformSlotSchema from "../../../contracts/plugins/platform/slot-view.schema.json";
import type {
  DirectoryGrantRequest,
  JournalCadence,
  JournalStatus,
  PlatformActionRequest,
  PlatformContributionList,
  PlatformManageRequest,
  PlatformSlotQuery,
  PlatformSlotView,
} from "../../../contracts/plugins/platform/types";

type JournalDeliveryRequest = {
  pluginId: string;
  digest: string;
  slotOrViewId: string;
  noteId: string;
  epoch: string;
  grantRevision: string;
  id: string;
};

const managePlatform = (
  request:
    | PlatformManageRequest
    | { openJournalDelivery: JournalDeliveryRequest }
    | { exportJournalReport: { dateKey: string; body: string } },
) => command<unknown>("manage_plugin_platform", { request });

export const platformPluginsApi = {
  async openJournalDelivery(request: JournalDeliveryRequest) {
    await managePlatform({ openJournalDelivery: request });
  },
  async exportJournalReport(dateKey: string, body: string) {
    const saved = await managePlatform({
      exportJournalReport: { dateKey, body },
    });
    if (saved === null) return null;
    if (
      typeof saved !== "string" ||
      !/^活动洞察-\d{4}-\d{2}-\d{2}(?: \(\d+\))?\.html$/.test(saved)
    )
      throw Error("未能确认报告是否已保存。");
    return saved;
  },
  async list() {
    return parseSchema<PlatformContributionList>(
      platformCatalogSchema,
      await command<unknown>("list_platform_contributions"),
    );
  },
  async query(request: PlatformSlotQuery) {
    return parseSchema<PlatformSlotView>(
      platformSlotSchema,
      await command<unknown>("query_platform_slot", { request }),
    );
  },
  async invoke(input: PlatformActionRequest) {
    const { storeId, ...request } = input;
    return submitPlatformAction(request, storeId ?? null, (body) =>
      command<unknown>("invoke_platform_action", { request: body }),
    );
  },
  async chooseDirectory(request: DirectoryGrantRequest) {
    const result = await command<unknown>("choose_plugin_directory_grant", {
      request,
    });
    if (result !== null) {
      invalidateCapabilityAccess();
      invalidateBackendReads();
    }
    return result;
  },
  async setJournalCadence(
    identity: Omit<PlatformManageRequest, "operation">,
    journal: JournalStatus,
    cadence: JournalCadence,
    schedules?: JournalCadence[],
  ) {
    // Only this operation retains the current recipient and permissions.
    // The caller refreshes the journal and platform directory after a confirmed write.
    try {
      const result = await managePlatform({
        ...identity,
        operation: {
          kind: "configure-journal",
          cadence,
          ...(schedules && { schedules }),
          targetKind: journal.targetKind ?? null,
          targetId: journal.targetId ?? null,
        },
      });
      if (!object(result) || typeof result.grantRevision !== "string")
        throw Error("整理频率保存结果未确认，请重新读取。");
      return result.grantRevision;
    } catch (error) {
      invalidateBackendReads();
      throw error;
    }
  },
  async manage(request: PlatformManageRequest) {
    if (request.operation.kind === "set-deliverable") {
      // The host advances the snapshot revision to reject stale corrections.
      // Reload only the owning view. A global reset unmounts the extension
      // and discards the user's search and selected purpose.
      const receipt = await managePlatform(request);
      if (!object(receipt) || typeof receipt.grantRevision !== "string")
        throw Error("归类保存结果未知，请刷新后核对。");
      return receipt;
    }
    if (
      request.operation.kind === "set-skill-feedback" ||
      request.operation.kind === "set-skill-task-feedback" ||
      request.operation.kind === "skill-quality"
    ) {
      // No grant or source changed. The owning explorer refreshes its page
      // without resetting the workspace, filters and open evidence dialog.
      const receipt = await managePlatform(request);
      if (
        !object(receipt) ||
        receipt.grantRevision !== request.expectedGrantRevision
      )
        throw Error("操作未确认，请刷新后核对。");
      return receipt;
    }
    const changingAccess =
      request.operation.kind.startsWith("revoke-") ||
      request.operation.kind === "reset-journal-directory" ||
      request.operation.kind === "clear-data";
    if (changingAccess) invalidateCapabilityAccess();
    try {
      return await managePlatform(request);
    } finally {
      if (changingAccess) invalidateCapabilityAccess();
      invalidateBackendReads();
    }
  },
};
