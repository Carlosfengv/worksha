import { useEffect, useRef, useState } from "react";
import { Alert, AlertDescription } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import {
  DetailList,
  DetailListItem,
  DetailListLabel,
  DetailListValue,
} from "@/components/ui/detail-list";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { useSharedRead } from "@/shared/hooks/use-shared-read";
import { providersApi } from "@/features/providers/api";
import { providerStatusResource } from "@/features/providers/queries";
import { LocalTokenRecovery } from "@/features/providers/components/local-token-recovery";
import { ConfigCleanupNotice } from "@/features/providers/components/provider-config-details";
import {
  captureLocalTokenSource,
  requireLocalTokenSource,
  type LocalTokenSource,
} from "@/features/providers/local-token-operation";
import type { ProviderTransaction } from "@/features/providers/types";
import { useIamAction } from "./actions";
import { iamApi } from "./api";
import type { IamBindingAgent, RemoteModelService } from "./types";

export function IamAgentBinding({
  agentId,
  service,
  close,
}: {
  agentId: IamBindingAgent;
  service: RemoteModelService;
  close: () => void;
}) {
  const isOpenCode = agentId === "opencode";
  const name = isOpenCode ? "OpenCode" : "Claude Code";
  const connectionHref = `#/agents/${isOpenCode ? "opencode-cli" : "claude-code-cli"}?tab=connection`;
  const status = useSharedRead(providerStatusResource);
  const action = useIamAction();
  const source = useRef<LocalTokenSource | null>(null);
  const [preview, setPreview] = useState<ProviderTransaction | null>(null);
  useEffect(
    () => () => {
      if (source.current) source.current.active = false;
    },
    [],
  );
  const config = status.data?.configs.find((item) => item.agentId === agentId);
  const pending = status.data?.transactions.find(
    (item) => item.agentId === agentId && item.state === "pending",
  );
  const transaction =
    preview ??
    (pending?.provider?.id === service.bindingTargetId ? pending : undefined);
  const applied = transaction?.state === "applied";
  const ready =
    !!config?.revision && !config.error && !status.error && !status.loading;
  const prepare = () => {
    if (!config?.revision || !service.bindingTargetId || pending) return;
    const origin = captureLocalTokenSource(status.data?.localTokenProtocol);
    source.current = origin;
    return iamApi
      .prepareBinding(
        {
          agentId,
          expectedRevision: config.revision,
          bindingTargetId: service.bindingTargetId,
          model: service.model,
        },
        origin,
      )
      .then(setPreview);
  };
  const switchConfig = (kind: "cancel" | "apply") => {
    if (!transaction) return;
    void action.run(async () => {
      // A prepared transaction must remain in its original local credential scope.
      if (source.current) requireLocalTokenSource(source.current);
      const identity = transaction.localTokenOperation;
      const protocol = status.data?.localTokenProtocol;
      if (
        !identity ||
        identity.storeId !== protocol?.storeId ||
        identity.namespaceId !== protocol.namespaceId
      ) {
        throw Error("请连接原后台并核查本机配置后再继续。");
      }
      const result = await providersApi.providerSwitchAction(
        transaction.id,
        kind,
      );
      setPreview(kind === "apply" ? result : null);
      await status.invalidate();
      if (kind === "cancel") close();
    });
  };

  return (
    <Dialog
      open
      onOpenChange={(open) => {
        if (!open && !action.busy) close();
      }}
    >
      <DialogContent size="lg">
        <DialogHeader>
          <DialogTitle>
            {applied ? `${name} 配置已写入` : `绑定 ${name}`}
          </DialogTitle>
          <DialogDescription>
            {service.name}。配置预览会保存加密备份。
            {isOpenCode
              ? "CLI 与桌面端共用这份配置，请退出两端后确认应用。"
              : "请退出 Claude Code 后确认应用。"}
          </DialogDescription>
        </DialogHeader>
        <div className="min-w-0 space-y-3">
          <DetailList>
            <DetailListItem>
              <DetailListLabel>{name} 配置</DetailListLabel>
              <DetailListValue className="wrap-anywhere">
                {transaction?.before.path ??
                  config?.path ??
                  "正在读取配置路径…"}
              </DetailListValue>
            </DetailListItem>
            {transaction?.routing && (
              <DetailListItem>
                <DetailListLabel>本机入口</DetailListLabel>
                <DetailListValue className="wrap-anywhere font-mono text-label">
                  {transaction.routing.localEndpoint}
                </DetailListValue>
              </DetailListItem>
            )}
          </DetailList>
          {transaction ? (
            <ConfigCleanupNotice transaction={transaction} />
          ) : null}
          {!isOpenCode && !service.capabilities.tools && (
            <p className="text-label text-fg-muted">
              此服务仅支持文本。请使用 <code>--tools ""</code> 启动 Claude
              Code。
            </p>
          )}
          {(action.error || status.error || config?.error) && (
            <Alert status="danger" role="alert">
              <AlertDescription>
                {action.error ?? status.error ?? config?.error}
              </AlertDescription>
            </Alert>
          )}
          {pending && !transaction && (
            <Alert status="warning">
              <AlertDescription>
                {name} 有待处理的配置事务。请在配置备份与恢复中继续。
              </AlertDescription>
            </Alert>
          )}
          {applied && (
            <p className="text-label text-fg-muted">
              重新打开 {name} 即可使用此连接。调用时请保持 Local Agent
              运行并登录该 Host。
            </p>
          )}
          {!transaction && (
            <LocalTokenRecovery
              protocol={status.data?.localTokenProtocol}
              agentId={agentId}
              onPreview={(found) => {
                if (found.provider?.id === service.bindingTargetId)
                  setPreview(found);
                void status.invalidate();
              }}
            />
          )}
        </div>
        <DialogFooter>
          <Button size="sm" variant="link" asChild>
            <a href={connectionHref} onClick={close}>
              配置备份与恢复
            </a>
          </Button>
          <Button
            size="sm"
            variant="secondary"
            onClick={close}
            disabled={action.busy}
          >
            {applied ? "完成" : "关闭"}
          </Button>
          {!applied &&
            (transaction ? (
              <>
                <Button
                  size="sm"
                  variant="tertiary"
                  onClick={() => switchConfig("cancel")}
                  disabled={action.busy}
                >
                  撤销预览
                </Button>
                <Button
                  size="sm"
                  onClick={() => switchConfig("apply")}
                  disabled={action.busy || !ready}
                >
                  确认写入
                </Button>
              </>
            ) : (
              <Button
                size="sm"
                onClick={() =>
                  void action.run(async () => {
                    try {
                      await prepare();
                    } finally {
                      await status.invalidate();
                    }
                  })
                }
                disabled={action.busy || !ready || !!pending}
              >
                生成配置预览
              </Button>
            ))}
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
