import type { Dispatch, RefObject } from "react";
import { Button } from "@/components/ui/button";
import {
  Accordion,
  AccordionContent,
  AccordionItem,
  AccordionTrigger,
} from "@/components/ui/accordion";
import {
  Field,
  FieldDescription,
  FieldGroup,
  FieldLabel,
} from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import type { ProviderDraftAction, ProviderEditorDraft } from "../editor-draft";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
} from "@/components/ui/select";
import { presetDefaultEndpoint } from "../preset-advice";
import type { ProviderKeyPolicy } from "../catalog";
import type { Provider } from "../types";
import { ProviderPresetField } from "./provider-preset-field";
import type { useProviderPresets } from "../hooks/use-provider-presets";

export function ProviderConnectionFields({
  state,
  dispatch,
  keyInput,
  keyPolicy,
  busy,
  clearError,
  hasNewKey,
  onKeyChange,
  presets,
  step,
}: {
  state: ProviderEditorDraft;
  step?: string;
  dispatch: Dispatch<ProviderDraftAction>;
  keyInput: RefObject<HTMLInputElement | null>;
  keyPolicy: ProviderKeyPolicy;
  busy: boolean;
  clearError: () => void;
  hasNewKey: boolean;
  onKeyChange: (hasValue: boolean) => void;
  presets: ReturnType<typeof useProviderPresets>;
}) {
  const { provider: draft, endpointMode, advanced } = state;
  const automatic = state.mode === "automatic";
  const subscription = draft.vendor === "minimax-plan";
  const presetConnection =
    step === "endpoint" &&
    state.preset?.origin.kind === "builtin" &&
    state.preset.origin.presetId !== "custom" &&
    Boolean(state.preset.endpoints[state.preset.protocol]);
  const connectionOptions = (
    <>
      {!automatic && (advanced || step === "endpoint") && (
        <>
          <Field
            className={advanced && !subscription ? undefined : "sm:col-span-2"}
          >
            <FieldLabel>接口协议</FieldLabel>
            <Select
              value={draft.protocol}
              onValueChange={(v) =>
                dispatch({
                  type: "protocol",
                  value: v as Provider["protocol"],
                })
              }
            >
              <SelectTrigger aria-label="接口协议" />
              <SelectContent>
                <SelectItem value="responses">
                  OpenAI Responses · Codex
                </SelectItem>
                <SelectItem value="messages">
                  Anthropic Messages · Claude Code
                </SelectItem>
                <SelectItem value="chat-completions">
                  Chat Completions
                </SelectItem>
              </SelectContent>
            </Select>
            <FieldDescription>
              选择供应商实际提供的接口。Agent
              切换时自动匹配或转换协议，保存后可单独验证。
            </FieldDescription>
          </Field>
          {advanced && !subscription && (
            <Field>
              <FieldLabel>Endpoint 来源</FieldLabel>
              <Select
                value={endpointMode}
                onValueChange={(mode) =>
                  dispatch({
                    type: "endpoint-source",
                    value: mode as "default" | "custom",
                  })
                }
              >
                <SelectTrigger aria-label="Endpoint 来源" />
                <SelectContent>
                  <SelectItem
                    value="default"
                    disabled={!presetDefaultEndpoint(state)}
                  >
                    {state.preset?.origin.kind === "external"
                      ? "所选预设 Endpoint"
                      : "官方默认 Endpoint"}
                  </SelectItem>
                  <SelectItem value="custom">自定义 Endpoint</SelectItem>
                </SelectContent>
              </Select>
              <FieldDescription>
                {state.preset?.origin.kind === "external"
                  ? "预设地址只是初始值，可选择自定义并编辑；目录访问仍需单独授权。"
                  : draft.vendor === "ollama" || draft.vendor === "vllm"
                    ? "默认地址指本机服务地址；服务部署在其他位置时选择自定义。"
                    : "使用服务商官方地址，或填写代理、网关等自定义地址。"}
              </FieldDescription>
            </Field>
          )}
        </>
      )}
      <Field className="sm:col-span-2">
        <FieldLabel>
          {automatic ? "服务地址 URL" : advanced ? "Endpoint" : "服务地址"}
        </FieldLabel>
        <Input
          aria-label={
            automatic ? "服务地址 URL" : advanced ? "Endpoint" : "服务地址"
          }
          type="url"
          required
          readOnly={subscription}
          maxLength={2048}
          value={draft.endpoint}
          onChange={(e) =>
            dispatch({ type: "endpoint", value: e.target.value })
          }
        />
        <FieldDescription>
          {subscription
            ? "MiniMax M Plan 国际站官方地址。"
            : automatic
              ? "可填写服务地址或完整调用地址。"
              : draft.vendor === "ollama"
                ? "本机和 Ollama 的局域网私有地址可用 HTTP。其他远程地址使用 HTTPS。"
                : "远程使用 HTTPS，本机回环可用 HTTP。"}
          地址中请勿填写密钥或认证参数。
        </FieldDescription>
      </Field>
    </>
  );
  return (
    <>
      <div
        className="space-y-3.5 rounded-xl border border-border-subtle bg-surface-base p-4"
        hidden={step !== undefined && step !== "endpoint"}
      >
        <p className="text-label font-semibold text-fg-default">
          服务连接与接口协议
        </p>
        <FieldGroup className="grid gap-3.5 sm:grid-cols-2">
          {!automatic && (
            <ProviderPresetField
              state={state}
              presets={presets}
              disabled={!draft.id.startsWith("custom-")}
            />
          )}
          <Field className={automatic ? "sm:col-span-2" : undefined}>
            <FieldLabel>连接名称（可选）</FieldLabel>
            <Input
              maxLength={100}
              placeholder="留空默认使用服务商名称"
              value={draft.name}
              onChange={(e) =>
                dispatch({ type: "name", value: e.target.value })
              }
            />
          </Field>
          {presetConnection ? (
            <Accordion type="single" className="sm:col-span-2">
              <AccordionItem value="connection">
                <AccordionTrigger>高级设置</AccordionTrigger>
                <AccordionContent>
                  <FieldGroup className="grid gap-3.5 sm:grid-cols-2">
                    {connectionOptions}
                  </FieldGroup>
                </AccordionContent>
              </AccordionItem>
            </Accordion>
          ) : step !== "endpoint" || state.vendorChosen ? (
            connectionOptions
          ) : null}
        </FieldGroup>
      </div>

      <div
        className="space-y-3.5 rounded-xl border border-border-subtle bg-surface-base p-4"
        hidden={step !== undefined && step !== "credentials"}
      >
        <p className="text-label font-semibold text-fg-default">
          安全凭据（macOS 钥匙串）
        </p>
        <FieldGroup className="space-y-3">
          <Field>
            <FieldLabel>API Key</FieldLabel>
            <Input
              ref={keyInput}
              type="password"
              autoComplete="off"
              maxLength={8192}
              aria-label="API Key"
              onChange={(event) => onKeyChange(!!event.currentTarget.value)}
              placeholder={
                draft.credentialRef
                  ? "已存入钥匙串；留空沿用"
                  : keyPolicy === "required"
                    ? "输入供应商提供的 API Key"
                    : "留空可获取模型"
              }
            />
            <FieldDescription>
              {subscription
                ? "使用 MiniMax M Plan 控制台签发的 sk-cp- 订阅 Key。已保存的 Key 可留空沿用。"
                : keyPolicy === "omit"
                  ? "通过 HTTP 连接局域网 Ollama 时，请留空 API Key。"
                  : hasNewKey
                    ? step === "credentials"
                      ? "验证连接或读取模型目录时会将新 Key 写入 macOS 钥匙串。"
                      : "新 API Key 尚未保存；获取模型或保存连接后生效。"
                    : draft.credentialRef
                      ? `当前凭据：${draft.credentialLabel ?? "已保存"}。留空沿用。`
                      : keyPolicy === "optional"
                        ? "此连接可留空 API Key，直接获取模型。"
                        : "API Key 仅保存到 macOS 钥匙串。"}
            </FieldDescription>
          </Field>

          {!automatic && advanced && (
            <Field>
              <FieldLabel>凭据名称</FieldLabel>
              <Input
                maxLength={100}
                value={state.label}
                onChange={(e) =>
                  dispatch({ type: "label", value: e.target.value })
                }
              />
            </Field>
          )}
        </FieldGroup>
        <div className="flex flex-wrap gap-3 pt-0.5">
          <Button
            type="button"
            variant="link"
            size="sm"
            disabled={busy}
            onClick={() => {
              dispatch({ type: "advanced" });
              clearError();
            }}
          >
            {automatic || !advanced ? "高级设置" : "收起高级设置"}
          </Button>
          {!automatic && step === undefined && (
            <Button
              type="button"
              variant="link"
              size="sm"
              disabled={busy}
              onClick={() => {
                dispatch({ type: "mode", value: "automatic" });
                clearError();
              }}
            >
              自动识别并验证
            </Button>
          )}
        </div>
      </div>
    </>
  );
}
