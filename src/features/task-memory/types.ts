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
  projectState?: "active" | "decision" | "merged" | "background" | null;
  category?: keyof typeof categoryLabels;
  historyReason?: keyof typeof historyLabels | null;
};
type Excerpt = {
  discussion?: boolean;
  explanation?: string | null;
  additional?: Excerpt[];
  text: string;
  truncated?: boolean;
  kind: Kind;
  validThrough?: string | null;
};
export const progressLabels = {
  reported: "用户反馈",
  verify: "待验证",
  blocked: "受阻",
  next: "待办",
  closed: "已结束",
  goal: "目标",
  rule: "约定",
  unknown: "相关要求",
};
export type Highlight = Ref & {
  pendingCheck?: string;
  progressLines?: {
    kind: keyof typeof progressLabels;
    text: string;
    truncated: boolean;
  }[];
  amendmentCount?: number;
  assessment?: Omit<ProjectFacts, "sources">;
  verified?: boolean;
  excerpt?: Excerpt | null;
  previous?: Excerpt | null;
  retainedCount?: number;
};
export type Summary = Ref &
  Classification & {
    historical?: boolean;
    knowledgeSection?: { id: string; title: string } | null;
    repositoryCitations?: boolean;
    supportOrder?: number | null;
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
        progressState?: keyof typeof progressLabels | null;
        share: Share | null;
      }
  );
export const sourceKinds = {
  guide: "规范文档",
  plan: "计划",
  test: "测试源码",
  code: "项目代码",
};
export const assessmentLabels = {
  supported: "有文件支持",
  partial: "部分有文件依据",
  conflict: "与当前文件有冲突",
  unknown: "没有找到直接依据",
  invalid: "核验回复未通过检查，保留原记忆",
  inconsistent: "模型解释与代码属性不符，已隐藏解释",
  stale: "分支或文件已变化，原结论已隐藏",
  paused: "重新授权项目文件后可查看",
};
type Qualifier = { text: string; source: number; local?: boolean };
export type ProjectFacts = {
  linked?: {
    kind: "guide" | "branches" | "variants";
    subject?: string;
    text: string;
    usage?: string[];
    cases?: { when: string; result: string; sources: number[] }[];
    sources: number[];
  };
  boundaries?: string[];
  conditions?: Qualifier[];
  exceptions?: Qualifier[];
  relation: keyof typeof assessmentLabels;
  currentRule?: { text: string; refs: number[] };
  finding?: string;
  sources?: {
    path: string;
    line: number;
    text: string;
    kind: keyof typeof sourceKinds;
    phase?: string;
    guideSubject?: string;
    neighbor?: boolean;
    nextPhase?: boolean;
    relatedRule?: boolean;
    supplemental?: boolean;
  }[];
};
export type Detail = Classification & {
  amendments?: [string, string][];
  projectFacts?: ProjectFacts | null;
  discussion?: boolean;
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
    topic?: {
      identity?: string;
      headline?: string | null;
      notes: Record<string, { field: string; summary: string }>;
    };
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
  backfill?: boolean;
  verifyProject?: boolean;
  maintainProject?: boolean;
  deriveProject?: boolean;
  useProjectFacts?: boolean;
  expandTitles?: boolean;
};
export type AutomationRule = {
  id: string;
  projectId: string;
  active: boolean;
  persistent?: boolean;
  restoring?: boolean;
  config: AutomationConfig | null;
  status: string;
  lastRun: string | null;
  lastSuccess?: string | null;
  since?: number | null;
  history?: {
    checking?: boolean;
    checks?: number;
    rechecks?: number;
    grounded?: number;
    reused?: number;
    merged?: number;
    unavailable?: number;
    grouping: boolean;
    interrupted?: boolean;
    total: number;
    main: number;
    delegated: number;
    approvals: number;
    processed: number;
    skipped: number;
    pending: number;
    batches: number;
    turns: number;
    rejected: number;
    truncated: number;
  } | null;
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
  | "projectSidebar"
  | "projectLayout"
  | "projectFact"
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
export type AnswerCheck = {
  kind?: "evidence";
  identifier?: string | null;
  warnings?: string[];
  status:
    | "review"
    | "legacy"
    | "stale"
    | "pending"
    | "unknown"
    | "partial"
    | "matched"
    | "conflict";
  questionEventId?: string;
  answerEventId?: string;
  lines?: string[];
  sources?: { path: string; line: number }[];
  total?: number;
  checked?: number;
  differences?: { label: string; expected: string; observed: string }[];
};
export type MemoryUsage = UseTarget & {
  answerCheck?: AnswerCheck;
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
type SavedRow = Ref & { title: string; text: string; truncated: boolean };
export type LocalOverview = {
  id: string;
  name: string;
  progress: SavedRow | null;
  agreements: SavedRow[];
};
export type AutomationOptions = {
  updating?: boolean;
  localOverview?: LocalOverview;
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
    projectFacts?: ProjectFacts | null;
    title: string;
    partial: boolean;
    entries: Entry[];
    reports?: Entry[];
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
