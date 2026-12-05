import { useEffect, useId, useRef, useState } from "react";
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Checkbox } from "@/components/ui/checkbox";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import {
  Field,
  FieldDescription,
  FieldGroup,
  FieldLabel,
  Fieldset,
} from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import {
  Stepper,
  StepperItem,
  StepperList,
  StepperTitle,
  StepperTrigger,
} from "@/components/ui/stepper";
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
  const [step, setStep] = useState("endpoint");
  const guided = props.guidedCreation && !props.provider.configured;
  const steps = [
    ["endpoint", "供应商"],
    ["credentials", "凭据"],
    ["models", "选择模型"],
  ];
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
  const automatic = form.mode === "automatic";
  const endpointReady = form.vendorChosen && !!form.provider.endpoint.trim();
  const credentialReady =
    editor.keyPolicy === "omit"
      ? !editor.hasNewKey && !form.provider.credentialRef
      : editor.keyPolicy === "optional" ||
        editor.hasNewKey ||
        !!form.provider.credentialRef;
  const availableStep = (next: string) =>
    next === "endpoint" ||
    (endpointReady && (next === "credentials" || credentialReady));
  const moveTo = (next: string) => {
    if (flags.busy || !availableStep(next)) return;
    setStep(next);
    if (next === "models" && !editor.activeCatalog && flags.canReadModels)
      void actions.fetchModels();
  };
  const makeService =
    props.canCreateDefaultService && editor.createDefaultService;
  const recoveryDisabled =
    flags.saving ||
    flags.fetching ||
    flags.probing ||
    flags.presetResolving ||
    flags.sourceUnavailable;
  const pendingCredential = flags.credentialBlocked;
  const refreshError = committed ? editor.viewError : null;

  useEffect(() => {
    if (guided) titleRef.current?.focus();
  }, [guided]);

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
        if (!guided || step === "models") void actions.save();
      }}
    >
      {guided && (
        <div className="mb-4 border-b border-border-subtle pb-2">
          <Stepper
            value={step}
            onValueChange={moveTo}
            disabled={flags.busy}
            activationMode="manual"
          >
            <StepperList aria-label="供应商设置步骤">
              {steps.map(([value, label]) => (
                <StepperItem
                  key={value}
                  value={value}
                  disabled={!availableStep(value)}
                >
                  <StepperTrigger type="button">
                    <StepperTitle>{label}</StepperTitle>
                  </StepperTrigger>
                </StepperItem>
              ))}
            </StepperList>
          </Stepper>
        </div>
      )}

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
                : "当前后台无法核查保存结果。更新或重新连接后再打开此表单。"}
            </AlertDescription>
          </Alert>
        )}

        <Fieldset disabled={flags.fieldsetDisabled} className="space-y-4">
          <FieldGroup className="space-y-4">
            <ProviderConnectionFields
              step={guided ? step : undefined}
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

            {guided && step === "credentials" && (
              <div className="space-y-3 rounded-xl border border-border-subtle bg-surface-base p-4">
                <Field>
                  <FieldLabel>探活模型 ID</FieldLabel>
                  <Input
                    value={form.provider.model}
                    maxLength={200}
                    onChange={(event) =>
                      dispatch({ type: "model", value: event.target.value })
                    }
                    placeholder="知道模型 ID 时可先验证"
                  />
                  <FieldDescription>
                    向所选模型发送一次最多 16 个输出 Token 的短请求，可能产生
                    API 费用。未知模型 ID 时，可先继续获取目录。
                  </FieldDescription>
                </Field>
                <div className="flex flex-wrap items-center gap-3">
                  <Button
                    type="button"
                    variant="secondary"
                    size="sm"
                    loading={flags.probing}
                    disabled={!credentialReady || !form.provider.model.trim()}
                    onClick={() => void actions.probe()}
                  >
                    验证连接
                  </Button>
                  {editor.probeVerified && (
                    <Badge status="success" role="status">
                      短请求验证通过
                    </Badge>
                  )}
                </div>
              </div>
            )}

            <div
              className="space-y-3.5 rounded-xl border border-border-subtle bg-surface-base p-4"
              hidden={guided && step !== "models"}
            >
              <p className="text-label font-semibold text-fg-default">
                上游模型目录与默认模型
              </p>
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
              />
            </div>
          </FieldGroup>
        </Fieldset>

        <div className="space-y-3" hidden={guided && step !== "credentials"}>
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
                  : flags.probing || step === "credentials" || automatic
                    ? "连接未完成"
                    : "未能保存"}
              </AlertTitle>
              <AlertDescription>
                <p>
                  {shownError ??
                    "有凭据保存记录尚未确认或无法读取，请先核查原结果；没有自动重发保存请求。"}
                </p>
                {pendingCredential && (
                  <Button
                    type="button"
                    variant="tertiary"
                    size="sm"
                    className="mt-2"
                    disabled={flags.busy}
                    onClick={() => {
                      if (guided) setStep("credentials");
                      editor.setShowRecovery(true);
                    }}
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
          验证最多发送 6 次短模型请求，每次最多 16 个输出 Token，可能产生 API
          费用。
        </p>
      )}

      {props.canCreateDefaultService && guided && step === "models" && (
        <label className="mt-3 flex cursor-pointer items-center gap-2.5 rounded-xl border border-border-subtle bg-surface-base px-4 py-3 text-body font-medium text-fg-default">
          <Checkbox
            aria-label="同时生成同名默认模型服务"
            checked={editor.createDefaultService}
            onCheckedChange={editor.setCreateDefaultService}
            disabled={flags.busy || !!committed}
          />
          <span>同时生成同名默认模型服务</span>
        </label>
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
        {guided && step !== "endpoint" && (
          <Button
            type="button"
            variant="secondary"
            disabled={flags.busy}
            onClick={() =>
              moveTo(step === "models" ? "credentials" : "endpoint")
            }
          >
            上一步
          </Button>
        )}
        {guided && step !== "models" ? (
          <Button
            key="continue"
            type="button"
            disabled={
              flags.busy ||
              !availableStep(step === "endpoint" ? "credentials" : "models")
            }
            onClick={(event) => {
              event.preventDefault();
              moveTo(step === "endpoint" ? "credentials" : "models");
            }}
          >
            {step === "endpoint" ? "下一步" : "继续并获取模型"}
          </Button>
        ) : (
          <Button
            key="save"
            type="submit"
            variant="neutral"
            aria-describedby={automatic ? validationId : undefined}
            loading={flags.saving}
            disabled={flags.submitDisabled}
          >
            {guided
              ? (props.continueLabel ??
                (makeService ? "保存并前往绑定 Agent" : "保存并管理模型"))
              : automatic
                ? flags.saving
                  ? "正在识别并验证…"
                  : "连接并保存"
                : "保存连接"}
          </Button>
        )}
      </DialogFooter>
    </form>
  );

  if (guided)
    return (
      <section
        aria-labelledby={titleId}
        className="min-w-0 max-w-4xl space-y-4"
      >
        <div className="space-y-1">
          <h3
            ref={titleRef}
            id={titleId}
            tabIndex={-1}
            className="text-title font-medium text-fg-default"
          >
            添加模型供应商
          </h3>
          <p className="text-label text-fg-muted">
            {props.continueLabel
              ? "保存连接后，继续选择模型服务的默认模型。"
              : "选择供应商并启用要使用的模型。"}
          </p>
        </div>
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
                配置服务地址、macOS 钥匙串凭据与默认启用模型。
              </DialogDescription>
            </div>
          </div>
        </DialogHeader>
        {formContent}
      </DialogContent>
    </Dialog>
  );
}
