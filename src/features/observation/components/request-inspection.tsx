import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  DetailList,
  DetailListItem,
  DetailListLabel,
  DetailListValue,
} from "@/components/ui/detail-list";
import { Input } from "@/components/ui/input";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
} from "@/components/ui/select";
import { TabItem, TabPanel, Tabs, TabsList } from "@/components/ui/tabs";
import { date } from "@/features/sessions/display";
import { useBackendReadEpoch } from "@/shared/hooks/use-backend-read-epoch";
import { backendReadEpoch } from "@/shared/lib/backend-recovery";
import { useEffect, useRef, useState, type ReactNode } from "react";
import { observationApi } from "../api";
import type {
  RequestDiagnostics,
  RequestExchange,
  RequestRecord,
} from "../request-types";
import {
  CapturedPayload,
  ContextSummary,
  NativeRequestContext,
} from "./request-context";

const tabs = [
  ["overview", "概览"],
  ["http", "请求与响应"],
  ["context", "模型上下文"],
  ["routing", "路由与尝试"],
] as const;

const httpTabs = [
  ["requestHeaders", "请求头"],
  ["requestJson", "请求 JSON"],
  ["responseHeaders", "响应头"],
  ["responseJson", "响应 JSON"],
] as const;

function HttpFields({
  label,
  exchange,
  query,
  missing,
}: {
  label: string;
  exchange: RequestExchange | null;
  query: string;
  missing: string;
}) {
  if (!exchange)
    return (
      <section aria-label={label} className="space-y-1">
        <h3 className="text-body font-medium">{label}</h3>
        <p className="text-label text-fg-muted">{missing}</p>
      </section>
    );
  const headers = Object.entries(exchange.headers);
  const fields = headers.filter(
    ([name, values]) =>
      name.includes(query) ||
      values.some((value) => value.toLowerCase().includes(query)),
  );
  return (
    <section
      aria-label={label}
      className="min-w-0 space-y-2 rounded-lg border border-border bg-surface-base p-3"
    >
      <div className="flex min-w-0 flex-wrap items-center justify-between gap-2">
        <h3 className="text-body font-medium">{label}</h3>
        {exchange.status != null && (
          <Badge
            size="sm"
            variant="plain"
            status={exchange.status < 400 ? "success" : "warning"}
          >
            HTTP {exchange.status}
          </Badge>
        )}
      </div>
      {exchange.method && (
        <p className="wrap-anywhere font-mono text-label select-text">
          {exchange.method} {exchange.path ?? "路径未记录"}
        </p>
      )}
      {fields.length > 0 ? (
        <DetailList>
          {fields.map(([name, values]) => (
            <DetailListItem key={name}>
              <DetailListLabel className="wrap-anywhere font-mono">
                {name}
              </DetailListLabel>
              <DetailListValue className="wrap-anywhere font-mono select-text">
                {values.map((value, index) => (
                  <span className="block" key={index}>
                    {value}
                  </span>
                ))}
              </DetailListValue>
            </DetailListItem>
          ))}
        </DetailList>
      ) : (
        <p className="text-label text-fg-muted">
          {headers.length ? "没有匹配的 HTTP 头" : "没有记录允许采集的 HTTP 头"}
        </p>
      )}
    </section>
  );
}

export function RequestInspection({
  request,
  compact,
  returnSearch,
  canReadSessionCalls,
  onFollow,
  overview,
  routing,
}: {
  request: RequestRecord;
  compact: boolean;
  returnSearch: string;
  canReadSessionCalls: boolean;
  onFollow?: () => void;
  overview: ReactNode;
  routing: (openAttempt: (id: string) => void) => ReactNode;
}) {
  const params = new URLSearchParams(returnSearch);
  const initialTab = params.get("detail");
  const [tab, setTab] = useState(
    tabs.find(([value]) => value === initialTab)?.[0] ?? "overview",
  );
  const [selected, setSelected] = useState(params.get("attempt"));
  const [leg, setLeg] = useState(
    params.get("leg") === "upstream" ? "upstream" : "client",
  );
  const [search, setSearch] = useState("");
  const [httpPart, setHttpPart] = useState(
    httpTabs.find(([value]) => value === params.get("httpPart"))?.[0] ??
      "requestHeaders",
  );
  const httpTab = useRef<HTMLButtonElement>(null);
  const captureWrite = useRef<symbol | null>(null);
  const [revision, refresh] = useState(0);
  const epoch = useBackendReadEpoch();
  const gateway = request.source !== "native" && !request.native;
  const live = request.status === "waiting" || request.status === "streaming";
  const upstream = leg === "upstream";
  const attempt =
    request.attempts.find((attempt) => attempt.id === selected) ??
    request.attempts.at(-1);
  const attemptId =
    upstream &&
    attempt &&
    (attempt.sentMs != null || attempt.httpStatus != null)
      ? attempt.id
      : null;
  const includeBody =
    tab === "context" ||
    (tab === "http" &&
      (httpPart === "requestJson" || httpPart === "responseJson"));
  const read = gateway && (tab === "http" || includeBody);
  const key = JSON.stringify([request.id, attemptId, includeBody, revision]);
  const mutationKey = JSON.stringify([request.id, attemptId]);
  const [snapshot, setSnapshot] = useState<{
    epoch: symbol;
    key: string;
    data?: RequestDiagnostics;
    error?: string;
  }>();
  const [change, setChange] = useState<{
    epoch: symbol;
    key: string;
    busy: boolean;
    error?: string;
  }>();
  const current =
    snapshot?.epoch === epoch && snapshot.key === key ? snapshot : undefined;
  const adjustment =
    change?.epoch === epoch && change.key === mutationKey ? change : undefined;
  const savingCapture = change?.epoch === epoch && change.busy;
  const diagnostics = current?.data;
  const enabledUntil = diagnostics?.capture.enabledUntil;
  const defaultCapture = diagnostics?.capture.defaultEnabled === true;

  useEffect(() => {
    if (!read || savingCapture) return;
    let alive = true;
    let timer: number | undefined;
    let pendingRetries = 0;
    const load = async () => {
      try {
        const data = await observationApi.requestDiagnostics(
          request.id,
          attemptId,
          includeBody,
        );
        if (!alive || backendReadEpoch() !== epoch) return;
        setSnapshot({ epoch, key, data });
        const pending = [data.clientResponse, data.upstreamResponse].some(
          (exchange) => exchange?.bodyState === "pending",
        );
        if (live || (pending && pendingRetries++ < 4)) {
          timer = window.setTimeout(() => void load(), 2000);
        }
      } catch (error) {
        if (alive && backendReadEpoch() === epoch)
          setSnapshot((old) => ({
            epoch,
            key,
            data:
              old?.key === key && old.epoch === epoch ? old.data : undefined,
            error: error instanceof Error ? error.message : String(error),
          }));
      }
    };
    void load();
    return () => {
      alive = false;
      window.clearTimeout(timer);
    };
  }, [
    attemptId,
    epoch,
    includeBody,
    key,
    live,
    read,
    request.id,
    savingCapture,
  ]);

  useEffect(() => {
    if (!enabledUntil) return;
    const timer = window.setTimeout(
      () => refresh((value) => value + 1),
      Math.max(100, Date.parse(enabledUntil) - Date.now()),
    );
    return () => window.clearTimeout(timer);
  }, [enabledUntil]);

  async function setCapture(enabled: boolean) {
    if (captureWrite.current === epoch) return;
    captureWrite.current = epoch;
    setChange({ epoch, key: mutationKey, busy: true });
    try {
      await observationApi.setRequestCapture(request.id, attemptId, enabled);
      if (backendReadEpoch() === epoch)
        setChange({ epoch, key: mutationKey, busy: false });
    } catch (error) {
      if (backendReadEpoch() === epoch) {
        setChange({
          epoch,
          key: mutationKey,
          busy: false,
          error: error instanceof Error ? error.message : String(error),
        });
      }
    } finally {
      if (captureWrite.current === epoch) captureWrite.current = null;
      if (backendReadEpoch() === epoch) refresh((value) => value + 1);
    }
  }

  function inspectAttempt(id: string) {
    setSelected(id);
    setLeg("upstream");
    setHttpPart("responseHeaders");
    setTab("http");
    httpTab.current?.focus();
  }

  params.set("detail", tab);
  if (attempt) params.set("attempt", attempt.id);
  else params.delete("attempt");
  params.set("leg", leg);
  if (tab === "http") params.set("httpPart", httpPart);
  else params.delete("httpPart");
  const fullHref = `/requests/${encodeURIComponent(request.id)}?${params.toString()}`;
  const panelClass = compact
    ? "min-h-0 min-w-0 flex-1 overflow-y-auto px-3 py-3"
    : "min-w-0 py-3";
  const requestHttp =
    (upstream ? diagnostics?.upstreamRequest : diagnostics?.clientRequest) ??
    null;
  const responseHttp =
    (upstream ? diagnostics?.upstreamResponse : diagnostics?.clientResponse) ??
    null;
  const captureEnabled = enabledUntil
    ? Date.parse(enabledUntil) > Date.now()
    : diagnostics?.capture.enabled === true;
  const controls = gateway && (
    <div className="flex min-w-0 flex-wrap items-center gap-2">
      <Tabs
        value={leg}
        onValueChange={setLeg}
        variant="segment"
        color="default"
      >
        <TabsList aria-label="HTTP 连接方向">
          <TabItem value="client" label="客户端 ↔ 网关" />
          <TabItem value="upstream" label="网关 ↔ Provider" />
        </TabsList>
      </Tabs>
      {upstream && attempt && (
        <Select
          value={attempt.id}
          onValueChange={(value) =>
            typeof value === "string" && setSelected(value)
          }
        >
          <SelectTrigger aria-label="上游尝试" className="max-w-full" />
          <SelectContent>
            {request.attempts.map((item, index) => (
              <SelectItem key={item.id} value={item.id}>
                尝试 {index + 1} · {item.provider}
                {item.httpStatus ? ` · HTTP ${item.httpStatus}` : ""}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
      )}
      <Button
        size="xs"
        variant="tertiary"
        onClick={() => refresh((value) => value + 1)}
      >
        刷新
      </Button>
    </div>
  );
  const readStatus = gateway && (
    <>
      {!current && (
        <p role="status" className="text-label text-fg-muted">
          正在读取请求诊断…
        </p>
      )}
      {current?.error && (
        <p role="alert" className="wrap-anywhere text-label text-fg-muted">
          {current.error}
        </p>
      )}
      {diagnostics?.degraded && (
        <p role="status" className="text-label text-fg-muted">
          诊断写入有丢失，部分字段可能未记录。
        </p>
      )}
    </>
  );
  const missingUpstream = upstream && (!attempt || attempt.sentMs == null);

  return (
    <Tabs
      value={tab}
      onValueChange={(value) =>
        setTab(tabs.find(([item]) => item === value)?.[0] ?? "overview")
      }
      variant="underline"
      color="default"
      className={compact ? "flex min-h-0 min-w-0 flex-1 flex-col" : "min-w-0"}
    >
      {compact && (
        <div className="flex shrink-0 justify-end px-3">
          <Button size="xs" variant="tertiary" asChild>
            <a href={`#${fullHref}`} data-workspace-resource onClick={onFollow}>
              展开完整详情
            </a>
          </Button>
        </div>
      )}
      <TabsList
        aria-label="请求详情视图"
        className={`${compact ? "px-3" : ""} max-w-full shrink-0 overflow-x-auto border-b border-border-subtle`}
      >
        {tabs.map(([value, label]) => (
          <TabItem
            key={value}
            ref={value === "http" ? httpTab : undefined}
            value={value}
            label={label}
          />
        ))}
      </TabsList>
      <TabPanel value="overview" className={panelClass}>
        {overview}
      </TabPanel>
      <TabPanel value="http" className={panelClass}>
        <div className="min-w-0 space-y-3">
          {controls}
          {readStatus}
          {!gateway && (
            <p className="text-body text-fg-muted">
              原生来源提供模型响应记录，HTTP 头仅随网关请求采集。
            </p>
          )}
          {gateway && (
            <>
              {(attempt || !upstream) && (
                <p className="text-label text-fg-muted">
                  {upstream
                    ? `${attempt?.provider ?? "Provider"} · ${attempt?.protocol ?? "协议未知"}`
                    : `本地网关 · ${attempt?.clientProtocol ?? attempt?.protocol ?? "协议未知"}`}
                </p>
              )}
              <Tabs
                value={httpPart}
                onValueChange={(value) =>
                  setHttpPart(
                    httpTabs.find(([item]) => item === value)?.[0] ??
                      "requestHeaders",
                  )
                }
                variant="segment"
                color="default"
                className="min-w-0 space-y-3"
              >
                <TabsList
                  aria-label="HTTP 内容"
                  className="max-w-full overflow-x-auto"
                >
                  {httpTabs.map(([value, label]) => (
                    <TabItem key={value} value={value} label={label} />
                  ))}
                </TabsList>
                {!includeBody && (requestHttp || responseHttp) && (
                  <Input
                    value={search}
                    onChange={(event) => setSearch(event.target.value)}
                    size="sm"
                    aria-label="搜索请求头与响应头"
                    placeholder="搜索 HTTP 头"
                  />
                )}
                <TabPanel value="requestHeaders">
                  {diagnostics && (
                    <HttpFields
                      label="请求头"
                      exchange={requestHttp}
                      query={search.trim().toLowerCase()}
                      missing={
                        missingUpstream
                          ? "本次未记录向上游发送"
                          : "该请求未保存此方向的请求头"
                      }
                    />
                  )}
                </TabPanel>
                <TabPanel value="requestJson">
                  {diagnostics && (
                    <CapturedPayload
                      label="请求正文"
                      exchange={requestHttp}
                      showSource
                    />
                  )}
                </TabPanel>
                <TabPanel value="responseHeaders">
                  {diagnostics && (
                    <HttpFields
                      label="响应头"
                      exchange={responseHttp}
                      query={search.trim().toLowerCase()}
                      missing={
                        missingUpstream
                          ? "本次未记录向上游发送"
                          : upstream &&
                              attempt?.sentMs != null &&
                              attempt.httpStatus == null
                            ? "已尝试发送，未收到可确认的上游响应"
                            : "该请求未保存此方向的响应头"
                      }
                    />
                  )}
                </TabPanel>
                <TabPanel value="responseJson">
                  {diagnostics && (
                    <CapturedPayload
                      label="响应正文"
                      exchange={responseHttp}
                      showSource
                    />
                  )}
                </TabPanel>
                {diagnostics?.capture.available &&
                  (httpPart === "requestJson"
                    ? requestHttp
                    : httpPart === "responseJson"
                      ? responseHttp
                      : null
                  )?.bodyState === "disabled" && (
                    <Button
                      size="sm"
                      variant="link"
                      onClick={() => setTab("context")}
                    >
                      查看连接采集设置
                    </Button>
                  )}
              </Tabs>
            </>
          )}
        </div>
      </TabPanel>
      <TabPanel value="context" className={panelClass}>
        <div className="min-w-0 space-y-4">
          {controls}
          {readStatus}
          {diagnostics?.capture.available && (
            <section
              aria-label="连接正文采集"
              className="space-y-2 rounded-lg border border-border bg-surface-base p-3"
            >
              <div className="flex flex-wrap items-center justify-between gap-2">
                <h3 className="text-body font-medium">连接正文采集</h3>
                <Badge
                  size="sm"
                  variant="plain"
                  status={captureEnabled ? "info" : "neutral"}
                >
                  {captureEnabled ? "采集中" : "已关闭"}
                </Badge>
              </div>
              <p className="text-label text-fg-muted">
                {captureEnabled
                  ? enabledUntil
                    ? `临时开启至 ${date(enabledUntil)}。`
                    : "此连接自动采集请求与响应正文。"
                  : defaultCapture
                    ? "此连接已关闭采集。开启后对新请求生效。"
                    : "系统默认关闭，可为此连接临时开启 30 分钟。"}
              </p>
              <div className="flex flex-wrap items-center gap-2">
                <Button
                  size="sm"
                  variant="secondary"
                  disabled={savingCapture}
                  onClick={() => void setCapture(!captureEnabled)}
                >
                  {savingCapture
                    ? "正在更新…"
                    : captureEnabled
                      ? "停止此连接采集"
                      : defaultCapture
                        ? "开启此连接采集"
                        : "为此连接开启 30 分钟"}
                </Button>
                <Button size="sm" variant="link" asChild>
                  <a href="#/settings?tab=storage">管理正文留存</a>
                </Button>
              </div>
              {adjustment?.error && (
                <p
                  role="alert"
                  className="wrap-anywhere text-label text-fg-muted"
                >
                  {adjustment.error}
                </p>
              )}
            </section>
          )}
          <ContextSummary
            exchange={requestHttp}
            request={request}
            attempt={upstream ? attempt : undefined}
          />
          {gateway && diagnostics && (
            <>
              <CapturedPayload
                label={upstream ? "本次尝试发送" : "客户端提交"}
                exchange={requestHttp}
              />
              <CapturedPayload
                label={upstream ? "Provider 返回" : "网关返回客户端"}
                exchange={responseHttp}
              />
            </>
          )}
          <NativeRequestContext
            request={request}
            attemptId={upstream ? attemptId : null}
            allowed={canReadSessionCalls}
            returnTo={fullHref}
            onFollow={onFollow}
          />
        </div>
      </TabPanel>
      <TabPanel value="routing" className={panelClass}>
        {tab === "routing" && routing(inspectAttempt)}
      </TabPanel>
    </Tabs>
  );
}
