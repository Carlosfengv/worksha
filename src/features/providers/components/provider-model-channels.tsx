import type { ReactNode } from "react";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  Popover,
  PopoverContent,
  PopoverTitle,
  PopoverTrigger,
} from "@/components/ui/popover";
import { accountsResource } from "@/features/accounts/queries";
import type { BillingAccount } from "@/features/accounts/types";
import { modelServiceDraftHref } from "@/features/model-services/navigation";
import { date } from "@/features/sessions/display";
import { useSharedRead } from "@/shared/hooks/use-shared-read";
import { useWorkspaceNavigation } from "@/shared/hooks/use-workspace-navigation";
import { modelConnectionTargets } from "@/features/agents/connection-targets";
import type { AgentConnections, AgentDiscovery } from "@/shared/types/agent";
import { EntityMark } from "@/shared/ui/entity-mark";
import { protocolName, verificationName } from "../display";
import {
  inventoryCalls,
  modelLimit,
  modelSupport,
  modelVerification,
  type InventoryRow,
} from "../model-inventory";
import { providerBindingHref, providerModelsHref } from "../navigation";
import {
  dynamicBindingFor,
  type Provider,
  type ProviderStatus,
} from "../types";
import { providerCosts, providerTokens } from "../usage-display";
import { ModelLatencyButton } from "./model-latency";
import { ProviderModelEvidence } from "./provider-model-evidence";
import { ProviderModelObservations } from "./provider-model-observations";

function connectedAgents(
  row: InventoryRow,
  status: ProviderStatus | null | undefined,
  agents: readonly AgentDiscovery[],
  connections: AgentConnections | undefined,
) {
  return agents.filter((agent) => {
    if (agent.connectionAdapter) {
      const age = connections
        ? Date.now() - Date.parse(connections.checkedAt)
        : NaN;
      if (connections?.error || !(age >= -1000 && age < 15000)) return false;
      return (
        connections?.items.some(
          (connection) =>
            connection.agentId === agent.configId &&
            connection.mode === "gateway" &&
            connection.providerId === row.provider.id &&
            connection.model === row.model.id,
        ) ?? false
      );
    }
    if (!agent.found || agent.sourceId || !status) return false;
    const config = status.configs.find(
      (item) => item.agentId === agent.configId,
    );
    if (!config?.endpoint || config.error) return false;
    const dynamic = dynamicBindingFor(status, config);
    if (dynamic)
      return (
        dynamic.target.provider.id === row.provider.id &&
        dynamic.target.provider.model === row.model.id
      );

    const route = status.transactions.find(
      (entry) =>
        entry.agentId === config.agentId &&
        entry.before.path === config.path &&
        entry.state === "applied" &&
        entry.routing &&
        (entry.routing.localEndpoint === config.endpoint ||
          (config.agentId === "opencode" &&
            `${entry.routing.localEndpoint}/v1` === config.endpoint)),
    );
    return (
      route?.provider?.id === row.provider.id &&
      !status.dynamicBindings?.some(
        (binding) => binding.id === route.routing?.id && binding.modelService,
      ) &&
      (route.routing?.models?.includes(row.model.id) ||
        (route.model ?? route.provider.model) === row.model.id)
    );
  });
}

function quotaText(account: BillingAccount | undefined, error: boolean) {
  if (error) return "暂不可读取";
  const snapshot = account?.snapshot;
  if (!snapshot) return "未读取";
  if (
    account.state !== "ready" ||
    !(Date.now() - Date.parse(snapshot.asOf) <= snapshot.validForSeconds * 1000)
  )
    return "待核对";
  return (
    [
      ...snapshot.windows.flatMap((window) =>
        window.remainingPercent == null
          ? []
          : [
              `${window.label} 余 ${window.remainingPercent}%${window.resetsAt ? ` · ${date(new Date(window.resetsAt * 1000).toISOString())} 重置` : ""}`,
            ],
      ),
      ...snapshot.money.flatMap((item) =>
        item.amount == null
          ? []
          : [`${item.label} ${item.amount} ${item.currency}`],
      ),
    ].join(" / ") || "来源未提供"
  );
}

function ChannelFacts({ row, quota }: { row: InventoryRow; quota: string }) {
  const { model, catalog, totals } = row;
  const contextLabel =
    !model.contextWindow && model.maxInputTokens != null
      ? "输入上限"
      : "上下文";
  const tokens = (field: "inputTokens" | "outputTokens" | "totalTokens") =>
    totals
      ? providerTokens(totals, field)
      : row.usageState === "ready"
        ? "0"
        : "未知";
  const facts = [
    [contextLabel, modelLimit(model.contextWindow ?? model.maxInputTokens)],
    ["最大输出", modelLimit(model.maxOutputTokens)],
    ["配额 / 余额", quota],
    [
      "首字延迟 P95",
      totals?.ttftSamples && totals.ttftP95Ms != null
        ? `${Math.round(totals.ttftP95Ms)} ms`
        : "暂无实测样本",
    ],
    ["调用次数", inventoryCalls(row)],
    [
      "输入 / 输出 / 总 Token",
      `${tokens("inputTokens")} / ${tokens("outputTokens")} / ${tokens("totalTokens")}`,
    ],
    [
      "累计费用",
      totals
        ? providerCosts(totals.cost)
        : row.usageState === "ready"
          ? "无调用"
          : "未知",
    ],
    [
      "目录",
      catalog?.loading
        ? "读取中…"
        : catalog?.error
          ? "读取失败"
          : catalog?.data
            ? "目录已读取"
            : "尚未读取",
    ],
  ];
  return (
    <div className="grid min-w-0 gap-4 @xl:grid-cols-2">
      <div className="space-y-2">
        <dl className="grid grid-cols-2 gap-x-3 gap-y-2 text-label">
          {facts.map(([label, value]) => (
            <div key={label} className="min-w-0 wrap-anywhere">
              <dt className="text-fg-muted">{label}</dt>
              <dd>{value}</dd>
            </div>
          ))}
        </dl>
        {row.contextNote && (
          <p className="text-label text-fg-muted">{row.contextNote}</p>
        )}
        {catalog?.data && (
          <p className="text-label text-fg-muted">
            {catalog.error ||
            catalog.loading ||
            Date.now() - Date.parse(catalog.data.fetchedAt) > 86_400_000
              ? "上次快照 · "
              : "读取时间 · "}
            {date(catalog.data.fetchedAt)}
          </p>
        )}
      </div>
      <div className="min-w-0 space-y-2">
        <h5 className="text-label font-medium">目录 / 官方声明</h5>
        <dl className="grid grid-cols-2 gap-1 text-label">
          {(
            [
              ["tools", "工具调用"],
              ["vision", "图片输入"],
              ["reasoning", "推理思考"],
              ["structuredOutput", "结构化输出"],
              ["jsonOutput", "JSON 模式"],
            ] as const
          ).map(([key, label]) => (
            <div key={key}>
              <dt className="inline text-fg-muted">{label}：</dt>
              <dd className="inline">
                {modelSupport(model.capabilities?.[key])}
              </dd>
            </div>
          ))}
        </dl>
        <ProviderModelEvidence sources={model.documentation ?? []} />
        <ProviderModelObservations row={row} />
      </div>
    </div>
  );
}

export function ProviderModelChannels({
  channels,
  status,
  agents,
  connections,
  storeId,
  canCreateService,
  onVerify,
  usageControls,
}: {
  channels: InventoryRow[];
  status?: ProviderStatus | null;
  agents: readonly AgentDiscovery[];
  connections?: AgentConnections;
  storeId?: string;
  canCreateService: boolean;
  onVerify?: (provider: Provider, model: string) => void;
  usageControls: ReactNode;
}) {
  const workspace = useWorkspaceNavigation();
  const accounts = useSharedRead(accountsResource);
  const nativeAgents =
    status?.configs.flatMap((config) =>
      config.revision &&
      !config.error &&
      status.runtimes.every(
        (runtime) => runtime.agentId !== config.agentId || runtime.supported,
      )
        ? [config.agentId]
        : [],
    ) ?? [];
  const targets = modelConnectionTargets(agents, nativeAgents);

  return (
    <div className="space-y-3">
      {channels.map((row) => {
        const { provider, model, state } = row;
        const enabled = state === "已启用";
        const selection =
          enabled && storeId
            ? {
                providerId: provider.id,
                revision: provider.revision,
                model: model.id,
                storeId,
              }
            : undefined;
        const verified = modelVerification(row, status);
        const attached = connectedAgents(row, status, agents, connections);
        const account = accounts.data?.accounts.find(
          (item) => item.providerId === provider.id && !item.upstreamAccount,
        );
        const href = providerModelsHref(provider.id, model.id);

        return (
          <section
            key={row.key}
            aria-label={provider.name}
            className="@container space-y-3 rounded-xl border border-border bg-surface-floating p-4"
          >
            <div className="flex flex-wrap items-start justify-between gap-2">
              <div className="flex min-w-0 items-start gap-2">
                <EntityMark
                  kind="vendor"
                  name={provider.vendor || provider.name}
                />
                <div className="min-w-0 space-y-1">
                  <h4 className="wrap-anywhere text-body font-medium">
                    {provider.name}
                  </h4>
                  <p className="wrap-anywhere text-label text-fg-muted">
                    {protocolName(provider.protocol)} · {provider.endpoint}
                  </p>
                  <div className="flex flex-wrap items-center gap-1.5">
                    <Badge size="sm">{state}</Badge>
                    {provider.model === model.id && (
                      <Badge size="sm">连接默认</Badge>
                    )}
                    {enabled && (
                      <Badge
                        size="sm"
                        status={
                          verified?.state === "verified" ? "success" : "neutral"
                        }
                      >
                        {status ? verificationName(verified) : "验证状态未知"}
                      </Badge>
                    )}
                    {verified && (
                      <span className="text-label text-fg-muted">
                        {date(verified.checkedAt)}
                      </span>
                    )}
                  </div>
                  {attached.length > 0 && (
                    <p className="text-label text-fg-muted">
                      已接入 {attached.map((agent) => agent.name).join("、")}
                    </p>
                  )}
                </div>
              </div>
              <div className="flex flex-wrap gap-1.5">
                <Button
                  asChild
                  size="sm"
                  variant={enabled ? "tertiary" : "secondary"}
                >
                  <a
                    href={href}
                    data-workspace-resource
                    data-workspace-title={provider.name}
                  >
                    {state === "目录可选"
                      ? "添加模型"
                      : enabled
                        ? "管理模型"
                        : "启用模型"}
                  </a>
                </Button>
                {selection && targets.length > 0 && (
                  <Popover>
                    <PopoverTrigger
                      render={<Button variant="secondary" size="sm" />}
                    >
                      用于 Agent
                    </PopoverTrigger>
                    <PopoverContent align="end" className="w-60">
                      <PopoverTitle>选择本机 Agent</PopoverTitle>
                      <div className="mt-2 flex flex-col items-stretch gap-1">
                        {targets.map((agent) => (
                          <Button
                            asChild
                            key={agent.id}
                            variant="tertiary"
                            size="sm"
                          >
                            <a
                              href={providerBindingHref(agent.id, selection)}
                              data-workspace-resource
                              data-workspace-title={agent.name}
                            >
                              {agent.name}
                            </a>
                          </Button>
                        ))}
                      </div>
                    </PopoverContent>
                  </Popover>
                )}
                {selection && canCreateService && (
                  <Button
                    variant="tertiary"
                    size="sm"
                    onClick={() =>
                      workspace.open(modelServiceDraftHref(selection), {
                        pin: true,
                      })
                    }
                  >
                    新建模型服务
                  </Button>
                )}
                {enabled && onVerify && (
                  <Button
                    variant="tertiary"
                    size="sm"
                    onClick={() => onVerify(provider, model.id)}
                  >
                    验证模型
                  </Button>
                )}
                {enabled && (
                  <ModelLatencyButton
                    name={provider.name}
                    scope={{
                      kind: "provider",
                      id: provider.id,
                      model: model.id,
                    }}
                    ariaLabel={`测速 ${provider.name} · ${model.id}`}
                  />
                )}
              </div>
            </div>
            <ChannelFacts
              row={row}
              quota={quotaText(account, !!accounts.error)}
            />
          </section>
        );
      })}
      {usageControls}
    </div>
  );
}
