import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { useIcon } from "@/lib/icon-context";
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
  InfoItemGroup,
  InfoItemLeading,
  InfoItemTitle,
  InfoItemTrailing,
} from "@/components/ui/info-item";
import type { Provider, ProviderUsage } from "@/features/providers/types";
import { EntityMark } from "@/shared/ui/entity-mark";
import { useMemo } from "react";
import { buildAvailableModelsInventory } from "../model-centric-inventory";

export function AvailableModelsStrip({
  providers,
  usage,
  onOpenModels,
  onConfigureProviders,
  limit = 6,
}: {
  providers: readonly Provider[];
  usage?: ProviderUsage | null;
  onOpenModels: () => void;
  onConfigureProviders: () => void;
  limit?: number;
}) {
  const Arrow = useIcon("arrow-right");
  const groups = useMemo(
    () => buildAvailableModelsInventory({ providers, usage }),
    [providers, usage],
  );

  return (
    <section className="space-y-3" aria-labelledby="available-models-heading">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex items-baseline gap-2.5">
          <h3
            id="available-models-heading"
            className="text-body font-semibold text-fg-default"
          >
            当前可用模型
          </h3>
          <span className="text-label text-fg-subtle">
            {groups.length > 0
              ? `${groups.length} 款已配置模型`
              : "尚未配置可用模型通道"}
          </span>
        </div>
        <Button
          variant="ghost"
          size="xs"
          trailingIcon={Arrow}
          onClick={onOpenModels}
        >
          完整模型目录与探针配置
        </Button>
      </div>

      {groups.length === 0 ? (
        <Empty
          reason="no-data"
          density="compact"
          scope="inline"
          className="rounded-xl border border-border bg-surface-base"
        >
          <EmptyHeader>
            <EmptyTitle>暂未发现已配置的可用模型</EmptyTitle>
            <EmptyDescription>
              添加供应商后，可按模型查看已配置的渠道。
            </EmptyDescription>
          </EmptyHeader>
          <EmptyActions>
            <Button
              variant="secondary"
              size="sm"
              onClick={onConfigureProviders}
            >
              前往配置供应商
            </Button>
          </EmptyActions>
        </Empty>
      ) : (
        <div className="grid grid-cols-1 gap-2.5 @xl:grid-cols-2 @4xl:grid-cols-3">
          {groups.slice(0, limit).map((group) => (
            <div
              key={group.model}
              className="flex min-w-0 flex-col gap-2 rounded-xl border border-border bg-surface-raised p-2.5 shadow-xs"
            >
              <InfoItem className="px-1 py-0.5">
                <InfoItemLeading className="size-8 rounded-lg border border-border-subtle bg-surface-raised">
                  <EntityMark kind="model" name={group.model} size={16} />
                </InfoItemLeading>
                <InfoItemContent>
                  <InfoItemTitle
                    className="truncate font-mono"
                    title={group.model}
                  >
                    {group.model}
                  </InfoItemTitle>
                </InfoItemContent>
                <InfoItemTrailing>
                  <Badge variant="solid" status="neutral" size="sm">
                    {group.channels.length} 渠道
                  </Badge>
                </InfoItemTrailing>
              </InfoItem>

              <InfoItemGroup className="bg-surface-base">
                {group.channels.slice(0, 3).map((ch) => (
                  <InfoItem
                    key={ch.id}
                    layout="inline"
                    className="px-2.5 py-1.5"
                  >
                    <InfoItemLeading className="size-5 rounded-md bg-transparent">
                      <EntityMark
                        kind="vendor"
                        name={ch.vendorName}
                        size={13}
                      />
                    </InfoItemLeading>
                    <InfoItemContent>
                      <InfoItemTitle className="truncate text-label font-normal text-fg-muted">
                        {ch.vendorName}
                      </InfoItemTitle>
                    </InfoItemContent>
                    <InfoItemTrailing>
                      <span className="font-mono text-label text-fg-muted tabular-nums">
                        {ch.ttftP95Ms != null
                          ? `${Math.round(ch.ttftP95Ms)} ms`
                          : "暂无实测"}
                      </span>
                    </InfoItemTrailing>
                  </InfoItem>
                ))}
              </InfoItemGroup>
            </div>
          ))}
        </div>
      )}
    </section>
  );
}
