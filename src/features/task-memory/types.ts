export type MemoryModelStatus =
  | { phase: "checking" | "standby" | "unsupported" }
  | { phase: "loading"; model: "E5" | "BGE" }
  | {
      phase: "downloading";
      model: "E5" | "BGE";
      bytes: number;
      total: number;
    }
  | { phase: "ready"; reranking: boolean; deferred?: boolean }
  | { phase: "failed"; model: "E5" | "BGE"; message: string };

export const labels = {
  goal: "目标",
  decision: "决定",
  constraint: "约束",
  followUp: "待办",
  report: "助手自述",
  failure: "异常",
};
export type Kind = keyof typeof labels;
export type Source = {
  branch?: string;
  id: string;
  agent: string;
  title: string;
  projectId: string;
  project: string;
  updatedAt: string | null;
};
export type Entry = {
  key: string;
  sessionId: string;
  eventId: string;
  at: string | null;
  author: string;
  kind: Kind;
  text: string;
  corrected?: boolean;
  truncated?: boolean;
  validThrough?: string;
};
export type Ref = { id: string; revision: number };
export type AutomaticUse = { paused: boolean; stamp: string | null };
export type UseTarget = Ref & { title: string; autoUse?: AutomaticUse };
export type Share = { client: string; reads: number; lastRead: string | null };
export const reviewLabels = {
  applied: "已自动记住",
  uncertain: "待确认",
  conflict: "有新说法",
  withdrawn: "已撤销",
};
type Review = keyof typeof reviewLabels;
type SavedVia = "command" | "retry" | null;
export function reviewLabel(review: Review, via?: SavedVia) {
  if (review === "applied" && via)
    return via === "retry" ? "已补存" : "已按指令记住";
  return reviewLabels[review];
}
export type MemoryGroup = "agreement" | "review" | "progress" | "history";
export const categoryLabels = {
  preference: "长期偏好",
  agreement: "项目约定",
  progress: "任务进展",
  temporary: "临时要求",
};
export const historyLabels = {
  taskOnly: "仅限原任务",
  expired: "已过期",
  completed: "已完成",
  obsolete: "已失效",
  temporary: "仅当次有效",
  withdrawn: "已撤销",
  superseded: "已被替代",
};
type Classification = {
  category?: keyof typeof categoryLabels;
  historyReason?: keyof typeof historyLabels | null;
};
type Excerpt = {
  additional?: Excerpt[];
  text: string;
  truncated?: boolean;
  kind: Kind;
  validThrough?: string | null;
};
export type Highlight = Ref & {
  verified?: boolean;
  excerpt?: Excerpt | null;
  previous?: Excerpt | null;
  retainedCount?: number;
};
export type Summary = Ref &
  Classification & {
    automatic?: boolean;
    review?: Review | null;
    savedVia?: SavedVia;
  } & (
    | { unavailable: true }
    | {
        unavailable?: false;
        group: MemoryGroup;
        autoUse?: AutomaticUse;
        title: string;
        project: string;
        sources: Source[];
        count: number;
        expiredCount?: number;
        updatedAt: string;
        sourceAt?: string | null;
        share: Share | null;
      }
  );
export type Detail = Classification & {
  inactiveReasons?: Record<string, keyof typeof historyLabels>;
  autoUse?: AutomaticUse;
  feedback?: {
    token: string;
    rating: Exclude<MemoryFeedback, "neutral">;
    service: string | null;
    at: string;
  }[];
  previous?:
    (Ref & { title: string; text: string[]; retain?: string[] | null }) | null;
  preference?: { format: string; count: number; matches: boolean } | null;
  expiredKeys?: string[];
  task: Ref & {
    title: string;
    entries: Entry[];
    concepts?: string[];
    partial: boolean;
    automatic?: boolean;
    savedVia?: SavedVia;
    review?: Review;
  };
  sources: Source[];
  handoff: string | null;
  share: Share | null;
};
export type Preview = { candidates: Entry[]; partial: boolean };
export type AutomationConfig = {
  projectId: string;
  agents: string[];
  organizer: string;
  recipients: string[];
  confirmedOnly: boolean;
  autoDecisions?: boolean;
  chatCommands?: boolean;
  futureOnly: boolean;
  resumeTasks?: boolean;
  reviewHistory?: boolean;
  expandTitles?: boolean;
};
export type AutomationRule = {
  id: string;
  projectId: string;
  active: boolean;
  config: AutomationConfig | null;
  status: string;
  lastRun: string | null;
  lastSuccess?: string | null;
  since?: number | null;
  coverage?: {
    sessions: number;
    available: number;
    excerpts: number;
    partial: boolean;
    rejected: number;
  } | null;
  injections: number;
  lastInjection: string | null;
  lastCommand?: { at: string; status: string } | null;
};
type ActivityEntry = Pick<Entry, "kind" | "text" | "eventId" | "corrected">;
type Citation = Pick<Entry, "sessionId" | "eventId"> & {
  agent: string;
  text?: string;
  kind?: Kind;
  corrected?: boolean;
};
export type MatchReason =
  | "namedField"
  | "topicAndAction"
  | "keywords"
  | "semantic"
  | "reranked"
  | "priorTopic"
  | "resume";
export type ActivityChange = UseTarget & {
  entries?: ActivityEntry[];
  text: string;
  at: string;
  eventId: string;
  automatic: boolean;
  savedVia?: SavedVia;
  review: Review | null;
  previous: string | null;
  canWithdraw: boolean;
};
export type MemoryFeedback = "neutral" | "helpful" | "irrelevant";
export type MemoryUsage = UseTarget & {
  unrelated?: boolean;
  at: string;
  text: string;
  version: string;
  reason?: MatchReason | null;
  feedback?: MemoryFeedback;
  feedbackToken?: string | null;
  references: Citation[];
  canWithdraw: boolean;
};
type PendingSave = {
  retrying?: boolean;
  token: string;
  text: string;
  eventId: string;
  at?: string;
};
export type SessionActivity = {
  source: Source;
  temporary: boolean;
  pending?: PendingSave[];
  command: {
    at: string;
    status: string;
    failed?: boolean;
    retry?: PendingSave;
  } | null;
  usage: MemoryUsage | null;
  earlier?: MemoryUsage[];
  changes: ActivityChange[];
};
export type AutomationOptions = {
  pendingSources?: Pick<Source, "id" | "agent" | "projectId" | "title">[];
  projects: {
    id: string;
    name: string;
    agents: string[];
    observed: string[];
  }[];
  services: { id: string; label: string; agents: string[] }[];
  session?: SessionActivity | null;
  rules: AutomationRule[];
};
export type PageResult<T> = { scope: string; data: T };
export type Guide = {
  path: string;
  title: string;
  lines: { line: number; text: string }[];
};
export type ProjectReceipt = Ref & {
  source: Source;
  at: string;
  title: string;
  reason?: MatchReason | null;
  unrelated?: boolean;
};
export type ProjectMemory = {
  sessions: number;
  guides: Guide[];
  partial: boolean;
  receipts: ProjectReceipt[];
  progress: {
    title: string;
    partial: boolean;
    entries: Entry[];
    activity?: Pick<Entry, "sessionId" | "eventId" | "text">[];
  } | null;
  knowledge: (Ref & { title: string; text: string })[];
};
export type Sources = { items: Source[]; total: number; coverage: string };
export type Draft = {
  replaces?: Ref;
  id: string;
  revision: number;
  title: string;
  sessionIds: string[];
  entries: Pick<Entry, "key" | "kind" | "text">[];
};
