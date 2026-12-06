import type { ServiceReceipt } from "../operation-receipt";
import { modelServicesApi } from "../api";
import {
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type RefObject,
} from "react";
import type { ColumnDef } from "@tanstack/react-table";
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
import { DataTable, useDataTable } from "@/shared/ui/data-table";
import { Field, FieldGroup, FieldLabel } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
} from "@/components/ui/select";
import { Switch } from "@/components/ui/switch";
import { availableProviderModelIds } from "@/features/providers/catalog";
import type { Provider } from "@/features/providers/types";
import { EntityMark } from "@/shared/ui/entity-mark";
import { useServiceWrite } from "../hooks/use-service-write";
import { ServiceWriteFeedback } from "./service-write-feedback";
import {
  commonCapabilities,
  defaultCapabilities,
  defaultRoutingPolicy,
  serviceDraft,
  type AccountPool,
  type ModelService,
  type ModelServiceDraft,
} from "../types";
import { RoutingPolicySettings } from "./routing-policy-settings";
import { classifierReady } from "./intent-classifier-settings";
import { routeRuleReady } from "./route-rules-editor";
import { verifyServiceModels } from "../verification";
import { AccountPoolPicker } from "./account-pool-picker";
import { PublicationReview } from "./publication-review";

type Member = ModelServiceDraft["models"][number];
const orderedIds = (d: ModelServiceDraft): string[] =>
  [
    ...new Set([
      d.defaultModelId,
      ...(d.routingPolicy?.order ?? []),
      ...d.models.map((m) => m.id),
    ]),
  ].filter((id) => d.models.some((m) => m.id === id));

const normalize = (d: ModelServiceDraft): ModelServiceDraft => ({
  ...d,
  routingPolicy: {
    ...(d.routingPolicy ?? defaultRoutingPolicy()),
    order: orderedIds(d),
    disabledModels: (d.routingPolicy?.disabledModels ?? []).filter((id) =>
      d.models.some((m) => m.id === id),
    ),
    limits: (d.routingPolicy?.limits ?? []).filter((l) =>
      d.models.some((m) => m.id === l.modelId),
    ),
    ...(d.routingPolicy?.accountPools?.length
      ? {
          accountPools: d.routingPolicy.accountPools.filter((p) =>
            d.models.some((m) => m.id === p.modelId),
          ),
        }
      : {}),
  },
});

type MemberRow = Member & {
  priority: number;
  routeEnabled: boolean;
  canUp: boolean;
  canDown: boolean;
  move: (delta: number) => void;
  isDefault: boolean;
  disabled: boolean;
  edit: () => void;
  remove: () => void;
};

const memberColumns: ColumnDef<MemberRow>[] = [
  {
    id: "priority",
    header: "优先级",
    cell: ({ row }) => (
      <div className="flex flex-wrap items-center gap-1 text-label">
        <span className="font-mono font-medium text-fg-muted tabular-nums">
          #{row.original.priority}
          {row.original.routeEnabled ? "" : " · 停用"}
        </span>
        <Button
          variant="tertiary"
          size="xs"
          disabled={row.original.disabled || !row.original.canUp}
          onClick={() => row.original.move(-1)}
          aria-label={`提高 ${row.original.name || "未命名模型"} 优先级`}
        >
          上移
        </Button>
        <Button
          variant="tertiary"
          size="xs"
          disabled={row.original.disabled || !row.original.canDown}
          onClick={() => row.original.move(1)}
          aria-label={`降低 ${row.original.name || "未命名模型"} 优先级`}
        >
          下移
        </Button>
      </div>
    ),
  },
  {
    id: "name",
    header: "模型",
    cell: ({ row }) => (
      <div className="flex items-center gap-1.5">
        <EntityMark
          kind="model"
          name={row.original.model || row.original.name}
          size={14}
        />
        <Button
          variant="link"
          size="sm"
          className="h-auto px-0"
          disabled={row.original.disabled}
          onClick={row.original.edit}
        >
          {row.original.name || "未命名模型"}
          {row.original.isDefault ? " · 默认" : ""}
        </Button>
      </div>
    ),
  },
  {
    id: "source",
    header: "来源",
    cell: ({ row }) => (
      <span className="block max-w-44 break-words font-mono text-label text-fg-muted">
        {row.original.child ? "子服务" : row.original.model || "待选择"}
      </span>
    ),
  },
  {
    id: "actions",
    header: "操作",
    cell: ({ row }) => (
      <Button
        variant="tertiary"
        size="xs"
        disabled={row.original.disabled}
        onClick={row.original.remove}
      >
        移除<span className="sr-only"> {row.original.name}</span>
      </Button>
    ),
  },
];

export interface ServiceEditorDraftState {
  tabId: string;
  storeId: string | undefined;
  baseline: ModelServiceDraft;
  draft: ModelServiceDraft;
  selectedModelId: string;
}

export function ServiceEditor({
  service,
  providers,
  services,
  onConfigureProvider,
  originStoreId,
  onClose,
  onSaved,
  onDirtyChange,
  initialDraft,
  tabId,
  draftState,
}: {
  service: ModelService | null;
  initialDraft?: ModelServiceDraft;
  tabId: string;
  draftState: RefObject<ServiceEditorDraftState | null>;
  providers: Provider[];
  services: ModelService[];
  onConfigureProvider?: () => void;
  originStoreId: string | undefined;
  onClose: () => void;
  onSaved: (receipt: ServiceReceipt) => void;
  onDirtyChange: (dirty: boolean) => void;
}) {
  const [initial] = useState(() => {
    const remembered = draftState.current;
    if (remembered?.tabId === tabId) return remembered;
    const baseline =
      initialDraft ??
      (service
        ? serviceDraft(service)
        : {
            id: crypto.randomUUID(),
            revision: 0,
            name: "",
            defaultModelId: "",
            models: [],
            routingPolicy: defaultRoutingPolicy(),
          });
    return {
      tabId,
      storeId: originStoreId,
      baseline,
      draft: baseline,
      selectedModelId: baseline.models[0]?.id ?? "",
    };
  });
  const origin = initial.storeId;
  const [draft, setDraft] = useState(initial.draft);
  const [selected, setSelected] = useState(initial.selectedModelId);
  const baseline = useRef(initial.baseline);
  const dirty = JSON.stringify(draft) !== JSON.stringify(baseline.current);

  useLayoutEffect(() => {
    draftState.current = dirty
      ? {
          tabId,
          storeId: origin,
          baseline: baseline.current,
          draft,
          selectedModelId: selected,
        }
      : null;
  }, [dirty, draft, draftState, origin, selected, tabId]);
  useEffect(() => onDirtyChange(dirty), [dirty, onDirtyChange]);

  const operation = useServiceWrite((receipt) => {
    if (receipt.service) {
      const published = serviceDraft(receipt.service);
      baseline.current = published;
      setDraft(published);
    }
    onDirtyChange(false);
    onSaved(receipt);
  });
  const { busy, progress } = operation;
  const locked = busy || operation.uncertain;
  const member = draft.models.find((m) => m.id === selected);
  const children = services.filter((child) => child.id !== draft.id);
  const child = member?.child;
  const versions = children.map((service) => service.versionId);
  const pinned = child?.versionId && !versions.includes(child.versionId);
  const childLabel = (version: string) => {
    const option = children.find((item) => item.versionId === version);
    if (option) return `${option.name} · 第 ${option.revision} 版`;
    const service = children.find((item) => item.id === child?.serviceId);
    return `${service?.name ?? "子服务"} · 已固定的历史版本`;
  };
  const source = providers.find((p) => p.id === member?.providerId);
  const sources = providers.filter((p) => p.configured);
  const firstSource = sources.find(
    (provider) => availableProviderModelIds(provider).length > 0,
  );
  const models = source ? availableProviderModelIds(source) : [];
  const setPool = (pool?: AccountPool) =>
    setDraft((d) => {
      const policy = d.routingPolicy ?? defaultRoutingPolicy();
      return {
        ...d,
        routingPolicy: {
          ...policy,
          accountPools: [
            ...(policy.accountPools ?? []).filter(
              (p) => p.modelId !== selected,
            ),
            ...(pool ? [pool] : []),
          ],
        },
      };
    });
  const update = (change: Partial<Member>) =>
    setDraft((d) => ({
      ...d,
      models: d.models.map((m) =>
        m.id === selected ? { ...m, ...change } : m,
      ),
    }));
  const rows = useMemo(
    () =>
      orderedIds(draft).map((id, index) => {
        const m = draft.models.find((m) => m.id === id)!;
        return {
          ...m,
          isDefault: m.id === draft.defaultModelId,
          priority: index + 1,
          routeEnabled: !draft.routingPolicy?.disabledModels.includes(m.id),
          canUp: index > 0,
          canDown: index < draft.models.length - 1,
          move: (delta: number) =>
            setDraft((d) => {
              const order = orderedIds(d);
              const other = index + delta;
              [order[index], order[other]] = [order[other], order[index]];
              return {
                ...d,
                defaultModelId: order[0],
                routingPolicy: {
                  ...(d.routingPolicy ?? defaultRoutingPolicy()),
                  order,
                },
              };
            }),
          disabled: locked,
          edit: () => setSelected(m.id),
          remove: () =>
            setDraft((d) =>
              normalize({
                ...d,
                defaultModelId:
                  d.defaultModelId === m.id
                    ? (d.models.find((other) => other.id !== m.id)?.id ?? "")
                    : d.defaultModelId,
                models: d.models.filter((other) => other.id !== m.id),
              }),
            ),
        };
      }),
    [draft, locked],
  );
  const { table } = useDataTable({
    data: rows,
    columns: memberColumns,
    getRowId: (m) => m.id,
    manualPagination: true,
    enableSorting: false,
    enableHiding: false,
    enableRowSelection: false,
  });
  const add = (nested = false) => {
    const provider = firstSource;
    const id = crypto.randomUUID();
    setDraft((d) => ({
      ...d,
      defaultModelId: d.defaultModelId || id,
      routingPolicy: nested
        ? { ...(d.routingPolicy ?? defaultRoutingPolicy()), enabled: true }
        : d.routingPolicy,
      models: [
        ...d.models,
        {
          id,
          name: "",
          providerId: nested ? "" : (provider?.id ?? ""),
          model: "",
          ...(nested ? { child: { serviceId: "", versionId: "" } } : {}),
          capabilities: defaultCapabilities(),
        },
      ],
    }));
    setSelected(id);
  };
  const policy = draft.routingPolicy ?? defaultRoutingPolicy();
  const validPolicy =
    (policy.enabled || !draft.models.some((m) => m.child)) &&
    Number.isInteger(policy.maxAttempts) &&
    policy.maxAttempts >= 1 &&
    policy.maxAttempts <= 5 &&
    Number.isInteger(policy.deadlineSeconds) &&
    policy.deadlineSeconds >= 5 &&
    policy.deadlineSeconds <= 300 &&
    Number.isInteger(policy.cooldownSeconds) &&
    policy.cooldownSeconds >= 1 &&
    policy.cooldownSeconds <= 3600 &&
    policy.disabledModels.length < draft.models.length &&
    (policy.rules ?? []).every((rule) => routeRuleReady(rule, draft.models)) &&
    classifierReady(policy, draft.models) &&
    (policy.accountPools ?? []).every((pool) =>
      Object.values(pool.weights ?? {}).every(
        (weight) => Number.isInteger(weight) && weight >= 1 && weight <= 1000,
      ),
    ) &&
    policy.limits.every(
      (l) =>
        Number.isInteger(l.maxConcurrent) &&
        l.maxConcurrent >= 0 &&
        l.maxConcurrent <= 1024 &&
        Number.isInteger(l.requestsPerMinute) &&
        l.requestsPerMinute >= 0 &&
        l.requestsPerMinute <= 1000000,
    );
  const valid =
    validPolicy &&
    draft.name.trim() &&
    draft.models.length &&
    draft.models.every(
      (m) =>
        m.name.trim() &&
        (m.child
          ? m.child.serviceId && m.child.versionId
          : m.providerId && m.model) &&
        Number.isInteger(m.capabilities.contextWindow) &&
        Number.isInteger(m.capabilities.maxOutputTokens) &&
        m.capabilities.maxOutputTokens < m.capabilities.contextWindow,
    );
  const save = async () => {
    if (locked || !valid) return;
    const publication = normalize(draft);
    await operation.start(
      { kind: "save", draft: publication },
      origin,
      (progress, isCurrent, storeId) =>
        verifyServiceModels(
          publication,
          providers,
          progress,
          (providerId, expectedRevision, model, upstreamAccount) =>
            modelServicesApi.verifyMember({
              storeId,
              providerId,
              expectedRevision,
              model,
              upstreamAccount,
            }),
          service,
          isCurrent,
        ),
    );
  };

  const memberPriority = rows.find((r) => r.id === member?.id)?.priority;
  const hasAdvancedPolicy = Boolean(
    draft.routingPolicy?.enabled ||
    draft.routingPolicy?.rules?.length ||
    draft.routingPolicy?.accountPools?.length ||
    draft.routingPolicy?.intentClassifier?.modelId ||
    draft.models.some((item) => item.child),
  );
  const [memberAdvancedOpen, setMemberAdvancedOpen] = useState(
    Boolean(service),
  );
  const [policyAdvancedOpen, setPolicyAdvancedOpen] =
    useState(hasAdvancedPolicy);

  return (
    <section className="max-w-4xl space-y-4" aria-label="模型服务编辑器">
      <div className="space-y-4 rounded-xl border border-border bg-surface-floating p-4 shadow-xs">
        <ServiceWriteFeedback operation={operation} />
        <FieldGroup className="grid gap-4 md:grid-cols-2">
          <Field>
            <FieldLabel htmlFor="service-name">服务名称</FieldLabel>
            <Input
              id="service-name"
              placeholder="例如：日常编码主力路由"
              value={draft.name}
              maxLength={80}
              disabled={locked}
              onChange={(e) =>
                setDraft((d) => ({ ...d, name: e.target.value }))
              }
            />
          </Field>
          {draft.models.length > 0 && (
            <Field>
              <FieldLabel>服务默认模型</FieldLabel>
              <Select
                value={draft.defaultModelId}
                onValueChange={(value) => {
                  if (value)
                    setDraft((d) => normalize({ ...d, defaultModelId: value }));
                }}
                disabled={locked}
              >
                <SelectTrigger
                  aria-label="服务默认模型"
                  placeholder="选择默认模型"
                />
                <SelectContent>
                  {draft.models.map((m) => (
                    <SelectItem key={m.id} value={m.id}>
                      {m.name || "未命名模型"}
                    </SelectItem>
                  ))}
                </SelectContent>
              </Select>
            </Field>
          )}
        </FieldGroup>
      </div>

      <section
        className="min-w-0 space-y-4 rounded-xl border border-border bg-surface-floating p-4 shadow-xs"
        aria-label="候选链"
      >
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="flex items-center gap-2">
            <h3 className="text-body font-semibold text-fg-default">
              候选模型链
            </h3>
            <Badge size="sm">{draft.models.length} 个成员</Badge>
          </div>
          <div className="flex flex-wrap gap-2">
            <Button
              variant="secondary"
              size="sm"
              disabled={locked || draft.models.length >= 32 || !firstSource}
              onClick={() => add()}
            >
              添加模型
            </Button>
            {children.length > 0 && (
              <Button
                variant="tertiary"
                size="sm"
                disabled={locked || draft.models.length >= 32}
                onClick={() => add(true)}
              >
                添加子服务
              </Button>
            )}
          </div>
        </div>

        {!firstSource && !children.length && (
          <div className="flex flex-wrap items-center gap-2">
            <p className="text-body text-fg-muted">
              请先添加供应商并启用模型。
            </p>
            {onConfigureProvider && (
              <Button
                variant="secondary"
                size="sm"
                disabled={locked}
                onClick={onConfigureProvider}
              >
                添加供应商
              </Button>
            )}
          </div>
        )}

        <DataTable
          table={table}
          showPagination={false}
          aria-label="模型服务成员"
          role="region"
          emptyMessage="点击「添加模型」加入候选链。"
          onRowActivate={(row) => {
            if (!busy) setSelected(row.original.id);
          }}
          activeRowId={selected}
        />

        {member && (
          <section
            className="space-y-3.5 rounded-xl border border-border-subtle bg-surface-base p-4"
            aria-label="编辑服务模型"
          >
            <div className="flex flex-wrap items-center justify-between gap-2 border-b border-border-subtle pb-2">
              <span className="text-label font-semibold text-fg-default">
                {member.name || "新建成员"}
                {memberPriority ? ` · 优先级 #${memberPriority}` : ""}
              </span>
              {member.id === draft.defaultModelId && (
                <Badge size="sm" status="info">
                  默认首选
                </Badge>
              )}
            </div>

            <FieldGroup className="space-y-3.5">
              {child ? (
                <Field>
                  <FieldLabel>子服务版本</FieldLabel>
                  <Combobox<string>
                    items={pinned ? [child.versionId, ...versions] : versions}
                    value={child.versionId || null}
                    itemToStringLabel={childLabel}
                    onValueChange={(version) => {
                      const next = children.find(
                        (item) => item.versionId === version,
                      );
                      if (!next || version === child.versionId) return;
                      update({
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
                      placeholder="搜索已发布的服务"
                    />
                    <ComboboxContent>
                      <ComboboxEmpty>没有匹配的已发布服务</ComboboxEmpty>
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
                          setPool();
                          update({ providerId: value, model: "" });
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
                          update({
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

              <details
                className="rounded-lg border border-border-subtle px-3 py-2"
                open={memberAdvancedOpen || Boolean(child)}
                onToggle={(event) =>
                  setMemberAdvancedOpen(event.currentTarget.open)
                }
              >
                <summary className="cursor-pointer text-label font-medium text-fg-muted">
                  别名、能力参数与限流（默认自动沿用模型名）
                </summary>
                <div className="mt-3 space-y-3.5">
                  <Field>
                    <FieldLabel htmlFor="service-model-name">
                      显示名称
                    </FieldLabel>
                    <Input
                      id="service-model-name"
                      value={member.name}
                      disabled={locked}
                      maxLength={80}
                      placeholder="留空自动使用模型 ID"
                      onChange={(e) => update({ name: e.target.value })}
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
                        storeId={origin}
                        pool={draft.routingPolicy?.accountPools?.find(
                          (p) => p.modelId === member.id,
                        )}
                        onChange={setPool}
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
                          update({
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
                          update({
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
                      update({
                        capabilities: { ...member.capabilities, tools },
                      })
                    }
                  />

                  {draft.routingPolicy?.enabled && (
                    <div className="space-y-3 rounded-lg border border-border-subtle bg-surface-floating p-3">
                      <Switch
                        label="参与路由候选"
                        checked={
                          !draft.routingPolicy.disabledModels.includes(
                            member.id,
                          )
                        }
                        disabled={locked}
                        onCheckedChange={(enabled) =>
                          setDraft((d) => {
                            const p = d.routingPolicy ?? defaultRoutingPolicy();
                            return {
                              ...d,
                              routingPolicy: {
                                ...p,
                                disabledModels: enabled
                                  ? p.disabledModels.filter(
                                      (id) => id !== member.id,
                                    )
                                  : [
                                      ...new Set([
                                        ...p.disabledModels,
                                        member.id,
                                      ]),
                                    ],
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
                              child
                                ? "子服务每分钟请求数"
                                : "来源模型每分钟请求数",
                            ],
                          ] as const
                        ).map(([key, label]) => (
                          <Field key={key}>
                            <FieldLabel htmlFor={`limit-${key}`}>
                              {label}
                            </FieldLabel>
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
                                setDraft((d) => {
                                  const p =
                                    d.routingPolicy ?? defaultRoutingPolicy();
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
                    /^https:\/\/api\.deepseek\.com(?:\/|$)/.test(
                      source.endpoint,
                    ) && (
                      <Button
                        variant="tertiary"
                        size="sm"
                        disabled={locked}
                        onClick={() =>
                          update({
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
                    [
                      "MiniMax-M3.1-Flash",
                      "MiniMax-M3.1-Flash-Preview",
                    ].includes(member.model) && (
                      <p className="text-label text-fg-muted">
                        Flash 内置推理占用输出预算。
                      </p>
                    )}
                </div>
              </details>
            </FieldGroup>
          </section>
        )}
      </section>

      <details
        className="rounded-xl border border-border bg-surface-floating p-4 shadow-xs"
        open={policyAdvancedOpen || hasAdvancedPolicy}
        onToggle={(event) => setPolicyAdvancedOpen(event.currentTarget.open)}
      >
        <summary className="cursor-pointer text-body font-medium text-fg-default">
          高级路由策略与发布预览
        </summary>
        <section className="mt-4 min-w-0 space-y-4" aria-label="服务与路由">
          <RoutingPolicySettings
            value={draft.routingPolicy}
            models={draft.models}
            storeId={origin}
            disabled={locked}
            onChange={(routingPolicy) =>
              setDraft((d) => ({ ...d, routingPolicy }))
            }
          />
          <div className="border-t border-border-subtle pt-4">
            <PublicationReview
              draft={normalize(draft)}
              storeId={origin}
              disabled={locked}
            />
          </div>
        </section>
      </details>

      <div className="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-border bg-surface-floating px-4 py-3 shadow-xs">
        <p className="text-label text-fg-muted" role="status">
          {progress || ""}
        </p>
        <div className="flex flex-wrap items-center gap-2">
          <Button variant="tertiary" disabled={busy} onClick={onClose}>
            取消
          </Button>
          <Button
            loading={busy}
            disabled={!valid || locked}
            onClick={() => void save()}
          >
            发布新版本 rev#{draft.revision + 1}
          </Button>
        </div>
      </div>
    </section>
  );
}
