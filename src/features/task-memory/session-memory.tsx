import { useState } from "react";
import { Button } from "@/components/ui/button";
import { useAgentDirectory } from "@/shared/hooks/use-agent-directory";
import { ActivityDetails } from "./session-activity";
import type { AutomationOptions, Ref } from "./types";

export function SessionMemory({
  session,
  services,
  busy,
  open,
  makeTemporary,
  retry,
  rate,
  mark,
  toggle,
}: {
  session: NonNullable<AutomationOptions["session"]>;
  services: AutomationOptions["services"];
  busy: boolean;
  open: (ref: Ref) => void;
  makeTemporary: () => void;
  retry: (token: string) => void;
  rate: React.ComponentProps<typeof ActivityDetails>["rate"];
  mark: React.ComponentProps<typeof ActivityDetails>["mark"];
  toggle: React.ComponentProps<typeof ActivityDetails>["toggle"];
}) {
  const { sourceName } = useAgentDirectory();
  const [confirm, setConfirm] = useState(false);
  const { source, temporary, usage } = session;
  return (
    <section aria-label="本次会话" className="space-y-2 text-body">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <h3 className="min-w-0 break-words font-medium">
          {source.project} · {sourceName(source.agent)} · {source.title}
        </h3>
        {!temporary && !confirm && (
          <Button
            variant="secondary"
            size="sm"
            disabled={busy}
            onClick={() => setConfirm(true)}
          >
            设为临时会话
          </Button>
        )}
      </div>
      {temporary ? (
        <p role="status">临时会话 · 不读取或保存记忆，原对话保留。</p>
      ) : confirm ? (
        <div className="space-y-2">
          <p>
            此对话不再读写记忆，来自它的记忆将停用。已发送的内容无法收回。此操作不可撤销。
          </p>
          <div className="flex gap-2">
            <Button
              disabled={busy}
              variant="secondary"
              onClick={() => setConfirm(false)}
            >
              取消
            </Button>
            <Button disabled={busy} onClick={makeTemporary}>
              确认设为临时
            </Button>
          </div>
        </div>
      ) : (
        <ActivityDetails
          retry={retry}
          busy={busy}
          rate={rate}
          mark={mark}
          toggle={toggle}
          session={session}
          service={
            usage
              ? (services.find((s) => s.id === usage.version)?.label ??
                "原服务版本已变更")
              : undefined
          }
          action={(row) => (
            <Button
              variant="secondary"
              size="sm"
              disabled={busy}
              onClick={() => open(row)}
            >
              {"references" in row ? "这条记忆错了" : "查看来源与更正"}
            </Button>
          )}
        />
      )}
    </section>
  );
}
