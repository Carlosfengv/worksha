import { command } from "@/shared/lib/desktop-command";
import {
  acceptLocalTokenPreview,
  LocalTokenPreparationError,
  requireLocalTokenSource,
  stageLocalToken,
  type LocalTokenSource,
} from "@/features/providers/local-token-operation";
import type {
  Account,
  AccountEdit,
  AccountInput,
  ChangePassword,
  ClientConnection,
  ClientLogin,
  IamBindingAgent,
  IamStatus,
  MemberQuota,
  MemberQuotas,
  Resource,
  ResourceDetail,
  Role,
  SetupPermit,
  SetMemberQuota,
} from "./types";

type Action =
  | { kind: "prepare"; recovery: boolean }
  | ({ kind: "initialize"; operationId: string } & AccountInput)
  | {
      kind: "recover";
      operationId: string;
      recoveryCode: string;
      password: string;
    }
  | { kind: "login"; username: string; password: string }
  | { kind: "logout" | "accounts" | "resources" }
  | ({ kind: "create"; role: Role } & AccountInput)
  | { kind: "edit"; accountId: string; input: AccountEdit }
  | { kind: "delete"; accountId: string; revision: number }
  | ({ kind: "password" } & ChangePassword)
  | { kind: "grants"; accountId: string }
  | { kind: "grant"; accountId: string; serviceId: string; allow: boolean }
  | { kind: "memberQuotas"; accountId: string }
  | { kind: "setMemberQuota"; input: SetMemberQuota }
  | { kind: "clientView" | "clientDisconnect" }
  | ({ kind: "clientLogin" } & ClientLogin)
  | {
      kind: "clientPrepareBinding";
      draft: {
        operation: LocalTokenSource["identity"];
        agentId: IamBindingAgent;
        expectedRevision: string;
        bindingTargetId: string;
        model: string;
      };
    }
  | { kind: "resource"; serviceId: string };

const perform = <T>(input: Action) => command<T>("perform_iam", { input });
export const iamApi = {
  status: () => command<IamStatus>("get_iam_status"),
  prepare: (recovery: boolean) =>
    perform<SetupPermit>({ kind: "prepare", recovery }),
  initialize: (operationId: string, input: AccountInput) =>
    perform({ kind: "initialize", operationId, ...input }),
  recover: (operationId: string, recoveryCode: string, password: string) =>
    perform({ kind: "recover", operationId, recoveryCode, password }),
  login: (username: string, password: string) =>
    perform({ kind: "login", username, password }),
  logout: () => perform({ kind: "logout" }),
  accounts: () => perform<Account[]>({ kind: "accounts" }),
  create: (input: AccountInput, role: Role) =>
    perform<Account>({ kind: "create", ...input, role }),
  edit: (accountId: string, input: AccountEdit) =>
    perform<Account>({ kind: "edit", accountId, input }),
  remove: (accountId: string, revision: number) =>
    perform({ kind: "delete", accountId, revision }),
  changePassword: (input: ChangePassword) =>
    perform({ kind: "password", ...input }),
  grants: (accountId: string) =>
    perform<string[]>({ kind: "grants", accountId }),
  grant: (accountId: string, serviceId: string, allow: boolean) =>
    perform({ kind: "grant", accountId, serviceId, allow }),
  memberQuotas: (accountId: string) =>
    perform<MemberQuotas>({ kind: "memberQuotas", accountId }),
  setMemberQuota: (input: SetMemberQuota) =>
    perform<MemberQuota>({ kind: "setMemberQuota", input }),
  clientView: () => perform<ClientConnection>({ kind: "clientView" }),
  clientLogin: (input: ClientLogin) =>
    perform<null>({ kind: "clientLogin", ...input }),
  clientDisconnect: () => perform<null>({ kind: "clientDisconnect" }),
  async prepareBinding(
    input: {
      agentId: IamBindingAgent;
      expectedRevision: string;
      bindingTargetId: string;
      model: string;
    },
    source: LocalTokenSource,
  ) {
    const origin = requireLocalTokenSource(source);
    const hint = stageLocalToken(origin, {
      purpose: "iam_client",
      agentId: input.agentId,
      expectedRevision: input.expectedRevision,
      providerId: input.bindingTargetId,
      providerRevision: 1,
      model: input.model,
    });
    try {
      const preview = await perform({
        kind: "clientPrepareBinding",
        draft: { ...input, operation: origin.identity },
      });
      return acceptLocalTokenPreview(preview, origin, hint);
    } catch (error) {
      throw new LocalTokenPreparationError(error, origin.identity);
    }
  },
  resources: () => perform<Resource[]>({ kind: "resources" }),
  resource: (serviceId: string) =>
    perform<ResourceDetail>({ kind: "resource", serviceId }),
};
