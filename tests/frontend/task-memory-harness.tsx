import { sidebarFacts } from "./task-memory-conditions";
import { createRoot } from "react-dom/client";
import { mockIPC } from "@tauri-apps/api/mocks";
import { IconProvider } from "@/lib/icon-context";
import { useState } from "react";
import { ConversationMemory } from "@/features/task-memory/conversation-memory";
import { MemoryPage } from "@/features/task-memory/page";
import type {
  Draft,
  Entry,
  AutomationRule,
  AutomationConfig,
  Ref,
} from "@/features/task-memory/types";
import "@/styles/globals.css";

const sources = ["claude", "opencode"].map((agent, i) => ({
  id: agent,
  agent,
  projectId: "demo",
  project: "Demo",
  updatedAt: null,
  title: ["初始需求", "格式更改"][i],
}));
const candidates: Entry[] = ["请导出账单", "只用 CSV", "改为 JSON"].map(
  (text, i) => ({
    key: String(i),
    kind: i === 0 ? "goal" : "decision",
    sessionId: sources[i === 2 ? 1 : 0].id,
    eventId: "ev" + i,
    author: "用户",
    at: null,
    text,
  }),
);
let saved: Draft | undefined;
let temporary = false;
let rejected = false;
const params = new URLSearchParams(location.search);
let detailReads = 0;
let startupReads = 0;
let pendingFiles = params.has("pendingFiles");
let timeouts = 0;
const projectFacts = params.has("simulate")
  ? sidebarFacts()
  : params.has("branchFact")
    ? {
        relation: "partial",
        finding: "锁定时显示编辑按钮。",
        linked: {
          kind: "branches",
          text: "按是否锁定显示操作。",
          cases: [
            { when: "已锁定", result: "仅查看", sources: [2, 3, 4] },
            { when: "未锁定", result: "允许编辑", sources: [2, 3, 4] },
          ],
          sources: [1, 2, 3, 4],
        },
        sources: [
          "const amount = total;",
          "{locked ? (",
          "<Read amount={amount} />",
          "<Edit amount={amount} />",
        ].map((text, i) => ({
          path: "src/Billing.tsx",
          line: i + 1,
          kind: "code",
          text,
        })),
      }
    : params.has("milestone")
      ? {
          relation: "partial",
          finding: "模型推测的后续行动",
          sources: [
            {
              kind: "plan",
              path: "docs/plans/billing.md",
              phase: "2",
              line: 42,
              nextPhase: true,
              text: "- [ ] 验收条件为跨日日期正确。",
            },
            {
              kind: "plan",
              path: "docs/plans/billing.md",
              phase: "1",
              line: 34,
              text: "- [x] 已记录旧账单样例。",
            },
            {
              kind: "plan",
              path: "docs/plans/billing.md",
              phase: "1",
              line: 36,
              text: "跨日验证尚未完成。",
            },
            {
              kind: "plan",
              path: "docs/plans/billing.md",
              phase: "2",
              line: 40,
              text: "- [ ] 验证夏令时和跨日导出。",
            },
          ],
        }
      : params.has("invalidLinked")
        ? {
            relation: "invalid",
            linked: {
              kind: "guide",
              text: "开票时需选择税区。",
              sources: [1, 2],
            },
            sources: [
              {
                path: "docs/tax.md",
                line: 12,
                kind: "guide",
                text: "开票时需选择税区。",
                supplemental: true,
              },
              {
                path: "docs/tax.md",
                line: 13,
                kind: "guide",
                text: "税区与币种分别核对。",
                supplemental: true,
              },
            ],
          }
        : params.has("staleFact")
          ? { relation: "stale" }
          : params.has("fact")
            ? {
                relation: "partial",
                finding: "规范要求保留时区，尚无跨日测试结果。",
                ...(params.has("scoped") && {
                  currentRule: { text: "账单按结算时区切分。", refs: [1] },
                }),
                ...(params.has("linked") && {
                  linked: {
                    kind: "guide",
                    text: "账单按结算时区切分。",
                    usage: ["除非账单已锁定。"],
                    sources: [1, 2],
                  },
                  boundaries: ["沿用日期格式，不是把旧数据搬过来"],
                }),
                conditions: [{ text: "仅按结算日切分跨日账单", source: 1 }],
                exceptions: [{ text: "已锁定账单不再切分", source: 2 }],
                sources: [
                  {
                    path: "docs/billing.md",
                    kind: "guide",
                    line: 28,
                    text: "账单按结算时区切分。",
                  },
                  {
                    path: "docs/billing.md",
                    kind: "guide",
                    line: 29,
                    relatedRule: true,
                    text: "除非账单已锁定。",
                  },
                ],
              }
            : undefined;
let modelFailure = params.has("modelFailure");
let review = params.get("status");
let automatic = params.has("review") || Boolean(review);
const previous = {
  id: "prior",
  revision: 3,
  title: "账单导出",
  text: params.has("partial")
    ? ["原格式 CSV，批次代号为 TM-17"]
    : ["原格式 CSV"],
  retain: params.has("partial") ? ["批次代号为 TM-17"] : null,
};
if (automatic)
  saved = {
    id: "example",
    revision: 1,
    title: "账单导出",
    sessionIds: ["opencode"],
    entries: [
      params.has("progress")
        ? { ...candidates[2], kind: "followUp", text: "下一步补跨日测试" }
        : candidates[2],
    ],
  };
if (saved && params.has("topics")) {
  saved.entries.push(candidates[1]);
  saved.sessionIds.push("claude");
}
let downloading = false;
let previews = 0;
if (saved && params.has("conversation") && params.has("multi")) {
  saved.entries.push({
    ...candidates[1],
    kind: "constraint",
    text: "按上海时区结算",
  });
  saved.sessionIds.push("claude");
}
const corrections = new Set<string>();
let unrelated = false;
let useStamp = 0;
let autoUse: { paused: boolean; stamp: string | null } = params.has("paused")
  ? { paused: true, stamp: "previous" }
  : { paused: false, stamp: null };
let feedback = params.has("rated") ? "irrelevant" : "neutral";
const feedbackToken = () =>
  feedback === "neutral" ? null : "saved-" + feedback;
let rule: AutomationRule | undefined;
const projectState = params.get("projectState");
if (params.has("restart")) {
  rule = {
    id: "original",
    projectId: "demo",
    active: !!projectState,
    persistent: params.has("restoring"),
    restoring: params.has("restoring"),
    config: {
      useProjectFacts: !!projectState,
      projectId: "demo",
      agents: params.has("missing") ? ["claude", "hermes"] : ["claude"],
      organizer: params.has("newVersion") ? "retired" : "svc",
      recipients: params.has("only") ? [] : ["svc"],
      confirmedOnly: true,
      futureOnly: !params.has("history"),
      autoDecisions: false,
      chatCommands: false,
    },
    history: params.has("topics")
      ? {
          interrupted: params.has("interrupted"),
          total: 85,
          main: 8,
          delegated: 28,
          approvals: 49,
          processed: 6,
          pending: 2,
          checks: 4,
          grounded: 3,
          reused: 12,
          merged: 2,
          rechecks: 1,
          skipped: 0,
          turns: 43,
          batches: 8,
          truncated: 1,
          rejected: 0,
          grouping: false,
        }
      : null,
    status: "授权已暂停，请重新确认",
    lastRun: null,
    injections: 0,
    lastInjection: null,
  };
}
let recovered = false;
const backfill = params.has("multiturn")
  ? [
      {
        token: "new",
        eventId: "ev2",
        text: "海棠结算采用北京时间",
        at: "2026-12-16T09:02:00Z",
      },
      {
        token: "old",
        eventId: "ev1",
        text: "月末归档采用 PDF 格式",
        at: "2026-12-16T09:01:00Z",
      },
    ]
  : undefined;
function commandResult() {
  const at = "2026-12-16T10:00:00Z";
  if (recovered) return { at, status: "已补存这条项目约定。", failed: false };
  if (params.has("denied"))
    return { at, status: "这条约定已过期，没有记住。", failed: true };
  if (!params.has("missed")) return null;
  return {
    at,
    status: "未找到这条指令的保存记录。请核对原文后补存。",
    failed: true,
    retry: {
      token: "latest-only",
      retrying: params.has("retrying"),
      at,
      text: "松林返修登记统一采用 CSV 格式",
      eventId: "ev0",
    },
  };
}
Object.defineProperty(globalThis, "isTauri", { value: true });
mockIPC(async (cmd, args) => {
  if (cmd === "export_task_memory") return false;
  if (cmd !== "manage_task_memory") throw Error("unexpected command");
  const { action } = (
    args as {
      input: {
        action: Draft & {
          action: string;
          versions: Ref[];
          guides?: boolean;
          task?: Ref;
          query: string;
          sessionId?: string;
          initialProject?: string;
          waitForStartup?: boolean;
          config: AutomationConfig;
          persistent?: boolean;
          reprocessHistory?: boolean;
          expected?: string;
          previous?: string;
          token?: string | null;
          rating: string;
          at?: string;
          stamp?: string | null;
          unrelated?: boolean;
          paused?: boolean;
        };
      };
    }
  ).input;
  const result = (data: unknown) => ({ scope: "one", data });
  if (params.get("timeOut") === action.action) {
    document.body.dataset.readAttempts = String(++timeouts);
    if (timeouts === 1 || params.has("permanent"))
      throw JSON.stringify({
        code: "transport_timeout",
        message: "本地读取超时",
        outcomeUnknown: false,
      });
    await new Promise((resolve) => setTimeout(resolve, 1000));
  }
  switch (action.action) {
    case "retryRemember":
      if (backfill) {
        const index = backfill.findIndex((p) => p.token === action.token);
        if (
          index < 0 ||
          action.sessionId !== "claude" ||
          temporary ||
          "text" in action
        )
          throw Error("错误的补存来源");
        backfill.splice(index, 1);
        recovered = true;
        return { status: "已补存这条项目约定。" };
      }
      if (
        (args as { input: { scope?: string } }).input.scope !== "one" ||
        action.sessionId !== "claude" ||
        action.token !== "latest-only" ||
        "text" in action ||
        recovered ||
        temporary ||
        params.has("retryFailed")
      )
        throw Error("记录已变化");
      recovered = true;
      return { status: "已补存这条项目约定。" };
    case "markUnrelated":
      if (
        (args as { input: { scope?: string } }).input.scope !== "one" ||
        action.sessionId !== "claude" ||
        action.id !== saved?.id ||
        action.revision !== saved?.revision ||
        action.at !== "2026-12-14T10:00:00Z" ||
        action.unrelated !== !unrelated ||
        params.has("feedbackFailed")
      )
        throw Error("引用记录已变化");
      unrelated = action.unrelated;
      return { unrelated };
    case "setAutomaticUse":
      if (
        (args as { input: { scope?: string } }).input.scope !== "one" ||
        action.id !== saved?.id ||
        action.revision !== saved?.revision ||
        action.stamp !== autoUse.stamp ||
        action.paused !== !autoUse.paused ||
        params.has("staleUse")
      )
        throw Error("使用状态已变化");
      autoUse = { paused: action.paused, stamp: String(++useStamp) };
      return autoUse;
    case "clearFeedback":
      if (
        (args as { input: { scope?: string } }).input.scope !== "one" ||
        action.token !== feedbackToken() ||
        !action.token ||
        action.id !== saved?.id ||
        action.revision !== saved?.revision
      )
        throw Error("反馈已变化");
      feedback = "neutral";
      return { cleared: true };
    case "feedback":
      if (
        (args as { input: { scope?: string } }).input.scope !== "one" ||
        action.sessionId !== "claude" ||
        action.id !== saved?.id ||
        action.revision !== saved?.revision ||
        action.previous !== feedback ||
        action.token !== feedbackToken() ||
        action.at !== "2026-12-14T10:00:00Z" ||
        params.has("feedbackFailed")
      )
        throw Error("附带记录已变化");
      feedback = action.rating;
      return { feedback };
    case "modelStatus":
      if (params.has("standby")) return result({ phase: "standby" });
      if (params.has("deferred"))
        return result({ phase: "ready", reranking: false, deferred: true });
      if (modelFailure)
        return result({
          phase: "failed",
          model: "BGE",
          message: "模型文件校验失败。",
        });
      if (downloading) {
        downloading = false;
        return result({
          phase: "downloading",
          model: "BGE",
          bytes: 10000000,
          total: 573565768,
        });
      }
      return result({ phase: "ready", reranking: true });
    case "retryModels":
      if (
        (args as { input: { scope?: string } }).input.scope !== "one" ||
        !modelFailure
      )
        throw Error("下载状态已变化");
      modelFailure = false;
      downloading = true;
      return result({ phase: "checking" });
    case "makeTemporary":
      if (action.sessionId !== "claude") throw Error("错误会话");
      temporary = true;
      return { temporary };
    case "sessionActivity": {
      if (params.has("failure")) throw Error("来源暂不可用");
      const source = sources.find((s) => s.id === action.sessionId);
      const hidden = params.has("temporary") || action.sessionId === "opencode";
      const attached = params.has("attached");
      const check = params.get("check");
      const item =
        saved && !hidden
          ? {
              id: saved.id,
              revision: saved.revision,
              title: saved.title,
              text: saved.entries[0].text,
              at: "2026-12-14T10:00:00Z",
              autoUse,
              canWithdraw:
                review === "applied" &&
                saved.revision === 1 &&
                saved.entries.length === 1,
            }
          : null;
      const response = result({
        source,
        temporary: hidden,
        pending: backfill,
        command:
          commandResult() ??
          (!attached && item && review === "applied"
            ? { at: item.at, status: "已记住这条项目约定。" }
            : null),
        usage:
          attached && item && item.revision === 1 && review !== "withdrawn"
            ? {
                ...item,
                title:
                  check && check !== "review"
                    ? "侧栏状态与计数传值"
                    : item.title,
                unrelated,
                feedback,
                feedbackToken: feedbackToken(),
                version: "svc",
                reason:
                  check === "review"
                    ? "resume"
                    : check
                      ? "projectSidebar"
                      : params.has("legacy")
                        ? null
                        : "namedField",
                answerCheck: !check
                  ? undefined
                  : check === "review"
                    ? {
                        kind: "evidence",
                        status: "review",
                        questionEventId: "q/1",
                        answerEventId: "a/2",
                        identifier: "验收编号为 DOC-19。",
                        warnings: ["原记录仍是未验证，请核对回答中的执行结果"],
                      }
                    : check === "stale" || check === "legacy"
                      ? { status: check }
                      : {
                          status: check,
                          questionEventId: "q/1",
                          answerEventId:
                            check === "pending" ? undefined : "a/2",
                          lines: [
                            "1. 手机收起，未读 → Counter.value=13（起点）",
                            "2. 桌面收起，未读 → NotificationBell.count=13（换接收方，计 1 次）",
                            "3. 桌面展开，已读 → Counter.value=0（已读传零）",
                            "接收方共更换 2 次。",
                          ],
                          sources: [
                            { path: "src/sidebar.tsx", line: 29 },
                            { path: "src/sidebar.tsx", line: 14 },
                          ],
                          total: 7,
                          checked: check === "matched" ? 7 : 5,
                          differences:
                            check === "conflict"
                              ? [
                                  {
                                    label: "第 3 步 · 接收方",
                                    expected: "Counter.value",
                                    observed: "NotificationBell.count",
                                  },
                                ]
                              : [],
                        },
                references: check
                  ? []
                  : [
                      {
                        agent: "opencode",
                        sessionId: "opencode",
                        eventId: "ev2",
                        text: item.text,
                        kind: "decision",
                      },
                    ],
              }
            : null,
        earlier:
          !hidden && params.has("earlier")
            ? [
                {
                  id: "earlier",
                  revision: 1,
                  title: "结算时区",
                  text: "下一步做跨日测试",
                  reason: "resume",
                  at: "2026-12-14T09:00:00Z",
                  version: "svc",
                  canWithdraw: false,
                  references: [
                    {
                      agent: "opencode",
                      sessionId: "opencode",
                      eventId: "ev3",
                      text: "下一步做跨日测试",
                      kind: "followUp",
                    },
                  ],
                },
              ]
            : [],
        changes:
          recovered && !hidden
            ? [
                {
                  id: "recovered",
                  revision: 1,
                  title: "松林返修登记",
                  text: "松林返修登记统一采用 CSV 格式",
                  eventId: "ev0",
                  review: "applied",
                  savedVia: "retry",
                  automatic: true,
                  canWithdraw: true,
                  at: "2026-12-16T10:01:00Z",
                },
              ]
            : !attached && item
              ? [
                  {
                    ...item,
                    review,
                    automatic,
                    eventId: "ev1",
                    entries: saved?.entries.map((entry, i) => ({
                      ...entry,
                      eventId: "ev" + (i + 1),
                      corrected: corrections.has(entry.key),
                    })),
                    previous: review === "conflict" ? previous.text[0] : null,
                  },
                ]
              : [],
      });
      if (params.has("slow") && !hidden)
        return new Promise((resolve) => {
          window.addEventListener("release-activity", () => resolve(response), {
            once: true,
          });
        });
      return response;
    }
    case "automation":
      if (timeouts && params.has("accessLost")) throw Error("来源已撤权");
      if (action.waitForStartup)
        await new Promise((resolve) => setTimeout(resolve, 900));
      if (
        params.has("startup") &&
        action.initialProject !== undefined &&
        startupReads++ === 0
      ) {
        return result({
          projects: [
            {
              id: "other-project",
              name: "Other",
              agents: ["claude"],
              observed: ["claude"],
            },
          ],
          services: [],
          rules: [],
          updating: true,
          localOverview: {
            id: "demo",
            name: "Demo",
            progress: null,
            agreements: [
              {
                id: "example",
                title: "账单导出",
                text: "上次保存的格式",
                revision: 1,
                truncated: false,
              },
            ],
          },
        });
      }
      if (params.has("revoked") && startupReads > 0) throw Error("来源已撤权");
      if (rule?.config && params.has("resumeStartup")) {
        rule.config.useProjectFacts = true;
        rule.restoring = startupReads === 2;
        rule.active = !rule.restoring;
      }
      return result({
        pendingSources: backfill?.length ? [sources[0]] : [],
        session: action.sessionId
          ? {
              source: sources.find((s) => s.id === action.sessionId),
              temporary,
              changes: [],
              pending: backfill,
              command: commandResult(),
              usage:
                saved?.revision === 2 && params.has("review")
                  ? {
                      id: saved.id,
                      revision: saved.revision,
                      version: "svc",
                      references: [
                        {
                          agent: "opencode",
                          sessionId: "opencode",
                          eventId: "ev2",
                        },
                      ],
                      canWithdraw: false,
                      title: saved.title,
                      text: saved.entries[0].text,
                      autoUse,
                      at: "2026-12-14T00:00:00Z",
                    }
                  : null,
            }
          : null,
        projects: [
          ...(params.has("otherFirst")
            ? [
                {
                  id: "other-project",
                  name: "Other",
                  agents: ["claude"],
                  observed: ["claude"],
                },
              ]
            : []),
          {
            id: "demo",
            name: "Demo",
            agents: ["claude", "opencode"],
            observed: ["claude"],
          },
        ],
        services: params.has("offline")
          ? []
          : [
              {
                id: "svc",
                agents: ["claude", "opencode"],
                label:
                  "Local Model · 动态路由 · 主模型 · a.example / 备用模型 · b.example",
              },
              ...(params.has("ambiguous")
                ? [
                    {
                      id: "other",
                      agents: ["claude", "opencode"],
                      label: "Another",
                    },
                  ]
                : []),
            ],
        rules: rule ? [rule] : [],
      });
    case "configure":
      if (params.has("restart")) {
        if (
          !rule ||
          rule.active ||
          action.expected !== rule.id ||
          JSON.stringify(action.config) !== JSON.stringify(rule.config)
        )
          throw Error("不能扩展原授权");
        rule = {
          ...rule,
          active: true,
          id: "restored",
          persistent: action.persistent,
          status: "等待本机检查",
        };
        return { enabled: true };
      }
      if (
        action.config.organizer !== "svc" ||
        action.config.agents.length !== 2 ||
        !action.config.confirmedOnly ||
        (params.has("derive")
          ? action.config.futureOnly ||
            !action.config.verifyProject ||
            !action.config.backfill ||
            !action.config.deriveProject ||
            !action.config.useProjectFacts
          : !action.config.futureOnly || action.config.deriveProject) ||
        (params.has("only")
          ? action.config.recipients.length !== 0
          : action.config.recipients[0] !== "svc")
      )
        throw Error("授权范围错误");
      rule = {
        id: "one",
        active: true,
        persistent: action.persistent,
        config: action.config,
        status: "已整理 1 项自动记忆",
        lastCommand: params.has("receipt")
          ? { at: "2026-12-14T10:00:00Z", status: "已记住这条项目约定。" }
          : null,
        injections: 0,
        lastInjection: null,
        lastRun: null,
        projectId: "demo",
      };
      return { enabled: true };
    case "pause":
      if (!rule || rule.id !== action.expected) throw Error("范围已变化");
      rule = {
        ...rule,
        id: "two",
        active: false,
        persistent: false,
        restoring: false,
        status: "授权已暂停，请重新确认",
      };
      return { paused: true };
    case "projectMemory":
      if (action.task && params.has("changed") && ++previews > 1)
        throw Error("项目记忆已更新");
      return result({
        sessions: 2,
        receipts: params.has("handoff")
          ? [
              {
                id: "example",
                revision: 1,
                at: "2026-12-17T13:00:00Z",
                title: "账单验收",
                reason: "resume",
                source: sources[1],
              },
            ]
          : [],
        guides: action.guides
          ? [
              {
                path: "AGENTS.md",
                title: "仓库约定",
                lines: [{ line: 8, text: "用独立时区验证跨日记录" }],
              },
            ]
          : [],
        partial: false,
        knowledge: [],
        progress:
          action.task && saved
            ? {
                title: saved.title,
                projectFacts,
                partial: false,
                entries: saved.entries,
                activity: params.has("tools")
                  ? [
                      {
                        text: "cargo test · 包含失败用例",
                        sessionId: "claude",
                        eventId: "check",
                      },
                    ]
                  : [],
              }
            : null,
      });
    case "highlights":
      if (
        (args as { input: { scope?: string } }).input.scope !== "one" ||
        !action.versions.length ||
        action.versions.length > 10 ||
        action.versions.some(
          (v) => Object.keys(v).length !== 2 || v.id === "expired",
        )
      )
        throw Error("请求应只包含当前页的有效版本");
      if (params.has("failed")) throw Error("版本已变化");
      if (params.has("slow")) {
        document.body.dataset.highlights = String(
          Number(document.body.dataset.highlights ?? 0) + 1,
        );
        return new Promise((resolve) =>
          setTimeout(
            () =>
              resolve(
                result({
                  items: action.versions.map((v) => ({
                    ...v,
                    verified: true,
                    excerpt: saved?.entries[0],
                  })),
                }),
              ),
            12500,
          ),
        );
      }
      return result({
        items: action.versions.map((ref) => {
          if (params.has("unverified")) return ref;
          if (ref.id === "progress")
            return {
              ...ref,
              verified: true,
              progressLines: params.has("parallel")
                ? [
                    {
                      kind: "reported",
                      text: "已完成桌面自查",
                      truncated: false,
                    },
                    {
                      kind: "verify",
                      text: "移动端尚未验证",
                      truncated: false,
                    },
                  ]
                : undefined,
              excerpt: { kind: "followUp", text: "补充时区边界测试" },
            };
          if (ref.id.startsWith("note"))
            return {
              ...ref,
              verified: true,
              assessment: params.has("priority")
                ? { relation: "supported", finding: "当前文档明确了金额单位。" }
                : undefined,
              excerpt: { kind: "constraint", text: "约定 " + ref.id },
            };
          return {
            ...ref,
            verified: true,
            assessment:
              projectState === "active" && !params.has("scoped")
                ? { relation: "supported", finding: "账单按结算时区切分。" }
                : projectFacts,
            excerpt: params.has("question")
              ? {
                  kind: "decision",
                  discussion: true,
                  text: "是否要改成导出表格",
                }
              : params.has("topics")
                ? {
                    kind: "decision",
                    text: "原话",
                    explanation: "跨日导出按结算时区切分",
                  }
                : params.has("multi")
                  ? {
                      kind: "decision",
                      text: "默认导出 CSV",
                      additional: [
                        { kind: "constraint", text: "按上海时区结算" },
                      ],
                    }
                  : saved?.entries[0],
            previous:
              review === "conflict"
                ? { kind: "decision", text: previous.text[0] }
                : null,
            retainedCount: previous.retain?.length,
          };
        }),
      });
    case "list": {
      const deferred = pendingFiles;
      pendingFiles = false;
      if (params.has("resumeStartup") && startupReads >= 3)
        await new Promise((resolve) => setTimeout(resolve, 2500));
      return result({
        verificationPending: deferred ? ["demo"] : undefined,
        items: saved
          ? [
              {
                id: saved.id,
                revision: saved.revision,
                title: saved.title,
                autoUse,
                historical: params.has("topics"),
                projectState: deferred ? "background" : projectState,
                knowledgeSection: params.has("section")
                  ? { id: "billing", title: "账单与结算" }
                  : null,
                supportOrder: params.has("priority") ? 3 : null,
                category: params.has("habit") ? "preference" : undefined,
                historyReason: params.get("reason"),
                group:
                  params.has("expired") ||
                  params.get("reason") === "taskOnly" ||
                  review === "withdrawn"
                    ? "history"
                    : params.has("progress")
                      ? "progress"
                      : automatic && review !== "applied"
                        ? "review"
                        : "agreement",
                automatic,
                review,
                project: "Demo",
                sources,
                count: saved.entries.length,
                expiredCount: params.has("expired") ? 1 : 0,
                updatedAt: "2026-12-14T00:00:00Z",
                share: null,
              },
              ...(params.has("priority")
                ? [
                    {
                      id: "note-retained",
                      revision: 1,
                      historical: true,
                      automatic: true,
                      review: "uncertain",
                      group: "review",
                      title: "较早的依据",
                      knowledgeSection: params.has("section")
                        ? { id: "billing", title: "账单与结算" }
                        : null,
                      project: "Demo",
                      sources,
                      count: 1,
                      supportOrder: 0,
                      updatedAt: "2026-09-14T00:00:00Z",
                      share: null,
                    },
                  ]
                : []),
              ...(params.has("parallel")
                ? ["progress", "closed"].map((id) => ({
                    id,
                    revision: 1,
                    title: id === "closed" ? "已结束的迁移" : "账单校验",
                    group: "progress",
                    progressState: id === "closed" ? "closed" : "verify",
                    project: "Demo",
                    sources: [sources[0]],
                    count: 1,
                    updatedAt: "2026-10-01T00:00:00Z",
                    share: null,
                  }))
                : []),
              ...(params.has("many")
                ? [
                    "progress",
                    "expired",
                    ...Array.from({ length: 11 }, (_, i) => "note" + i),
                  ].map((id) => ({
                    id,
                    revision: 1,
                    title:
                      id === "expired"
                        ? "过期约定"
                        : id === "progress"
                          ? "账单校验"
                          : "对账",
                    group:
                      id === "expired"
                        ? "history"
                        : id === "progress"
                          ? "progress"
                          : "agreement",
                    project: "Demo",
                    sources: [sources[0]],
                    count: 1,
                    expiredCount: id === "expired" ? 1 : 0,
                    updatedAt: "2026-12-14T00:00:00Z",
                    share: null,
                  }))
                : []),
            ]
          : [],
      });
    }
    case "sources":
      return result({
        items: sources.filter(
          (s) => !action.sessionId || action.sessionId === s.id,
        ),
        total: 2,
        coverage: "ready",
      });
    case "preview":
      return result({
        candidates: candidates.filter(
          (c) =>
            (!params.has("topics") || c.key !== "1") &&
            action.sessionIds.includes(c.sessionId),
        ),
        partial: false,
      });
    case "withdraw":
      if (params.has("stale") && !rejected && saved) {
        rejected = true;
        saved = { ...saved, revision: saved.revision + 1 };
        review = null;
        automatic = false;
        throw Error("版本已变化");
      }
      if (
        !saved ||
        saved.revision !== action.revision ||
        saved.id !== action.id
      )
        throw Error("版本已变化");
      review = "withdrawn";
      saved = { ...saved, revision: saved.revision + 1 };
      return { id: saved.id, revision: saved.revision };
    case "merge":
      if (
        !saved ||
        action.id !== saved.id ||
        action.revision !== saved.revision ||
        action.replaces?.id !== previous.id ||
        action.replaces?.revision !== previous.revision ||
        !previous.retain ||
        Object.keys(action.replaces).length !== 2
      )
        throw Error("未确认更新版本");
      review = null;
      automatic = false;
      saved = {
        ...saved,
        revision: saved.revision + 1,
        sessionIds: ["opencode", "claude"],
        entries: [
          { ...candidates[1], text: previous.retain[0] },
          ...saved.entries,
        ],
      };
      return { id: saved.id, revision: saved.revision };
    case "save":
      if (params.has("conversation")) {
        if (
          !saved ||
          saved.revision !== action.revision ||
          saved.id !== action.id ||
          action.entries.length !== saved.entries.length ||
          [...action.sessionIds].sort().join() !==
            [...saved.sessionIds].sort().join() ||
          (args as { input: { scope?: string } }).input.scope !== "one"
        )
          throw Error("记录不完整");
        if (params.has("staleEdit")) {
          saved = { ...saved, revision: saved.revision + 1 };
          throw Error("记录版本已更新");
        }
        for (const [i, entry] of saved.entries.entries()) {
          if (entry.text !== action.entries[i].text) corrections.add(entry.key);
        }
      }
      if (
        review === "conflict" &&
        (action.replaces?.id !== previous.id ||
          action.replaces?.revision !== previous.revision)
      )
        throw Error("未确认替换版本");
      review = null;
      automatic = false;
      saved = { ...action, revision: action.revision + 1 };
      return { id: saved.id, revision: saved.revision };
    case "read": {
      if (!saved) throw Error("不存在");
      const entries = saved.entries.map((e) => ({
        ...candidates[Number(e.key)],
        validThrough: params.has("expired") ? "2025-01-31" : undefined,
        ...e,
      }));
      return result({
        previous: review === "conflict" ? previous : null,
        projectState,
        category: params.has("habit") ? "preference" : undefined,
        historyReason: params.get("reason"),
        inactiveReasons:
          params.has("expired") && params.has("reason")
            ? { [entries[0].key]: params.get("reason") }
            : {},
        discussion: params.has("question"),
        amendments: params.has("amended") ? [["1", "2"]] : [],
        projectFacts:
          params.has("changeOnCopy") && detailReads++ > 0
            ? { relation: "stale" }
            : projectFacts,
        task: {
          ...saved,
          entries,
          automatic,
          review,
          partial: false,
          topic: params.has("topics")
            ? { headline: "跨日导出按结算时区切分", notes: {} }
            : undefined,
        },
        autoUse,
        feedback:
          feedback === "neutral"
            ? []
            : [
                {
                  token: feedbackToken(),
                  rating: feedback,
                  at: "2026-12-14T10:00:00Z",
                  service: "项目路由",
                },
              ],
        sources: sources.filter((s) => saved?.sessionIds.includes(s.id)),
        expiredKeys: params.has("expired") ? [entries[0].key] : [],
        preference: params.has("preference")
          ? { format: "XLSX", count: 2, matches: false }
          : null,
        handoff:
          params.has("expired") || params.has("unverified")
            ? null
            : entries.map((e) => e.text).join("\n"),
        share: null,
      });
    }
    case "forget":
      saved = undefined;
      return { forgotten: true };
    default:
      throw Error("unexpected action");
  }
});
function ConversationFixture() {
  const [id, setId] = useState("claude");
  return (
    <div className="flex items-center justify-end gap-2">
      {params.has("slow") && (
        <button onClick={() => setId("opencode")}>切换会话</button>
      )}
      <ConversationMemory sessionId={id} />
    </div>
  );
}
createRoot(document.getElementById("root")!).render(
  <IconProvider>
    <main className="p-4">
      {params.has("conversation") ? (
        <ConversationFixture />
      ) : (
        <MemoryPage from={params.get("from") ?? undefined} />
      )}
    </main>
  </IconProvider>,
);
