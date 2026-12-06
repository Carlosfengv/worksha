import { useId, useMemo, type Dispatch } from "react";
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Checkbox } from "@/components/ui/checkbox";
import {
  Combobox,
  ComboboxContent,
  ComboboxEmpty,
  ComboboxInput,
  ComboboxItem,
  ComboboxList,
} from "@/components/ui/combobox";
import { DataTable, useDataTable } from "@/shared/ui/data-table";
import { Field, FieldDescription, FieldLabel } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { date } from "@/features/sessions/display";
import { EntityMark } from "@/shared/ui/entity-mark";
import type { ColumnDef } from "@tanstack/react-table";
import type { ProviderDraftAction, ProviderEditorDraft } from "../editor-draft";
import type { ProviderModelCatalog } from "../types";

type CatalogModelRow = ProviderModelCatalog["models"][number] & {
  isDefault: boolean;
  included: boolean;
  setIncluded: (included: boolean) => void;
};

const catalogModelColumns: ColumnDef<CatalogModelRow>[] = [
  {
    id: "model",
    header: "模型 ID",
    cell: ({ row }) => (
      <div className="flex flex-wrap items-center gap-2">
        <EntityMark kind="model" name={row.original.id} size={14} />
        <span className="break-all font-mono text-label">
          {row.original.id}
        </span>
        {row.original.isDefault && (
          <Badge size="sm" status="info">
            默认
          </Badge>
        )}
      </div>
    ),
  },
  {
    id: "include",
    header: "加入连接",
    cell: ({ row }) => (
      <Checkbox
        aria-label={`加入 ${row.original.id}`}
        checked={row.original.included}
        disabled={row.original.isDefault}
        onCheckedChange={row.original.setIncluded}
      />
    ),
  },
];

function CatalogModelChoices({
  catalog,
  draft,
  dispatch,
}: {
  catalog: ProviderModelCatalog;
  draft: ProviderEditorDraft;
  dispatch: Dispatch<ProviderDraftAction>;
}) {
  const selectedModel = draft.provider.model;
  const excludedModels = draft.excludedCatalogModels;
  const rows = useMemo(
    () =>
      catalog.models.map((model) => ({
        ...model,
        isDefault: model.id === selectedModel,
        included:
          model.id === selectedModel || !excludedModels.includes(model.id),
        setIncluded: (included: boolean) =>
          dispatch({
            type: "include-catalog-model",
            model: model.id,
            included,
          }),
      })),
    [catalog.models, dispatch, excludedModels, selectedModel],
  );
  const { table } = useDataTable({
    data: rows,
    columns: catalogModelColumns,
    getRowId: (row) => row.id,
    enableHiding: false,
    autoResetPageIndex: false,
    initialState: { pagination: { pageIndex: 0, pageSize: 5 } },
  });
  return (
    <DataTable
      table={table}
      role="region"
      aria-label="上游模型目录"
      showPagination={rows.length > 5}
      paginationProps={{ pageSizeOptions: [5, 10, 20, 50] }}
    />
  );
}

export function ProviderModelFields({
  state,
  guided = false,
  dispatch,
  activeCatalog,
  modelOptions,
  modelError,
  displayModel,
  fetching,
  saving,
  canReadModels,
  fetchModels,
  probing = false,
  probeVerified = false,
  canProbe = false,
  onProbe,
}: {
  state: ProviderEditorDraft;
  guided?: boolean;
  dispatch: Dispatch<ProviderDraftAction>;
  activeCatalog: ProviderModelCatalog | null;
  modelOptions: Map<string, string>;
  modelError: string | null;
  displayModel: boolean;
  fetching: boolean;
  saving: boolean;
  canReadModels: boolean;
  fetchModels: () => Promise<void>;
  probing?: boolean;
  probeVerified?: boolean;
  canProbe?: boolean;
  onProbe?: () => void;
}) {
  const { provider: draft, manualModel, advanced, catalog } = state;
  const automatic = state.mode === "automatic";
  const probeDescriptionId = useId();

  return (
    <>
      {automatic &&
        (displayModel ? (
          <Field>
            <FieldLabel>指定模型 ID（可选）</FieldLabel>
            <Input
              maxLength={200}
              value={draft.model}
              onChange={(e) =>
                dispatch({ type: "model", value: e.target.value })
              }
              placeholder="目录无法读取时填写模型 ID"
            />
          </Field>
        ) : (
          <Button
            type="button"
            variant="link"
            size="sm"
            onClick={() => dispatch({ type: "show-model", value: true })}
          >
            指定默认模型（可选）
          </Button>
        ))}

      {!automatic && (
        <div className="space-y-3">
          <div className="flex flex-wrap items-center gap-2">
            <Button
              type="button"
              variant="secondary"
              size="sm"
              loading={fetching}
              disabled={!canReadModels}
              onClick={() => void fetchModels()}
            >
              {fetching ? "正在获取模型…" : "获取模型"}
            </Button>
            {guided && onProbe && (
              <Button
                type="button"
                variant="tertiary"
                size="sm"
                loading={probing}
                disabled={!canProbe || !draft.model.trim()}
                aria-describedby={probeDescriptionId}
                onClick={onProbe}
              >
                测试连接
              </Button>
            )}
            <Button
              type="button"
              variant="ghost"
              size="sm"
              disabled={fetching || saving}
              onClick={() =>
                dispatch({ type: "manual-model", value: !manualModel })
              }
            >
              {manualModel ? "从目录选择" : "手动输入模型 ID"}
            </Button>
            {probeVerified && (
              <Badge status="success" role="status">
                连接已验证
              </Badge>
            )}
          </div>
          {guided && onProbe && (
            <p id={probeDescriptionId} className="text-label text-fg-muted">
              测试连接会发送一次最多输出 16 Token 的短请求，可能产生 API 费用。
            </p>
          )}

          <Field>
            <FieldLabel>默认模型</FieldLabel>
            {!manualModel ? (
              <Combobox<string>
                items={[...modelOptions.keys()]}
                value={draft.model || null}
                required
                limit={200}
                itemToStringLabel={(id) =>
                  modelOptions.get(id) === id
                    ? id
                    : `${modelOptions.get(id)} · ${id}`
                }
                onValueChange={(model) => {
                  if (model && modelOptions.has(model))
                    dispatch({ type: "select-model", value: model });
                }}
              >
                <ComboboxInput
                  aria-label="默认模型"
                  placeholder={
                    modelOptions.size
                      ? "搜索或选择默认模型"
                      : "点击「获取模型」或切换到手动输入"
                  }
                  triggerAriaLabel="展开模型目录"
                />
                <ComboboxContent>
                  <ComboboxEmpty>没有匹配的模型，可手动输入。</ComboboxEmpty>
                  <ComboboxList>
                    {(id: string) => (
                      <ComboboxItem key={id} value={id}>
                        {modelOptions.get(id) === id
                          ? id
                          : `${modelOptions.get(id)} · ${id}`}
                        {draft.disabledModels?.includes(id) ? " · 已停用" : ""}
                      </ComboboxItem>
                    )}
                  </ComboboxList>
                </ComboboxContent>
              </Combobox>
            ) : (
              <Input
                required
                maxLength={200}
                value={draft.model}
                onChange={(e) =>
                  dispatch({ type: "model", value: e.target.value })
                }
                placeholder="输入服务商提供的模型 ID"
              />
            )}
            {(activeCatalog || modelOptions.size > 0) && (
              <FieldDescription>
                {activeCatalog
                  ? activeCatalog.models.length === 0
                    ? "服务商返回空目录，请手动输入模型 ID。"
                    : `已获取 ${activeCatalog.models.length} 个模型（${date(activeCatalog.fetchedAt)}）${activeCatalog.truncated ? "，目录较大仅加载部分" : ""}。`
                  : `当前共 ${modelOptions.size} 个可选模型。`}
              </FieldDescription>
            )}
            {modelError && (
              <Alert status="warning">
                <AlertTitle>未能获取模型</AlertTitle>
                <AlertDescription>{modelError}</AlertDescription>
              </Alert>
            )}
          </Field>

          {guided ? (
            <details className="rounded-lg border border-border-subtle px-3 py-2">
              <summary className="cursor-pointer text-label font-medium text-fg-muted">
                自定义启用范围与补充模型（默认启用全部已获取模型）
              </summary>
              <div className="mt-3 space-y-3">
                {activeCatalog && activeCatalog.models.length > 0 && (
                  <CatalogModelChoices
                    key={activeCatalog.fetchedAt}
                    catalog={activeCatalog}
                    draft={state}
                    dispatch={dispatch}
                  />
                )}
                <Field>
                  <FieldLabel>补充模型目录</FieldLabel>
                  <Input
                    maxLength={400000}
                    value={catalog}
                    onChange={(e) =>
                      dispatch({ type: "catalog", value: e.target.value })
                    }
                    placeholder="多个模型 ID 用逗号分隔"
                  />
                </Field>
              </div>
            </details>
          ) : (
            advanced && (
              <Field>
                <FieldLabel>补充模型目录</FieldLabel>
                <Input
                  maxLength={400000}
                  value={catalog}
                  onChange={(e) =>
                    dispatch({ type: "catalog", value: e.target.value })
                  }
                  placeholder="多个模型 ID 用逗号分隔"
                />
              </Field>
            )
          )}
        </div>
      )}
    </>
  );
}
