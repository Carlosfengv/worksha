import { useId } from "react";
import {
  Field,
  FieldDescription,
  FieldGroup,
  FieldLabel,
} from "@/components/ui/field";
import { Input } from "@/components/ui/input";

export function CredentialFields({
  mode,
}: {
  mode: "login" | "setup" | "create";
}) {
  const id = useId();
  return (
    <FieldGroup>
      <Field>
        <FieldLabel htmlFor={id + "username"}>登录名</FieldLabel>
        <Input
          id={id + "username"}
          name="username"
          required
          maxLength={64}
          autoComplete="username"
          autoCapitalize="none"
          spellCheck={false}
        />
        {mode !== "login" && (
          <FieldDescription>
            3 至 64 位字母、数字、点、短横线或下划线。
          </FieldDescription>
        )}
      </Field>
      {mode !== "login" && (
        <Field>
          <FieldLabel htmlFor={id + "displayName"}>显示名</FieldLabel>
          <Input
            id={id + "displayName"}
            name="displayName"
            required
            maxLength={64}
            autoComplete="off"
          />
        </Field>
      )}
      <PasswordField
        label={mode === "create" ? "初始密码" : "密码"}
        name="password"
        existing={mode === "login"}
      />
    </FieldGroup>
  );
}

export function PasswordField({
  label,
  name,
  existing = false,
}: {
  label: string;
  name: string;
  existing?: boolean;
}) {
  const id = useId();
  return (
    <Field>
      <FieldLabel htmlFor={id}>{label}</FieldLabel>
      <Input
        id={id}
        name={name}
        type="password"
        required
        minLength={existing ? undefined : 12}
        maxLength={256}
        autoComplete={existing ? "current-password" : "new-password"}
      />
      {!existing && <FieldDescription>至少 12 个字符。</FieldDescription>}
    </Field>
  );
}
