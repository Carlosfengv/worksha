export type Agent = "opencode" | "claude";
export type ConversationModel = {
  key: string;
  model: string;
  destination: string;
  selected: boolean;
};
export type Conversation = {
  gateway: boolean;
  permit: string;
  agent: Agent;
  project: string;
  sessionId: string;
  model: string;
  version: string;
  destination: string;
  revision: number;
  operationId: string;
  phase:
    | "ready"
    | "running"
    | "stopping"
    | "completed"
    | "stopped"
    | "failed"
    | "unknown";
  answer: string;
  error: string | null;
};
export type ConversationAction =
  | {
      kind: "send";
      permit: string;
      operationId: string;
      text: string;
      revision: number;
    }
  | { kind: "read" | "stop"; permit: string; operationId: string };
export type RequestScope = "current" | "other" | "external" | "unknown";
export type OperationScope = {
  storeId: string;
  authorizationRevision: string;
};
export type OperationKind = "create" | "send" | "sharedCreate" | "liveSend";
export type OperationReceipt = {
  targetId: string;
  accepted: boolean;
  committedRevision: number | null;
  sessionId: string | null;
};

export type TaskDraft = {
  text: string;
  error?: string;
  uncertainTurn?: string;
  operationScope?: OperationScope;
  operationRevision?: number;
};

export const agentLabels: Record<Agent, string> = {
  opencode: "OpenCode",
  claude: "Claude Code CLI",
};

export const desktopLabels: Record<Agent, string> = {
  opencode: "OpenCode Desktop",
  claude: "Claude Desktop",
};

export type Phase =
  | "ready"
  | "starting"
  | "running"
  | "approval"
  | "stopping"
  | "completed"
  | "failed"
  | "stopped"
  | "unknown";

export interface TaskSummary {
  id: string;
  agent: Agent;
  nativeHistory: boolean;
  nativeBusy: boolean;
  parentTaskId: string | null;
  title: string;
  directory: string;
  route: string;
  phase: Phase;
  updated: number;
}

export interface Task extends TaskSummary {
  revision: number;
  sessionId: string | null;
  turnId: string | null;
  parts: {
    id: string;
    kind: "user" | "assistant" | "tool";
    text: string;
    truncated: boolean;
  }[];
  approval: { id: string; tool: "bash" | "edit"; targets: string[] } | null;
  error: string | null;
  cliResumeCommand?: string;
  operationScope?: OperationScope;
}

export interface ClaudeConnection {
  requestScope: RequestScope;
  desktopRequestScope: RequestScope;
  desktopError: string | null;
}

export interface WorkspaceSnapshot {
  tasks: TaskSummary[];
  task: Task | null;
  activeTaskId: string | null;
  claudeConnection?: ClaudeConnection;
}

export interface ModelRoutes {
  installed: boolean;
  routes:
    | {
        id: string;
        label: string;
        isDefault: boolean;
        requestScope?: RequestScope | null;
      }[]
    | null;
  error: string | null;
  operationScope?: OperationScope;
  connectionId?: string;
}

export type TurnAction = {
  taskId: string;
  turnId: string;
} & ({ kind: "stop" } | { kind: "decide"; approvalId: string; allow: boolean });

export interface LiveSession {
  id: string;
  title: string;
  directory: string;
}

export interface LiveBoard {
  connectionId: string;
  sessions: (LiveSession & {
    updated: number;
    phase: "running" | "approval" | "ended" | "unknown";
  })[];
}

export interface LiveConnection {
  id: string;
  operationScope?: OperationScope;
  version: string;
  sessions: LiveSession[];
  selected: {
    session: LiveSession;
    phase: "busy" | "retry" | "idle" | "unknown";
    live: boolean;
    parts: { id: string; role: "user" | "assistant" | "tool"; text: string }[];
    approvals: NonNullable<Task["approval"]>[];
    otherApproval: boolean;
    model: string | null;
    requestScope?: RequestScope;
    problem: "route" | "execution" | null;
  } | null;
}

export type LiveAction =
  | { kind: "discover" }
  | {
      kind: "connect";
      port: number;
      user: string;
      password: string;
      directory: string | null;
    }
  | { kind: "disconnect"; connectionId: string }
  | ({ connectionId: string; sessionId: string } & (
      | { kind: "select" }
      | { kind: "stop" }
      | {
          kind: "send";
          text: string;
          messageId?: string;
          scope?: OperationScope;
        }
      | { kind: "decide"; approvalId: string; allow: boolean }
    ));
