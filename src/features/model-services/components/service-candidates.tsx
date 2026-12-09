import { ModelLatencyButton } from "@/features/providers/components/model-latency";
import type { Provider } from "@/features/providers/types";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/shared/ui/table";
import { EntityMark } from "@/shared/ui/entity-mark";
import { useAgentDirectory } from "@/shared/hooks/use-agent-directory";
import type { ModelService, ModelServiceCatalog } from "../types";
import { ServiceBindControl } from "./service-bind-control";

const abnormalHealthLabels: Record<string, string> = {
  cooling: "冷却熔断",
  waitingForProbe: "恢复待探测",
  probing: "恢复探测中",
};

export function ServiceCandidates({
  service,
  health,
  providers,
  catalog,
  onReload,
}: {
  service: ModelService;
  health: ModelServiceCatalog["routingHealth"];
  providers: Provider[];
  catalog: ModelServiceCatalog | null;
  onReload: () => void;
}) {
  const { configAgentName } = useAgentDirectory();
  const policy = service.routingPolicy;
  const defaultModel = service.models.find(
    ({ id }) => id === service.defaultModelId,
  );
  const connectedAgents = [
    ...new Set(
      (catalog?.attachments ?? [])
        .filter((a) => a.serviceId === service.id && a.attached && a.agentId)
        .map((a) => configAgentName(a.agentId)),
    ),
  ];
  const hasUnknownConfig = (catalog?.attachments ?? []).some(
    (a) => a.serviceId === service.id && a.configurationUnknown,
  );
  const fallbackActive = Boolean(policy?.enabled && service.models.length > 1);
  const orderedModels = [
    ...new Set([
      service.defaultModelId,
      ...(policy?.order ?? []),
      ...service.models.map((m) => m.id),
    ]),
  ]
    .map((id) => service.models.find((m) => m.id === id))
    .filter((m): m is ModelService["models"][number] => Boolean(m));

  return (
    <section
      className="@container overflow-hidden rounded-xl border border-border bg-surface-floating"
      aria-label={service.name}
    >
      <header className="flex flex-wrap items-center justify-between gap-x-3 gap-y-2 border-b border-border bg-surface-raised px-3.5 py-2.5">
        <div className="flex min-w-0 flex-1 flex-wrap items-center gap-2">
          <EntityMark
            kind="model"
            name={defaultModel?.provider.model ?? service.name}
            size={17}
          />
          <a
            className="min-w-0 truncate font-medium text-fg-default hover:underline"
            href={`#/model-services/${encodeURIComponent(service.id)}`}
            data-workspace-resource
            data-workspace-title={service.name}
            title={service.name}
          >
            {service.name}
          </a>
          <Badge status="neutral" size="sm" className="shrink-0 font-mono">
            rev#{service.revision}
          </Badge>
          <Badge
            size="sm"
            status={fallbackActive ? "info" : "neutral"}
            className="shrink-0"
          >
            {service.models.length <= 1
              ? "单模型"
              : fallbackActive
                ? "主备自动回退"
                : "仅主力模型"}
          </Badge>
          {connectedAgents.map((agentName) => (
            <Badge
              key={agentName}
              size="sm"
              status="success"
              className="shrink-0"
            >
              {agentName}
            </Badge>
          ))}
          {hasUnknownConfig && (
            <Badge size="sm" status="warning" className="shrink-0">
              有配置未知
            </Badge>
          )}
        </div>
        <div className="flex shrink-0 flex-wrap items-center gap-1.5">
          <ServiceBindControl
            service={service}
            providers={providers}
            catalog={catalog}
            triggerVariant={
              connectedAgents.length === 0 ? "primary" : "secondary"
            }
            onReload={onReload}
          />
          <Button variant="secondary" size="sm" asChild>
            <a
              href={`#/model-services/${encodeURIComponent(service.id)}`}
              data-workspace-resource
              data-workspace-title={service.name}
            >
              编辑
            </a>
          </Button>
          <ModelLatencyButton
            name={service.name}
            scope={{ kind: "service", id: service.id }}
          />
        </div>
      </header>
      <Table
        size="sm"
        className="min-w-[28rem] table-fixed"
        containerClassName="overflow-x-auto"
      >
        <colgroup>
          <col className="w-[34%]" />
          <col className="w-[40%]" />
          <col className="w-[26%]" />
        </colgroup>
        <TableHeader>
          <TableRow>
            <TableHead className="px-3.5 whitespace-nowrap text-fg-muted">
              优先级与来源
            </TableHead>
            <TableHead className="px-3.5 whitespace-nowrap text-fg-muted">
              模型
            </TableHead>
            <TableHead className="px-3.5 text-right whitespace-nowrap text-fg-muted">
              角色与状态
            </TableHead>
          </TableRow>
        </TableHeader>
        <TableBody>
          {orderedModels.map((model, index) => {
            const state = health?.find(
              (record) =>
                record.serviceId === service.id && record.modelId === model.id,
            )?.status;
            const disabled =
              policy?.enabled && policy.disabledModels.includes(model.id);
            const preferred = model.id === service.defaultModelId;
            const upstream = model.child ? "子路由组" : model.provider.name;
            const modelId = model.child
              ? model.name
              : model.provider.model || model.name;
            const abnormalLabel = state?.state
              ? abnormalHealthLabels[state.state]
              : undefined;
            return (
              <TableRow key={model.id}>
                <TableCell className="px-3.5 py-2.5">
                  <div
                    className="flex min-w-0 items-center gap-2"
                    title={`${upstream} · 优先级 #${index + 1}`}
                  >
                    <span className="shrink-0 font-mono text-fg-subtle">
                      #{index + 1}
                    </span>
                    <EntityMark
                      kind={model.child ? "model" : "vendor"}
                      name={
                        model.child
                          ? model.name
                          : model.provider.vendor === "custom"
                            ? model.provider.name
                            : model.provider.vendor || model.provider.name
                      }
                      size={14}
                    />
                    <span className="truncate font-medium text-fg-default">
                      {upstream}
                    </span>
                  </div>
                </TableCell>
                <TableCell className="px-3.5 py-2.5">
                  <span
                    className="flex min-w-0 items-center gap-2"
                    title={
                      model.name && model.name !== modelId
                        ? `${model.name} (${modelId})`
                        : modelId
                    }
                  >
                    <EntityMark kind="model" name={modelId} size={13} />
                    <span className="truncate font-mono text-fg-default">
                      {model.name || modelId}
                    </span>
                    {model.name && model.name !== modelId && !model.child && (
                      <span className="truncate font-mono text-fg-subtle">
                        {modelId}
                      </span>
                    )}
                  </span>
                </TableCell>
                <TableCell className="px-3.5 py-2.5 text-right whitespace-nowrap">
                  <div className="inline-flex items-center justify-end gap-1.5">
                    {abnormalLabel && (
                      <Badge size="sm" status="warning">
                        {abnormalLabel}
                      </Badge>
                    )}
                    <Badge
                      size="sm"
                      status={
                        disabled ? "neutral" : preferred ? "info" : "neutral"
                      }
                    >
                      {disabled
                        ? "已停用"
                        : preferred
                          ? "主力"
                          : fallbackActive
                            ? "备用"
                            : "候选"}
                    </Badge>
                  </div>
                </TableCell>
              </TableRow>
            );
          })}
        </TableBody>
      </Table>
      <footer className="flex flex-wrap items-center justify-between gap-x-4 gap-y-2 border-t border-border-subtle bg-card px-3.5 py-2 text-label text-fg-muted">
        <div className="flex flex-wrap items-center gap-1.5">
          {policy?.rules && policy.rules.length > 0 ? (
            <>
              <Badge size="sm" status="info">
                条件规则 {policy.rules.length} 条
              </Badge>
              {policy.rules.slice(0, 3).map((rule) => (
                <span
                  key={rule.id}
                  className="rounded border border-border-subtle bg-surface-raised px-1.5 py-0.5 text-label text-fg-default"
                >
                  {rule.name}
                </span>
              ))}
              {policy.rules.length > 3 && (
                <span className="text-fg-subtle">
                  +{policy.rules.length - 3}
                </span>
              )}
            </>
          ) : (
            <span className="text-fg-subtle">按主备候选顺序调度</span>
          )}
          {policy?.enabled && (
            <span className="font-mono text-fg-subtle tabular-nums">
              · 最多尝试 {policy.maxAttempts} 次 · 时限 {policy.deadlineSeconds}
              s · 冷却 {policy.cooldownSeconds}s
              {policy.fallbackOnRateLimit ? " · 429 自动切换" : ""}
              {policy.fallbackAcrossModels ? " · 允许跨模型回退" : ""}
            </span>
          )}
          {policy?.accountPools && policy.accountPools.length > 0 && (
            <Badge size="sm" status="neutral">
              账户池 {policy.accountPools.length}
            </Badge>
          )}
        </div>
        <span className="text-fg-subtle">
          仅在输出提交前回退，流式正文开始后保留原目标
        </span>
      </footer>
    </section>
  );
}
