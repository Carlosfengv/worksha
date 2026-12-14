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
  truncated?: boolean;
};
export type Ref = { id: string; revision: number };
export type Share = { client: string; reads: number; lastRead: string | null };
export type Summary = Ref & { automatic?: boolean } & (
    | { unavailable: true }
    | {
        unavailable?: false;
        title: string;
        project: string;
        sources: Source[];
        count: number;
        updatedAt: string;
        share: Share | null;
      }
  );
export type Detail = {
  task: Ref & {
    title: string;
    entries: Entry[];
    concepts?: string[];
    partial: boolean;
    automatic?: boolean;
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
};
export type AutomationRule = {
  id: string;
  projectId: string;
  active: boolean;
  config: AutomationConfig | null;
  status: string;
  lastRun: string | null;
  injections: number;
  lastInjection: string | null;
};
export type AutomationOptions = {
  projects: { id: string; name: string; agents: string[] }[];
  services: { id: string; label: string }[];
  rules: AutomationRule[];
};
export type PageResult<T> = { scope: string; data: T };
export type Sources = { items: Source[]; total: number; coverage: string };
export type Draft = {
  id: string;
  revision: number;
  title: string;
  sessionIds: string[];
  entries: Pick<Entry, "key" | "kind" | "text">[];
};
