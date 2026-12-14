import { command } from "@/shared/lib/desktop-command";
import type {
  Ref,
  Sources,
  Detail,
  Summary,
  Preview,
  Draft,
  AutomationConfig,
  AutomationOptions,
  PageResult,
} from "./types";

function request<T>(
  action: Record<string, unknown>,
  scope?: string,
): Promise<T> {
  const input = { action, scope };
  return command("manage_task_memory", { input });
}
export const memoryApi = {
  check: (scope: string, projectId: string, expected: string) =>
    request({ action: "check", projectId, expected }, scope),
  automation: () =>
    request<PageResult<AutomationOptions>>({ action: "automation" }),
  configure: (scope: string, config: AutomationConfig, expected?: string) =>
    request({ action: "configure", config, expected }, scope),
  pause: (scope: string, projectId: string, expected: string) =>
    request({ action: "pause", projectId, expected }, scope),
  list: (query: string) =>
    request<PageResult<{ items: Summary[] }>>({ action: "list", query }),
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
