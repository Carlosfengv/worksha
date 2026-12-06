import type { Dispatch, RefObject } from "react";
import {
  Accordion,
  AccordionContent,
  AccordionItem,
  AccordionTrigger,
} from "@/components/ui/accordion";
import { Button } from "@/components/ui/button";
import {
  Field,
  FieldDescription,
  FieldGroup,
  FieldLabel,
} from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
} from "@/components/ui/select";
import type { ProviderKeyPolicy } from "../catalog";
import { protocolName } from "../display";
import type { ProviderDraftAction, ProviderEditorDraft } from "../editor-draft";
import type { useProviderPresets } from "../hooks/use-provider-presets";
import { presetDefaultEndpoint } from "../preset-advice";
import type { Provider } from "../types";
import { ProviderPresetField } from "./provider-preset-field";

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
  guided = false,
}: {
  state: ProviderEditorDraft;
  guided?: boolean;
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
    guided &&
    state.preset?.origin.kind === "builtin" &&
    state.preset.origin.presetId !== "custom" &&
    Boolean(state.preset.endpoints[state.preset.protocol]);

  const connectionOptions = (
    <>
      {!automatic && (advanced || guided) && (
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
          placeholder={
            draft.vendor === "ollama"
              ? "http://127.0.0.1:11434/v1"
              : "https://api.example.com/v1"
          }
          value={draft.endpoint}
          onChange={(e) =>
            dispatch({ type: "endpoint", value: e.target.value })
          }
        />
      </Field>
    </>
  );

  const keyHint = subscription
    ? "使用 MiniMax M Plan 的 sk-cp- 订阅 Key。"
    : keyPolicy === "omit"
      ? "局域网 HTTP Ollama 请留空 API Key。"
      : draft.credentialRef && !hasNewKey
        ? `已保存（${draft.credentialLabel ?? "钥匙串"}），留空沿用。`
        : undefined;

  return (
    <div className="space-y-3.5 rounded-xl border border-border-subtle bg-surface-base p-4">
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
            placeholder="留空默认使用供应商名称"
            value={draft.name}
            onChange={(e) => dispatch({ type: "name", value: e.target.value })}
          />
        </Field>

        <Field className="sm:col-span-2">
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
                ? "已存入钥匙串，留空沿用"
                : keyPolicy === "required"
                  ? "粘贴 API Key（存入本机钥匙串）"
                  : "可选，本地服务留空即可"
            }
          />
          {keyHint && <FieldDescription>{keyHint}</FieldDescription>}
        </Field>

        {!automatic && advanced && (
          <Field className="sm:col-span-2">
            <FieldLabel>凭据名称</FieldLabel>
            <Input
              maxLength={80}
              value={state.label}
              onChange={(e) =>
                dispatch({ type: "label", value: e.target.value })
              }
            />
          </Field>
        )}

        {presetConnection ? (
          <Accordion type="single" className="sm:col-span-2">
            <AccordionItem value="connection">
              <AccordionTrigger aria-label="高级设置">
                <span className="flex min-w-0 flex-wrap items-center gap-x-2 gap-y-0.5 text-label font-normal text-fg-muted">
                  <span className="font-medium text-fg-default">高级设置</span>
                  <span className="truncate font-mono">
                    {draft.endpoint} · {protocolName(draft.protocol)}
                  </span>
                </span>
              </AccordionTrigger>
              <AccordionContent>
                <FieldGroup className="grid gap-3.5 pt-2 sm:grid-cols-2">
                  {connectionOptions}
                </FieldGroup>
              </AccordionContent>
            </AccordionItem>
          </Accordion>
        ) : !guided || state.vendorChosen ? (
          connectionOptions
        ) : null}
      </FieldGroup>

      {!guided && (
        <div className="flex flex-wrap gap-2">
          <Button
            type="button"
            variant="tertiary"
            size="sm"
            disabled={busy}
            onClick={() => {
              dispatch({
                type: "mode",
                value: automatic ? "catalog" : "automatic",
              });
              clearError();
            }}
          >
            {automatic ? "按供应商与目录填写" : "自动识别并验证"}
          </Button>
          <Button
            type="button"
            variant="tertiary"
            size="sm"
            disabled={busy}
            onClick={() => dispatch({ type: "advanced" })}
          >
            {advanced && !automatic ? "收起高级设置" : "高级设置"}
          </Button>
        </div>
      )}
    </div>
  );
}
