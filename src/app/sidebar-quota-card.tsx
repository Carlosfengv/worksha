import { countActiveAgents } from "@/features/agents/bundled-source";
import { Badge } from "@/components/ui/badge";
import type { BillingAccount } from "@/features/accounts/types";
import { primaryQuota } from "@/features/accounts/subscription";
import type { Snapshot } from "./types";

function readPrimarySubscriptionWindow(accounts: BillingAccount[] | undefined) {
  if (!accounts?.length) return null;
  const now = Date.now();
  for (const account of accounts) {
    const quota = primaryQuota(account, now);
    if (quota) {
      const source =
        quota.id === "native-claude"
          ? "Claude"
          : quota.id === "native-codex"
            ? "Codex"
            : quota.id === "native-antigravity"
              ? "Google"
              : quota.name;
      const label = quota.label.replace(/窗口$/, "");
      return {
        ...quota,
        title: label.startsWith(source) ? label : source + " · " + label,
      };
    }
  }
  return null;
}

export function SidebarQuotaCard({
  data,
  accounts,
  onOpen,
}: {
  data: Snapshot | null;
  accounts?: BillingAccount[];
  onOpen: (href: string) => void;
}) {
  if (!data) return null;

  const totalProviders = data.providers.length;
  const configuredProviders = data.providers.filter(
    (provider) => provider.configured,
  ).length;
  const availableModels = data.providers.reduce((sum, provider) => {
    if (!provider.configured) return sum;
    const disabled = new Set(provider.disabledModels ?? []);
    const active = provider.models.filter((model) => !disabled.has(model));
    return sum + Math.max(active.length, provider.model ? 1 : 0);
  }, 0);
  const connectedAgents = countActiveAgents(data.agents);
  const subWindow = readPrimarySubscriptionWindow(accounts);
  const subscriptionCount =
    accounts?.filter((account) => account.accountType === "subscription")
      .length ?? 0;

  const gatewayLabel =
    data.gatewayStatus === "ready"
      ? "网关运行中"
      : data.gatewayStatus === "paused"
        ? "网关已暂停"
        : "网关未配置";
  const gatewayStatus =
    data.gatewayStatus === "ready"
      ? "success"
      : data.gatewayStatus === "paused"
        ? "warning"
        : "neutral";

  const barSegments = subWindow
    ? [
        {
          key: "used",
          width: `${subWindow.usedPercent}%`,
          className: "bg-chart-1",
        },
        {
          key: "remaining",
          width: `${subWindow.remainingPercent}%`,
          className: "bg-chart-3/40",
        },
      ]
    : totalProviders > 0
      ? [
          {
            key: "configured",
            width: `${Math.round((configuredProviders / totalProviders) * 100)}%`,
            className: "bg-chart-1",
          },
          {
            key: "sub",
            width: subscriptionCount > 0 ? "18%" : "0%",
            className: "bg-chart-2",
          },
        ]
      : [];

  return (
    <button
      type="button"
      onClick={() =>
        onOpen(subWindow ? "#/providers?tab=quotas" : "#/providers?tab=models")
      }
      title={
        subWindow
          ? subWindow.name + " · " + subWindow.label
          : "查看模型池、供应商与官方订阅额度"
      }
      className="group mb-2 w-full rounded-lg border border-border bg-card p-2.5 text-left transition-colors hover:border-input-hover hover:bg-hover focus-visible:outline-2 focus-visible:outline-offset-1 focus-visible:outline-focus-ring"
    >
      <div className="flex items-center justify-between gap-1.5">
        <span className="truncate text-label font-medium text-fg-muted group-hover:text-fg-default">
          {subWindow?.title ?? "供给与模型池"}
        </span>
        <Badge
          variant="dot"
          status={subWindow ? "neutral" : gatewayStatus}
          size="sm"
          className="shrink-0"
        >
          {subWindow ? `剩 ${subWindow.remainingPercent}%` : gatewayLabel}
        </Badge>
      </div>

      <div
        aria-hidden="true"
        className="my-2 flex h-1.5 w-full gap-0.5 overflow-hidden rounded-full bg-surface-raised"
      >
        {barSegments.length > 0 ? (
          barSegments.map((segment) => (
            <div
              key={segment.key}
              style={{ width: segment.width }}
              className={`h-full rounded-full transition-all ${segment.className}`}
            />
          ))
        ) : (
          <div className="h-full w-full rounded-full bg-muted" />
        )}
      </div>

      <div className="flex items-center justify-between gap-1 font-mono text-label tabular-nums text-fg-subtle">
        <span className="truncate">
          <strong className="font-semibold text-fg-default">
            {availableModels}
          </strong>{" "}
          模型 · {configuredProviders}/{totalProviders} 源
        </span>
        <span className="shrink-0">
          {connectedAgents > 0 ? `${connectedAgents} Agents` : gatewayLabel}
        </span>
      </div>
    </button>
  );
}
