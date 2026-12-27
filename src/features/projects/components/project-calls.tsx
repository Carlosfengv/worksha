import { periodFields } from "@/shared/lib/time-range";
import { useCallback, useState } from "react";
import { Button } from "@/components/ui/button";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
} from "@/components/ui/select";
import { AgentCallsTable } from "@/features/agents/components/agent-calls-table";
import { sessionsApi } from "@/features/sessions/api";
import { kindNames } from "@/features/sessions/display";
import type { CallKind } from "@/features/sessions/types";
import { usePollingResource } from "@/shared/hooks/use-polling-resource";

export function ProjectCalls({
  projectId,
  agent,
  days,
  provider,
  sourceKey,
}: {
  projectId: string;
  agent: string;
  days: string;
  provider?: string;
  sourceKey: string;
}) {
  const [kind, setKind] = useState("all");
  const [limit, setLimit] = useState(40);
  const loader = useCallback(async () => {
    const query = {
      project: projectId,
      agent: agent === "all" ? undefined : agent,
      ...periodFields(days),
      provider,
      kind: provider
        ? ("model" as const)
        : kind === "all"
          ? undefined
          : (kind as CallKind),
    };
    let result = await sessionsApi.calls(query);
    while (result.nextCursor && result.items.length < limit) {
      const next = await sessionsApi.calls({
        ...query,
        cursor: result.nextCursor,
      });
      result = { ...next, items: [...result.items, ...next.items] };
    }
    return result;
  }, [projectId, agent, days, provider, kind, limit]);
  const resource = usePollingResource(
    JSON.stringify([
      "project-calls",
      projectId,
      agent,
      days,
      provider,
      kind,
      limit,
      sourceKey,
    ]),
    loader,
    true,
  );
  return (
    <section className="space-y-3">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <h3 className="text-title font-medium">
          项目调用记录 · {resource.data?.total ?? "未知"}
        </h3>
        {!provider && (
          <Select
            value={kind}
            onValueChange={(value) => {
              setKind(value);
              setLimit(40);
            }}
          >
            <SelectTrigger aria-label="项目调用类型" />
            <SelectContent>
              <SelectItem value="all">全部调用类型</SelectItem>
              {(["model", "tool", "mcp", "skill", "diagnostic"] as const).map(
                (value) => (
                  <SelectItem key={value} value={value}>
                    {kindNames[value]}
                  </SelectItem>
                ),
              )}
            </SelectContent>
          </Select>
        )}
      </div>
      {resource.error && (
        <p role="alert" className="text-label text-fg-muted">
          {resource.error} · 已有快照可能过期。
        </p>
      )}
      <AgentCallsTable
        items={resource.data?.items ?? []}
        loading={resource.loading}
        error={resource.error}
      />
      {resource.data?.nextCursor && (
        <Button
          variant="tertiary"
          loading={resource.loading}
          onClick={() => setLimit((n) => n + 40)}
        >
          加载更多项目调用
        </Button>
      )}
      <p className="text-label text-fg-subtle">
        日期按调用发生时间筛选。Token 来自逐次模型响应，诊断记录用量未知。
      </p>
    </section>
  );
}
