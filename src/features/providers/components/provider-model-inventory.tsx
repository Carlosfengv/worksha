import { useEffect, useMemo, useRef, useState } from "react";
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { PageActions, PageHeader } from "@/components/ui/page-layout";
import { TabItem, Tabs, TabsList } from "@/components/ui/tabs";
import {
  InputGroup,
  InputGroupAddon,
  InputGroupInput,
} from "@/components/ui/input-group";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
} from "@/components/ui/select";
import { useIcon } from "@/lib/icon-context";
import { ConnectionEmpty } from "@/shared/ui/connection-empty";
import { useSharedQuery, useSharedRead } from "@/shared/hooks/use-shared-read";
import { isDesktopRuntime } from "@/shared/lib/desktop-command";
import { accountsResource } from "@/features/accounts/queries";
import type { AgentConnections, AgentDiscovery } from "@/shared/types/agent";
import { providerUsageResource } from "../queries";
import { providerModelIds } from "../catalog";
import {
  directorySourceRevisions,
  providerConnectionsHref,
} from "../navigation";
import { protocolName } from "../display";
import { useModelCatalogs } from "../hooks/use-model-catalogs";
import {
  catalogKey,
  groupModelInventory,
  modelInventory,
} from "../model-inventory";
import type { Provider, ProviderStatus } from "../types";
import { ProviderModelTable } from "./provider-model-table";
import { ProviderModelChannels } from "./provider-model-channels";
import { ProviderUsageNotes, ProviderUsageStatus } from "./provider-history";
import {
  ProviderUsageFilters,
  type UsageFilters,
} from "./provider-usage-filters";

const noAgents: readonly AgentDiscovery[] = [];

export function ProviderModelInventory({
  providers,
  active = true,
  storeId,
  status,
  agents = noAgents,
  connections,
  canCreateService = false,
  onVerify,
  onAddProvider,
  onConnections,
  modelId,
  modelSearch = "",
}: {
  providers: Provider[];
  active?: boolean;
  storeId?: string;
  status?: ProviderStatus | null;
  agents?: readonly AgentDiscovery[];
  connections?: AgentConnections;
  canCreateService?: boolean;
  onVerify?: (provider: Provider, model: string) => void;
  onAddProvider?: () => void;
  onConnections?: () => void;
  modelId?: string;
  modelSearch?: string;
}) {
  const Search = useIcon("search");
  const [filters, setFilters] = useState<UsageFilters>({
    source: "gateway",
    days: 7,
  });
  const [search, setSearch] = useState("");
  const [providerId, setProviderId] = useState("all");
  const [category, setCategory] = useState<
    "all" | "cloud" | "local" | "custom"
  >("all");
  const [availability, setAvailability] = useState("all");
  const configured = useMemo(
    () => providers.filter((p) => p.configured),
    [providers],
  );
  const sourceRevisions = useMemo(
    () => directorySourceRevisions(modelSearch, storeId),
    [modelSearch, storeId],
  );
  const sources = useMemo(
    () =>
      !modelId
        ? configured
        : configured.filter(
            (provider) =>
              sourceRevisions.get(provider.id) === provider.revision ||
              providerModelIds(provider).includes(modelId),
          ),
    [configured, modelId, sourceRevisions],
  );
  const { catalogs, reading, available, readAll } = useModelCatalogs(
    sources,
    storeId,
    active,
  );
  const openedDirectory = useRef("");
  useEffect(() => {
    if (!modelId) {
      openedDirectory.current = "";
      return;
    }
    const key = JSON.stringify([modelId, modelSearch]);
    if (
      !available ||
      openedDirectory.current === key ||
      document.visibilityState === "hidden"
    )
      return;
    const requested = sources.filter(
      (provider) => sourceRevisions.get(provider.id) === provider.revision,
    );
    if (!requested.length) return;
    openedDirectory.current = key;
    void readAll(requested);
  }, [available, modelId, modelSearch, readAll, sourceRevisions, sources]);
  const usage = useSharedQuery(
    providerUsageResource,
    filters,
    active && !!modelId && sources.length > 0,
  );
  const accounts = useSharedRead(
    accountsResource,
    active && !modelId && isDesktopRuntime(),
  );
  const subscriptionAccounts = (accounts.data?.accounts ?? []).filter(
    (account) => account.accountType === "subscription",
  );
  const rows = useMemo(
    () => modelInventory(sources, catalogs, usage.data),
    [sources, catalogs, usage.data],
  );
  const query = search.trim().toLowerCase();
  const selectedProvider = configured.some((p) => p.id === providerId)
    ? providerId
    : "all";
  const groups = useMemo(
    () =>
      groupModelInventory(
        rows.filter(
          (row) =>
            (selectedProvider === "all" ||
              row.provider.id === selectedProvider) &&
            (category === "all" || row.provider.category === category) &&
            (availability === "all" || row.state === availability) &&
            (!query ||
              `${row.model.id} ${row.model.name} ${row.provider.name}`
                .toLowerCase()
                .includes(query)),
        ),
      ),
    [rows, selectedProvider, category, availability, query],
  );
  const total = new Set(rows.map((row) => row.model.id)).size;
  const enabledModels = new Set(
    rows.filter((row) => row.state === "已启用").map((row) => row.model.id),
  ).size;
  const localModels = new Set(
    rows
      .filter((row) => row.provider.category === "local")
      .map((row) => row.model.id),
  ).size;
  if (!configured.length && !modelId)
    return (
      <div className="space-y-3">
        <ConnectionEmpty
          title="尚无已配置的模型渠道"
          description="添加供应商连接后，可搜索模型并选择要使用的通道。"
          icon="globe"
          action={onAddProvider ? "添加供应商" : undefined}
          onAction={onAddProvider}
        />
        {onConnections && (
          <Button variant="tertiary" onClick={onConnections}>
            导入客户端配置或连接团队网关
          </Button>
        )}
      </div>
    );

  const catalogFeedback = (
    <>
      {!available && (
        <Alert status="warning">
          <AlertTitle>模型目录来源尚未核对</AlertTitle>
          <AlertDescription>
            当前后台未提供数据库身份。刷新原后台后可重新读取目录，已登记模型仍可查看。
          </AlertDescription>
        </Alert>
      )}
      {sources
        .filter(
          (p) =>
            catalogs[catalogKey(p)]?.error ||
            catalogs[catalogKey(p)]?.data?.truncated ||
            catalogs[catalogKey(p)]?.data?.models.length === 0,
        )
        .map((p) => {
          const state = catalogs[catalogKey(p)];
          return (
            <Alert key={p.id} status="warning">
              <AlertTitle>
                {p.name} · {protocolName(p.protocol)}
              </AlertTitle>
              <AlertDescription>
                {state.error
                  ? state.data
                    ? `${state.error}。保留上次目录和已登记模型，可重新读取。`
                    : `${state.error}。已登记模型仍保留，可重新读取目录。`
                  : state.data?.truncated
                    ? "目录达到读取上限，当前为部分结果；已登记模型仍完整保留。"
                    : "供应商返回空目录，已登记模型仍保留。"}
              </AlertDescription>
            </Alert>
          );
        })}
    </>
  );
  if (modelId) {
    const channels = rows.filter((row) => row.model.id === modelId);
    return (
      <section className="min-w-0 space-y-3" aria-label="模型详情">
        <PageHeader className="px-0">
          <h2 className="min-w-0 wrap-anywhere text-title font-medium">
            {modelId}
          </h2>
          {sources.length > 0 && (
            <PageActions>
              <Button
                variant="secondary"
                size="sm"
                loading={reading}
                disabled={!available || reading}
                onClick={() => void readAll()}
              >
                读取来源目录
              </Button>
            </PageActions>
          )}
        </PageHeader>
        {catalogFeedback}
        {channels.length > 0 ? (
          <>
            <h3 className="text-label font-medium text-fg-muted">
              来源通道 · {channels.length}
            </h3>
            <ProviderModelChannels
              channels={channels}
              providers={providers}
              status={status}
              agents={agents}
              connections={connections}
              storeId={storeId}
              canCreateService={canCreateService}
              onVerify={onVerify}
              usageControls={
                <div className="space-y-2 border-t border-border-subtle pt-3">
                  <div className="flex flex-wrap items-center justify-between gap-2">
                    <ProviderUsageFilters
                      value={filters}
                      onChange={setFilters}
                    />
                    <Button
                      variant="tertiary"
                      size="sm"
                      loading={usage.loading}
                      onClick={usage.reload}
                    >
                      刷新用量
                    </Button>
                  </div>
                  <ProviderUsageStatus
                    data={usage.data}
                    error={usage.error}
                    reload={usage.reload}
                  />
                  {usage.data && usage.data.missingTime > 0 && (
                    <p className="text-label text-fg-muted">
                      {usage.data.missingTime.toLocaleString("zh-CN")}{" "}
                      次调用缺少可靠时间
                      {filters.days
                        ? "，未计入所选日期范围。"
                        : "，保留在全部日期统计中。"}
                    </p>
                  )}
                  {usage.data && !usage.data.providerModels && (
                    <p className="text-label text-fg-muted">
                      当前服务尚未提供按连接划分的模型汇总，用量暂不可用。
                    </p>
                  )}
                  <ProviderUsageNotes />
                </div>
              }
            />
          </>
        ) : (
          <ConnectionEmpty
            compact
            title={reading ? "正在核对模型目录" : "当前未取得该模型的来源"}
            description={
              sources.length
                ? "可重新读取来源目录，核对当前可选模型。"
                : "在模型目录中查找其他模型，或管理供应商连接。"
            }
          />
        )}
        {!sources.length && (
          <Button variant="tertiary" asChild>
            <a href={providerConnectionsHref}>管理供应商连接</a>
          </Button>
        )}
      </section>
    );
  }
  return (
    <section aria-label="模型查找" className="min-w-0 space-y-3">
      <div className="flex flex-wrap items-center justify-between gap-2.5 rounded-xl border border-border bg-card px-3.5 py-2.5">
        <div className="flex flex-wrap items-center gap-2">
          <Tabs
            value={category}
            onValueChange={(value) =>
              setCategory(value as "all" | "cloud" | "local" | "custom")
            }
            variant="segment"
            color="default"
          >
            <TabsList aria-label="供给池分类筛选">
              <TabItem value="all" label="全部来源" />
              <TabItem value="cloud" label="云端 API" />
              <TabItem value="local" label="本机推理" />
              <TabItem value="custom" label="自定义兼容" />
            </TabsList>
          </Tabs>
          <Badge status="info" size="sm">
            已启用 {enabledModels} / {total} 模型
          </Badge>
          {localModels > 0 && (
            <Badge status="success" size="sm">
              本机推理 {localModels}
            </Badge>
          )}
          {subscriptionAccounts.map((account) => {
            const win = account.snapshot?.windows.find(
              (item) =>
                item.remainingPercent !== null || item.usedPercent !== null,
            );
            const remaining =
              win?.remainingPercent ??
              (win?.usedPercent != null
                ? Math.max(0, 100 - win.usedPercent)
                : null);
            return (
              <Badge key={account.id} status="neutral" size="sm">
                订阅 · {account.name}
                {remaining != null ? ` (剩 ${Math.round(remaining)}%)` : ""}
              </Badge>
            );
          })}
        </div>
        <div className="flex flex-wrap items-center gap-1.5">
          <Button variant="ghost" size="xs" asChild>
            <a href="#/providers?tab=quotas">官方订阅与额度 →</a>
          </Button>
          <Button variant="tertiary" size="xs" asChild>
            <a href="#/model-services">配置路由服务 →</a>
          </Button>
        </div>
      </div>

      <div className="flex flex-wrap items-center gap-2">
        <InputGroup size="sm" className="w-full flex-1 basis-64">
          <InputGroupAddon>
            <Search aria-hidden="true" />
          </InputGroupAddon>
          <InputGroupInput
            aria-label="搜索模型或供应商"
            placeholder="搜索模型 ID、名称或供应商"
            value={search}
            onChange={(event) => setSearch(event.target.value)}
          />
        </InputGroup>
        <Select
          size="sm"
          value={selectedProvider}
          onValueChange={setProviderId}
        >
          <SelectTrigger aria-label="模型来源筛选" />
          <SelectContent>
            <SelectItem value="all">全部供应商</SelectItem>
            {configured.map((p) => (
              <SelectItem key={p.id} value={p.id}>
                {p.name}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
        <Select size="sm" value={availability} onValueChange={setAvailability}>
          <SelectTrigger aria-label="模型可用状态筛选" />
          <SelectContent>
            <SelectItem value="all">全部状态</SelectItem>
            <SelectItem value="已启用">已启用</SelectItem>
            <SelectItem value="已停用">已停用</SelectItem>
            <SelectItem value="目录可选">目录可选</SelectItem>
          </SelectContent>
        </Select>
        <Button
          variant="secondary"
          size="sm"
          loading={reading}
          disabled={reading || !available}
          onClick={() => void readAll()}
        >
          读取全部模型目录
        </Button>
      </div>
      {catalogFeedback}
      <p role="status" className="text-label text-fg-muted">
        显示 {groups.length} / {total} 个模型
      </p>
      {groups.length ? (
        <ProviderModelTable
          key={JSON.stringify([
            query,
            selectedProvider,
            category,
            availability,
          ])}
          groups={groups}
          status={status}
          storeId={storeId}
        />
      ) : (
        <ConnectionEmpty
          compact
          title={total ? "没有匹配的模型" : "尚未登记模型"}
          description={
            total
              ? "可调整搜索和筛选，或重新读取供应商目录查找可选模型。"
              : "可读取供应商目录，或在连接中手动添加模型。"
          }
        />
      )}
    </section>
  );
}
