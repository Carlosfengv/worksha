import { command, DesktopError } from "@/shared/lib/desktop-command";
import type {
  MemoryModelStatus,
  MemoryFeedback,
  AutomaticUse,
  MemoryUsage,
  UseTarget,
  SessionActivity,
  Ref,
  Sources,
  Detail,
  Summary,
  Highlight,
  Preview,
  Draft,
  AutomationConfig,
  AutomationOptions,
  PageResult,
  ProjectMemory,
} from "./types";

function request<T>(
  action: Record<string, unknown>,
  scope?: string,
): Promise<T> {
  const input = { action, scope };
  return command("manage_task_memory", { input });
}

type OverviewPage<T> = PageResult<{
  items: T[];
  verificationPending?: string[];
}>;

// A cold evidence check can finish just after the desktop read deadline.
// Revalidate access first. Only these two project reads may be tried once more.
async function overviewRead<T>(
  action:
    | { action: "list"; query: string }
    | { action: "highlights"; versions: Ref[] },
  scope: string,
  projectId?: string,
) {
  try {
    return await request<OverviewPage<T>>(action, scope);
  } catch (error) {
    if (
      !projectId ||
      !(error instanceof DesktopError) ||
      error.code !== "transport_timeout" ||
      error.outcomeUnknown
    )
      throw error;
    const current = await request<PageResult<AutomationOptions>>(
      { action: "automation" },
      scope,
    );
    if (
      current.scope !== scope ||
      !current.data.projects.some((p) => p.id === projectId)
    )
      throw error;
    return request<OverviewPage<T>>(action, scope);
  }
}
export const memoryApi = {
  project: (scope: string, projectId: string, guides: boolean, task?: Ref) =>
    request<PageResult<ProjectMemory>>(
      {
        action: "projectMemory",
        projectId,
        guides,
        task: task && { id: task.id, revision: task.revision },
      },
      scope,
    ),
  modelStatus: () =>
    request<PageResult<MemoryModelStatus>>({ action: "modelStatus" }),
  retryModels: (scope: string) =>
    request<PageResult<MemoryModelStatus>>({ action: "retryModels" }, scope),
  check: (scope: string, projectId: string, expected: string) =>
    request({ action: "check", projectId, expected }, scope),
  activity: (sessionId: string) =>
    request<PageResult<SessionActivity>>({
      action: "sessionActivity",
      sessionId,
    }),
  automation: (
    sessionId?: string,
    initialProject?: string,
    waitForStartup?: boolean,
  ) =>
    request<PageResult<AutomationOptions>>({
      action: "automation",
      sessionId,
      initialProject,
      waitForStartup,
    }),
  makeTemporary: (scope: string, sessionId: string) =>
    request({ action: "makeTemporary", sessionId }, scope),
  retryRemember: (scope: string, sessionId: string, token: string) =>
    request<{ status: string }>(
      { action: "retryRemember", sessionId, token },
      scope,
    ),
  markUnrelated: (
    scope: string,
    sessionId: string,
    { id, revision, at, unrelated }: MemoryUsage,
  ) =>
    request(
      {
        action: "markUnrelated",
        sessionId,
        id,
        revision,
        at,
        unrelated: !unrelated,
      },
      scope,
    ),
  toggleAutomaticUse: (scope: string, { id, revision, autoUse }: UseTarget) => {
    if (!autoUse) return Promise.reject(new Error("请重新核对记忆使用状态。"));
    return request<AutomaticUse>(
      {
        action: "setAutomaticUse",
        id,
        revision,
        stamp: autoUse.stamp,
        paused: !autoUse.paused,
      },
      scope,
    );
  },
  feedback: (
    scope: string,
    sessionId: string,
    usage: NonNullable<SessionActivity["usage"]>,
    rating: MemoryFeedback,
  ) =>
    request(
      {
        action: "feedback",
        sessionId,
        id: usage.id,
        revision: usage.revision,
        at: usage.at,
        previous: usage.feedback,
        token: usage.feedbackToken,
        rating,
      },
      scope,
    ),
  clearFeedback: (scope: string, { id, revision }: Ref, token: string) =>
    request({ action: "clearFeedback", id, revision, token }, scope),
  configure: (
    scope: string,
    config: AutomationConfig,
    expected: string | undefined,
    persistent: boolean,
    reprocessHistory: boolean,
  ) =>
    request(
      { action: "configure", config, expected, persistent, reprocessHistory },
      scope,
    ),
  pause: (scope: string, projectId: string, expected: string) =>
    request({ action: "pause", projectId, expected }, scope),
  list: (query: string, scope: string, projectId?: string) =>
    overviewRead<Summary>({ action: "list", query }, scope, projectId),
  highlights: (scope: string, versions: Ref[], projectId?: string) =>
    overviewRead<Highlight>(
      { action: "highlights", versions },
      scope,
      projectId,
    ),
  sources: (
    query: string,
    projectId?: string,
    sessionId?: string,
    scope?: string,
    page?: { pageSize: number; pageIndex: number },
  ) =>
    request<PageResult<Sources>>(
      {
        action: "sources",
        query,
        projectId,
        sessionId,
        offset: page ? page.pageSize * page.pageIndex : 0,
        limit: page?.pageSize,
      },
      scope,
    ),
  preview: (scope: string, sessionIds: string[]) =>
    request<PageResult<Preview>>({ action: "preview", sessionIds }, scope),
  read: (scope: string, { id, revision }: Ref) =>
    request<PageResult<Detail>>({ action: "read", id, revision }, scope),
  save: (scope: string, draft: Draft) =>
    request<Ref>({ action: "save", ...draft }, scope),
  merge: (scope: string, { id, revision }: Ref, previous: Ref) =>
    request<Ref>(
      {
        action: "merge",
        id,
        revision,
        replaces: { id: previous.id, revision: previous.revision },
      },
      scope,
    ),
  withdraw: (scope: string, { id, revision }: Ref) =>
    request<Ref>({ action: "withdraw", id, revision }, scope),
  forget: (scope: string, { id, revision }: Ref) =>
    request({ action: "forget", id, revision }, scope),
  revoke: (scope: string, { id, revision }: Ref) =>
    request({ action: "revoke", id, revision }, scope),
  export: (
    scope: string,
    { id, revision }: Ref,
    client: string,
  ): Promise<boolean> => {
    const input = { scope, id, revision, client };
    return command("export_task_memory", { input });
  },
};
