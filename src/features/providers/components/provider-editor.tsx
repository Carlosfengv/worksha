import { useEffect, useId, useRef, useState } from "react";
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { FieldGroup, Fieldset } from "@/components/ui/field";
import { useWorkspaceNavigation } from "@/shared/hooks/use-workspace-navigation";
import { EntityMark } from "@/shared/ui/entity-mark";
import {
  useProviderEditor,
  type ProviderEditorProps,
} from "../hooks/use-provider-editor";
import { CredentialDiscovery } from "./credential-discovery";
import { CredentialNamespaceRecovery } from "./credential-namespace-recovery";
import { CredentialRecovery } from "./credential-recovery";
import { ProviderCatalogSourceFields } from "./provider-catalog-source-fields";
import { ProviderConnectionFields } from "./provider-connection-fields";
import { ProviderModelFields } from "./provider-model-fields";
import { ProviderWriteStatus } from "./provider-write-status";

export const providerWizardFormId = "new-provider-wizard";

export function ProviderEditor(
  props: ProviderEditorProps & {
    guidedCreation?: boolean;
    continueLabel?: string;
  },
) {
  const editor = useProviderEditor(props);
  const guided = props.guidedCreation && !props.provider.configured;
  const { setDirty } = useWorkspaceNavigation();
  const titleId = useId();
  const recoveryId = useId();
  const validationId = useId();
  const titleRef = useRef<HTMLHeadingElement>(null);
  const feedbackRef = useRef<HTMLDivElement>(null);
  const {
    form,
    dispatch,
    flags,
    credentials,
    write,
    actions,
    committed,
    shownError,
  } = editor;
  const [initialForm] = useState(form);
  const unsaved =
    !committed &&
    (editor.hasNewKey ||
      form.provider !== initialForm.provider ||
      form.label !== initialForm.label ||
      form.catalog !== initialForm.catalog ||
      form.mode !== initialForm.mode ||
      form.excludedCatalogModels.length > 0);
  const automatic = form.mode === "automatic";
  const endpointReady = form.vendorChosen && !!form.provider.endpoint.trim();
  const credentialReady =
    editor.keyPolicy === "omit"
      ? !editor.hasNewKey && !form.provider.credentialRef
      : editor.keyPolicy === "optional" ||
        editor.hasNewKey ||
        !!form.provider.credentialRef;
  const recoveryDisabled =
    flags.saving ||
    flags.fetching ||
    flags.probing ||
    flags.presetResolving ||
    flags.sourceUnavailable;
  const pendingCredential = flags.credentialBlocked;
  const refreshError = committed ? editor.viewError : null;
  const showRecoveryControl =
    !guided ||
    pendingCredential ||
    credentials.records.length > 0 ||
    editor.showRecovery;

  useEffect(() => {
    if (guided) titleRef.current?.focus();
  }, [guided]);

  useEffect(() => {
    if (!guided) return;
    setDirty(unsaved);
    return () => setDirty(false);
  }, [guided, setDirty, unsaved]);

  useEffect(() => {
    if (shownError || pendingCredential || write.unresolved || refreshError)
      feedbackRef.current?.scrollIntoView({ block: "nearest" });
  }, [shownError, pendingCredential, write.unresolved, refreshError]);

  const formContent = (
    <form
      id={guided ? providerWizardFormId : undefined}
      className="flex min-h-0 flex-col"
      onReset={(event) => {
        event.preventDefault();
        if (!flags.busy) props.onClose();
      }}
      onSubmit={(event) => {
        event.preventDefault();
        void actions.save();
      }}
    >
      <div
        className={
          guided
            ? "min-w-0 space-y-4"
            : "-mx-1 min-h-0 space-y-4 overflow-y-auto px-1 pb-1"
        }
      >
        {flags.sourceUnavailable && (
          <Alert status="warning">
            <AlertTitle>配置来源尚未核对</AlertTitle>
            <AlertDescription>
              {editor.originStoreId
                ? "草稿属于原来的本机数据库，请连接原后台后核查。"
                : "当前后台无法核查保存结果，请重新连接后再打开。"}
            </AlertDescription>
          </Alert>
        )}

        <Fieldset disabled={flags.fieldsetDisabled} className="space-y-4">
          <FieldGroup className="space-y-4">
            <ProviderConnectionFields
              guided={guided}
              presets={editor.presets}
              state={form}
              dispatch={dispatch}
              keyInput={editor.keyInput}
              keyPolicy={editor.keyPolicy}
              busy={flags.saving || flags.fetching || flags.probing}
              clearError={actions.clearError}
              hasNewKey={editor.hasNewKey}
              onKeyChange={actions.keyChanged}
            />

            <div className="space-y-3 rounded-xl border border-border-subtle bg-surface-base p-4">
              <ProviderCatalogSourceFields
                source={editor.catalogSource}
                disabled={
                  flags.saving || flags.fetching || flags.sourceUnavailable
                }
              />
              <ProviderModelFields
                guided={guided}
                state={form}
                dispatch={dispatch}
                activeCatalog={editor.activeCatalog}
                modelOptions={editor.modelOptions}
                modelError={editor.modelError}
                displayModel={editor.displayModel}
                fetching={flags.fetching}
                saving={flags.saving}
                canReadModels={flags.canReadModels}
                fetchModels={actions.fetchModels}
                probing={flags.probing}
                probeVerified={editor.probeVerified}
                canProbe={endpointReady && credentialReady && !flags.busy}
                onProbe={() => void actions.probe()}
              />
            </div>
          </FieldGroup>
        </Fieldset>

        {showRecoveryControl && (
          <div className="space-y-3">
            <Button
              type="button"
              variant="link"
              size="sm"
              aria-expanded={editor.showRecovery}
              aria-controls={recoveryId}
              disabled={flags.busy}
              onClick={() => editor.setShowRecovery(!editor.showRecovery)}
            >
              {editor.showRecovery
                ? "收起 API Key 恢复选项"
                : "API Key 保存与恢复"}
            </Button>
            {editor.showRecovery && (
              <div
                id={recoveryId}
                role="region"
                aria-label="API Key 保存与恢复"
                className="space-y-3 rounded-xl border border-border-subtle bg-surface-base p-4"
              >
                <CredentialNamespaceRecovery
                  operations={credentials}
                  disabled={recoveryDisabled}
                />
                <CredentialDiscovery
                  operations={credentials}
                  disabled={recoveryDisabled}
                />
                {credentials.records.length > 0 && (
                  <CredentialRecovery
                    operations={credentials}
                    disabled={recoveryDisabled}
                    currentReference={form.provider.credentialRef}
                    readSecret={actions.takeSecret}
                    onAdopt={actions.adoptCredential}
                  />
                )}
              </div>
            )}
          </div>
        )}

        <div ref={feedbackRef}>
          <ProviderWriteStatus write={write} />
          {refreshError && (
            <Alert className="mt-3">
              <AlertTitle>保存已确认</AlertTitle>
              <AlertDescription>
                {refreshError}
                <Button
                  type="button"
                  variant="tertiary"
                  size="sm"
                  onClick={() => {
                    if (committed) void actions.reloadSaved(committed);
                  }}
                >
                  重新读取列表
                </Button>
              </AlertDescription>
            </Alert>
          )}
          {(shownError || pendingCredential) && (
            <Alert
              status={pendingCredential ? "warning" : "danger"}
              className="mt-3"
            >
              <AlertTitle>
                {pendingCredential
                  ? "凭据结果待核查"
                  : flags.probing || automatic
                    ? "连接未完成"
                    : "未能保存"}
              </AlertTitle>
              <AlertDescription>
                <p>
                  {shownError ?? "有凭据保存记录尚未确认，请先核查原结果。"}
                </p>
                {pendingCredential && (
                  <Button
                    type="button"
                    variant="tertiary"
                    size="sm"
                    className="mt-2"
                    disabled={flags.busy}
                    onClick={() => editor.setShowRecovery(true)}
                  >
                    查看待核查记录
                  </Button>
                )}
              </AlertDescription>
            </Alert>
          )}
        </div>
      </div>

      {automatic && (
        <p id={validationId} className="mt-3 text-label text-fg-muted">
          自动识别最多发送 6 次短请求，每次最多输出 16 Token，可能产生 API
          费用。
        </p>
      )}

      <DialogFooter className="mt-4 shrink-0 border-t border-border-subtle pt-3">
        <Button
          type="button"
          variant="tertiary"
          disabled={flags.busy}
          onClick={props.onClose}
        >
          {write.unresolved
            ? "关闭并保留记录"
            : committed || flags.sourceUnavailable
              ? "关闭"
              : "取消"}
        </Button>
        <Button
          key="save"
          type="submit"
          variant="neutral"
          aria-describedby={automatic ? validationId : undefined}
          loading={flags.saving}
          disabled={flags.submitDisabled}
        >
          {guided
            ? (props.continueLabel ?? "保存供应商")
            : automatic
              ? flags.saving
                ? "正在识别并验证…"
                : "连接并保存"
              : "保存连接"}
        </Button>
      </DialogFooter>
    </form>
  );

  if (guided)
    return (
      <section
        aria-labelledby={titleId}
        className="min-w-0 max-w-2xl space-y-4"
      >
        <h3
          ref={titleRef}
          id={titleId}
          tabIndex={-1}
          className="text-title font-medium text-fg-default"
        >
          添加模型供应商
        </h3>
        {formContent}
      </section>
    );

  return (
    <Dialog
      open
      onOpenChange={(open) => {
        if (!open && !flags.busy) props.onClose();
      }}
    >
      <DialogContent
        size="lg"
        className="flex max-h-[calc(100dvh-2rem)] flex-col overflow-hidden"
      >
        <DialogHeader className="shrink-0">
          <div className="flex items-center gap-2.5">
            <span className="flex size-8 items-center justify-center rounded-lg border border-border-subtle bg-surface-raised">
              <EntityMark
                kind="vendor"
                name={form.provider.vendor || form.provider.name || "provider"}
                size={16}
              />
            </span>
            <div>
              <DialogTitle>
                {props.provider.configured
                  ? `配置 ${props.provider.name || "模型连接"}`
                  : "添加模型供应商"}
              </DialogTitle>
              <DialogDescription>
                选供应商、填 Key 并确认默认模型。
              </DialogDescription>
            </div>
          </div>
        </DialogHeader>
        {formContent}
      </DialogContent>
    </Dialog>
  );
}
