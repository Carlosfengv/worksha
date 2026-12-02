import { ModelLatencyButton } from "./model-latency";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  Empty,
  EmptyActions,
  EmptyDescription,
  EmptyHeader,
  EmptyTitle,
} from "@/components/ui/empty";
import {
  InfoItem,
  InfoItemContent,
  InfoItemDescription,
  InfoItemLeading,
  InfoItemTitle,
} from "@/components/ui/info-item";
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/table";
import { accountsResource } from "@/features/accounts/queries";
import type { BillingAccount } from "@/features/accounts/types";
import { date } from "@/features/sessions/display";
import { useSharedRead } from "@/shared/hooks/use-shared-read";
import { EntityMark } from "@/shared/ui/entity-mark";
import { useMemo } from "react";
import { buildAvailableModelsInventory } from "../model-centric-inventory";
import type { Provider, ProviderUsage } from "../types";

function quotaText(account?: BillingAccount) {
  const snapshot = account?.snapshot;
  if (!snapshot) return "余量未读取";
  if (
    account.state !== "ready" ||
    Date.now() - Date.parse(snapshot.asOf) > snapshot.validForSeconds * 1000
  )
    return "配额待核对";
  const windows = snapshot.windows.flatMap((window) =>
    window.remainingPercent == null
      ? []
      : [
          `${window.label} 余 ${window.remainingPercent}%${window.resetsAt ? ` · ${date(new Date(window.resetsAt * 1000).toISOString())} 重置` : ""}`,
        ],
  );
  const money = snapshot.money.flatMap((item) =>
    item.amount == null
      ? []
      : [`${item.label} ${item.amount} ${item.currency}`],
  );
  return [...windows, ...money].join(" / ") || "来源未提供配额";
}

export function AvailableModelsCatalog({
  providers,
  usage,
  bySource = false,
  emptyAction,
}: {
  providers: readonly Provider[];
  usage?: ProviderUsage | null;
  bySource?: boolean;
  emptyAction?: {
    label: string;
    description: string;
    onClick: () => void;
  };
}) {
  const accounts = useSharedRead(accountsResource);
  const groups = useMemo(
    () => buildAvailableModelsInventory({ providers, usage }),
    [providers, usage],
  );
  const billing = accounts.error ? [] : (accounts.data?.accounts ?? []);
  const subscriptions = billing.filter(
    (item) => item.accountType === "subscription" && !item.providerId,
  );
  const byProvider = new Map(
    providers.map((provider) => [provider.id, provider]),
  );
  const accountFor = (id: string) =>
    billing.find(
      (account) => account.providerId === id && !account.upstreamAccount,
    );
  const ttft = (ms: number | null) =>
    ms == null ? "暂无实测样本" : `${Math.round(ms)} ms`;

  if (bySource) {
    return (
      <section className="space-y-2" aria-label="按供应商与订阅">
        <div className="overflow-x-auto rounded-xl border border-border bg-surface-floating shadow-xs">
          <Table>
            <TableHeader>
              <TableRow>
                <TableHead>供应商 / 订阅账户</TableHead>
                <TableHead>可用模型</TableHead>
                <TableHead>配额 / 余额状态</TableHead>
                <TableHead className="text-right">首字延迟</TableHead>
              </TableRow>
            </TableHeader>
            <TableBody>
              {groups.flatMap((group) =>
                group.channels.map((channel) => {
                  const provider = byProvider.get(channel.id);
                  return (
                    <TableRow key={JSON.stringify([channel.id, group.model])}>
                      <TableCell>
                        <InfoItem className="px-0 py-0.5">
                          <InfoItemLeading className="size-7 rounded-md border border-border-subtle bg-surface-raised">
                            <EntityMark
                              kind="vendor"
                              name={provider?.vendor || channel.vendorName}
                              size={15}
                            />
                          </InfoItemLeading>
                          <InfoItemContent>
                            <InfoItemTitle>
                              <a
                                className="hover:underline"
                                href={`#/providers/${encodeURIComponent(channel.id)}`}
                                data-workspace-resource
                                data-workspace-title={channel.vendorName}
                              >
                                {channel.vendorName}
                              </a>
                            </InfoItemTitle>
                            {provider?.endpoint && (
                              <InfoItemDescription
                                className="max-w-56 truncate font-mono"
                                title={provider.endpoint}
                              >
                                {provider.endpoint}
                              </InfoItemDescription>
                            )}
                          </InfoItemContent>
                        </InfoItem>
                      </TableCell>
                      <TableCell className="font-mono">{group.model}</TableCell>
                      <TableCell>{quotaText(accountFor(channel.id))}</TableCell>
                      <TableCell className="text-right font-mono tabular-nums">
                        {ttft(channel.ttftP95Ms)}
                      </TableCell>
                    </TableRow>
                  );
                }),
              )}
              {subscriptions.map((account) => (
                <TableRow key={account.id}>
                  <TableCell>
                    <InfoItem className="px-0 py-0.5">
                      <InfoItemLeading className="size-7 rounded-md border border-border-subtle bg-surface-raised">
                        <EntityMark
                          kind="vendor"
                          name={account.name}
                          size={15}
                        />
                      </InfoItemLeading>
                      <InfoItemContent>
                        <InfoItemTitle>
                          <a
                            className="hover:underline"
                            href="#/providers?tab=quotas"
                          >
                            {account.name}
                          </a>
                        </InfoItemTitle>
                        <InfoItemDescription>
                          官方订阅账户 · 仅客户端原生 OAuth
                        </InfoItemDescription>
                      </InfoItemContent>
                    </InfoItem>
                  </TableCell>
                  <TableCell className="text-label text-fg-muted">
                    由客户端订阅管理
                  </TableCell>
                  <TableCell>{quotaText(account)}</TableCell>
                  <TableCell className="text-right">
                    <Badge size="sm" status="info">
                      官方直连（不经模型服务）
                    </Badge>
                  </TableCell>
                </TableRow>
              ))}
              {!groups.length && !subscriptions.length && (
                <TableRow>
                  <TableCell colSpan={4}>尚无已配置的供给渠道</TableCell>
                </TableRow>
              )}
            </TableBody>
          </Table>
        </div>
        {accounts.error && (
          <p role="status" className="text-label text-fg-muted">
            账户额度暂不可读取
          </p>
        )}
      </section>
    );
  }
  if (!groups.length)
    return (
      <Empty
        reason="first-use"
        scope="inline"
        density="compact"
        align="start"
        className="max-w-xl rounded-lg border border-border-subtle bg-surface-floating"
      >
        <EmptyHeader>
          <EmptyTitle>尚无已配置的模型渠道</EmptyTitle>
          {emptyAction && (
            <EmptyDescription>{emptyAction.description}</EmptyDescription>
          )}
        </EmptyHeader>
        {emptyAction && (
          <EmptyActions>
            <Button size="sm" onClick={emptyAction.onClick}>
              {emptyAction.label}
            </Button>
          </EmptyActions>
        )}
      </Empty>
    );
  return (
    <section aria-label="按模型聚合" className="space-y-3">
      {groups.map((group) => (
        <section
          key={group.model}
          className="overflow-hidden rounded-xl border border-border bg-surface-floating shadow-xs"
        >
          <header className="flex items-center justify-between gap-2 border-b border-border bg-surface-raised px-3.5 py-2">
            <h3 className="inline-flex min-w-0 items-center gap-2 font-mono text-body font-semibold text-fg-default">
              <EntityMark kind="model" name={group.model} size={17} />
              <span className="wrap-anywhere">{group.model}</span>
            </h3>
            <Badge size="sm" className="whitespace-nowrap">
              {group.channels.length} 个供给渠道
            </Badge>
          </header>
          <div className="overflow-x-auto">
            <Table>
              <TableHeader>
                <TableRow>
                  <TableHead>提供方 / 订阅来源</TableHead>
                  <TableHead>通路类型</TableHead>
                  <TableHead>余量与配额窗口</TableHead>
                  <TableHead className="text-right">实测 TTFT 与探针</TableHead>
                </TableRow>
              </TableHeader>
              <TableBody>
                {group.channels.map((channel) => {
                  const provider = byProvider.get(channel.id);
                  return (
                    <TableRow key={channel.id}>
                      <TableCell>
                        <InfoItem className="px-0 py-0.5">
                          <InfoItemLeading className="size-7 rounded-md border border-border-subtle bg-surface-raised">
                            <EntityMark
                              kind="vendor"
                              name={provider?.vendor || channel.vendorName}
                              size={15}
                            />
                          </InfoItemLeading>
                          <InfoItemContent>
                            <InfoItemTitle>
                              <a
                                href={`#/providers/${encodeURIComponent(channel.id)}`}
                                data-workspace-resource
                                data-workspace-title={channel.vendorName}
                                className="hover:underline"
                              >
                                {channel.vendorName}
                              </a>
                            </InfoItemTitle>
                            {provider?.endpoint && (
                              <InfoItemDescription
                                className="max-w-56 truncate font-mono"
                                title={provider.endpoint}
                              >
                                {provider.endpoint}
                              </InfoItemDescription>
                            )}
                          </InfoItemContent>
                        </InfoItem>
                      </TableCell>
                      <TableCell>
                        <Badge size="sm">
                          {provider?.category === "local"
                            ? "本机模型"
                            : provider?.vendor === "minimax-plan"
                              ? "订阅 Key 供给"
                              : "API 供给"}
                        </Badge>
                      </TableCell>
                      <TableCell>{quotaText(accountFor(channel.id))}</TableCell>
                      <TableCell className="text-right whitespace-nowrap">
                        <span
                          className="font-mono text-label text-fg-muted tabular-nums"
                          title="已观测请求首字延迟 P95"
                        >
                          {ttft(channel.ttftP95Ms)}
                        </span>
                        {provider && (
                          <span className="ml-2">
                            <ModelLatencyButton
                              name={provider.name}
                              scope={{
                                kind: "provider",
                                id: provider.id,
                                model: group.model,
                              }}
                              label="探针"
                            />
                          </span>
                        )}
                      </TableCell>
                    </TableRow>
                  );
                })}
              </TableBody>
            </Table>
          </div>
        </section>
      ))}
    </section>
  );
}
