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
import { DataTable, useDataTable } from "@/shared/ui/data-table";
import { Field, FieldGroup, FieldLabel } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { Switch } from "@/components/ui/switch";
import { availableProviderModelIds } from "@/features/providers/catalog";
import type { Provider } from "@/features/providers/types";
import { EntityMark } from "@/shared/ui/entity-mark";
import { useServiceWrite } from "../hooks/use-service-write";
import { ServiceWriteFeedback } from "./service-write-feedback";
import {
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
import { MemberConfigDialog } from "./member-config-dialog";
import {
  ModelPickerDialog,
  type SelectedServiceModel,
} from "./model-picker-dialog";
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
  providerLabel: string;
  routeEnabled: boolean;
  fallbackActive: boolean;
  canUp: boolean;
  canDown: boolean;
  move: (delta: number) => void;
  makePrimary: () => void;
  isDefault: boolean;
  disabled: boolean;
  configure: () => void;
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
        </span>
        <Badge
          size="sm"
          status={
            !row.original.routeEnabled
              ? "neutral"
              : row.original.isDefault
                ? "info"
                : "neutral"
          }
        >
          {!row.original.routeEnabled
            ? "停用"
            : row.original.isDefault
              ? "主力"
              : row.original.fallbackActive
                ? "备用"
                : "候选"}
        </Badge>
        {!row.original.isDefault && (
          <Button
            variant="tertiary"
            size="xs"
            disabled={row.original.disabled}
            onClick={(event) => {
              event.stopPropagation();
              row.original.makePrimary();
            }}
          >
            设为主力
          </Button>
        )}
        <Button
          variant="tertiary"
          size="xs"
          disabled={row.original.disabled || !row.original.canUp}
          onClick={(event) => {
            event.stopPropagation();
            row.original.move(-1);
          }}
          aria-label={`提高 ${row.original.name || "未命名模型"} 优先级`}
        >
          上移
        </Button>
        <Button
          variant="tertiary"
          size="xs"
          disabled={row.original.disabled || !row.original.canDown}
          onClick={(event) => {
            event.stopPropagation();
            row.original.move(1);
          }}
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
    cell: ({ row }) => {
      const displayName = row.original.name || row.original.model || "待选择";
      const showId =
        !row.original.child &&
        row.original.model &&
        row.original.model !== displayName;
      return (
        <div className="min-w-0 space-y-0.5">
          <div className="flex min-w-0 items-center gap-1.5">
            <EntityMark
              kind="model"
              name={row.original.model || row.original.name}
              size={14}
            />
            <span className="truncate font-medium text-fg-default">
              {displayName}
            </span>
            {showId && (
              <span className="truncate font-mono text-label text-fg-subtle">
                {row.original.model}
              </span>
            )}
          </div>
          <p className="truncate text-label text-fg-subtle tabular-nums">
            上下文{" "}
            {row.original.capabilities.contextWindow.toLocaleString("zh-CN")}{" "}
            tokens · 输出{" "}
            {row.original.capabilities.maxOutputTokens.toLocaleString("zh-CN")}{" "}
            tokens
          </p>
        </div>
      );
    },
  },
  {
    id: "source",
    header: "供应商",
    cell: ({ row }) => (
      <span className="block max-w-44 truncate text-label text-fg-muted">
        {row.original.providerLabel}
      </span>
    ),
  },
  {
    id: "actions",
    header: "操作",
    cell: ({ row }) => (
      <div className="flex items-center gap-1">
        <Button
          variant="tertiary"
          size="xs"
          disabled={row.original.disabled}
          onClick={(event) => {
            event.stopPropagation();
            row.original.configure();
          }}
        >
          配置<span className="sr-only"> {row.original.name}</span>
        </Button>
        <Button
          variant="tertiary"
          size="xs"
          disabled={row.original.disabled}
          onClick={(event) => {
            event.stopPropagation();
            row.original.remove();
          }}
        >
          移除<span className="sr-only"> {row.original.name}</span>
        </Button>
      </div>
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
  const [pickerOpen, setPickerOpen] = useState(false);
  const [configOpen, setConfigOpen] = useState(false);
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
  const member = draft.models.find((m) => m.id === selected) ?? null;
  const children = services.filter((child) => child.id !== draft.id);
  const sources = providers.filter((p) => p.configured);
  const firstSource = sources.find(
    (provider) => availableProviderModelIds(provider).length > 0,
  );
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
  const policy = draft.routingPolicy ?? defaultRoutingPolicy();
  const fallbackLocked =
    locked ||
    Boolean(policy.accountPools?.length) ||
    draft.models.some((m) => m.child);

  const rows = useMemo(
    () =>
      orderedIds(draft).map((id, index) => {
        const m = draft.models.find((item) => item.id === id)!;
        const providerName = m.child
          ? "子路由组"
          : (providers.find((p) => p.id === m.providerId)?.name ?? "待选择");
        return {
          ...m,
          providerLabel: providerName,
          isDefault: m.id === draft.defaultModelId,
          priority: index + 1,
          routeEnabled: !draft.routingPolicy?.disabledModels.includes(m.id),
          fallbackActive: Boolean(
            draft.routingPolicy?.enabled && draft.models.length > 1,
          ),
          canUp: index > 0,
          canDown: index < draft.models.length - 1,
          makePrimary: () =>
            setDraft((d) => {
              const order = [m.id, ...orderedIds(d).filter((x) => x !== m.id)];
              return normalize({
                ...d,
                defaultModelId: m.id,
                routingPolicy: {
                  ...(d.routingPolicy ?? defaultRoutingPolicy()),
                  order,
                },
              });
            }),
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
          configure: () => {
            setSelected(m.id);
            setConfigOpen(true);
          },
          remove: () => {
            setDraft((d) =>
              normalize({
                ...d,
                defaultModelId:
                  d.defaultModelId === m.id
                    ? (d.models.find((other) => other.id !== m.id)?.id ?? "")
                    : d.defaultModelId,
                models: d.models.filter((other) => other.id !== m.id),
              }),
            );
            if (selected === m.id) setConfigOpen(false);
          },
        };
      }),
    [draft, locked, providers, selected],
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
  const addModels = (items: SelectedServiceModel[]) => {
    if (items.length === 0) return;
    const entries = items.map((item) => ({
      id: crypto.randomUUID(),
      name: item.model,
      providerId: item.providerId,
      model: item.model,
      capabilities: defaultCapabilities(),
    }));
    setDraft((d) => {
      const nextModels = [...d.models, ...entries];
      const basePolicy = d.routingPolicy ?? defaultRoutingPolicy();
      const autoEnableFallback =
        d.models.length <= 1 && nextModels.length >= 2 && !basePolicy.enabled;
      return normalize({
        ...d,
        defaultModelId: d.defaultModelId || entries[0].id,
        routingPolicy: autoEnableFallback
          ? { ...basePolicy, enabled: true }
          : basePolicy,
        models: nextModels,
      });
    });
    setSelected(entries[entries.length - 1].id);
  };
  const addChild = () => {
    const id = crypto.randomUUID();
    setDraft((d) => ({
      ...d,
      defaultModelId: d.defaultModelId || id,
      routingPolicy: {
        ...(d.routingPolicy ?? defaultRoutingPolicy()),
        enabled: true,
      },
      models: [
        ...d.models,
        {
          id,
          name: "",
          providerId: "",
          model: "",
          child: { serviceId: "", versionId: "" },
          capabilities: defaultCapabilities(),
        },
      ],
    }));
    setSelected(id);
    setConfigOpen(true);
  };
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
  const hasAdvancedRules = Boolean(
    draft.routingPolicy?.rules?.length ||
    draft.routingPolicy?.accountPools?.length ||
    draft.routingPolicy?.intentClassifier?.modelId ||
    draft.models.some((item) => item.child),
  );
  const [policyAdvancedOpen, setPolicyAdvancedOpen] =
    useState(hasAdvancedRules);

  return (
    <section className="max-w-4xl space-y-4" aria-label="模型服务编辑器">
      <div className="space-y-4 rounded-xl border border-border bg-surface-floating p-4 shadow-xs">
        <ServiceWriteFeedback operation={operation} />
        <FieldGroup>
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
        </FieldGroup>
      </div>

      <section
        className="min-w-0 space-y-3.5 rounded-xl border border-border bg-surface-floating p-4 shadow-xs"
        aria-label="候选链"
      >
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="flex items-center gap-2">
            <h3 className="text-body font-semibold text-fg-default">
              候选模型链
            </h3>
            <Badge size="sm">{draft.models.length} 个模型</Badge>
          </div>
          <div className="flex flex-wrap gap-2">
            <Button
              variant="secondary"
              size="sm"
              disabled={locked || draft.models.length >= 32 || !firstSource}
              onClick={() => setPickerOpen(true)}
            >
              添加模型
            </Button>
            {children.length > 0 && (
              <Button
                variant="tertiary"
                size="sm"
                disabled={locked || draft.models.length >= 32}
                onClick={addChild}
              >
                添加子服务
              </Button>
            )}
          </div>
        </div>

        {draft.models.length >= 2 && (
          <div className="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-border-subtle bg-surface-base px-3 py-2">
            <Switch
              label="主力异常时自动切换下一候选"
              checked={policy.enabled}
              disabled={fallbackLocked}
              onCheckedChange={(enabled) =>
                setDraft((d) => ({
                  ...d,
                  routingPolicy: {
                    ...(d.routingPolicy ?? defaultRoutingPolicy()),
                    enabled,
                  },
                }))
              }
            />
            <span className="text-label text-fg-muted">
              按 #1 → #2 顺序自动回退，工具续调保持原路由
            </span>
          </div>
        )}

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

        <ModelPickerDialog
          open={pickerOpen}
          onOpenChange={setPickerOpen}
          providers={providers}
          existing={draft.models
            .filter((item) => !item.child && item.providerId && item.model)
            .map((item) => ({
              providerId: item.providerId,
              model: item.model,
            }))}
          currentCount={draft.models.length}
          onAdd={addModels}
        />

        <DataTable
          table={table}
          showPagination={false}
          aria-label="模型服务成员"
          role="region"
          emptyMessage="点击「添加模型」勾选加入主力与备用模型。"
          onRowActivate={(row) => {
            if (!busy) {
              setSelected(row.original.id);
              setConfigOpen(true);
            }
          }}
          activeRowId={selected}
        />

        <MemberConfigDialog
          open={configOpen && !!member}
          onOpenChange={setConfigOpen}
          member={member}
          priority={memberPriority}
          isDefault={member?.id === draft.defaultModelId}
          draft={draft}
          providers={providers}
          childrenServices={children}
          originStoreId={origin}
          locked={locked}
          onUpdate={update}
          onSetPool={setPool}
          onUpdateDraft={setDraft}
        />
      </section>

      <details
        className="rounded-xl border border-border bg-surface-floating p-4 shadow-xs"
        open={policyAdvancedOpen || hasAdvancedRules}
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
          {progress ||
            (draft.revision > 0
              ? `保存后将热更新已绑定的固定入口（rev#${draft.revision + 1}）`
              : "保存后可直接分配给本机 Agent")}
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
            保存并生效
          </Button>
        </div>
      </div>
    </section>
  );
}
