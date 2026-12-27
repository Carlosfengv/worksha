import { useEffect, useRef, useState } from "react";
import {
  Combobox,
  ComboboxInput,
  ComboboxContent,
  ComboboxList,
  ComboboxItem,
  ComboboxEmpty,
} from "@/components/ui/combobox";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Textarea } from "@/components/ui/textarea";
import { useIcon } from "@/lib/icon-context";
import { useBackendReadEpoch } from "@/shared/hooks/use-backend-read-epoch";
import { conversationApi } from "./api";
import {
  agentLabels,
  type Agent,
  type Conversation,
  type ConversationModel,
} from "./types";

type Props = {
  onFinished: () => void;
  excerpt?: string;
} & (
  | { sessionId: string; agent: Agent; onOpen?: (id: string) => void }
  | { sessionId?: never; agent?: never; onOpen: (id: string) => void }
);

type Exchange = { question: string; answer: string; id: string };
const message = (error: unknown) =>
  error instanceof Error ? error.message : String(error);
const active = (thread: Conversation | null) =>
  thread?.phase === "running" || thread?.phase === "stopping";
const release = (permit: string) =>
  void conversationApi.close(permit).catch(() => {});

function GatewayModels({
  models,
  chosen,
  onSelect,
  disabled,
}: {
  models: ConversationModel[];
  chosen: string | null;
  onSelect: (key: string | null) => void;
  disabled: boolean;
}) {
  const labels = new Map(
    models.map((m) => [m.key, m.model + " · " + m.destination]),
  );
  return (
    <div className="space-y-2">
      <p className="text-label font-medium">Worksha 网关 · 选择模型和接收方</p>
      {models.length <= 4 ? (
        <div
          className="flex flex-col gap-1.5"
          role="group"
          aria-label="网关模型"
        >
          {models.map((m) => (
            <Button
              key={m.key}
              variant={m.key === chosen ? "primary" : "secondary"}
              disabled={disabled}
              aria-pressed={chosen === m.key}
              onClick={() => onSelect(m.key)}
            >
              <span className="truncate" title={labels.get(m.key)}>
                {labels.get(m.key)}
              </span>
            </Button>
          ))}
        </div>
      ) : (
        <Combobox<string>
          items={models.map((m) => m.key)}
          value={chosen}
          itemToStringLabel={(key) => labels.get(key) ?? ""}
          onValueChange={onSelect}
          disabled={disabled}
        >
          <ComboboxInput aria-label="网关模型" placeholder="搜索模型或接收方" />
          <ComboboxContent>
            <ComboboxEmpty>没有匹配的模型</ComboboxEmpty>
            <ComboboxList>
              {(key) => (
                <ComboboxItem key={key} value={key}>
                  {labels.get(key)}
                </ComboboxItem>
              )}
            </ComboboxList>
          </ComboboxContent>
        </Combobox>
      )}
    </div>
  );
}
export function AgentConversation(props: Props) {
  const Plus = useIcon("plus");
  const epoch = useBackendReadEpoch();
  const [open, setOpen] = useState<symbol | null>(null);
  const title = props.sessionId ? "继续对话" : "新建对话";
  return (
    <>
      <Button
        size="sm"
        leadingIcon={props.sessionId ? undefined : Plus}
        onClick={() => setOpen(epoch)}
      >
        {title}
      </Button>
      {open === epoch && <Composer {...props} close={() => setOpen(null)} />}
    </>
  );
}

function Composer({
  agent,
  sessionId,
  excerpt,
  onFinished,
  onOpen,
  close,
}: Props & { close: () => void }) {
  const [selected, select] = useState<Agent>(agent ?? "opencode");
  const handoff = agent === "claude" && selected === "opencode";
  const [catalog, setCatalog] = useState<ConversationModel[] | null>(null);
  const [choice, setChoice] = useState<string | null>(null);
  const [lookupError, setLookupError] = useState("");
  const [retry, setRetry] = useState(0);
  const [thread, setThread] = useState<Conversation | null>(null);
  const [error, setError] = useState("");
  const [pending, setPending] = useState(false);
  const [draft, setDraft] = useState("");
  const [history, setHistory] = useState<Exchange[]>([]);
  const transcript = useRef<HTMLDivElement>(null);
  const input = useRef<HTMLTextAreaElement>(null);
  const owner = useRef<Conversation | null>(null);
  const locked = useRef(false);
  const mounted = useRef(false);
  const busy = active(thread);
  const pinnedSession = !!sessionId && agent === "opencode";
  const blocked =
    !pinnedSession &&
    (!catalog || (!!catalog.length && !choice) || (handoff && !choice));
  useEffect(() => {
    if (thread || pinnedSession) return;
    let current = true;
    conversationApi
      .models(selected)
      .then((models) => {
        if (!current) return;
        setCatalog(models);
        setChoice(models.find((m) => m.selected)?.key ?? null);
      })
      .catch((reason) => {
        if (current) setLookupError(message(reason));
      });
    return () => {
      current = false;
    };
  }, [selected, pinnedSession, thread, retry]);

  const changeAgent = (next: Agent) => {
    if (next === selected) return;
    setError("");
    setLookupError("");
    setChoice(null);
    setCatalog(null);
    select(next);
  };
  const writable = thread?.phase === "ready" || thread?.phase === "completed";
  const text = draft.trim();
  const invalid = text.startsWith("/")
    ? "仅支持文本消息，不能执行斜杠命令。"
    : new TextEncoder().encode(text).length > 24576
      ? "消息超过 24 KB，请缩短后发送。"
      : "";

  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
      if (owner.current) release(owner.current.permit);
    };
  }, []);
  useEffect(() => {
    const container = transcript.current;
    if (container) container.scrollTop = container.scrollHeight;
  }, [thread?.answer, history]);
  useEffect(() => {
    if (writable) input.current?.focus();
  }, [writable]);

  function publish(next: Conversation) {
    if (!mounted.current) {
      release(next.permit);
      return;
    }
    owner.current = next;
    setThread(next);
    if (!active(next) && next.phase !== "ready") {
      setHistory((prior) =>
        prior.map((item) =>
          item.id === next.operationId
            ? { ...item, answer: next.answer }
            : item,
        ),
      );
    }
  }

  useEffect(() => {
    if (!thread || !active(thread) || pending || error) return;
    let current = true;
    const timer = window.setTimeout(async () => {
      try {
        const fresh = await conversationApi.operate({
          kind: "read",
          permit: thread.permit,
          operationId: thread.operationId,
        });
        if (current && !locked.current) publish(fresh);
      } catch (reason) {
        if (current && !locked.current) setError(message(reason));
      }
    }, 450);
    return () => {
      current = false;
      window.clearTimeout(timer);
    };
  }, [thread, pending, error]);

  async function run(kind: "prepare" | "send" | "stop" | "read") {
    if (locked.current) return;
    locked.current = true;
    setPending(true);
    setError("");
    try {
      if (kind === "prepare") {
        const ready = await conversationApi.prepare(
          selected,
          sessionId ?? null,
          choice,
          handoff,
        );
        if (ready) publish(ready);
      } else if (thread && kind === "send" && text && !invalid && writable) {
        const operationId = crypto.randomUUID();
        const next: Conversation = {
          ...thread,
          operationId,
          phase: "running",
          answer: "",
        };
        // Once IPC starts, only query this operation. A lost reply is never a retry grant.
        publish(next);
        setHistory((items) => [
          ...items.slice(-19),
          { id: operationId, question: text, answer: "" },
        ]);
        setDraft("");
        publish(
          await conversationApi.operate({
            kind,
            permit: thread.permit,
            operationId,
            revision: thread.revision,
            text,
          }),
        );
      } else if (thread && (kind === "stop" || kind === "read")) {
        publish(
          await conversationApi.operate({
            kind,
            permit: thread.permit,
            operationId: thread.operationId,
          }),
        );
      }
    } catch (reason) {
      setError(message(reason));
    } finally {
      locked.current = false;
      setPending(false);
    }
  }
  function finish(view = false) {
    if (locked.current || (busy && !error)) return;
    close();
    if (thread?.operationId) {
      onFinished();
      if (view) onOpen?.(thread.sessionId);
    }
  }
  const name = agentLabels[selected];
  return (
    <Dialog
      open
      onOpenChange={(next) => {
        if (!next) finish();
      }}
    >
      <DialogContent
        size="lg"
        className="flex max-h-[90dvh] flex-col gap-4 overflow-y-auto"
      >
        <DialogHeader>
          <DialogTitle>
            {thread ? name : sessionId ? "继续对话" : "新建对话"}
          </DialogTitle>
          <DialogDescription>
            {thread ? (
              <span className="break-all">
                {thread.model} · {thread.destination}
                {thread.gateway && " · Worksha 网关"} · v{thread.version}
                <br />
                {thread.project}
              </span>
            ) : handoff ? (
              "在原项目新建 OpenCode 会话。可在授权后手动带入对话摘录，原 Claude Code 记录保持不变。"
            ) : sessionId ? (
              `将核对 ${name} 的原始会话和项目目录，确认后可在原会话发送消息。`
            ) : (
              "选择 Agent 和可信的项目目录。确认连接后再输入消息。"
            )}
          </DialogDescription>
        </DialogHeader>
        {!thread && (
          <>
            {(!sessionId || agent === "claude") && (
              <div className="flex gap-2" role="group" aria-label="选择 Agent">
                {(sessionId
                  ? (["claude", "opencode"] as const)
                  : (["opencode", "claude"] as const)
                ).map((id) => (
                  <Button
                    key={id}
                    variant={selected === id ? "primary" : "secondary"}
                    aria-pressed={selected === id}
                    disabled={pending}
                    onClick={() => changeAgent(id)}
                  >
                    {sessionId
                      ? id === "opencode"
                        ? "转到 OpenCode"
                        : "继续原会话"
                      : agentLabels[id]}
                  </Button>
                ))}
              </div>
            )}
            <p className="text-label text-fg-muted">
              {selected === "opencode"
                ? "需要运行 OpenCode Desktop 2.x 本机服务。仅可继续已明确禁用工具的会话。"
                : "通过 Worksha 网关使用 Claude Code 时，只支持本人直付的官方 Claude 模型。其他模型可使用 OpenCode。"}
            </p>
            {!pinnedSession && !catalog && !lookupError && (
              <p role="status" className="text-label text-fg-muted">
                正在核对模型与接收方…
              </p>
            )}
            {lookupError && (
              <p role="alert" className="text-label text-fg-danger">
                {lookupError}
              </p>
            )}
            {handoff && catalog?.length === 0 && (
              <p role="alert" className="text-label text-fg-danger">
                请先将 OpenCode 连接到当前 Worksha 的多模型服务。
              </p>
            )}
            {catalog && catalog.length > 0 && (
              <GatewayModels
                models={catalog}
                chosen={choice}
                onSelect={setChoice}
                disabled={pending}
              />
            )}
          </>
        )}
        {thread && (
          <>
            {history.length > 0 && (
              <div
                ref={transcript}
                role="log"
                aria-label="本次对话"
                className="max-h-[38dvh] min-h-24 space-y-4 overflow-y-auto border-y border-border py-3 text-body"
              >
                {history.map((item) => (
                  <div
                    key={item.id}
                    className="space-y-2 break-words whitespace-pre-wrap"
                  >
                    <p className="ml-auto w-fit max-w-11/12 rounded-lg bg-surface-raised px-3 py-2">
                      {item.question}
                    </p>
                    <p>
                      {item.answer ||
                        (thread.operationId === item.id && thread.answer) ||
                        (busy ? "等待回复…" : "未收到文本回复")}
                    </p>
                  </div>
                ))}
              </div>
            )}
            {handoff && writable && !history.length && (
              <div className="space-y-2">
                <p className="text-label text-fg-muted">
                  只发送下方输入框中的内容。可带入当前已加载的最后 4
                  条完整对话消息，请核对并删去敏感信息后再发送。
                </p>
                {excerpt && (
                  <Button
                    size="sm"
                    variant="secondary"
                    disabled={!!draft || pending}
                    onClick={() => {
                      setDraft(excerpt);
                      input.current?.focus();
                    }}
                  >
                    带入对话摘录
                  </Button>
                )}
              </div>
            )}
            {writable && (
              <Textarea
                ref={input}
                value={draft}
                aria-label="消息"
                rows={handoff && !history.length ? 7 : 3}
                placeholder={
                  sessionId || history.length
                    ? "继续这条会话…"
                    : "输入第一条消息…"
                }
                onChange={(event) => setDraft(event.target.value)}
                onKeyDown={(event) => {
                  if (
                    event.key === "Enter" &&
                    event.metaKey &&
                    !event.nativeEvent.isComposing &&
                    !event.repeat
                  ) {
                    event.preventDefault();
                    void run("send");
                  }
                }}
              />
            )}
            <p role="status" className="text-label text-fg-muted">
              {thread.error ||
                invalid ||
                (busy
                  ? thread.phase === "stopping"
                    ? "正在确认停止…"
                    : "正在等待 Agent 回复…"
                  : "仅发送文本，禁用工具。消息保存在 Agent 原生历史中。⌘ Enter 发送")}
            </p>
          </>
        )}
        {error && (
          <p role="alert" className="text-label text-fg-danger">
            {error}
            {busy && " 结果待核对，请勿重复发送。"}
          </p>
        )}
        <DialogFooter>
          {thread?.phase === "completed" &&
            onOpen &&
            (!sessionId || handoff) && (
              <Button variant="tertiary" onClick={() => finish(true)}>
                {handoff ? "查看新会话" : "查看原会话"}
              </Button>
            )}
          <Button
            variant="tertiary"
            disabled={pending || (busy && !error)}
            onClick={() => finish()}
          >
            {thread ? "关闭" : "取消"}
          </Button>
          {!thread && lookupError && (
            <Button
              variant="secondary"
              onClick={() => {
                setLookupError("");
                setRetry((n) => n + 1);
              }}
            >
              重新核对
            </Button>
          )}
          {!thread && !lookupError && (
            <Button
              loading={pending}
              disabled={blocked}
              onClick={() => void run("prepare")}
            >
              {handoff
                ? "核对新会话"
                : sessionId
                  ? "核对并授权"
                  : "选择项目目录"}
            </Button>
          )}
          {writable && (
            <Button
              disabled={!text || !!invalid || pending}
              onClick={() => void run("send")}
            >
              发送
            </Button>
          )}
          {busy && error && (
            <Button disabled={pending} onClick={() => void run("read")}>
              查询本轮
            </Button>
          )}
          {busy && thread?.phase !== "stopping" && (
            <Button disabled={pending} onClick={() => void run("stop")}>
              停止本轮
            </Button>
          )}
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
