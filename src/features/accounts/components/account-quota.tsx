import { TimeWindowTimeline } from "@/components/ui/time-window-timeline";
import { ExtensionSlot } from "@/features/plugins/extension-slot";
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
} from "@/components/ui/select";
import { accountsApi } from "@/features/accounts/api";
import {
  accountsForProvider,
  resetCountdown,
  routingQuotaLabels,
  selectBillingAccount,
} from "@/features/accounts/display";
import type { BillingAccount } from "@/features/accounts/types";
import { date } from "@/features/sessions/display";
import { useSharedRead } from "@/shared/hooks/use-shared-read";
import { accountsResource } from "../queries";
import type { ConfigAgentId } from "@/shared/types/agent";
import { ConnectionEmpty } from "@/shared/ui/connection-empty";
import { useCallback, useEffect, useRef, useState } from "react";
import { ProviderQuotaForecast } from "./provider-quota-forecast";
import { SubscriptionQuotaHistory } from "./subscription-quota-history";
import { ProviderBalanceEstimate } from "./provider-balance-estimate";
import { ClaudeStatusLineControl } from "./claude-statusline";
import { currentSnapshot, currentWindow } from "../subscription";
import { GoogleQuotaHelp, SubscriptionRefresh } from "./subscription-refresh";
const stateLabel: Record<string, string> = {
  not_loaded: "尚未读取",
  unsupported: "读取能力未接入",
  ready: "已读取",
  stale: "快照已过期",
  refreshing: "正在刷新",
  refresh_failed: "刷新失败 · 上次快照",
  last_read: "上次读取 · 当前账号待核验",
  subscription_authorization_failed: "订阅授权未通过",
  subscription_unconfirmed: "订阅状态待确认",
  failed: "读取失败",
  not_available: "来源未提供额度",
};
function accountFeedback(account: BillingAccount, reason: unknown) {
  return {
    id: account.id,
    revision: account.sourceRevision,
    message: reason instanceof Error ? reason.message : String(reason),
  };
}
export function AccountQuota({
  agentId,
  providerId,
  accountId,
  upstreamAccount,
  overviewHref,
}: {
  agentId?: ConfigAgentId;
  providerId?: string;
  accountId?: string;
  upstreamAccount?: BillingAccount["upstreamAccount"];
  overviewHref?: string;
}) {
  const resource = useSharedRead(accountsResource);
  const reload = resource.invalidate;
  const [selected, setSelected] = useState("");
  const [busy, setBusy] = useState(false);
  const [feedback, setError] = useState<ReturnType<
    typeof accountFeedback
  > | null>(null);
  const [now, setNow] = useState(Date.now());
  const [readConfirm, setReadConfirm] = useState<BillingAccount | null>(null);
  const [collectorOpen, setCollectorOpen] = useState(false);
  const [launcher, setLauncher] = useState<string | null>(null);
  const returnAccount = useRef<BillingAccount | null>(null);
  const scoped = accountsForProvider(resource.data?.accounts ?? [], providerId);
  const upstreamVersions = upstreamAccount
    ? scoped.filter(
        (account) =>
          account.providerId === providerId &&
          account.upstreamAccount?.id === upstreamAccount.id,
      )
    : [];
  const rows = upstreamAccount
    ? upstreamVersions.filter(
        (account) =>
          account.upstreamAccount?.revision === upstreamAccount.revision,
      )
    : accountId
      ? scoped.filter((account) => account.id === accountId)
      : scoped;
  const account = selectBillingAccount(
    rows,
    selected || (accountId === "native-claude" ? accountId : ""),
    agentId,
  );
  const scopeReady = !upstreamAccount || (!resource.loading && !resource.error);
  const canConfirm =
    scopeReady &&
    !resource.error &&
    account?.readable &&
    account.id === readConfirm?.id &&
    account.sourceRevision === readConfirm.sourceRevision;
  const error =
    feedback?.id === account?.id &&
    feedback?.revision === account?.sourceRevision
      ? feedback?.message
      : null;
  const snapshot = account?.snapshot;
  const fresh = !!account && !resource.error && currentSnapshot(account, now);
  const routingQuota = resource.error ? undefined : account?.routingQuota;
  const snapshotTime = snapshot?.asOf;
  const timelineRows =
    fresh && snapshot?.accountType === "subscription"
      ? snapshot.windows.flatMap((window) => {
          if (
            !currentWindow(window, now) ||
            window.resetsAt == null ||
            window.durationMins == null ||
            window.durationMins <= 0
          )
            return [];
          const end = window.resetsAt * 1000;
          return [
            {
              id: window.id,
              label: window.label,
              intervals: [
                {
                  id: window.id,
                  start: end - window.durationMins * 60_000,
                  end,
                  label: window.label,
                  ariaLabel: `${window.label} · 重置于 ${date(new Date(end).toISOString())}`,
                  ...(window.usedPercent != null &&
                  window.usedPercent >= 0 &&
                  window.usedPercent <= 100
                    ? { value: window.usedPercent }
                    : {}),
                },
              ],
            },
          ];
        })
      : undefined;
  useEffect(() => {
    if (!snapshotTime) return;
    setNow(Date.now());
    const timer = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(timer);
  }, [snapshotTime]);
  const refresh = useCallback(
    async (a: BillingAccount, authorizeCodex = false) => {
      setBusy(true);
      setError(null);
      try {
        if (authorizeCodex && a.id === "native-codex") {
          await accountsApi.setCodexQuotaConsent(a.sourceRevision, true);
        }
        await accountsApi.refreshAccount(a.id, a.sourceRevision);
        reload();
        return true;
      } catch (reason) {
        setError(accountFeedback(a, reason));
        reload();
        return false;
      } finally {
        setBusy(false);
      }
    },
    [reload],
  );
  useEffect(() => {
    const onFocus = () => {
      const previous = returnAccount.current;
      returnAccount.current = null;
      if (previous?.readable && previous.accountType === "api")
        void refresh(previous);
      else reload();
    };
    window.addEventListener("focus", onFocus);
    return () => window.removeEventListener("focus", onFocus);
  }, [refresh, reload]);
  const openOfficial = async () => {
    if (!account) return;
    setError(null);
    try {
      returnAccount.current = account;
      await accountsApi.openAccountConsole(account.id);
    } catch (reason) {
      returnAccount.current = null;
      setError(accountFeedback(account, reason));
    }
  };
  const createCollector = async () => {
    if (!account) return;
    setBusy(true);
    setError(null);
    try {
      const result = await accountsApi.createClaudeQuotaLauncher();
      setLauncher(result.launcherPath);
      void resource.invalidate();
    } catch (reason) {
      setError(accountFeedback(account, reason));
    } finally {
      setBusy(false);
    }
  };
  if (overviewHref && !account && resource.data && !resource.error) return null;
  const windows = overviewHref
    ? snapshot?.windows.slice(0, 2)
    : snapshot?.windows;
  return (
    <section className="min-w-0 space-y-4" aria-label="账户用量与额度">
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div>
          <h2 className="text-title font-medium">账户用量与额度</h2>
        </div>
        {overviewHref ? (
          <Button asChild variant="tertiary" size="sm">
            <a href={overviewHref}>查看额度明细</a>
          </Button>
        ) : (
          <Button
            variant="tertiary"
            size="sm"
            onClick={resource.reload}
            loading={resource.loading}
          >
            重新读取目录
          </Button>
        )}
      </div>
      {resource.error && (
        <Alert>
          <AlertTitle>账户目录未更新</AlertTitle>
          <AlertDescription>{resource.error}</AlertDescription>
        </Alert>
      )}
      {resource.loading && !resource.data && (
        <p role="status" className="text-body text-fg-muted">
          正在读取账户目录…
        </p>
      )}
      {!overviewHref &&
        (rows.length > 1 || (rows.length > 0 && providerId === undefined)) && (
          <Select
            value={account?.id ?? ""}
            disabled={busy}
            onValueChange={(v) => {
              setSelected(String(v));
              setError(null);
            }}
          >
            <SelectTrigger
              aria-label="选择计费账户"
              placeholder="选择账户查看额度"
            />
            <SelectContent>
              {rows.map((a) => (
                <SelectItem key={a.id} value={a.id}>
                  {a.accountType === "subscription" ? "订阅" : "API"} · {a.name}
                  {agentId && a.declaredFor.includes(agentId)
                    ? " · 文件默认连接"
                    : ""}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        )}
      {!overviewHref &&
        !agentId &&
        !accountId &&
        providerId === undefined &&
        resource.data && (
          <GoogleQuotaHelp
            connected={rows.some((row) => row.id === "native-antigravity")}
          />
        )}
      {resource.data && rows.length > 0 && !account && (
        <ConnectionEmpty
          compact
          title="尚未确认此 Agent 的计费账户"
          description="可从账户目录选择查看。未建立账户归属时，不自动展示其他 Agent 的订阅或把模型 Token 换算为余额。"
        />
      )}
      {!resource.loading &&
        !resource.error &&
        resource.data &&
        !rows.length && (
          <ConnectionEmpty
            compact
            title={
              upstreamAccount
                ? upstreamVersions.length
                  ? "额度目录中的账号版本已变化"
                  : "此账号暂无可关联的额度来源"
                : providerId !== undefined
                  ? "此连接暂无账户额度数据"
                  : "尚无可读取的账户"
            }
            description={
              upstreamAccount
                ? "重新读取目录以核对当前账号版本。缺少当前版本的额度数据时保持未知。"
                : providerId !== undefined
                  ? "此连接没有可关联的计费账户，用量和额度保持未知。"
                  : "保存服务商连接或接入本机订阅账户后可查看。云服务商未提供账单接口时，可前往官方控制台。"
            }
          />
        )}
      {account && (
        <>
          <div className="flex flex-wrap items-center justify-between gap-3">
            <div className="min-w-0 space-y-1">
              <h3 className="break-words text-body font-medium">
                {account.name}
              </h3>
              <p className="break-words text-label text-fg-muted">
                {account.scope}
              </p>
              {providerId === undefined && (
                <p className="text-label text-fg-subtle">
                  {account.id === "native-claude"
                    ? "随 Claude Code 会话自动更新，空闲时等待下一次状态栏输出"
                    : account.id === "native-antigravity"
                      ? "可选用状态栏采集或 CLI 联网查询"
                      : agentId && account.declaredFor.includes(agentId)
                        ? "默认额度入口 · 当前账号按读取结果核验"
                        : "当前查看账户 · 历史用量归属未知"}
                </p>
              )}
            </div>
            <Badge>
              {snapshot && account.state === "ready" && !fresh
                ? "快照待更新"
                : account.codexRead &&
                    !account.codexRead.historical &&
                    account.state === "ready"
                  ? "本次读取确认"
                  : (stateLabel[account.state] ?? "状态未知")}
            </Badge>
            {account.codexRead?.historical && account.state !== "last_read" && (
              <span className="text-label text-fg-muted">当前账号待核验</span>
            )}
          </div>
          <div className="flex flex-wrap gap-2">
            {account.readable && (
              <Button
                size="sm"
                variant="neutral"
                loading={busy}
                disabled={!scopeReady || account.state === "refreshing"}
                onClick={() => {
                  setError(null);
                  if (account.codexRead?.authorized || account.automatic)
                    void refresh(account);
                  else setReadConfirm(account);
                }}
              >
                {snapshot ? "刷新账户用量" : "读取真实账户"}
              </Button>
            )}
            {!overviewHref &&
              account.readable &&
              account.accountType === "subscription" && (
                <SubscriptionRefresh
                  key={account.id + ":" + account.sourceRevision}
                  account={account}
                  disabled={busy || !scopeReady || !!resource.error}
                />
              )}
            {!overviewHref && account.codexRead?.authorized && (
              <Button
                size="sm"
                variant="tertiary"
                disabled={busy}
                onClick={async () => {
                  setBusy(true);
                  setError(null);
                  try {
                    await accountsApi.setCodexQuotaConsent(
                      account.sourceRevision,
                      false,
                    );
                    await reload();
                  } catch (reason) {
                    setError(accountFeedback(account, reason));
                  } finally {
                    setBusy(false);
                  }
                }}
              >
                撤销读取授权
              </Button>
            )}
            {!overviewHref && account.officialUrl && (
              <Button
                size="sm"
                variant="tertiary"
                disabled={!scopeReady}
                onClick={() => void openOfficial()}
              >
                官方用量与账单
              </Button>
            )}
            {account.id === "native-claude" && (
              <Button
                size="sm"
                variant="neutral"
                onClick={() => {
                  setCollectorOpen(true);
                  setError(null);
                }}
              >
                接入 Claude 额度
              </Button>
            )}
          </div>
          {routingQuota && (
            <Alert status={routingQuota === "exhausted" ? "warning" : "info"}>
              <AlertTitle>
                模型服务 · {routingQuotaLabels[routingQuota] ?? "额度状态未知"}
              </AlertTitle>
              {routingQuota === "exhausted" && (
                <AlertDescription>
                  此凭据已退出模型服务调度。可刷新账户用量，核对是否恢复。
                </AlertDescription>
              )}
            </Alert>
          )}
          {(error || account.error) && !collectorOpen && !readConfirm && (
            <Alert>
              <AlertTitle>账户数据未更新</AlertTitle>
              <AlertDescription>
                {error ?? account.error}
                {account.state === "subscription_authorization_failed" &&
                  account.providerId &&
                  (account.upstreamAccount
                    ? " 如需更换订阅 Key，请在供应商的「上游账号」更新该账号，再验证并发布引用它的模型服务。"
                    : " 如需更换订阅 Key，请编辑此供应商连接并重新验证。")}
                {snapshot ? ` 上次读取：${date(snapshot.asOf)}。` : ""}
              </AlertDescription>
            </Alert>
          )}
          {snapshot ? (
            <>
              <p
                className="break-words text-label text-fg-subtle"
                title={snapshot.source}
              >
                {snapshot.source} · 更新于 {date(snapshot.asOf)}
              </p>
              {account.accountType === "subscription" ? (
                <>
                  <dl className="grid gap-3 sm:grid-cols-3">
                    <Value
                      label={!fresh ? "历史套餐" : "套餐"}
                      value={
                        snapshot.plan
                          ? snapshot.plan[0].toUpperCase() +
                            snapshot.plan.slice(1)
                          : "来源未提供"
                      }
                    />
                    {!overviewHref && (
                      <>
                        <Value
                          label="账户身份"
                          value={snapshot.identity ?? "来源未提供"}
                        />
                        <Value label="续费 / 到期时间" value="来源未提供" />
                      </>
                    )}
                  </dl>
                  {!!timelineRows?.length && (
                    <TimeWindowTimeline
                      ariaLabel="订阅额度周期"
                      start={Math.min(
                        ...timelineRows.map((row) => row.intervals[0].start),
                      )}
                      end={Math.max(
                        ...timelineRows.map((row) => row.intervals[0].end),
                      )}
                      now={now}
                      nowLabel="现在"
                      minTrackWidth={360}
                      labelWidth={120}
                      ticks={[]}
                      groups={[
                        {
                          id: account.id,
                          label: "额度窗口",
                          rows: timelineRows,
                        },
                      ]}
                    />
                  )}
                  {providerId !== undefined ? (
                    <ProviderQuotaForecast
                      key={account.id}
                      account={account}
                      providerId={providerId}
                      now={now}
                      directoryError={!!resource.error}
                    />
                  ) : windows?.length ? (
                    <div className="grid gap-3 lg:grid-cols-2">
                      {windows.map((w) => (
                        <article
                          key={w.id}
                          className="min-w-0 space-y-3 rounded-xl border border-border p-4"
                        >
                          <h4 className="break-words text-body font-medium">
                            {w.label}
                          </h4>
                          {w.disabled ? (
                            <p>已停用</p>
                          ) : !fresh || !currentWindow(w, now) ? (
                            <p>额度待更新</p>
                          ) : w.remainingAmount != null &&
                            w.remainingPercent == null ? (
                            <p>
                              剩余 {w.remainingAmount.toLocaleString("zh-CN")}{" "}
                              次
                            </p>
                          ) : (
                            <div className="flex flex-wrap justify-between gap-2 text-body">
                              <span>
                                已用{" "}
                                {w.usedPercent === null
                                  ? "未知"
                                  : `${w.usedPercent}%`}
                              </span>
                              <span>
                                剩余{" "}
                                {w.remainingPercent === null
                                  ? "未知"
                                  : `${Number(w.remainingPercent.toFixed(2))}%`}
                              </span>
                            </div>
                          )}
                          {fresh &&
                            currentWindow(w, now) &&
                            w.usedPercent !== null && (
                              <div
                                className="h-2 w-full overflow-hidden rounded-full bg-muted"
                                role="progressbar"
                                aria-valuemin={0}
                                aria-valuemax={100}
                                aria-valuenow={w.usedPercent}
                                aria-label={`${w.label}已用百分比`}
                              >
                                <div
                                  className="h-full bg-fg-default"
                                  style={{ width: `${w.usedPercent}%` }}
                                />
                              </div>
                            )}
                          <p className="text-label tabular-nums">
                            {resetCountdown(w.resetsAt, now)}
                          </p>
                          <p className="text-label text-fg-muted">
                            重置时间：
                            {w.resetsAt === null
                              ? "未知"
                              : date(new Date(w.resetsAt * 1000).toISOString())}
                          </p>
                        </article>
                      ))}
                    </div>
                  ) : (
                    <p className="text-body text-fg-muted">
                      该来源未提供额度窗口。
                    </p>
                  )}
                  {!overviewHref && account.id === "native-codex" && (
                    <article className="space-y-3 rounded-xl border border-border p-4">
                      <div className="flex flex-wrap items-center justify-between gap-2">
                        <h4 className="text-body font-medium">
                          重置券 ·{" "}
                          {!fresh
                            ? "数量待更新"
                            : snapshot.resetCredits.availableCount === null
                              ? "数量未知"
                              : `${snapshot.resetCredits.availableCount} 张可用`}
                        </h4>
                        {account.officialUrl && (
                          <Button
                            size="sm"
                            variant="tertiary"
                            onClick={() => void openOfficial()}
                          >
                            {fresh && snapshot.resetCredits.availableCount
                              ? "前往官方使用重置券"
                              : "查看官方重置券入口"}
                          </Button>
                        )}
                      </div>
                      <p className="text-label text-fg-muted">
                        {snapshot.resetCredits.reason}
                      </p>
                      {fresh &&
                        snapshot.resetCredits.expirations.map((expires, i) => (
                          <p key={i} className="text-label text-fg-subtle">
                            已返回券明细 {i + 1} · 有效期{" "}
                            {expires === null
                              ? "未知"
                              : date(new Date(expires * 1000).toISOString())}
                          </p>
                        ))}
                      {fresh && !snapshot.resetCredits.detailsComplete && (
                        <p className="text-label text-fg-subtle">
                          明细未完整提供，数量按官方总数显示。
                        </p>
                      )}
                    </article>
                  )}
                </>
              ) : (
                <>
                  <dl className="grid gap-3 sm:grid-cols-2 lg:grid-cols-3">
                    {snapshot.money.map((m, i) => (
                      <Value
                        key={`${m.kind}:${m.currency}:${i}`}
                        label={m.label}
                        value={
                          m.amount === null
                            ? "未知"
                            : `${m.currency} ${m.amount}`
                        }
                        description={`${m.period ?? "账期未提供"}${m.resetsAt ? ` · 重置于 ${date(m.resetsAt)}` : ""}`}
                      />
                    ))}
                    {!snapshot.money.some((m) => m.kind === "period_spend") && (
                      <Value label="本期已用金额" value="来源未提供" />
                    )}
                    {!snapshot.money.some((m) => m.kind === "balance") && (
                      <Value label="账户余额" value="来源未提供" />
                    )}
                  </dl>
                  {providerId !== undefined && (
                    <ProviderQuotaForecast
                      key={account.id}
                      account={account}
                      providerId={providerId}
                      now={now}
                      directoryError={!!resource.error}
                    />
                  )}
                </>
              )}
              {!overviewHref &&
                snapshot.notes.map((note, i) => (
                  <p key={i} className="break-words text-label text-fg-muted">
                    {note}
                  </p>
                ))}
            </>
          ) : providerId !== undefined ? (
            <ProviderQuotaForecast
              key={account.id}
              account={account}
              providerId={providerId}
              now={now}
              directoryError={!!resource.error}
            />
          ) : (
            <div className="rounded-xl border border-border p-4 text-body text-fg-muted">
              {account.id === "native-claude"
                ? "接入 Claude Code 状态栏后，等待会话提供额度窗口。API 会话可能没有订阅额度。"
                : "尚未取得此账户的用量。读取时只查询账户信息，不发起模型推理。"}
            </div>
          )}
          {!resource.error && (
            <SubscriptionQuotaHistory
              key={`quota-history:${account.id}`}
              history={account.quotaHistory}
            />
          )}
          {providerId !== undefined &&
            account.accountType === "api" &&
            !account.upstreamAccount && (
              <ProviderBalanceEstimate
                key={`balance:${account.id}`}
                account={account}
                providerId={providerId}
                now={now}
                directoryError={!!resource.error}
              />
            )}
        </>
      )}
      <Dialog
        open={Boolean(readConfirm)}
        onOpenChange={(v) => {
          if (!busy && !v) {
            setReadConfirm(null);
            setError(null);
          }
        }}
      >
        <DialogContent
          size="lg"
          className="max-h-[calc(100dvh-2rem)] overflow-y-auto"
        >
          <DialogHeader>
            <DialogTitle>读取 {readConfirm?.name}</DialogTitle>
            <DialogDescription>
              {readConfirm?.id === "native-codex"
                ? "允许点击刷新时通过 Codex 读取本机登录账号的套餐、额度窗口和重置券。切换账号后会读取新账号。自动更新需要单独开启，可随时撤销授权。"
                : readConfirm?.id === "native-antigravity"
                  ? "仅本次调用 Google 签名的 agy usage --json 联网读取当前 CLI 账号的模型组额度和重置时间。需要 CLI 1.5.22 或以上版本。"
                  : "使用该连接的凭据，只向已核对的服务商官方账户接口发送读取请求。原生配置内的 API Key 不导入或保存为新凭据。"}
            </DialogDescription>
          </DialogHeader>
          <p className="break-words text-body text-fg-muted">
            {readConfirm?.scope}
          </p>
          {!canConfirm && !busy && (
            <p role="status" className="text-body text-fg-muted">
              {resource.loading
                ? "正在核对额度来源。"
                : "当前额度来源待核查，请取消并重新读取目录。"}
            </p>
          )}
          {error && (
            <Alert>
              <AlertTitle>读取未完成</AlertTitle>
              <AlertDescription>{error}</AlertDescription>
            </Alert>
          )}
          <DialogFooter>
            <Button
              variant="tertiary"
              disabled={busy}
              onClick={() => setReadConfirm(null)}
            >
              取消
            </Button>
            <Button
              loading={busy}
              disabled={!canConfirm}
              onClick={() => {
                if (readConfirm && canConfirm && !busy)
                  void refresh(
                    readConfirm,
                    readConfirm.id === "native-codex",
                  ).then((ok) => {
                    if (ok) setReadConfirm(null);
                  });
              }}
            >
              确认读取
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
      <Dialog
        open={collectorOpen}
        onOpenChange={(v) => {
          if (!busy) {
            setCollectorOpen(v);
            setError(null);
          }
        }}
      >
        <DialogContent
          size="lg"
          className="max-h-[calc(100dvh-2rem)] overflow-y-auto"
        >
          <DialogHeader>
            <DialogTitle>接入 Claude 官方额度</DialogTitle>
            <DialogDescription>
              从 Claude Code 状态栏读取额度窗口。选择用户级接入或独立启动入口。
            </DialogDescription>
          </DialogHeader>
          {collectorOpen && (
            <ClaudeStatusLineControl onApply={() => void reload()} />
          )}
          <div className="space-y-3 text-body text-fg-muted">
            <p>
              在项目终端运行此入口，CLI
              参数可追加。该次会话的状态栏显示额度；现有状态栏、原生配置和其他会话保持原设置。
            </p>
            <p>
              仅保存额度百分比、重置时间和采集时间。状态栏未提供的
              Plan、账户身份或券数量显示未知；API /
              第三方会话没有额度时不会补算。
            </p>
            {launcher && (
              <p className="break-all rounded-lg border border-border p-3 font-mono text-label">
                &quot;{launcher}&quot;
              </p>
            )}
            {error && (
              <Alert>
                <AlertTitle>额度入口未创建</AlertTitle>
                <AlertDescription>{error}</AlertDescription>
              </Alert>
            )}
          </div>
          <DialogFooter>
            <Button
              variant="tertiary"
              disabled={busy}
              onClick={() => setCollectorOpen(false)}
            >
              关闭
            </Button>
            <Button loading={busy} onClick={() => void createCollector()}>
              {launcher ? "重新生成入口" : "生成独立额度入口"}
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
      {account && !resource.error && (
        <ExtensionSlot
          key={account.id}
          points={[
            "account.detail.card",
            "account.detail.tab",
            "account.detail.actions",
          ]}
          legacyDetail
          context={{ target: "account", objectId: account.id }}
          object={{ target: "account", id: account.id }}
        />
      )}
    </section>
  );
}
function Value({
  label,
  value,
  description,
}: {
  label: string;
  value: string;
  description?: string;
}) {
  return (
    <div className="min-w-0 rounded-xl border border-border p-4">
      <dt className="text-label text-fg-muted">{label}</dt>
      <dd className="mt-2 break-words text-title font-medium tabular-nums">
        {value}
      </dd>
      {description && (
        <p className="mt-2 break-words text-label text-fg-subtle">
          {description}
        </p>
      )}
    </div>
  );
}
