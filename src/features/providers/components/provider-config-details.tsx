import {
  DetailList,
  DetailListItem,
  DetailListLabel,
  DetailListValue,
} from "@/components/ui/detail-list";
import type {
  NativeConfig,
  ProviderTransaction,
} from "@/features/providers/types";

export const stateName: Record<string, string> = {
  pending: "待重启后生效",
  applying: "正在确认写入",
  applied: "已写入配置 · 下次启动使用",
  cancelled: "已撤销",
  conflict: "配置冲突",
};

export function ConfigCleanupNotice({
  transaction,
}: {
  transaction: ProviderTransaction;
}) {
  const count = transaction.removedProviderGroups;
  if (!count || transaction.state !== "pending") return null;
  return (
    <p className="text-label text-fg-muted">
      应用时会移除 {count} 个旧的 Worksha
      模型分组。使用这些分组的会话续聊时可能需要重新选择模型。
    </p>
  );
}

export function ConfigDetails({ config }: { config: NativeConfig }) {
  return (
    <DetailList>
      <DetailListItem>
        <DetailListLabel>配置文件</DetailListLabel>
        <DetailListValue className="break-all">{config.path}</DetailListValue>
      </DetailListItem>
      <DetailListItem>
        <DetailListLabel>连接方式</DetailListLabel>
        <DetailListValue>
          {config.mode === "native" ? "官方原生登录" : config.providerName}
        </DetailListValue>
      </DetailListItem>
      <DetailListItem>
        <DetailListLabel>端点</DetailListLabel>
        <DetailListValue className="break-all">
          {config.endpoint ?? "使用 Agent 默认端点"}
        </DetailListValue>
      </DetailListItem>
      <DetailListItem>
        <DetailListLabel>模型</DetailListLabel>
        <DetailListValue>{config.model ?? "由 Agent 管理"}</DetailListValue>
      </DetailListItem>
      <DetailListItem>
        <DetailListLabel>鉴权</DetailListLabel>
        <DetailListValue>{config.credential}</DetailListValue>
      </DetailListItem>
    </DetailList>
  );
}
