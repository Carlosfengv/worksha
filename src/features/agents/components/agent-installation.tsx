import { Badge } from "@/components/ui/badge";
import { useSharedRead } from "@/shared/hooks/use-shared-read";
import type { AgentDiscovery } from "@/shared/types/agent";
import { installations, installedProduct, expired } from "../installations";
import { AgentVersions } from "./agent-versions";

export function AgentInstallationStatus({
  agent,
  compact = false,
}: {
  agent: AgentDiscovery;
  compact?: boolean;
}) {
  const { data, error, loading } = useSharedRead(installations);
  const product = installedProduct(agent, data);
  if (product === null)
    return <span className="text-label text-fg-subtle">未提供安装检测</span>;
  if (!product || error) {
    return (
      <span className="text-label text-fg-muted">
        {error ? "检测失败" : loading ? "检测中…" : "安装状态未知"}
      </span>
    );
  }
  const { group, item, channels, source, invalid, canInstall } = product;
  const bundled = item?.kind === "bundled";
  const check = item?.update;
  const newer =
    source &&
    !expired(source) &&
    source.latest === check?.version &&
    (check.status === "update" || check.status === "preview")
      ? check
      : null;
  const state = item
    ? bundled
      ? "随应用安装"
      : "已安装"
    : invalid
      ? "安装异常"
      : "未安装";
  const available = channels.filter((r) => r.managed);
  const canUpdate = newer && source?.managed;
  const action = group.activeOperation
    ? "查看进度"
    : canUpdate
      ? "更新至 " + newer.version
      : !item && !invalid && canInstall
        ? "安装"
        : undefined;
  const version = canUpdate
    ? newer.version
    : !item && available.length === 1 && !expired(available[0])
      ? (available[0].latest ?? undefined)
      : undefined;
  const releaseFailed =
    source?.error || (!source && channels.some((r) => r.error));

  return (
    <span className="flex flex-wrap items-center gap-x-2 gap-y-1 whitespace-normal">
      <Badge
        size="sm"
        status={invalid ? "warning" : item ? "success" : "neutral"}
      >
        {state}
      </Badge>
      {item && (
        <span
          className="font-mono text-label text-fg-muted wrap-anywhere"
          title={item.channel + " · " + item.path}
        >
          {item.version ?? "版本未知"}
        </span>
      )}
      {!compact && (
        <>
          {item?.belowBaseline && item.baseline && (
            <Badge size="sm" status="warning" title="低于已验证的兼容版本">
              基线 v{item.baseline}
            </Badge>
          )}
          {newer && !source?.managed && (
            <span className="text-label text-fg-muted">
              有新版 {newer.version} ·{" "}
              {source?.desktop ? "在应用内更新" : "通过原渠道更新"}
            </span>
          )}
          {newer?.status === "preview" && (
            <Badge size="sm" status="warning">
              预发布版
            </Badge>
          )}
          {!newer && item && !bundled && releaseFailed && (
            <span className="text-label text-fg-subtle">查新失败</span>
          )}
          {canInstall && (
            <AgentVersions
              agentId={group.agentId}
              shortcut={{
                label: action,
                version,
              }}
            />
          )}
        </>
      )}
    </span>
  );
}
