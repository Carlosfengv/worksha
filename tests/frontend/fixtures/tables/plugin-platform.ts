import { mockIPC } from "@tauri-apps/api/mocks";
import { DesktopError } from "@/shared/lib/desktop-command";
import { invalidateCapabilityAccess } from "@/shared/lib/capability-access";
import { appApi } from "@/app/api";
import { sessionsApi } from "@/features/sessions/api";
import { platformPluginsApi, pluginsApi } from "@/features/plugins/api";
import { pluginDirectoryResource } from "@/features/plugins/queries";
import { invalidateBackendReads } from "@/shared/lib/backend-recovery";
import type {
  SkillFeedback,
  SkillBenchmark,
  SkillCase,
  SkillPoint,
  SkillRules,
  SkillVersion,
  JournalCadence,
  JournalNoteSummary,
  PlatformContribution,
  PlatformManageRequest,
  PlatformDefinition,
  PlatformRecord,
} from "../../../../contracts/plugins/platform/types";
import type { PluginStatus } from "@/features/plugins/types";
import { activityConversation, activitySessions } from "../../activity-fixture";
import { sampleOutputs } from "./deliverables";

declare global {
  interface Window {
    platformReads: Record<string, number>;
    staleSkillReads?: number;
    revokeFixtureSource: () => void;
    platformPatchCard: (patch: Record<string, unknown>) => void;
    finishJournalRead?: () => void;
    savedReport?: { dateKey: string; body: string };
    openedDeliveries?: string[];
    regenerationIds?: string[];
    journalDocumentReads?: number;
    journalRun?: { cadence?: JournalCadence | null; previous?: boolean };
    platformCatalogReads?: number;
    changeInstalledPlatform?: (
      state: "installed" | "active" | "removed",
      hold?: boolean,
    ) => Promise<void>;
    finishPlatformCatalog?: () => void;
  }
}

export function installPlatformFixture() {
  const session = activitySessions()[0];
  const project = "fixture-project";
  const id = "org.example.platform-fixture";
  const digest = "d".repeat(64);
  let enabled = true;
  const epoch = "1";
  let grantRevision = "1.1";
  let promoted = false;
  let superseded = false;
  if (new URLSearchParams(location.search).has("classified")) {
    // Exercise the real management adapter. A global read invalidation
    // unmounts the extension and loses the active search.
    (globalThis as { isTauri?: boolean }).isTauri = true;
    mockIPC(async (command, args) => {
      if (command !== "manage_plugin_platform")
        throw Error("Unexpected fixture command " + command);
      const { operation, expectedGrantRevision } = (
        args as { request: PlatformManageRequest }
      ).request;
      if (
        operation.kind !== "set-deliverable" ||
        operation.targetId !== "report" ||
        operation.expectedEpoch !== epoch ||
        expectedGrantRevision !== grantRevision
      )
        throw Error("未核准的归类请求");
      const { choice } = operation;
      if (choice.kind === "superseded" && choice.currentId !== "current")
        throw Error("版本目标不匹配");
      promoted = choice.kind === "deliver";
      superseded = choice.kind === "superseded";
      grantRevision = promoted || superseded ? "1.2" : "1.3";
      return { grantRevision };
    });
  }
  let cadence: JournalCadence = "manual";
  const multiJournal = new URLSearchParams(location.search).has("multiJournal");
  let schedules: JournalCadence[] = ["1h", "daily", "weekly", "monthly"];
  const retryJournal = new URLSearchParams(location.search).has("retryJournal");
  const reportJournal = new URLSearchParams(location.search).has(
    "reportJournal",
  );
  if (reportJournal) {
    platformPluginsApi.openJournalDelivery = async (request) => {
      (window.openedDeliveries ??= []).push(request.id);
      if (request.id === "c".repeat(64)) throw Error("文件已移动。");
    };
    (globalThis as { isTauri?: boolean }).isTauri = true;
    let exports = 0;
    mockIPC(async (command, args) => {
      if (command !== "manage_plugin_platform")
        throw Error("Unexpected fixture command " + command);
      const { exportJournalReport } = (
        args as {
          request: { exportJournalReport: { dateKey: string; body: string } };
        }
      ).request;
      if (new URLSearchParams(location.search).has("exportRetry")) {
        switch (++exports) {
          case 1:
            return null;
          case 2:
            throw Error("报告保存失败，请选择有写入权限的个人文件夹。");
          case 3:
            return "/private/report.html";
        }
      }
      window.savedReport = exportJournalReport;
      return `活动洞察-${exportJournalReport.dateKey}${exports ? " (2)" : ""}.html`;
    });
  }
  let imageDirectory: string | undefined;
  let additionalImageDirectories: string[] = [];
  if (new URLSearchParams(location.search).has("sessionPictures")) {
    platformPluginsApi.chooseDirectory = async ({
      purpose,
      saveSnapshots,
      appendImages,
    }) => {
      if (purpose !== "journal-images" || !saveSnapshots)
        throw Error("应授权保存本地快照");
      if (appendImages) {
        if (!imageDirectory) throw Error("需要先选择主目录");
        additionalImageDirectories = ["/approved/brand"];
        grantRevision = "1.3";
      } else {
        imageDirectory = "/approved/pictures";
        additionalImageDirectories = [];
        grantRevision = "1.2";
      }
      return {};
    };
    platformPluginsApi.manage = async ({ operation }) => {
      if (
        operation.kind !== "revoke-directory" ||
        operation.purpose !== "journal-images"
      )
        throw Error("应单独撤销配图");
      imageDirectory = undefined;
      additionalImageDirectories = [];
      grantRevision = "1.4";
      return {};
    };
  }
  const regenerate = new URLSearchParams(location.search).has(
    "regenerateJournal",
  );
  let sendAuthorized = regenerate || multiJournal;
  if (multiJournal) {
    cadence = "1h";
    platformPluginsApi.manage = async ({ operation }) => {
      if (operation.kind !== "run-journal") throw Error("不应修改发送授权");
      window.journalRun = operation;
      return { skipped: "no-activity" };
    };
  }
  if (regenerate) {
    platformPluginsApi.manage = async ({ operation }) => {
      if (operation.kind !== "regenerate-journal")
        throw Error("应按原笔记时段整理");
      (window.regenerationIds ??= []).push(operation.noteId);
      return { selectedNote: { noteId: "1" } };
    };
  }
  let excerpts = retryJournal;
  let diagnostics = false;
  let runs = 0;
  if (retryJournal) {
    platformPluginsApi.manage = async ({ operation }) => {
      if (operation.kind === "run-journal") window.journalRun = operation;
      if (operation.kind === "revoke-journal") {
        sendAuthorized = excerpts = diagnostics = false;
        return {};
      }
      if (
        operation.kind === "authorize-journal" &&
        operation.reviewRef === "fixture-review"
      ) {
        excerpts = operation.excerpts;
        diagnostics = operation.diagnostics;
        sendAuthorized = true;
        return {};
      }
      if (operation.kind !== "run-journal" || !sendAuthorized)
        throw Error("发送范围错误");
      if (++runs === 1) throw Error("整理引擎未能生成笔记");
      return { selectedNote: { noteId: "0" } };
    };
  }
  const definition: PlatformDefinition = {
    schemaVersion: 1,
    collections: {
      cards: {
        groupBy: "state",
        fields: {
          title: { kind: "text", label: "标题", required: true },
          state: {
            kind: "enum",
            label: "状态",
            required: true,
            options: ["待处理", "进行中", "完成"],
          },
          project: { kind: "ref:project", label: "项目" },
          session: { kind: "ref:session", label: "会话" },
        },
      },
    },
    views: {
      board: {
        title: "测试任务看板",
        kind: "kanban",
        collection: "cards",
        primaryField: "title",
        actions: ["records.create", "records.move", "records.update"],
      },
      "project-board": {
        title: "项目看板",
        kind: "kanban",
        collection: "cards",
        primaryField: "title",
        actions: ["records.move"],
      },
      "session-cards": {
        title: "会话关联卡片",
        kind: "detail-list",
        collection: "cards",
        primaryField: "title",
        actions: ["records.move"],
      },
      archive: { title: "测试归档", kind: "detail-list" },
      "archive-button": { title: "查看归档", kind: "action-bar" },
      overview: { title: "看板概况", kind: "stat-row", collection: "cards" },
    },
    slots: [
      {
        id: "board-nav",
        point: "nav.home-sidebar",
        viewId: "board",
        group: "observation",
      },
      {
        id: "archive-nav",
        point: "nav.home-sidebar",
        viewId: "archive",
        group: "supply",
      },
      {
        id: "request-toolbar",
        point: "requests.toolbar.actions",
        viewId: "archive-button",
      },
      {
        id: "session-toolbar",
        point: "sessions.toolbar.actions",
        viewId: "archive-button",
      },
      {
        id: "project-slot",
        point: "project.detail.tab",
        viewId: "project-board",
        filterByContext: "project",
      },
      {
        id: "session-slot",
        point: "session.inspector.card",
        viewId: "session-cards",
        filterByContext: "session",
      },
      { id: "overview-slot", point: "overview.section", viewId: "overview" },
    ],
  };
  const extended = new URLSearchParams(location.search).has("insights");
  const reviews = new Map<string, SkillFeedback>();
  const params = new URLSearchParams(location.search);
  const quality = params.has("quality");
  const taskOutcomes = params.has("taskOutcomes");
  let taskVote: { satisfied: boolean; version: string } | null = null;
  const paged = params.has("skillPages");
  const clearing = paged && params.has("clear");
  if (clearing) reviews.set("skill", { rating: "direct", version: "original" });
  let failSave = params.has("failSave");
  let revision = 0;
  let example: SkillCase | null = null;
  const previous: SkillVersion = { origin: "recorded", label: "v1" };
  let rules: SkillRules = { output: "any", acceptance: "adopted" };
  let reports: SkillBenchmark[] = [];
  const point = (candidate: boolean): SkillPoint => ({
    targetId: candidate ? "skill" : "previous",
    fingerprint: "fp" + revision,
    group: candidate && params.has("unpaired") ? "different" : "same",
    candidate,
    comparable: true,
    issues: candidate ? [] : ["feedback"],
    verdict: candidate ? "pass" : "fail",
    tokens: candidate ? "300" : "350",
  });
  const evaluation = (targetId: string) => ({
    targetId,
    feedback: reviews.get(targetId) ?? null,
  });
  let sourceGranted = true;
  window.revokeFixtureSource = () => {
    sourceGranted = false;
    invalidateCapabilityAccess();
  };
  if (new URLSearchParams(location.search).has("skills")) {
    definition.skills = {
      defaultDays: 30,
      includeWrites: true,
      insights: extended,
      taskOutcomes,
      quality,
    };
    if (extended)
      platformPluginsApi.manage = async ({
        operation,
        expectedGrantRevision,
      }) => {
        if (
          !sourceGranted ||
          expectedGrantRevision !== grantRevision ||
          !extended
        )
          throw Error("denied");
        if (failSave) {
          failSave = false;
          throw new DesktopError({ code: "resource_limit", message: "quota" });
        }
        if (operation.kind === "set-skill-task-feedback" && taskOutcomes) {
          const change = operation.change;
          if (
            !change.filter.calls ||
            !change.filter.tasks ||
            change.expectedEpoch !== epoch ||
            change.targetId !== "task" ||
            change.expectedVersion !== (taskVote?.version ?? null)
          )
            throw Error("scope");
          taskVote =
            change.satisfied == null
              ? null
              : { satisfied: change.satisfied, version: crypto.randomUUID() };
          return { grantRevision };
        }
        if (operation.kind === "skill-quality" && quality) {
          const {
            action,
            revision: expected,
            expectedEpoch,
            filter,
          } = operation.change;
          if (
            expected !== String(revision) ||
            expectedEpoch !== epoch ||
            !filter.calls
          )
            throw Error("stale");
          if (action.kind === "set-case") {
            if (
              action.targetId !== "skill" ||
              action.fingerprint !== "fp" + revision
            )
              throw Error("invalid sample");
            example = action.sample ?? null;
          } else if (
            !filter.benchmark ||
            filter.days !== 0 ||
            filter.skillId !== "s1"
          )
            throw Error("scope");
          else if (action.kind === "set-rules") {
            rules = action.rules;
            reports = reports.map((r) => ({ ...r, stale: true }));
          } else if (action.kind === "run") {
            if (
              action.targets.previous !== "fp" + revision ||
              action.targets.skill !== "fp" + revision ||
              action.candidate?.label !== "v2"
            )
              throw Error("invalid selection");
            reports = [
              {
                id: String(revision),
                createdAt: "2026-12-14T12:01:00Z",
                rules,
                skillId: "s1",
                baseline: previous,
                candidate: action.candidate,
                points: [point(false), point(true)],
                stale: false,
              },
              ...reports,
            ];
          } else reports = reports.filter((r) => r.id !== action.id);
          revision++;
          return { grantRevision };
        }
        if (operation.kind !== "set-skill-feedback") throw Error("denied");
        if (paged && params.has("revokeOnSave")) {
          sourceGranted = false;
          throw new DesktopError({ code: "grant_revoked", message: "revoked" });
        }
        const change = operation.change;
        const { targetId, rating, reason, expectedEpoch } = change;
        if (
          !change.filter.calls ||
          expectedEpoch !== epoch ||
          change.viewId !== "usage" ||
          (change.expectedVersion ?? null) !==
            (reviews.get(targetId)?.version ?? null)
        )
          throw Error("stale");
        if (rating)
          reviews.set(targetId, {
            rating,
            reason,
            version: crypto.randomUUID(),
          });
        else reviews.delete(targetId);
        revision++;
        return { grantRevision };
      };
    definition.views = {
      usage: { title: "Skill 观测", kind: "skill-explorer" },
    };
    definition.slots = [
      {
        id: "skill-nav",
        point: "nav.home-sidebar",
        viewId: "usage",
        group: "observation",
      },
    ];
  }
  if (new URLSearchParams(location.search).has("consumers")) {
    definition.deliverables = { defaultDays: 30 };
    definition.journal = { defaultCadence: "manual" };
    if (multiJournal)
      definition.journal = {
        defaultCadence: "1h",
        cadences: ["1h", "2h", "4h", "daily", "weekly", "monthly", "manual"],
        defaultSchedules: schedules,
      };
    if (!new URLSearchParams(location.search).has("legacyJournal"))
      definition.wasm = { journalDocument: true };
    definition.views!.outputs = {
      title: "交付回归",
      kind: "deliverables-explorer",
    };
    definition.views!.notes = { title: "笔记回归", kind: "markdown-tree" };
    definition.slots!.push(
      {
        id: "outputs-nav",
        point: "nav.home-sidebar",
        viewId: "outputs",
        group: "observation",
      },
      {
        id: "notes-nav",
        point: "nav.home-sidebar",
        viewId: "notes",
        group: "observation",
      },
    );
  }
  const rows: PlatformRecord[] = [
    {
      recordId: "fixture-card",
      values: {
        title: "跨页卡片",
        state: "待处理",
        project,
        session: session.id,
      },
      _hydrated: {
        session: {
          authorization: "authorized",
          freshness: "current",
          activityState: "生成中",
          title: session.title,
          totalTokens: 42,
        },
      },
    },
    {
      recordId: "directory-card",
      values: {
        title: "目录来源卡片",
        state: "待处理",
        session: "org.example.reader:imported",
      },
      _hydrated: {
        session: {
          authorization: "authorized",
          freshness: "current",
          title: "目录会话",
          sourceId: "org.example.reader:source",
          model: "fixture-cursor-model",
        },
      },
    },
  ];
  window.platformReads = {};
  window.platformPatchCard = (patch) => {
    rows[0].values = { ...rows[0].values, ...patch };
  };
  const listing = pluginsApi.list;
  const status = (): PluginStatus => ({
    digest,
    enabled,
    runtimeStatus: enabled ? "active" : "disabled",
    errorCode: null,
    activationEpoch: epoch,
    grantRevision,
    sourceAuthorized: false,
    connectionAuthorized: false,
    reportAuthorized: false,
    signingKey: "f".repeat(64),
    settings: {},
    manifest: {
      id,
      manifestVersion: 1,
      version: "1.0.0",
      displayName: "测试插件",
      publisher: "org.example",
      hostApi: "^1.0.0",
      runtime: { kind: "declarative" },
      capabilities: ["ui.platform@1", "storage.plugin-data@1"],
    },
  });
  pluginsApi.list = async () => ({ ...(await listing()), items: [status()] });
  pluginsApi.change = async (request) => {
    if (
      request.pluginId !== id ||
      request.digest !== digest ||
      !["enable", "disable"].includes(request.action)
    )
      throw Error("未声明的插件变更");
    enabled = request.action === "enable";
    invalidateBackendReads();
    return status();
  };
  platformPluginsApi.list = async () => ({
    items: [
      {
        pluginId: id,
        digest,
        epoch,
        grantRevision,
        enabled,
        definition,
        entityGrants: ["session", "project"],
        directoryGrants: [],
        usedRows: rows.length,
        usedBytes: 256,
      } satisfies PlatformContribution,
    ],
  });
  if (new URLSearchParams(location.search).has("externalInstall")) {
    const list = pluginsApi.list;
    const catalog = platformPluginsApi.list;
    let state = "removed";
    let activation = 0;
    let pending: Promise<void> | undefined;
    window.platformCatalogReads = 0;
    window.changeInstalledPlatform = async (next, hold) => {
      state = next;
      activation++;
      if (hold) {
        pending = new Promise<void>((resolve) => {
          window.finishPlatformCatalog = resolve;
        });
      }
      // Simulate a directory refresh without the desktop mutation event.
      await pluginDirectoryResource.invalidate();
    };
    pluginsApi.list = async () => {
      const directory = await list();
      if (state !== "removed") {
        directory.items.push({
          ...status(),
          manifest: { ...status().manifest, id: "org.example.installed" },
          digest: "a".repeat(64),
          enabled: state === "active",
          runtimeStatus: state === "active" ? "active" : "installed",
          activationEpoch: String(activation),
        });
      }
      return directory;
    };
    platformPluginsApi.list = async () => {
      window.platformCatalogReads!++;
      const reply = await catalog();
      if (state !== "removed") {
        reply.items.push({
          ...reply.items[0],
          pluginId: "org.example.installed",
          digest: "a".repeat(64),
          enabled: state === "active",
          epoch: String(activation),
          definition: {
            schemaVersion: 1,
            views: { notes: { kind: "detail-list", title: "新装活动笔记" } },
            slots: [
              { id: "new-nav", point: "nav.home-sidebar", viewId: "notes" },
            ],
          },
        });
      }
      const held = pending;
      pending = undefined;
      if (held) await held;
      return reply;
    };
  }
  platformPluginsApi.setJournalCadence = async (
    identity,
    journal,
    next,
    enabled,
  ) => {
    if (
      identity.expectedGrantRevision !== grantRevision ||
      journal.targetId !== "fixture"
    )
      throw Error("笔记配置已变化");
    cadence = next;
    if (enabled) schedules = enabled;
    grantRevision = `1.${Number(grantRevision.split(".")[1]) + 1}`;
    return grantRevision;
  };
  platformPluginsApi.query = async (request) => {
    if (!enabled) throw Error("插件已停用");
    const { slotOrViewId, context } = request;
    const slot = definition.slots!.find((slot) => slot.id === slotOrViewId);
    const view = definition.views![slot?.viewId ?? slotOrViewId];
    if (!view) throw Error("未声明的视图");
    window.platformReads[slotOrViewId] =
      (window.platformReads[slotOrViewId] ?? 0) + 1;
    if (view.kind === "skill-explorer") {
      const granted = sourceGranted;
      const filter = request.filter ?? {};
      const cursor = "next-" + revision;
      const second = !!request.cursor;
      if (
        paged &&
        second &&
        (params.has("staleRead") || request.cursor !== cursor)
      ) {
        window.staleSkillReads = (window.staleSkillReads ?? 0) + 1;
        throw new DesktopError({ code: "stale_snapshot", message: "expired" });
      }
      const match =
        granted &&
        (!params.has("emptyMonth") || filter.days === 0) &&
        filter.agent !== "opencode" &&
        (!filter.query ||
          filter.query === "delayed" ||
          filter.query === "docs") &&
        (!filter.result || filter.result === "returned") &&
        (!filter.verdict || filter.verdict === "pass") &&
        (!filter.skillId || filter.skillId === "s1");
      if (filter.query === "delayed")
        await new Promise((resolve) => setTimeout(resolve, 600));
      const asOf = "2026-12-14T12:00:00Z";
      const count = match ? 1 : 0;
      const taskCount = params.has("noDelivery") ? 0 : count;
      const lastPage =
        paged && filter.calls && filter.verdict === "pass" && !filter.benchmark;
      const hasMore =
        lastPage && (clearing ? reviews.has("skill") : !reviews.has("skill"));
      const counts = (ids: string[]) => ({
        eligible: ids.length,
        direct: ids.filter((id) => reviews.get(id)?.rating === "direct").length,
        modified: 0,
        rejected: 0,
        unsure: ids.filter((id) => reviews.get(id)?.rating === "unsure").length,
      });
      const version: SkillVersion | null = example?.version
        ? { origin: "manual", label: example.version }
        : null;
      const sample = {
        agent: "claude",
        sessionId: session.id,
        model: "model",
        scenario: "文档",
        environment: "默认",
        occurredAt: asOf,
        eventId: "tool-invoke",
      };
      const totals = {
        ...(quality ? { quality: { pass: count, fail: 0, unknown: 0 } } : {}),
        ...(extended
          ? {
              insights: {
                ...(taskOutcomes
                  ? {
                      tasks: {
                        total: taskCount,
                        shared: taskCount,
                        satisfied: taskVote?.satisfied === true ? taskCount : 0,
                        dissatisfied:
                          taskVote?.satisfied === false ? taskCount : 0,
                      },
                    }
                  : {}),
                observed: 0,
                responseTokens: "1200",
                responseCount: 1,
                coveredCalls: 1,
                turnTokens: "9007199254740993",
                coveredTurns: 1,
                measuredResponses: 2,
                turnResponses: 3,
                replies: 1,
                sharedFiles: 1,
                contributions: counts(["skill"]),
                outcomes: counts(["reply", "write"]),
              },
            }
          : {}),
        attempts: count,
        returned: count,
        errors: 0,
        unknown: 0,
        unnamed: 0,
        unknownTurns: 0,
        turns: count,
        sessions: count,
        files: count,
        writes: count,
        lastAt: asOf,
      };
      return {
        authorization: granted ? "authorized" : "unauthorized",
        freshness: "current",
        coverage: "partial",
        epoch,
        grantRevision,
        records: [],
        blocks: [view],
        nextCursor: hasMore && !second ? cursor : null,
        skills: {
          ...(quality ? { qualityRevision: String(revision) } : {}),
          ...(quality && match && filter.benchmark
            ? {
                lab: {
                  skillId: "s1",
                  rules,
                  runs: reports,
                  cohorts: [
                    {
                      version: previous,
                      selected: 1,
                      counts: { pass: 0, fail: 1, unknown: 0 },
                    },
                    {
                      version,
                      selected: example ? 1 : 0,
                      counts: { pass: 1, fail: 0, unknown: 0 },
                    },
                  ],
                  samples: [
                    {
                      ...sample,
                      version: previous,
                      targetId: "previous",
                      point: point(false),
                      turnId: "old",
                    },
                    ...(version && example
                      ? [
                          {
                            ...sample,
                            ...example,
                            version,
                            targetId: "skill",
                            turnId: "new",
                            point: point(true),
                          },
                        ]
                      : []),
                  ],
                },
              }
            : {}),
          asOf,
          offset: second ? 25 : 0,
          total: filter.tasks
            ? taskCount
            : lastPage
              ? hasMore
                ? 26
                : 25
              : count,
          totals,
          undated: 0,
          sources: [
            {
              agent: "claude",
              status: granted ? "ready" : "disabled",
              readable: granted,
            },
            { agent: "opencode", status: "disabled", readable: false },
          ],
          rows:
            match && !filter.calls
              ? [
                  {
                    id: "s1",
                    name: "check-docs",
                    agents: { claude: 1 },
                    totals,
                  },
                ]
              : [],
          tasks:
            taskOutcomes && taskCount && filter.tasks
              ? [
                  {
                    sessionId: session.id,
                    sessionTitle: "检查说明书",
                    project: "fixture",
                    agent: "claude",
                    targetId: "task",
                    feedback: taskVote,
                    occurredAt: asOf,
                    replyId: "reply-anchor",
                    fileCount: 1,
                    rewrittenFiles: 1,
                    files: [
                      {
                        path: "/fixture/manual.md",
                        writeId: "tool-write",
                        changes: 2,
                      },
                    ],
                    skillCount: 2,
                    processes: [
                      {
                        name: "check-docs",
                        eventId: "tool-invoke",
                        returned: 1,
                        errors: 1,
                        observed: 0,
                        unknown: 0,
                        recovered: true,
                        subsequentReply: true,
                        subsequentFiles: 1,
                      },
                      {
                        name: "write",
                        eventId: "tool-write",
                        returned: 1,
                        errors: 0,
                        observed: 0,
                        unknown: 0,
                        recovered: false,
                        subsequentReply: true,
                        subsequentFiles: 0,
                      },
                    ],
                  },
                ]
              : [],
          calls:
            match && filter.calls && !filter.tasks
              ? [
                  {
                    ...(extended
                      ? {
                          details: {
                            signal: "tool" as const,
                            profile: null,
                            readId: null,
                            responseTokens: "1200",
                            turnTokens: "9007199254740993",
                            turnResponses: 3,
                            measuredResponses: 2,
                            participants: ["check-docs", "write"],
                            participantCount: 2,
                            contribution: evaluation("skill"),
                            reply: {
                              id: "reply-anchor",
                              at: asOf,
                              shared: true,
                              references: ["/fixture/manual.md"],
                              evaluation: evaluation("reply"),
                            },
                          },
                        }
                      : {}),
                    ...(quality
                      ? {
                          turnId: "new",
                          assessment: {
                            skillId: "s1",
                            verdict: "pass" as const,
                            sample: example,
                            version,
                            checks: [
                              {
                                kind: "feedback" as const,
                                verdict: "pass" as const,
                                evidence: "本次贡献 · 直接采纳",
                              },
                            ],
                            fingerprint: "fp" + revision,
                          },
                        }
                      : {}),
                    id: "tool-invoke",
                    name: "check-docs",
                    agent: "claude",
                    sessionId: session.id,
                    sessionTitle: second ? "第二页样本" : "检查说明书",
                    result: "returned",
                    occurredAt: asOf,
                    fileCount: 1,
                    truncated: false,
                    fileEvents: [
                      {
                        ...(extended
                          ? { evaluation: evaluation("write") }
                          : {}),
                        writeId: "tool-write",
                        tool: "Write",
                        operation: "write",
                        path: "/fixture/manual.md",
                        shared: true,
                      },
                    ],
                  },
                ]
              : [],
        },
      };
    }
    if (view.kind === "deliverables-explorer") {
      const show = sourceGranted;
      if (show && new URLSearchParams(location.search).has("catalog")) {
        if (request.cursor === "src-more")
          await new Promise((resolve) => setTimeout(resolve, 250));
        return {
          authorization: "authorized",
          freshness: "current",
          coverage: "partial",
          epoch,
          grantRevision,
          records: [],
          blocks: [view],
          deliverables: sampleOutputs(request, promoted, superseded),
        };
      }
      if (request.filter?.query === "delayed" && show)
        await new Promise((resolve) => setTimeout(resolve, 600));
      return {
        authorization: "authorized",
        freshness: "current",
        coverage: "partial",
        epoch,
        grantRevision,
        records: [],
        blocks: [view],
        nextCursor: show && !request.cursor ? "batch2" : null,
        deliverables: {
          appliedDays: 30,
          asOf: "2026-12-12T12:00:00Z",
          coverage: "partial",
          writeCount: 0,
          issues: ["未取得项目目录许可"],
          stats: {
            existingFiles: 0,
            missingFiles: 0,
            totalFilesTouched: 0,
            totalDeliverables: 0,
            gitRepoCount: 0,
            workspaceCount: 0,
            fileCount: 0,
            gitCommitCount: 0,
          },
          sourceReports: show
            ? [
                {
                  sourceId: "org.example:source",
                  sessionId: "cli:1",
                  title: "CLI 会话",
                  agentLabel: "Antigravity CLI",
                  path: request.cursor ? "second.md" : "first.md",
                  diskState: "unknown",
                },
              ]
            : [],
        },
      };
    }
    if (view.kind === "markdown-tree") {
      const notes: JournalNoteSummary[] = Array.from(
        { length: 24 },
        (_, index) => {
          const day = index === 0 ? "12" : "11";
          const dateKey = `2026-12-${day}`;
          const timeLabel = `${String(23 - index).padStart(2, "0")}:00`;
          const createdAt = `${dateKey}T${timeLabel}:00Z`;
          return {
            noteId: String(index),
            cadence: "1h",
            windowStart: `${dateKey}T00:00:00Z`,
            windowEnd: createdAt,
            dateKey,
            timeLabel,
            title: index ? `活动笔记 ${timeLabel}` : "旧版笔记",
            generatorLabel: "fixture",
            requestCount: 8,
            relativePath: `log-${index}.md`,
            createdAt,
          };
        },
      );
      if (multiJournal) {
        notes[1].cadence = "daily";
        notes[2].cadence = "weekly";
        notes[3].cadence = "monthly";
      }
      const selected =
        notes.find((note) => note.noteId === request.filter?.noteId) ??
        notes[multiJournal ? 1 : 0];
      if (reportJournal) {
        notes[0].windowStart = "2026-12-12T22:00:00Z";
        notes[0].sessionCount = 10;
        notes[0].title = "相册 · 活动日报";
        notes[1].sessionCount = 5;
        notes[1].windowStart = "2026-12-11T21:00:00Z";
        notes[2].sessionCount = 99;
        notes[2].windowEnd = "2026-12-11T21:30:00Z";
        notes[3].sessionCount = 88;
        notes[3].cadence = "weekly";
        notes[4].sessionCount = 3;
      }
      let markdown = `笔记正文 ${selected.timeLabel}`;
      if (selected === notes[0]) {
        markdown = reportJournal
          ? "## 相册 · 照片排序\n\n**没有日期的放在最后**。\n\n<script>alert(1)</script>\n\n![外部图](https://invalid.example/remote.jpg) [备注](https://invalid.example/)\n\n<iframe src='file:///private/fixture'></iframe>"
          : runs > 1
            ? "重试成功的笔记"
            : "保留的历史正文";
      } else if (selected.timeLabel === "22:00") {
        markdown = [
          "## 相册 · 照片排序",
          "",
          "按拍摄时间排序，**没有日期的放在最后**。",
          "",
          "- 在 `v2.1` 里重新打开相册，顺序没变。",
          "- 旧手机导入的照片还没试。",
          "",
          "```text",
          "sort by date",
          "```",
        ].join("\n");
      }
      // Static responses represent plugin output. The host must not synthesize
      // charts, render Markdown or follow URLs when it receives these documents.
      const viewMode = request.filter?.document;
      const params = new URLSearchParams(location.search);
      if (viewMode && params.has("firstReadFails")) {
        window.journalDocumentReads = (window.journalDocumentReads ?? 0) + 1;
        if (window.journalDocumentReads === 1) throw Error("grant_revoked");
      }
      if (viewMode && params.has("failedDocument"))
        throw Error("worker_crashed");
      const content =
        selected === notes[0] && reportJournal
          ? "<h2>相册 · 照片排序</h2><p><strong>没有日期的放在最后</strong>。</p>"
          : selected === notes[1]
            ? "<h2>相册 · 照片排序</h2><p>按拍摄时间排序，<strong>没有日期的放在最后</strong>。</p><ul><li>在 <code>v2.1</code> 里重新打开相册，顺序没变。</li><li>旧手机导入的照片还没试。</li></ul><pre><code>sort by date</code></pre>"
            : "<p>" + markdown + "</p>";
      const charts =
        selected === notes[0]
          ? '<section class="fixture-layout"><h1>插件提供的分析</h1><p>相册 &lt;img src=x&gt;</p><figure class="jr-projects"><b>6</b><b>3</b><b>1</b></figure><figure class="jr-trend"><b>3</b><b>5</b><b>10</b></figure></section>'
          : selected === notes[1]
            ? '<p>这篇笔记没有保存项目和事件明细</p><figure class="jr-trend"><b>3</b><b>5</b></figure>'
            : "<p>当时未区分会话和网关请求</p>";
      const document = viewMode
        ? {
            html:
              viewMode === "report"
                ? charts +
                  "<figure data-illustration></figure>" +
                  content +
                  '<script>alert(1)</script><img src="https://invalid.example/remote.jpg"><a href="file:///private/file">link</a><iframe src="file:///private/file"></iframe><p class="passive" onclick="alert(1)" style="position:fixed">保留文本</p>'
                : content,
            css: ".fixture-layout {display:grid; position:fixed; background-image:url(https://invalid.example/bg)} :host{display:none} .passive {font-weight:700}",
          }
        : undefined;
      const sessionDeliveries =
        params.has("deliveries") && document && selected === notes[0]
          ? [
              {
                project: "相册",
                kind: "html",
                timeLabel: "10:18",
                id: "b".repeat(64),
                label: "排序预览.html",
              },
              {
                project: "相册",
                kind: "file",
                timeLabel: "10:19",
                id: "c".repeat(64),
                label: "对照表.xlsx",
              },
              {
                project: "相册",
                kind: "commit",
                timeLabel: "10:25",
                id: "d".repeat(64),
                label: "https://github.com/team/album/commit/1b2c3d4",
              },
            ]
          : undefined;
      if (document && sessionDeliveries)
        document.html +=
          '<span data-session-delivery="0" onclick="alert(1)">伪造文件</span><span data-session-delivery="0"></span><span data-session-delivery="1"></span><span data-session-delivery="2"></span><span data-session-delivery="3">伪造链接</span><button>伪造按钮</button>';
      const sessionImages =
        imageDirectory && document && selected === notes[0]
          ? [
              {
                project: "相册",
                kind: "screenshot",
                timeLabel: "22:52",
                jpeg: window.document
                  .createElement("canvas")
                  .toDataURL("image/jpeg")
                  .split(",")[1],
              },
            ]
          : undefined;
      if (sessionImages && document) {
        if (additionalImageDirectories.length)
          sessionImages.push({
            ...sessionImages[0],
            kind: "design",
            timeLabel: "22:54",
          });
        document.html +=
          '<figure data-session-image="0"><img src="file:///fake"><figcaption onclick="alert(1)">相册 · 产物截图 · 22:52</figcaption></figure><figure data-session-image="0"></figure><figure data-session-image="1"><figcaption>相册 · 设计图 · 22:54</figcaption></figure>';
      }
      if (selected.timeLabel === "02:00" && !window.finishJournalRead) {
        await new Promise<void>((resolve) => {
          window.finishJournalRead = resolve;
        });
      }
      return {
        authorization: "authorized",
        freshness: "current",
        coverage: "complete",
        epoch,
        grantRevision,
        records: [],
        blocks: [view],
        journal: {
          imageDirectory,
          additionalImageDirectories,
          snapshotEnabled: !!imageDirectory,
          imageAccess: imageDirectory ? "visible" : undefined,
          sessionAccess: params.has("deliveries") ? "fixture-grant" : undefined,
          cadence,
          ...(multiJournal && { schedules }),
          targetKind: "provider",
          targetId: "fixture",
          storageMode: "app-default",
          storagePath: "/owned/default",
          needsDirectory: !retryJournal && !regenerate && !multiJournal,
          running: false,
          noteCount: notes.length,
          sendAuthorized,
          sendReview: retryJournal ? "fixture-review" : null,
          excerpts,
          diagnostics,
          lastError:
            retryJournal && !sendAuthorized
              ? "无法确认上次请求是否已送达。自动整理已暂停。"
              : runs === 1
                ? "整理引擎返回 HTTP 429。请求受限，请稍后再试。"
                : null,
          targets: [
            {
              kind: "provider",
              id: "fixture",
              label: "本机模拟引擎",
              available: true,
            },
          ],
          sources: ["fixture-cli"],
          notes,
          selectedNote: {
            noteId: selected.noteId,
            markdown,
            sessionImages,
            sessionDeliveries,
            document,
            insights:
              reportJournal && selected === notes[0]
                ? {
                    projects: [
                      { name: "相册", sessions: 6 },
                      { name: "<img src=x>", sessions: 3 },
                    ],
                    partial: true,
                    unassignedSessions: 1,
                    sessionsWithWrites: 3,
                    sessionsWithIssues: 2,
                    attemptCount: 9,
                    recoveredRequests: 1,
                    successfulRequests: 5,
                    failedRequests: 1,
                    interruptedRequests: 1,
                  }
                : undefined,
          },
        },
      };
    }
    return {
      authorization: "authorized",
      freshness: "current",
      coverage: "complete",
      epoch,
      grantRevision,
      blocks: [view],
      records: !view.collection
        ? []
        : structuredClone(
            rows.filter(
              (row) =>
                !slot?.filterByContext ||
                row.values[slot.filterByContext] === context?.objectId,
            ),
          ),
    };
  };
  platformPluginsApi.invoke = async (request) => {
    if (
      !enabled ||
      request.expectedEpoch !== epoch ||
      request.expectedGrantRevision !== grantRevision
    )
      throw Error("声明已变化");
    const row = rows.find(({ recordId }) => recordId === request.recordId);
    if (
      row &&
      (request.actionId === "records.move" ||
        request.actionId === "records.update")
    ) {
      if (
        Object.entries(request.expectedValues ?? {}).some(
          ([key, value]) => (row.values[key] ?? null) !== value,
        )
      )
        throw Error("你修改的字段已在别处更新。请重新打开记录，核对后再保存。");
      row.values = { ...row.values, ...request.values };
    } else if (request.actionId === "records.create") {
      rows.push({
        recordId: "new-card",
        values: request.values ?? {},
        _hydrated: {},
      });
    } else {
      throw Error("未声明的操作");
    }
    return null;
  };

  const snapshot = appApi.snapshot;
  appApi.snapshot = async () => {
    const data = await snapshot();
    return {
      ...data,
      sessionSources: [
        {
          agentId: session.agentId,
          enabled: true,
          locations: [],
          status: "ready",
          sessionCount: 1,
          scannedFiles: 1,
          totalFiles: 1,
          skippedFiles: 0,
          lastScan: session.updatedAt,
          error: null,
          versions: [],
          capabilities: [],
        },
      ],
    };
  };
  sessionsApi.sessions = async () => ({
    items: [
      {
        ...session,
        projectId: project,
        projectName: "Fixture Project",
        projectPath: "/tmp/fixture",
      },
    ],
    total: 1,
    nextCursor: null,
    summary: null,
    asOf: "2026-10-19T00:00:00Z",
    coverage: "native_history",
    missingCounts: 0,
  });
  sessionsApi.conversation = async (id) => activityConversation(id);
}
