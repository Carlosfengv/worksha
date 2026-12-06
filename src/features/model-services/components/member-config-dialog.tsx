import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  Combobox,
  ComboboxContent,
  ComboboxEmpty,
  ComboboxInput,
  ComboboxItem,
  ComboboxList,
} from "@/components/ui/combobox";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Field, FieldGroup, FieldLabel } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { Switch } from "@/components/ui/switch";
import { availableProviderModelIds } from "@/features/providers/catalog";
import type { Provider } from "@/features/providers/types";
import {
  commonCapabilities,
  defaultRoutingPolicy,
  type AccountPool,
  type ModelService,
  type ModelServiceDraft,
} from "../types";
import { AccountPoolPicker } from "./account-pool-picker";

type Member = ModelServiceDraft["models"][number];

export function MemberConfigDialog({
  open,
  onOpenChange,
  member,
  priority,
  isDefault,
  draft,
  providers,
  childrenServices,
  originStoreId,
  locked,
  onUpdate,
  onSetPool,
  onUpdateDraft,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  member: Member | null;
  priority?: number;
  isDefault: boolean;
  draft: ModelServiceDraft;
  providers: Provider[];
  childrenServices: ModelService[];
  originStoreId?: string;
  locked: boolean;
  onUpdate: (change: Partial<Member>) => void;
  onSetPool: (pool?: AccountPool) => void;
  onUpdateDraft: (
    updater: (draft: ModelServiceDraft) => ModelServiceDraft,
  ) => void;
}) {
  if (!member) return null;
  const child = member.child;
  const versions = childrenServices.map((service) => service.versionId);
  const pinned = child?.versionId && !versions.includes(child.versionId);
  const childLabel = (version: string) => {
    const option = childrenServices.find((item) => item.versionId === version);
    if (option) return `${option.name} · 第 ${option.revision} 版`;
    const service = childrenServices.find(
      (item) => item.id === child?.serviceId,
    );
    return `${service?.name ?? "子路由组"} · 已固定的历史版本`;
  };
  const sources = providers.filter((p) => p.configured);
  const source = providers.find((p) => p.id === member.providerId);
  const models = source ? availableProviderModelIds(source) : [];

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent
        size="lg"
        className="flex max-h-[85dvh] flex-col"
        aria-label="编辑服务模型"
      >
        <DialogHeader>
          <DialogTitle className="flex flex-wrap items-center gap-2">
            <span>{member.name || "配置成员模型"}</span>
            {priority && (
              <Badge size="sm" status="neutral">
                优先级 #{priority}
              </Badge>
            )}
            {isDefault && (
              <Badge size="sm" status="info">
                主力
              </Badge>
            )}
          </DialogTitle>
          <DialogDescription>
            调整显示名称、来源模型、能力上限、账号池或单模型限流参数。
          </DialogDescription>
        </DialogHeader>

        <div className="min-h-0 flex-1 space-y-4 overflow-y-auto px-1">
          <FieldGroup className="space-y-3.5">
            {child ? (
              <Field>
                <FieldLabel>子服务版本</FieldLabel>
                <Combobox<string>
                  items={pinned ? [child.versionId, ...versions] : versions}
                  value={child.versionId || null}
                  itemToStringLabel={childLabel}
                  onValueChange={(version) => {
                    const next = childrenServices.find(
                      (item) => item.versionId === version,
                    );
                    if (!next || version === child.versionId) return;
                    onUpdate({
                      name: member.name || next.name,
                      child: {
                        serviceId: next.id,
                        versionId: next.versionId,
                      },
                      capabilities: commonCapabilities(next),
                    });
                  }}
                  disabled={locked}
                >
                  <ComboboxInput
                    aria-label="子服务版本"
                    placeholder="搜索已发布的路由组"
                  />
                  <ComboboxContent>
                    <ComboboxEmpty>没有匹配的已发布路由组</ComboboxEmpty>
                    <ComboboxList>
                      {(version) => (
                        <ComboboxItem key={version} value={version}>
                          {childLabel(version)}
                        </ComboboxItem>
                      )}
                    </ComboboxList>
                  </ComboboxContent>
                </Combobox>
              </Field>
            ) : (
              <div className="grid gap-3.5 md:grid-cols-2">
                <Field>
                  <FieldLabel>Provider 来源</FieldLabel>
                  <Combobox<string>
                    items={sources.map((p) => p.id)}
                    value={member.providerId}
                    onValueChange={(value) => {
                      if (value && value !== member.providerId) {
                        onSetPool();
                        onUpdate({ providerId: value, model: "" });
                      }
                    }}
                    itemToStringLabel={(id) =>
                      sources.find((p) => p.id === id)?.name ?? id
                    }
                    disabled={locked}
                  >
                    <ComboboxInput
                      aria-label="Provider 来源"
                      placeholder="搜索供应商"
                    />
                    <ComboboxContent>
                      <ComboboxEmpty>没有已配置来源</ComboboxEmpty>
                      <ComboboxList>
                        {(id) => (
                          <ComboboxItem key={id} value={id}>
                            {sources.find((p) => p.id === id)?.name ?? id}
                          </ComboboxItem>
                        )}
                      </ComboboxList>
                    </ComboboxContent>
                  </Combobox>
                </Field>
                <Field>
                  <FieldLabel>来源模型</FieldLabel>
                  <Combobox<string>
                    items={models}
                    value={member.model || null}
                    onValueChange={(value) => {
                      if (value)
                        onUpdate({
                          model: value,
                          name: member.name || value,
                        });
                    }}
                    disabled={locked || !source}
                  >
                    <ComboboxInput
                      aria-label="来源模型"
                      placeholder="搜索已启用模型"
                    />
                    <ComboboxContent>
                      <ComboboxEmpty>请先在供应商中启用模型</ComboboxEmpty>
                      <ComboboxList>
                        {(id) => (
                          <ComboboxItem key={id} value={id}>
                            {id}
                          </ComboboxItem>
                        )}
                      </ComboboxList>
                    </ComboboxContent>
                  </Combobox>
                </Field>
              </div>
            )}

            <Field>
              <FieldLabel htmlFor="service-model-name">显示名称</FieldLabel>
              <Input
                id="service-model-name"
                value={member.name}
                disabled={locked}
                maxLength={80}
                placeholder="留空自动使用模型 ID"
                onChange={(e) => onUpdate({ name: e.target.value })}
              />
            </Field>

            {source &&
              (draft.routingPolicy?.enabled ||
                draft.routingPolicy?.accountPools?.some(
                  (p) => p.modelId === member.id,
                )) && (
                <AccountPoolPicker
                  modelId={member.id}
                  providerId={source.id}
                  storeId={originStoreId}
                  pool={draft.routingPolicy?.accountPools?.find(
                    (p) => p.modelId === member.id,
                  )}
                  onChange={onSetPool}
                  disabled={locked}
                />
              )}

            <div className="grid gap-3.5 md:grid-cols-2">
              <Field>
                <FieldLabel htmlFor="service-context">
                  上下文窗口（Token）
                </FieldLabel>
                <Input
                  id="service-context"
                  type="number"
                  min={2048}
                  max={2000000}
                  value={member.capabilities.contextWindow}
                  disabled={locked || !!child}
                  onChange={(e) =>
                    onUpdate({
                      capabilities: {
                        ...member.capabilities,
                        contextWindow: Number(e.target.value),
                      },
                    })
                  }
                />
              </Field>
              <Field>
                <FieldLabel htmlFor="service-output">
                  最大输出（Token）
                </FieldLabel>
                <Input
                  id="service-output"
                  type="number"
                  min={16}
                  max={65536}
                  value={member.capabilities.maxOutputTokens}
                  disabled={locked || !!child}
                  onChange={(e) =>
                    onUpdate({
                      capabilities: {
                        ...member.capabilities,
                        maxOutputTokens: Number(e.target.value),
                      },
                    })
                  }
                />
              </Field>
            </div>

            <Switch
              label="支持标准工具调用"
              checked={member.capabilities.tools}
              disabled={locked || !!child}
              onCheckedChange={(tools) =>
                onUpdate({
                  capabilities: { ...member.capabilities, tools },
                })
              }
            />

            {draft.routingPolicy?.enabled && (
              <div className="space-y-3 rounded-lg border border-border-subtle bg-surface-base p-3">
                <Switch
                  label="参与路由候选"
                  checked={
                    !draft.routingPolicy.disabledModels.includes(member.id)
                  }
                  disabled={locked}
                  onCheckedChange={(enabled) =>
                    onUpdateDraft((d) => {
                      const p = d.routingPolicy ?? defaultRoutingPolicy();
                      return {
                        ...d,
                        routingPolicy: {
                          ...p,
                          disabledModels: enabled
                            ? p.disabledModels.filter((id) => id !== member.id)
                            : [...new Set([...p.disabledModels, member.id])],
                        },
                      };
                    })
                  }
                />
                <div className="grid gap-3 md:grid-cols-2">
                  {(
                    [
                      [
                        "maxConcurrent",
                        child ? "子服务最大并发" : "来源模型最大并发",
                      ],
                      [
                        "requestsPerMinute",
                        child ? "子服务每分钟请求数" : "来源模型每分钟请求数",
                      ],
                    ] as const
                  ).map(([key, label]) => (
                    <Field key={key}>
                      <FieldLabel htmlFor={`limit-${key}`}>{label}</FieldLabel>
                      <Input
                        id={`limit-${key}`}
                        type="number"
                        min={0}
                        max={key === "maxConcurrent" ? 1024 : 1000000}
                        disabled={locked}
                        value={
                          draft.routingPolicy?.limits.find(
                            (l) => l.modelId === member.id,
                          )?.[key] ?? 0
                        }
                        onChange={(e) =>
                          onUpdateDraft((d) => {
                            const p = d.routingPolicy ?? defaultRoutingPolicy();
                            const limit = p.limits.find(
                              (l) => l.modelId === member.id,
                            ) ?? {
                              modelId: member.id,
                              maxConcurrent: 0,
                              requestsPerMinute: 0,
                            };
                            return {
                              ...d,
                              routingPolicy: {
                                ...p,
                                limits: [
                                  ...p.limits.filter(
                                    (l) => l.modelId !== member.id,
                                  ),
                                  {
                                    ...limit,
                                    [key]: Number(e.target.value),
                                  },
                                ],
                              },
                            };
                          })
                        }
                      />
                    </Field>
                  ))}
                </div>
              </div>
            )}

            {source &&
              /^https:\/\/api\.deepseek\.com(?:\/|$)/.test(source.endpoint) && (
                <Button
                  variant="tertiary"
                  size="sm"
                  disabled={locked}
                  onClick={() =>
                    onUpdate({
                      capabilities: {
                        ...member.capabilities,
                        contextWindow: 1000000,
                      },
                    })
                  }
                >
                  使用 DeepSeek 官方 1M 上下文参考
                </Button>
              )}

            {source?.vendor === "minimax-plan" &&
              ["MiniMax-M3.1-Flash", "MiniMax-M3.1-Flash-Preview"].includes(
                member.model,
              ) && (
                <p className="text-label text-fg-muted">
                  Flash 内置推理占用输出预算。
                </p>
              )}
          </FieldGroup>
        </div>

        <DialogFooter>
          <Button onClick={() => onOpenChange(false)}>完成</Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
