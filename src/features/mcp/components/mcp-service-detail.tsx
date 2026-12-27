import { Button } from "@/components/ui/button";
import { InputCopy } from "@/components/ui/input-copy";
import { TabItem, TabPanel, Tabs, TabsList } from "@/components/ui/tabs";
import { useAgentDirectory } from "@/shared/hooks/use-agent-directory";
import { timeBounds, timeRangeLabel } from "@/shared/lib/time-range";
import { ConnectionEmpty } from "@/shared/ui/connection-empty";
import { date, number } from "@/features/sessions/display";
import { defaultFilters, serviceFilters } from "../directory";
import type { McpFilters, McpGroup, McpService, McpSnapshot } from "../types";
import { McpCallsTable } from "./mcp-calls-table";
import { mcpElapsed } from "./mcp-call-detail";
import { CallFilters } from "./mcp-filters";
import { Tokens } from "./mcp-token-summary";

function Configurations({ services }: { services: McpService[] }) {
  const { agentNames, familyNames } = useAgentDirectory();
  const configs = services.filter((s) => s.configurationStatus === "present");
  if (!configs.length)
    return (
      <ConnectionEmpty
        compact
        title={serviceFilters.history}
        description="会话里有调用记录。配置可能已变更，也可能由插件或远程环境提供。Worksha 没有检测服务是否在线。"
      />
    );
  return (
    <section className="space-y-3" aria-label="本机配置文件">
      <p className="text-label text-fg-muted">
        同名服务可以有多份配置。这里只读取文件，不会启动服务或测试连接。
      </p>
      <div className="divide-y divide-border rounded-xl border border-border px-4">
        {configs.map((service) => (
          <article key={service.id} className="min-w-0 space-y-2 py-4">
            <h3 className="text-body font-medium wrap-anywhere">
              {familyNames[service.agentId] ?? service.agentId} ·{" "}
              {service.projectPath ?? "全局配置"}
            </h3>
            <p className="text-label text-fg-muted wrap-anywhere">
              {service.applicableAgentIds
                .map((id) => agentNames[id] ?? id)
                .join(" / ") || "适用范围未知"}
              {service.applicableAgentIds.length > 1 ? " 共享" : ""}
              {" · "}
              {service.configuredEnabled === false
                ? "配置已禁用"
                : service.configuredEnabled === true
                  ? "配置已启用"
                  : "启用状态未知"}
              {" · "}
              {service.transport ?? "传输方式未知"}
            </p>
            {service.sources.map((source) => (
              <div
                key={`${source.scope}:${source.path}`}
                className="min-w-0 space-y-1"
              >
                <InputCopy value={source.path} label="配置文件路径" />
                <p className="text-label text-fg-muted">
                  文件更新于 {date(source.modifiedAt)}
                </p>
              </div>
            ))}
          </article>
        ))}
      </div>
    </section>
  );
}

function Statistics({ group }: { group: McpGroup }) {
  return (
    <section aria-label="MCP 调用统计" className="space-y-3">
      <dl className="flex flex-wrap gap-x-10 gap-y-4 rounded-xl border border-border p-4">
        <div>
          <dt className="text-label text-fg-muted">调用结果</dt>
          <dd className="mt-1 text-body tabular-nums">
            {group.callCount == null
              ? "未知"
              : `${number(group.returnedCount)} 次返回 · ${number(group.errorCount)} 次报错 · ${number(group.unknownCount)} 次其他结果`}
          </dd>
          <dd className="text-label text-fg-muted">
            错误率{" "}
            {group.errorRate == null
              ? "暂无可计算的结果"
              : `${(group.errorRate * 100).toFixed(1)}%`}
          </dd>
        </div>
        <div>
          <dt className="text-label text-fg-muted">调用耗时 P95</dt>
          <dd className="mt-1 text-body tabular-nums">
            {mcpElapsed(group.p95Ms)}
          </dd>
          <dd className="text-label text-fg-muted">
            {number(group.durationSamples)} 个有效样本
          </dd>
        </div>
        <div>
          <dt className="text-label text-fg-muted">关联模型 Token</dt>
          <dd className="mt-1 text-body">
            <Tokens group={group} />
          </dd>
        </div>
      </dl>
      <p className="text-label text-fg-muted">
        错误率只计算已返回和报错的调用。P95 表示约 95%
        的有效样本在这一时间内结束。Token
        按关联的模型响应统计，多次工具调用可能共享同一次响应。
      </p>
    </section>
  );
}

export function McpServiceDetail({
  data,
  group,
  filters,
  change,
  initializing,
  loading,
  more,
  loadMore,
}: {
  data: McpSnapshot;
  group: McpGroup;
  filters: McpFilters;
  change: (patch: Partial<McpFilters>) => void;
  initializing: boolean;
  loading: boolean;
  more: boolean;
  loadMore: () => Promise<void>;
}) {
  const { agentNames, familyNames } = useAgentDirectory();
  const serviceIds = new Set(group.serviceIds);
  const services = data.services.filter((s) => serviceIds.has(s.id));
  if (initializing)
    return group.configurationCount > 0 ? (
      <Configurations services={services} />
    ) : null;
  const { agent, days, model, project, tool, outcome } = filters;
  const bounds = timeBounds(days);
  const scope = [
    agent === "all"
      ? "全部本机 Agent"
      : (familyNames[agent] ?? agentNames[agent] ?? agent),
    days === "all"
      ? "全部已授权会话"
      : bounds
        ? timeRangeLabel(bounds) + " 开始的会话"
        : `最近 ${days} 天开始的会话`,
    model === "all"
      ? "全部模型"
      : (data.facets.models.find((f) => f.id === model)?.label ?? "所选模型"),
    project === "all"
      ? "全部项目"
      : (data.facets.projects.find((f) => f.id === project)?.label ??
        "所选项目"),
    tool !== "all" &&
      (data.facets.tools?.find((f) => f.id === tool)?.label ?? "所选工具"),
    outcome !== "all" && (outcome === "error" ? "仅报错" : "已返回"),
  ]
    .filter(Boolean)
    .join(" · ");
  const hasCallFilters = [model, project, tool, outcome, days].some(
    (v) => v !== "all",
  );
  const showConfig =
    group.configurationCount > 0 &&
    [model, project, tool, outcome].every((v) => v === "all") &&
    !data.calls.length;
  const unknown = group.callCount == null;
  const unverified = group.identity === "unattributed";
  const reasons = new Set(
    data.calls.flatMap(({ call }) =>
      call.toolSource?.status === "unknown" && call.toolSource.reason
        ? [call.toolSource.reason]
        : [],
    ),
  );
  const reason =
    !data.nextCursor && reasons.size === 1
      ? [...reasons][0]
      : "无法为这些工具找到唯一对应的 MCP 服务。打开调用详情可查看每条记录的原因。";
  return (
    <>
      {unverified ? (
        <div className="space-y-1">
          <p className="text-body">{reason}</p>
          <p className="text-label text-fg-muted">
            这些记录保留在原会话中，未计入 MCP 服务的调用、报错和关联 Token。
          </p>
        </div>
      ) : (
        <div className="space-y-1">
          <p className="text-body wrap-anywhere">
            {group.agentIds.map((id) => agentNames[id] ?? id).join(" / ") ||
              (unknown ? "调用数未知" : "未见调用")}
            {" · "}
            {group.configurationCount
              ? `${group.configurationCount} 份配置`
              : serviceFilters.history}{" "}
            · 连接状态未知
          </p>
          {showConfig && (
            <p className="text-label text-fg-muted">
              {unknown
                ? "当前无法确认调用次数，请检查会话来源的读取权限和状态。"
                : "当前范围内未记录调用，先查看本机配置。"}
            </p>
          )}
        </div>
      )}
      <Tabs
        defaultValue={showConfig ? "config" : "calls"}
        variant="underline"
        color="default"
      >
        <TabsList aria-label="服务详情">
          <TabItem
            value="calls"
            label="调用记录"
            badge={unknown ? "未知" : number(data.totalCalls)}
          />
          {!unverified && (
            <TabItem
              value="config"
              label="配置来源"
              badge={number(group.configurationCount)}
            />
          )}
          <TabItem value="stats" label="使用统计" />
        </TabsList>
        <TabPanel value="calls" className="pt-3">
          <section aria-label="MCP 历史调用" className="min-w-0 space-y-3">
            <CallFilters
              facets={data.facets}
              filters={filters}
              change={change}
            />
            {data.calls.length ? (
              <>
                <div className="flex flex-wrap items-center justify-between gap-2 text-label text-fg-muted">
                  <span>
                    已显示 {number(data.calls.length)} /{" "}
                    {number(data.totalCalls)} 次调用 ·{" "}
                    {number(group.sessionCount)} 个会话
                  </span>
                  {group.errorCount > 0 && outcome === "all" && (
                    <Button
                      variant="ghost"
                      size="sm"
                      onClick={() => change({ outcome: "error" })}
                    >
                      只看 {number(group.errorCount)} 次报错
                    </Button>
                  )}
                </div>
                <McpCallsTable
                  items={data.calls}
                  selected={group}
                  scope={scope}
                  asOf={data.asOf}
                />
              </>
            ) : (
              <ConnectionEmpty
                compact
                title={
                  unknown ? "暂时无法确认调用次数" : "当前范围没有调用记录"
                }
                description={
                  unknown
                    ? "请检查会话来源的授权和读取状态。"
                    : hasCallFilters
                      ? "调整工具、结果或会话筛选后重试。"
                      : "这里只显示已授权会话中记录的调用。"
                }
                action={
                  unknown
                    ? "管理会话来源"
                    : hasCallFilters
                      ? "查看全部调用"
                      : undefined
                }
                onAction={() => {
                  if (unknown) window.location.hash = "/agents";
                  else change(defaultFilters);
                }}
              />
            )}
            {data.nextCursor && (
              <Button
                variant="tertiary"
                disabled={loading}
                loading={more}
                onClick={() => void loadMore()}
              >
                加载更多调用
              </Button>
            )}
          </section>
        </TabPanel>
        {!unverified && (
          <TabPanel value="config" className="pt-3">
            <Configurations services={services} />
          </TabPanel>
        )}
        <TabPanel value="stats" className="space-y-3 pt-3">
          <p className="text-label text-fg-muted wrap-anywhere">{scope}</p>
          <Statistics group={group} />
        </TabPanel>
      </Tabs>
    </>
  );
}
