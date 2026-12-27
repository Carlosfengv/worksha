import {
  Accordion,
  AccordionContent,
  AccordionItem,
  AccordionTrigger,
} from "@/components/ui/accordion";
import { Button } from "@/components/ui/button";
import { date, number, sourceLabel } from "@/features/sessions/display";
import { useAgentDirectory } from "@/shared/hooks/use-agent-directory";
import { ConnectionEmpty } from "@/shared/ui/connection-empty";
import type { DirectoryRow } from "../directory";
import type { McpGroup, McpSnapshot } from "../types";

type Source = McpSnapshot["sources"][number];

function missingDatabase(source: Source) {
  return (
    source.enabled &&
    source.runtimeActive !== false &&
    source.status === "missing" &&
    source.sessionCount === 0
  );
}

export function UnverifiedToolsLink({
  group,
  onOpen,
}: {
  group: DirectoryRow;
  onOpen: (id: string) => void;
}) {
  return (
    <Button
      size="sm"
      variant="link"
      className="max-w-full px-0"
      data-mcp-group={group.id}
      onClick={() => onOpen(group.id)}
    >
      {group.matchedTool && (
        <span className="truncate">{group.matchedTool.label}</span>
      )}
      {number(group.matchedTool?.callCount ?? group.callCount)} 次工具调用未计入
      · 查看原因
    </Button>
  );
}

export function DirectorySummary({
  rows: named,
  sources,
  unverified,
  onOpen,
}: {
  rows: McpGroup[];
  sources: McpSnapshot["sources"];
  unverified?: DirectoryRow;
  onOpen: (id: string) => void;
}) {
  const { sourceName } = useAgentDirectory();
  const unknown = named.filter((g) => g.callCount === null).length;
  const calls = named.reduce((total, g) => total + (g.callCount ?? 0), 0);
  const refreshing = sources.some(
    (s) => s.enabled && s.runtimeActive !== false && s.status === "scanning",
  );
  const partial = sources.filter(
    (s) =>
      s.enabled &&
      !missingDatabase(s) &&
      (s.runtimeActive === false ||
        s.error ||
        !["ready", "scanning"].includes(s.status)),
  );
  return (
    <div
      role="status"
      className="flex min-w-0 flex-wrap items-center gap-x-4 gap-y-1 text-label text-fg-muted tabular-nums"
    >
      {named.length > 0 && (
        <>
          <span className="font-medium text-fg-default">
            {number(named.length)} 个服务
          </span>
          <span>
            {number(named.filter((g) => g.configurationCount > 0).length)}{" "}
            个有本机配置
          </span>
          {named.length > unknown && (
            <span>
              {number(named.filter((g) => (g.callCount ?? 0) > 0).length)}{" "}
              个有调用，共 {number(calls)} 次
            </span>
          )}
          {unknown > 0 && <span>{number(unknown)} 个调用数未知</span>}
        </>
      )}
      {unverified && <UnverifiedToolsLink group={unverified} onOpen={onOpen} />}
      {refreshing && <span>正在更新会话</span>}
      {partial.length > 0 && (
        <span className="text-fg-warning">
          {partial.map((s) => sourceName(s.agentId)).join("、")}{" "}
          部分会话未读到，调用数可能偏少
        </span>
      )}
    </div>
  );
}

export function McpSources({
  data,
  sources,
}: {
  data: McpSnapshot;
  sources: McpSnapshot["sources"];
}) {
  const { sourceName } = useAgentDirectory();
  return (
    <Accordion className="w-full min-w-0">
      <AccordionItem value="sources">
        <AccordionTrigger>
          数据来源与读取范围 · 会话更新于 {date(data.historyAsOf)}
        </AccordionTrigger>
        <AccordionContent>
          <div className="space-y-2 py-2 text-label text-fg-muted">
            {sources.map((s) => (
              <p key={s.agentId} className="wrap-anywhere">
                {sourceName(s.agentId)} ·{" "}
                {missingDatabase(s)
                  ? "未发现本机会话库，将继续检查已授权目录"
                  : [sourceLabel(s), s.error].filter(Boolean).join(" · ")}
              </p>
            ))}
            {data.warnings.map((w) => (
              <p key={w} className="wrap-anywhere">
                {w}
              </p>
            ))}
            <Button asChild size="sm" variant="tertiary">
              <a href="#/agents">管理会话来源</a>
            </Button>
          </div>
        </AccordionContent>
      </AccordionItem>
    </Accordion>
  );
}

export function DirectoryEmpty({
  sources,
  search,
  filtered,
  clear,
  hasPlugins,
  openPlugins,
}: {
  sources: McpSnapshot["sources"];
  search: string;
  filtered: boolean;
  clear: () => void;
  hasPlugins: boolean;
  openPlugins: () => void;
}) {
  if (search.trim())
    return (
      <ConnectionEmpty
        title="没有匹配的 MCP"
        description="试试服务名、会话里用过的工具名、Agent 或项目路径。"
        action="清除搜索"
        onAction={clear}
      />
    );
  if (filtered)
    return (
      <ConnectionEmpty
        title="当前筛选没有匹配的服务"
        description="重置后查看全部本机配置和已授权会话中的服务。"
      />
    );
  const denied =
    sources.length > 0 &&
    sources.every((s) => !s.enabled || s.runtimeActive === false);
  const incomplete = sources.some(
    (s) =>
      !missingDatabase(s) &&
      (s.error ||
        !s.enabled ||
        s.runtimeActive === false ||
        s.status !== "ready"),
  );
  const missing = sources.length > 0 && sources.every(missingDatabase);
  return (
    <>
      <ConnectionEmpty
        title={
          denied
            ? "尚未开启会话读取"
            : missing
              ? "未发现本机会话库"
              : incomplete
                ? "暂未读到本机配置或调用"
                : "当前范围未发现 MCP 配置或调用"
        }
        description={
          denied
            ? "本机未发现标准配置。授权读取会话后，可以查看用过的工具和调用记录。"
            : missing
              ? "当前来源还没有可读取的会话库。Worksha 会继续检查已授权目录。"
              : incomplete
                ? "部分会话来源无法完整读取，实际调用次数未知。请检查来源状态和授权。"
                : "在 Agent 中配置 MCP 服务或使用工具后，重新读取即可在这里查看。"
        }
        action="检查 Agent 读取范围"
        onAction={() => {
          window.location.hash = "/agents";
        }}
      />
      {hasPlugins && (
        <div className="flex justify-center">
          <Button variant="tertiary" onClick={openPlugins}>
            查看插件记录
          </Button>
        </div>
      )}
    </>
  );
}
