import { compactNumber } from "@/shared/lib/format";
import type { ContextRecord } from "./types";

export type ContextGroupKind = "compaction" | "workspace" | "system";

export interface ContextRecordView {
  tag: string;
  status: "info" | "warning" | "neutral";
  group: ContextGroupKind;
  title: string;
  subtitle?: string;
  snippet?: string;
}

export interface GroupedContextRecord {
  key: string;
  primary: ContextRecord;
  latest: ContextRecord;
  occurrences: ContextRecord[];
  view: ContextRecordView;
}

const injectedLabelTitles: Record<
  string,
  {
    tag: string;
    status: "info" | "neutral";
    group: ContextGroupKind;
    title: string;
  }
> = {
  developer_instructions: {
    tag: "策略",
    status: "neutral",
    group: "system",
    title: "开发者指令",
  },
  user_instructions: {
    tag: "规则",
    status: "info",
    group: "workspace",
    title: "用户指令",
  },
  "基础指令 · 原生注入记录": {
    tag: "系统",
    status: "neutral",
    group: "system",
    title: "系统基础指令",
  },
  "补充上下文 · 原生片段": {
    tag: "补充",
    status: "info",
    group: "workspace",
    title: "补充上下文",
  },
};

function compactWhitespace(value: string) {
  return value.replace(/\s+/g, " ").trim();
}

function truncateLine(value: string, max = 110) {
  const clean = compactWhitespace(value);
  if (clean.length <= max) return clean;
  return `${clean.slice(0, max - 1)}…`;
}

function xmlTagValue(text: string, tag: string) {
  const match = new RegExp(`<${tag}>\\s*([^<]+?)\\s*</${tag}>`, "i").exec(text);
  return match?.[1] ? compactWhitespace(match[1]) : undefined;
}

function firstMeaningfulLine(text: string | null | undefined) {
  if (!text) return undefined;
  for (const rawLine of text.split(/\r?\n/)) {
    const line = rawLine.trim();
    if (!line) continue;
    // Skip pure XML wrapper tags, closing tags, markdown fences, or horizontal rules.
    if (/^<\/?[a-zA-Z0-9_:-]+(?:\s+[^>]*)?>$/.test(line)) continue;
    if (/^```/.test(line) || /^[-*_]{3,}$/.test(line)) continue;
    const stripped = line
      .replace(/^#+\s*/, "")
      .replace(/^[-*•]\s+/, "")
      .replace(/<\/?[a-zA-Z0-9_:-]+(?:\s+[^>]*)?>/g, " ")
      .trim();
    if (!stripped) continue;
    return truncateLine(stripped);
  }
  return undefined;
}

function extractEnvironmentSnippet(text: string) {
  const cwd = xmlTagValue(text, "cwd");
  const shell = xmlTagValue(text, "shell");
  const tz = xmlTagValue(text, "timezone");
  const parts = [
    cwd ? `cwd: ${cwd.split(/[\\/]/).filter(Boolean).at(-1) ?? cwd}` : null,
    shell ? `shell: ${shell}` : null,
    tz ? tz : null,
  ].filter(Boolean);
  return parts.length ? parts.join(" · ") : firstMeaningfulLine(text);
}

function extractSkillsSnippet(text: string) {
  const names: string[] = [];
  const pattern = /^-\s+([a-zA-Z0-9._-]+):/gm;
  let match: RegExpExecArray | null;
  while ((match = pattern.exec(text)) && names.length < 4) {
    names.push(match[1]);
  }
  if (names.length) {
    return `包含 ${names.join("、")}${names.length >= 4 ? " 等" : ""}`;
  }
  return firstMeaningfulLine(text);
}

function classifyInjectedByText(
  label: string,
  text: string | null,
): ContextRecordView {
  const trimmed = text?.trim() ?? "";

  if (trimmed.startsWith("# AGENTS.md instructions")) {
    const firstLine = trimmed.split(/\r?\n/, 1)[0] ?? "";
    const forMatch = /instructions\s+for\s+(.+)$/i.exec(firstLine);
    const targetDir = forMatch?.[1]?.trim();
    return {
      tag: "规则",
      status: "info",
      group: "workspace",
      title: "项目规则 · AGENTS.md",
      subtitle: targetDir,
      snippet: targetDir
        ? undefined
        : firstMeaningfulLine(trimmed.slice(firstLine.length)),
    };
  }

  if (
    /^<permissions(?:\s+instructions)?>/i.test(trimmed) ||
    /^<sandbox_/i.test(trimmed)
  ) {
    return {
      tag: "策略",
      status: "neutral",
      group: "system",
      title: "权限与沙箱策略",
      snippet: firstMeaningfulLine(trimmed),
    };
  }

  if (/^<collaboration_mode>/i.test(trimmed)) {
    return {
      tag: "模式",
      status: "neutral",
      group: "system",
      title: "协作模式指令",
      snippet: firstMeaningfulLine(trimmed),
    };
  }

  if (/^<environment_context>/i.test(trimmed)) {
    return {
      tag: "环境",
      status: "neutral",
      group: "system",
      title: "运行环境上下文",
      snippet: extractEnvironmentSnippet(trimmed),
    };
  }

  if (
    /^<skills_instructions>/i.test(trimmed) ||
    /^<available_skills>/i.test(trimmed)
  ) {
    return {
      tag: "Skill",
      status: "info",
      group: "workspace",
      title: "可用 Skill 清单",
      snippet: extractSkillsSnippet(trimmed),
    };
  }

  if (
    /^<apps_instructions>/i.test(trimmed) ||
    /^<app-context>/i.test(trimmed)
  ) {
    return {
      tag: "应用",
      status: "neutral",
      group: "system",
      title: "应用与连接器上下文",
      snippet: firstMeaningfulLine(trimmed),
    };
  }

  if (/^<shell_environment_policy>/i.test(trimmed)) {
    return {
      tag: "环境",
      status: "neutral",
      group: "system",
      title: "Shell 环境策略",
      snippet: firstMeaningfulLine(trimmed),
    };
  }

  if (/^<personality_spec>/i.test(trimmed)) {
    return {
      tag: "风格",
      status: "neutral",
      group: "system",
      title: "交互风格指令",
      snippet: firstMeaningfulLine(trimmed),
    };
  }

  if (/^<turn_aborted>/i.test(trimmed)) {
    return {
      tag: "中断",
      status: "warning",
      group: "system",
      title: "轮次中断说明",
      snippet: firstMeaningfulLine(trimmed),
    };
  }

  if (/^<subagent_notification>/i.test(trimmed)) {
    return {
      tag: "子任务",
      status: "neutral",
      group: "system",
      title: "子 Agent 通知",
      snippet: firstMeaningfulLine(trimmed),
    };
  }

  if (/^<realtime_conversation>/i.test(trimmed)) {
    return {
      tag: "实时",
      status: "neutral",
      group: "system",
      title: "实时会话上下文",
      snippet: firstMeaningfulLine(trimmed),
    };
  }

  if (/^<user_(?:shell_command|action)>/i.test(trimmed)) {
    return {
      tag: "操作",
      status: "info",
      group: "workspace",
      title: "用户环境操作",
      snippet: firstMeaningfulLine(trimmed),
    };
  }

  if (Object.hasOwn(injectedLabelTitles, label)) {
    const known = injectedLabelTitles[label];
    return {
      ...known,
      subtitle:
        label === "developer_instructions" || label === "user_instructions"
          ? label
          : undefined,
      snippet: firstMeaningfulLine(trimmed),
    };
  }

  const openingTag = /^<([a-zA-Z][a-zA-Z0-9_ -]{1,36})>/.exec(trimmed);
  if (openingTag?.[1]) {
    return {
      tag: "注入",
      status: "neutral",
      group: "system",
      title: `系统指令 · ${openingTag[1].trim()}`,
      snippet: firstMeaningfulLine(trimmed),
    };
  }

  return {
    tag: "注入",
    status: "neutral",
    group: "system",
    title: label === "会话指令 · 原生消息" ? "会话指令" : label,
    snippet: firstMeaningfulLine(trimmed),
  };
}

export function classifyContextRecord(
  record: ContextRecord,
): ContextRecordView {
  if (record.kind === "compaction") {
    return {
      tag: "压缩",
      status: "warning",
      group: "compaction",
      title: record.label,
      snippet: firstMeaningfulLine(record.text),
    };
  }

  if (record.kind === "read") {
    const prefix = "读取记忆 / 规则：";
    if (record.label.startsWith(prefix)) {
      const fullPath = record.label.slice(prefix.length).trim();
      const parts = fullPath.split(/[\\/]/).filter(Boolean);
      const basename = parts.at(-1) || fullPath;
      return {
        tag: "文件",
        status: "info",
        group: "workspace",
        title: basename,
        subtitle: parts.length > 1 ? fullPath : undefined,
        snippet: firstMeaningfulLine(record.text),
      };
    }
    if (record.label === "Skill 加载结果") {
      return {
        tag: "Skill",
        status: "info",
        group: "workspace",
        title: "Skill 加载结果",
        snippet: firstMeaningfulLine(record.text),
      };
    }
    const parts = record.label.split(/[\\/]/).filter(Boolean);
    const basename = parts.at(-1) || record.label;
    return {
      tag: "文件",
      status: "info",
      group: "workspace",
      title: basename,
      subtitle: parts.length > 1 ? record.label : undefined,
      snippet: firstMeaningfulLine(record.text),
    };
  }

  return classifyInjectedByText(record.label, record.text);
}

/**
 * Collapses repeated identical injections into a single row while retaining
 * every occurrence's line number and timestamp for full provenance inspection.
 */
export function groupContextRecords(
  records: ContextRecord[],
): GroupedContextRecord[] {
  const groups: GroupedContextRecord[] = [];
  const bySignature = new Map<string, GroupedContextRecord>();

  for (const record of records) {
    const signature = JSON.stringify([
      record.kind,
      record.label,
      record.truncated,
      record.text ?? null,
    ]);
    const existing = bySignature.get(signature);
    if (existing) {
      existing.occurrences.push(record);
      existing.latest = record;
    } else {
      const entry: GroupedContextRecord = {
        key: record.id,
        primary: record,
        latest: record,
        occurrences: [record],
        view: classifyContextRecord(record),
      };
      bySignature.set(signature, entry);
      groups.push(entry);
    }
  }
  return groups;
}

export function formatRecordSize(record: ContextRecord): string | null {
  const chars =
    typeof record.charCount === "number" && record.charCount > 0
      ? record.charCount
      : record.text
        ? record.text.length
        : 0;
  if (chars <= 0) return null;
  if (record.truncated && typeof record.charCount !== "number") {
    return `>${compactNumber(chars)} 字符`;
  }
  return `${compactNumber(chars)} 字符`;
}
