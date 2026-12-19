import { useRef, useState } from "react";
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Checkbox } from "@/components/ui/checkbox";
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
import {
  InfoItem,
  InfoItemContent,
  InfoItemDescription,
  InfoItemLeading,
  InfoItemTitle,
  InfoItemTrailing,
} from "@/components/ui/info-item";
import { useIcon } from "@/lib/icon-context";
import { routingPolicyApi } from "@/features/model-services/api";
import { backendReadEpoch } from "@/shared/lib/backend-recovery";
import { EntityMark } from "@/shared/ui/entity-mark";
import { fullPluginsApi, pluginsApi, pluginUploadsApi } from "./api";
import { PermissionSummary } from "./controls";
import { sourcePluginName } from "./bundled-sources";
import type { PluginUploadReview } from "./types";

export type UploadedPluginIdentity = {
  kind: "plugin" | "source" | "policy";
  digest: string;
};

export function PluginAdmissionRules() {
  return (
    <div className="space-y-2 text-label">
      <p className="font-medium text-fg-default">插件标准与准入规则</p>
      <ul className="list-disc space-y-1.5 pl-5 text-fg-muted">
        <li>
          使用 .laplug
          插件包，声明唯一标识、发布者、版本、兼容的宿主接口、能力、依赖和所需权限。
        </li>
        <li>
          上传时验证包结构、文件摘要、签名及发布者；版本、能力或权限不受支持的包不能安装。
        </li>
        <li>
          确认来源与权限后安装并启用；需要文件、账户或模型服务时，再由你选择并授权具体资源。
        </li>
        <li>
          插件在受限环境中运行，不能自行读取本机文件或凭据。初始化失败保持未运行状态，错误结果不能冒充成功。
        </li>
        <li>“系统自带”和“用户上传”由应用记录，插件不能自行声明为系统功能。</li>
      </ul>
    </div>
  );
}

export function PluginUpload({
  storeId,
  installedPackage,
  onUploaded,
  disabled = false,
  onBusyChange,
}: {
  storeId?: string;
  installedPackage: (
    kind: UploadedPluginIdentity["kind"],
    id: string,
  ) => { digest: string; manifest: { version: string } } | undefined;
  onUploaded: (identity: UploadedPluginIdentity) => Promise<void>;
  disabled?: boolean;
  onBusyChange?: (busy: boolean) => void;
}) {
  const Upload = useIcon("upload");
  const [review, setReview] = useState<PluginUploadReview | null>(null);
  const [approve, setApprove] = useState(false);
  const [approveGatewayLogs, setApproveGatewayLogs] = useState(false);
  const [approveDeliverables, setApproveDeliverables] = useState(false);
  const [approveSkills, setApproveSkills] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const gate = useRef(false);
  const reviewEpoch = useRef<symbol | null>(null);
  const reviewName =
    review?.kind === "source"
      ? sourcePluginName(review.review)
      : (review?.review.manifest.displayName ?? "");
  const current =
    review && installedPackage(review.kind, review.review.manifest.id);
  const replacing = current && current.digest !== review?.review.digest;
  const inspect = async () => {
    if (gate.current || disabled) return;
    gate.current = true;
    setBusy(true);
    onBusyChange?.(true);
    setError(null);
    setApprove(false);
    setApproveGatewayLogs(false);
    setApproveDeliverables(false);
    setApproveSkills(false);
    try {
      const epoch = backendReadEpoch();
      const result = await pluginUploadsApi.inspect();
      if (epoch !== backendReadEpoch())
        throw Error("后台连接或功能状态已变化，请重新选择插件并核对。");
      reviewEpoch.current = epoch;
      setReview(result);
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : String(reason));
    } finally {
      setBusy(false);
      onBusyChange?.(false);
      gate.current = false;
    }
  };
  const install = async () => {
    if (!review || gate.current) return;
    const requireContext = () => {
      if (reviewEpoch.current !== backendReadEpoch())
        throw Error("后台连接或功能状态已变化，未继续执行；请重新读取并核对。");
    };
    gate.current = true;
    setBusy(true);
    onBusyChange?.(true);
    setError(null);
    let installed = false;
    const identity = { kind: review.kind, digest: review.review.digest };
    try {
      requireContext();
      const pkg = review.review;
      if (review.kind === "plugin") {
        await pluginsApi.install({
          packageRef: pkg.packageRef,
          digest: pkg.digest,
          approvePublisher: approve,
        });
        installed = true;
        requireContext();
        await pluginsApi.change({
          pluginId: pkg.manifest.id,
          digest: pkg.digest,
          action: "enable",
        });
      } else if (review.kind === "source") {
        if (!pkg.signingKey) throw Error("此插件需要有效的发布者签名。");
        await fullPluginsApi.install({
          packageRef: pkg.packageRef,
          digest: pkg.digest,
          approvePublisher: approve,
          expectedSigningKey: pkg.signingKey,
        });
        installed = true;
        requireContext();
        await fullPluginsApi.change({
          package: { pluginId: pkg.manifest.id, digest: pkg.digest },
          action: "enable",
        });
      } else {
        if (!storeId)
          throw Error("当前后台的插件配置尚未读取完成，请重新读取后再安装。");
        if (!pkg.signingKey) throw Error("此插件需要有效的发布者签名。");
        await routingPolicyApi.perform({
          kind: "install",
          storeId,
          packageRef: pkg.packageRef,
          digest: pkg.digest,
          expectedSigningKey: pkg.signingKey,
          approvePublisher: approve,
        });
        installed = true;
        requireContext();
        await routingPolicyApi.perform({
          kind: "state",
          storeId,
          package: { pluginId: pkg.manifest.id, digest: pkg.digest },
          action: "enable",
        });
      }
      setReview(null);
      await onUploaded(identity);
    } catch (reason) {
      setReview(null);
      setError(
        `${installed ? "插件已安装，启用结果待核查。请在列表中重新读取状态。" : "安装结果尚未确认，请重新读取列表核对。"} ${reason instanceof Error ? reason.message : String(reason)}`,
      );
      await onUploaded(identity);
    } finally {
      setBusy(false);
      onBusyChange?.(false);
      gate.current = false;
    }
  };
  return (
    <>
      <Button
        size="sm"
        leadingIcon={Upload}
        loading={busy}
        disabled={disabled}
        onClick={() => void inspect()}
      >
        上传插件
      </Button>
      {error && (
        <Alert status="warning">
          <AlertTitle>插件操作未完成</AlertTitle>
          <AlertDescription>{error}</AlertDescription>
        </Alert>
      )}
      <Dialog
        open={!!review}
        onOpenChange={(open) => !open && !busy && setReview(null)}
      >
        <DialogContent
          size="lg"
          className="flex max-h-[calc(100dvh-2rem)] flex-col"
        >
          <DialogHeader className="shrink-0">
            <DialogTitle>
              {replacing ? "确认更新插件" : "确认安装并启用插件"}
            </DialogTitle>
            <DialogDescription>
              {replacing
                ? `当前版本为 ${current.manifest.version}。新版本启用成功后将替换当前版本，插件列表只保留一项。`
                : "包校验已通过。确认发布者与权限后安装，文件和账户另行授权。"}
              {replacing &&
                review?.review.manifest.capabilities?.includes(
                  "activity.journal@1",
                ) &&
                " 同一发布者签名的升级会保留笔记。权限和发送范围不变时，继续使用现有发送授权。"}
            </DialogDescription>
          </DialogHeader>
          {review && (
            <div className="min-h-0 space-y-4 overflow-y-auto">
              <div className="rounded-lg border border-border-subtle bg-surface-base p-3">
                <InfoItem className="px-0 py-0">
                  <InfoItemLeading className="size-9 rounded-lg border border-border-subtle bg-surface-raised">
                    <EntityMark kind="skill" name={reviewName} size={18} />
                  </InfoItemLeading>
                  <InfoItemContent>
                    <InfoItemTitle>
                      {reviewName} · {review.review.manifest.version}
                    </InfoItemTitle>
                    <InfoItemDescription>来源：用户上传</InfoItemDescription>
                  </InfoItemContent>
                  <InfoItemTrailing>
                    <Badge size="sm">
                      {review.kind === "policy"
                        ? "路由策略"
                        : review.kind === "source"
                          ? "会话来源"
                          : "扩展插件"}
                    </Badge>
                  </InfoItemTrailing>
                </InfoItem>
              </div>

              {reviewEpoch.current !== backendReadEpoch() && (
                <Alert status="warning" role="alert">
                  <AlertDescription>
                    后台连接或功能状态已变化，请关闭弹层并重新上传核对。
                  </AlertDescription>
                </Alert>
              )}
              {review.kind === "policy" && !storeId && (
                <Alert status="warning" role="alert">
                  <AlertDescription>
                    后台插件配置尚未就绪，请重新读取插件目录后再安装。
                  </AlertDescription>
                </Alert>
              )}

              <DetailList>
                <DetailListItem>
                  <DetailListLabel>发布者</DetailListLabel>
                  <DetailListValue>
                    {review.review.manifest.publisher}
                  </DetailListValue>
                </DetailListItem>
                <DetailListItem>
                  <DetailListLabel>签名公钥</DetailListLabel>
                  <DetailListValue className="break-all font-mono text-label">
                    {review.review.signingKey ?? "未签名开发包"}
                  </DetailListValue>
                </DetailListItem>
                <DetailListItem>
                  <DetailListLabel>包摘要</DetailListLabel>
                  <DetailListValue className="break-all font-mono text-label">
                    {review.review.digest}
                  </DetailListValue>
                </DetailListItem>
              </DetailList>

              {review.kind === "policy" ? (
                <p className="text-label text-fg-muted">
                  对模型服务提供的有限候选进行排序，不获得文件、网络或凭据访问；启用后仍需在模型服务中明确绑定。
                </p>
              ) : (
                <PermissionSummary manifest={review.review.manifest} />
              )}

              {review.review.signingKey && !review.review.trustedPublisher && (
                <label className="flex cursor-pointer items-center gap-2.5 rounded-lg border border-border-subtle bg-surface-base px-3.5 py-2.5 text-body font-medium text-fg-default">
                  <Checkbox
                    checked={approve}
                    onCheckedChange={(value) => setApprove(value === true)}
                  />
                  <span>我已核对并信任此发布者公钥</span>
                </label>
              )}
              {review.review.trustedPublisher && (
                <p className="text-label text-fg-muted">
                  此公钥已在当前数据目录受信任。
                </p>
              )}
              {review.review.manifest.permissions?.some(
                (permission) => permission.kind === "gateway.logs.read-all",
              ) && (
                <label className="flex cursor-pointer items-center gap-2.5 rounded-lg border border-warning-border/35 bg-alert-warning-surface px-3.5 py-2.5 text-body font-medium text-fg-warning">
                  <Checkbox
                    checked={approveGatewayLogs}
                    onCheckedChange={(value) =>
                      setApproveGatewayLogs(value === true)
                    }
                  />
                  <span>
                    我已知晓并同意此插件跨所有 Agent
                    读取本机全部网关日志及已观测会话活动
                  </span>
                </label>
              )}
              {review.review.manifest.capabilities.includes(
                "skills.observation@1",
              ) && (
                <label className="flex cursor-pointer items-center gap-2.5 rounded-lg border border-warning-border/35 bg-alert-warning-surface px-3.5 py-2.5 text-body font-medium text-fg-warning">
                  <Checkbox
                    checked={approveSkills}
                    onCheckedChange={(value) =>
                      setApproveSkills(value === true)
                    }
                  />
                  <span>
                    我同意汇总已授权会话的 Skill 调用摘要
                    {review.review.manifest.requires?.includes(
                      "host.skill-insights@1",
                    )
                      ? "、观测依据、回复位置及 Token 用量，并在本机保存反馈。"
                      : "。"}
                    {review.review.manifest.requires?.includes(
                      "host.skill-quality@1",
                    ) && "同意本机评测并保存规则、版本标注、样本及基准结果。"}
                  </span>
                </label>
              )}
              {review.review.manifest.permissions?.some(
                (permission) => permission.kind === "deliverables.read",
              ) && (
                <label className="flex cursor-pointer items-center gap-2.5 rounded-lg border border-warning-border/35 bg-alert-warning-surface px-3.5 py-2.5 text-body font-medium text-fg-warning">
                  <Checkbox
                    checked={approveDeliverables}
                    onCheckedChange={(value) =>
                      setApproveDeliverables(value === true)
                    }
                  />
                  <span>
                    {review.review.manifest.capabilities.includes(
                      "skills.observation@1",
                    )
                      ? "我同意关联同回合的文件写入记录及路径。"
                      : "我同意汇总已授权来源的写入记录。核验文件与 Git 需要另选项目目录。"}
                  </span>
                </label>
              )}
            </div>
          )}
          <DialogFooter className="shrink-0">
            <Button
              variant="ghost"
              disabled={busy}
              onClick={() => setReview(null)}
            >
              取消
            </Button>
            <Button
              loading={busy}
              disabled={
                !review ||
                reviewEpoch.current !== backendReadEpoch() ||
                (review.kind === "policy" && !storeId) ||
                (!!review.review.signingKey &&
                  !review.review.trustedPublisher &&
                  !approve) ||
                (!!review.review.manifest.permissions?.some(
                  (permission) => permission.kind === "gateway.logs.read-all",
                ) &&
                  !approveGatewayLogs) ||
                (review.review.manifest.capabilities.includes(
                  "skills.observation@1",
                ) &&
                  !approveSkills) ||
                (!!review.review.manifest.permissions?.some(
                  (permission) => permission.kind === "deliverables.read",
                ) &&
                  !approveDeliverables)
              }
              onClick={() => void install()}
            >
              {replacing ? "更新并启用" : "安装并启用"}
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </>
  );
}
