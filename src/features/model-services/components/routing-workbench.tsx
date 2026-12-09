import { useState } from "react";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { useAgentDirectory } from "@/shared/hooks/use-agent-directory";
import type { Provider } from "@/features/providers/types";
import type { ModelService, ModelServiceCatalog, RouteRule } from "../types";
import { ServiceCandidates } from "./service-candidates";

function ruleConditions(rule: RouteRule): string[] {
  const parts: string[] = [];
  if (rule.minInputTokens != null) {
    parts.push(
      `输入 ≥ ${rule.minInputTokens >= 1000 ? `${Math.round(rule.minInputTokens / 1000)}k` : rule.minInputTokens} tok`,
    );
  }
  if (rule.agent) parts.push(`Agent = ${rule.agent}`);
  if (rule.projectId) parts.push("指定项目");
  if (rule.tools !== undefined) {
    parts.push(rule.tools ? "含工具调用" : "纯文本对话");
  }
  if (rule.stream !== undefined) {
    parts.push(rule.stream ? "流式请求" : "非流式");
  }
  if (rule.intent) parts.push(`意图 = ${rule.intent}`);
  return parts.length > 0 ? parts : ["匹配全部请求"];
}

export function RoutingWorkbench({
  services,
  health,
  providers,
  catalog,
  onReload,
  onClone,
}: {
  services: ModelService[];
  health: ModelServiceCatalog["routingHealth"];
  providers: Provider[];
  catalog: ModelServiceCatalog | null;
  onReload: () => void;
  onClone: (serviceId: string) => void;
}) {
  const { configAgentName } = useAgentDirectory();
  const [selectedId, setSelectedId] = useState<string>(services[0]?.id ?? "");
  const active =
    services.find((service) => service.id === selectedId) ?? services[0];

  if (!active) return null;

  const policy = active.routingPolicy;
  const rules = policy?.rules ?? [];
  const pools = policy?.accountPools ?? [];
  const modelNameById = new Map(
    active.models.map((item) => [
      item.id,
      item.name || item.provider.model || item.id,
    ]),
  );

  return (
    <div
      role="region"
      aria-label="模型服务列表"
      className="grid min-w-0 items-start gap-4 lg:grid-cols-[268px_minmax(0,1fr)]"
    >
      {/* Left Master List: All Routing Services */}
      <aside
        aria-label="路由服务导航"
        className="space-y-2 rounded-xl border border-border bg-card p-2.5"
      >
        <div className="flex items-center justify-between px-1.5 pb-1">
          <span className="text-label font-medium text-fg-muted">
            全部路由服务
          </span>
          <span className="font-mono text-label text-fg-subtle tabular-nums">
            {services.length}
          </span>
        </div>

        <div className="space-y-1.5">
          {services.map((service) => {
            const isActive = service.id === active.id;
            const serviceHealth =
              health?.filter((entry) => entry.serviceId === service.id) ?? [];
            const hasWarning = serviceHealth.some(
              (entry) => entry.status.state !== "ready",
            );
            const attachedAgents = [
              ...new Set(
                (catalog?.attachments ?? [])
                  .filter(
                    (a) =>
                      a.serviceId === service.id && a.attached && a.agentId,
                  )
                  .map((a) => configAgentName(a.agentId)),
              ),
            ];
            const ruleCount = service.routingPolicy?.rules?.length ?? 0;

            return (
              <button
                key={service.id}
                type="button"
                onClick={() => setSelectedId(service.id)}
                aria-current={isActive ? "true" : undefined}
                className={`w-full space-y-1.5 rounded-lg border p-2.5 text-left transition-colors ${
                  isActive
                    ? "border-info-border bg-info-surface"
                    : "border-border-subtle bg-surface-raised hover:bg-hover"
                }`}
              >
                <div className="flex items-center justify-between gap-2">
                  <div className="flex min-w-0 items-center gap-1.5">
                    <span
                      aria-hidden="true"
                      className={`size-2 shrink-0 rounded-full ${
                        hasWarning ? "bg-warning-strong" : "bg-success-strong"
                      }`}
                    />
                    <span className="truncate text-body font-medium text-fg-default">
                      {service.name}
                    </span>
                  </div>
                  <span className="shrink-0 font-mono text-label text-fg-subtle tabular-nums">
                    rev#{service.revision}
                  </span>
                </div>
                <p className="font-mono text-label text-fg-muted tabular-nums">
                  {service.models.length} 候选 · {ruleCount} 条件规则
                </p>
                {attachedAgents.length > 0 && (
                  <div className="flex flex-wrap gap-1 pt-0.5">
                    {attachedAgents.map((agentName) => (
                      <Badge key={agentName} size="sm" status="success">
                        {agentName}
                      </Badge>
                    ))}
                  </div>
                )}
              </button>
            );
          })}
        </div>
      </aside>

      {/* Right Full 3-Section Strategy Workbench */}
      <div className="min-w-0 space-y-4">
        {/* Section 1: Candidate Models & Primary/Fallback Priority */}
        <ServiceCandidates
          service={active}
          health={health}
          providers={providers}
          catalog={catalog}
          onReload={onReload}
        />

        {/* Section 2 & 3 Bento: Conditional Route Rules + Failover/Cooldown Policy */}
        <div className="grid min-w-0 gap-4 xl:grid-cols-2">
          <section
            aria-label="条件路由规则摘要"
            className="space-y-3 rounded-xl border border-border bg-card p-4"
          >
            <div className="flex items-center justify-between gap-2">
              <div>
                <h3 className="text-body font-medium text-fg-default">
                  条件路由规则（优先于主备链）
                </h3>
                <p className="text-label text-fg-subtle">
                  按输入长度、项目、Agent 或工具调用前置分流至指定模型
                </p>
              </div>
              <Button variant="tertiary" size="xs" asChild>
                <a
                  href={`#/model-services/${encodeURIComponent(active.id)}`}
                  data-workspace-resource
                  data-workspace-title={active.name}
                >
                  编辑规则
                </a>
              </Button>
            </div>

            {rules.length > 0 ? (
              <div className="space-y-2">
                {rules.map((rule, index) => (
                  <div
                    key={rule.id}
                    className="space-y-1.5 rounded-lg border border-border-subtle bg-surface-raised p-2.5"
                  >
                    <div className="flex items-center justify-between gap-2">
                      <span className="truncate text-label font-medium text-fg-default">
                        #{index + 1} {rule.name}
                      </span>
                      <Badge size="sm" status="info">
                        → {modelNameById.get(rule.modelId) ?? rule.modelId}
                      </Badge>
                    </div>
                    <div className="flex flex-wrap gap-1">
                      {ruleConditions(rule).map((cond) => (
                        <span
                          key={cond}
                          className="rounded border border-border-subtle bg-surface-base px-1.5 py-0.5 font-mono text-label text-fg-muted"
                        >
                          {cond}
                        </span>
                      ))}
                    </div>
                  </div>
                ))}
              </div>
            ) : (
              <div className="rounded-lg border border-border-subtle bg-surface-raised p-3 text-label text-fg-muted">
                当前未配置条件分流规则，全部请求直接按上方候选优先级调度。
              </div>
            )}
          </section>

          <section
            aria-label="回退、冷却与高可用策略"
            className="space-y-3 rounded-xl border border-border bg-card p-4"
          >
            <div className="flex items-center justify-between gap-2">
              <div>
                <h3 className="text-body font-medium text-fg-default">
                  回退触发条件与冷却参数
                </h3>
                <p className="text-label text-fg-subtle">
                  故障自动切换、429 冷却熔断与多账户池调度配置
                </p>
              </div>
              <div className="flex items-center gap-1.5">
                <Button
                  variant="ghost"
                  size="xs"
                  onClick={() => onClone(active.id)}
                >
                  克隆服务
                </Button>
                <Button variant="tertiary" size="xs" asChild>
                  <a
                    href={`#/model-services/${encodeURIComponent(active.id)}`}
                    data-workspace-resource
                    data-workspace-title={active.name}
                  >
                    调整策略
                  </a>
                </Button>
              </div>
            </div>

            {policy ? (
              <>
                <div className="grid grid-cols-3 gap-2">
                  <div className="rounded-lg border border-border-subtle bg-surface-raised p-2.5">
                    <div className="text-label text-fg-subtle">最多尝试</div>
                    <div className="mt-0.5 font-mono text-body font-semibold text-fg-default tabular-nums">
                      {policy.maxAttempts} 候选
                    </div>
                  </div>
                  <div className="rounded-lg border border-border-subtle bg-surface-raised p-2.5">
                    <div className="text-label text-fg-subtle">总等待时限</div>
                    <div className="mt-0.5 font-mono text-body font-semibold text-fg-default tabular-nums">
                      {policy.deadlineSeconds}s
                    </div>
                  </div>
                  <div className="rounded-lg border border-border-subtle bg-surface-raised p-2.5">
                    <div className="text-label text-fg-subtle">默认冷却</div>
                    <div className="mt-0.5 font-mono text-body font-semibold text-fg-default tabular-nums">
                      {policy.cooldownSeconds}s
                    </div>
                  </div>
                </div>

                <div className="flex flex-wrap gap-1.5">
                  <Badge
                    size="sm"
                    status={policy.enabled ? "success" : "neutral"}
                  >
                    自动回退：{policy.enabled ? "已开启" : "已关闭"}
                  </Badge>
                  <Badge
                    size="sm"
                    status={
                      policy.enabled && policy.fallbackOnFailure
                        ? "info"
                        : "neutral"
                    }
                  >
                    故障回退：{policy.fallbackOnFailure ? "开" : "关"}
                  </Badge>
                  <Badge
                    size="sm"
                    status={
                      policy.enabled && policy.fallbackOnRateLimit
                        ? "info"
                        : "neutral"
                    }
                  >
                    429 切换：{policy.fallbackOnRateLimit ? "开" : "关"}
                  </Badge>
                  <Badge
                    size="sm"
                    status={
                      policy.enabled && policy.fallbackAcrossModels
                        ? "info"
                        : "neutral"
                    }
                  >
                    跨模型回退：{policy.fallbackAcrossModels ? "开" : "关"}
                  </Badge>
                  {pools.length > 0 && (
                    <Badge size="sm" status="neutral">
                      多账户池 {pools.length} 个
                    </Badge>
                  )}
                </div>
              </>
            ) : (
              <p className="text-label text-fg-muted">
                当前使用单主力模型直通模式，未启用多候选自动回退。
              </p>
            )}

            <p className="text-label text-fg-subtle">
              边界说明：仅在模型响应正文提交前触发回退；已进入流式输出的请求保留原目标通道，429
              优先遵守上游冷却时间。
            </p>
          </section>
        </div>
      </div>
    </div>
  );
}
