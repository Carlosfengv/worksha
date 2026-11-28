import type { DraftRecoveryEntry } from "../../../contracts/domain/provider-draft-recovery/types";
import type {
  SourceQuery,
  SourceState,
} from "../../../contracts/domain/provider-source/types";
import sourceStateSchema from "../../../contracts/domain/provider-source/state.schema.json";
import { parseSchema } from "@/shared/lib/contract-schema";
import { DesktopError } from "@/shared/lib/desktop-command";
import { selectedProviderCatalog } from "./catalog-operation";
import { isCredentialOperationId } from "./credential-receipt";
import { storedProviderRequest } from "./operation-receipt";
import { response } from "./response-values";

export function credentialIdentity(storeId: string, operationId: string) {
  if (
    !isCredentialOperationId(storeId) ||
    !isCredentialOperationId(operationId)
  )
    throw new DesktopError({
      code: "invalid_credential_operation",
      outcomeUnknown: false,
      message: "凭据来源或操作编号无效，未发送请求。",
    });
}

export function checkNamespace(namespaceId: string) {
  if (!isCredentialOperationId(namespaceId))
    throw new DesktopError({
      code: "invalid_credential_operation",
      outcomeUnknown: false,
      message: "原凭据恢复空间无效，未发送请求。",
    });
}

export function catalogProviderRequest(
  input: import("../../../contracts/domain/provider-connection/types").ConnectionRequest,
) {
  const operation = storedProviderRequest(input.operation);
  const catalog = operation
    ? selectedProviderCatalog(input.catalog, operation)
    : null;
  if (!operation || !catalog)
    throw new DesktopError({
      code: "invalid_input",
      outcomeUnknown: false,
      message: "目录操作的原请求或选择无法核查，本次未提交。",
    });
  return { operation, catalog };
}

export function providerSourceState(
  value: unknown,
  query: SourceQuery,
  write = false,
) {
  return response(
    (value) => {
      const state = parseSchema<SourceState>(sourceStateSchema, value);
      if (
        state.providerId !== query.providerId ||
        state.expectedRevision !== query.expectedRevision
      )
        throw Error("source identity");
      if (
        state.sourceRevision != null &&
        !/^[a-f0-9]{64}$/.test(state.sourceRevision)
      )
        throw Error("source revision");
      if (state.kind === "builtin") {
        if (
          !state.authorized ||
          state.choice != null ||
          state.selection != null ||
          state.policy != null ||
          state.errorCode != null
        )
          throw Error("builtin authority");
      } else {
        if (!state.sourceRevision || !state.choice)
          throw Error("source choice");
        if (state.authorized) {
          const selection = state.selection;
          if (
            state.kind !== "external" ||
            !selection ||
            !state.policy ||
            state.errorCode != null ||
            selection.pluginId !== state.choice.pluginId ||
            selection.digest !== state.choice.digest ||
            selection.target.kind !== "saved" ||
            selection.target.providerId !== query.providerId ||
            selection.target.expectedRevision !== query.expectedRevision
          )
            throw Error("source authority");
        } else if (state.selection != null) throw Error("source authority");
      }
      return state;
    },
    value,
    "目录来源",
    write,
  );
}

export const draftRecoveryId = (value: string) =>
  /^[a-f0-9]{8}(-[a-f0-9]{4}){3}-[a-f0-9]{12}$/.test(value);

export function draftRecoveryEntry(entry: DraftRecoveryEntry, storeId: string) {
  if (
    entry.owner.storeId !== storeId ||
    !draftRecoveryId(entry.owner.ownerId) ||
    (entry.operationId != null && !draftRecoveryId(entry.operationId)) ||
    (entry.state === "unattached" && entry.operationId != null) ||
    (!["unchecked", "unattached", "unavailable"].includes(entry.state) &&
      !entry.operationId) ||
    (entry.canFinish &&
      !["unattached", "committed", "failed", "cancelled"].includes(entry.state))
  )
    throw Error("draft recovery identity");
  if (
    entry.pluginId == null ||
    entry.digest == null ||
    entry.endpointOrigin == null
  ) {
    if (
      entry.ownership !== "missing" ||
      entry.state !== "unchecked" ||
      entry.pluginId != null ||
      entry.digest != null ||
      entry.endpointOrigin != null
    )
      throw Error("draft recovery scope");
  } else {
    const origin = new URL(entry.endpointOrigin);
    if (
      !/^[a-f0-9]{64}$/.test(entry.digest) ||
      origin.origin !== entry.endpointOrigin
    )
      throw Error("draft recovery scope");
  }
  return entry;
}
