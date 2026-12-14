import { createRoot } from "react-dom/client";
import { mockIPC } from "@tauri-apps/api/mocks";
import { IconProvider } from "@/lib/icon-context";
import { MemoryPage } from "@/features/task-memory/page";
import type {
  Draft,
  Entry,
  AutomationRule,
  AutomationConfig,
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
let rule: AutomationRule | undefined;
Object.defineProperty(globalThis, "isTauri", { value: true });
mockIPC((cmd, args) => {
  if (cmd === "export_task_memory") return false;
  if (cmd !== "manage_task_memory") throw Error("unexpected command");
  const { action } = (
    args as {
      input: {
        action: Draft & {
          action: string;
          sessionId?: string;
          config: AutomationConfig;
          expected?: string;
        };
      };
    }
  ).input;
  const result = (data: unknown) => ({ scope: "one", data });
  switch (action.action) {
    case "automation":
      return result({
        projects: [
          { id: "demo", name: "Demo", agents: ["claude", "opencode"] },
        ],
        services: [
          {
            id: "svc",
            label:
              "Local Model · 动态路由 · 主模型 · a.example / 备用模型 · b.example",
          },
        ],
        rules: rule ? [rule] : [],
      });
    case "configure":
      if (
        action.config.organizer !== "svc" ||
        action.config.agents.length !== 2 ||
        action.config.recipients[0] !== "svc"
      )
        throw Error("授权范围错误");
      rule = {
        id: "one",
        active: true,
        config: action.config,
        status: "已整理 1 项自动记忆",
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
        status: "授权已暂停，请重新确认",
      };
      return { paused: true };
    case "list":
      return result({ items: [] });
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
        candidates: candidates.filter((c) =>
          action.sessionIds.includes(c.sessionId),
        ),
        partial: false,
      });
    case "save":
      saved = { ...action, revision: 1 };
      return { id: saved.id, revision: saved.revision };
    case "read": {
      if (!saved) throw Error("不存在");
      const entries = saved.entries.map((e) => ({
        ...candidates[Number(e.key)],
        ...e,
      }));
      return result({
        task: { ...saved, entries, partial: false },
        sources,
        handoff: entries.map((e) => e.text).join("\n"),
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
createRoot(document.getElementById("root")!).render(
  <IconProvider>
    <main className="p-4">
      <MemoryPage
        from={new URLSearchParams(location.search).get("from") ?? undefined}
      />
    </main>
  </IconProvider>,
);
