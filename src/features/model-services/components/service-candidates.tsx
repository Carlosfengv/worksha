import { ModelLatencyButton } from "@/features/providers/components/model-latency";
import { Badge } from "@/components/ui/badge";
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/table";
import { EntityMark } from "@/shared/ui/entity-mark";
import type { ModelService, ModelServiceCatalog } from "../types";

const healthLabels = {
  ready: "无冷却记录",
  cooling: "冷却熔断",
  unknown: "健康待核查",
  waitingForProbe: "恢复待探测",
  probing: "恢复探测中",
} as const;

export function ServiceCandidates({
  service,
  health,
}: {
  service: ModelService;
  health: ModelServiceCatalog["routingHealth"];
}) {
  const policy = service.routingPolicy;
  const defaultModel = service.models.find(
    ({ id }) => id === service.defaultModelId,
  );
  return (
    <section
      className="@container overflow-hidden rounded-xl border border-border bg-surface-floating"
      aria-label={service.name}
    >
      <header className="flex flex-wrap items-center justify-between gap-x-3 gap-y-1.5 border-b border-border bg-surface-raised px-3.5 py-2.5">
        <div className="flex min-w-0 flex-1 items-center gap-2 whitespace-nowrap">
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
          <Badge size="sm" status="neutral" className="shrink-0">
            rev#{service.revision}
          </Badge>
          <span className="shrink-0 text-label text-fg-muted">
            {policy?.enabled ? "启用路由策略" : "仅首选目标"}
          </span>
        </div>
        <div className="flex shrink-0 items-center gap-2">
          <span className="text-label text-fg-muted">日预算水位 未提供</span>
          <ModelLatencyButton
            name={service.name}
            scope={{ kind: "service", id: service.id }}
          />
        </div>
      </header>
      <Table
        size="sm"
        className="min-w-[33rem] table-fixed"
        containerClassName="overflow-x-auto"
      >
        <colgroup>
          <col className="w-[27%]" />
          <col className="w-[26.5%]" />
          <col className="w-[29.75%]" />
          <col className="w-[16.75%]" />
        </colgroup>
        <TableHeader>
          <TableRow>
            <TableHead className="px-3.5 whitespace-nowrap text-fg-muted">
              候选上游成员
            </TableHead>
            <TableHead className="px-3.5 whitespace-nowrap text-fg-muted">
              归属模型
            </TableHead>
            <TableHead className="px-3.5 whitespace-nowrap text-fg-muted">
              健康与配额余量
            </TableHead>
            <TableHead className="px-2 text-right whitespace-nowrap text-fg-muted @2xl:px-3.5">
              当前调度角色
            </TableHead>
          </TableRow>
        </TableHeader>
        <TableBody>
          {service.models.map((model, index) => {
            const state = health?.find(
              (record) =>
                record.serviceId === service.id && record.modelId === model.id,
            )?.status;
            const disabled =
              policy?.enabled && policy.disabledModels.includes(model.id);
            const preferred = model.id === service.defaultModelId;
            const upstream = model.child ? "嵌套模型服务" : model.provider.name;
            const name = model.child
              ? model.name
              : model.provider.model || model.name;
            return (
              <TableRow key={model.id}>
                <TableCell className="px-3.5 py-2.5">
                  <div
                    className="flex min-w-0 items-center gap-2"
                    title={`${upstream} · 优先级 #${index + 1}`}
                  >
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
                    <span className="shrink-0 font-mono text-fg-subtle">
                      #{index + 1}
                    </span>
                  </div>
                </TableCell>
                <TableCell className="px-3.5 py-2.5">
                  <span
                    className="flex min-w-0 items-center gap-2"
                    title={name}
                  >
                    <EntityMark kind="model" name={name} size={13} />
                    <span className="truncate font-mono">{name}</span>
                  </span>
                </TableCell>
                <TableCell className="px-3.5 py-2.5 whitespace-nowrap">
                  {healthLabels[state?.state ?? "unknown"]} · 配额未知
                </TableCell>
                <TableCell className="px-2 py-2.5 text-right whitespace-nowrap @2xl:px-3.5">
                  <Badge
                    size="sm"
                    status={
                      state?.state === "cooling"
                        ? "warning"
                        : preferred && !disabled
                          ? "info"
                          : "neutral"
                    }
                  >
                    {disabled
                      ? "已停用"
                      : preferred
                        ? "默认首选"
                        : policy?.enabled
                          ? "候选回退"
                          : "未启用回退"}
                  </Badge>
                </TableCell>
              </TableRow>
            );
          })}
        </TableBody>
      </Table>
    </section>
  );
}
