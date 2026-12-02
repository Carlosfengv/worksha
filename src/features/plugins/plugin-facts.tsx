import {
  DetailList,
  DetailListItem,
  DetailListLabel,
  DetailListValue,
} from "@/components/ui/detail-list";
import type { Manifest } from "./types";

export function PluginFacts({
  id,
  capabilities,
  runtime,
  requires,
  sandbox,
}: {
  id: string;
  capabilities: readonly string[];
  runtime: string;
  requires: readonly string[];
  sandbox: string;
}) {
  return (
    <DetailList>
      {[
        ["插件标识", id],
        ["挂载能力", capabilities.join(" · ") || "未声明"],
        ["运行时与签名", runtime],
        ["前置依赖", requires.join(" · ") || "无"],
        ["沙箱边界", sandbox],
      ].map(([label, value]) => (
        <DetailListItem key={label}>
          <DetailListLabel>{label}</DetailListLabel>
          <DetailListValue className="wrap-anywhere">{value}</DetailListValue>
        </DetailListItem>
      ))}
    </DetailList>
  );
}

export function PackageFacts({
  manifest,
  signingKey,
}: {
  manifest: Manifest;
  signingKey?: string | null;
}) {
  return (
    <PluginFacts
      id={manifest.id}
      capabilities={manifest.capabilities}
      requires={manifest.requires ?? []}
      runtime={`${manifest.runtime.kind} · ${signingKey ? `签名公钥 ${signingKey}` : "未提供签名公钥"}`}
      sandbox={
        manifest.permissions?.map(({ kind }) => kind).join(" · ") ||
        "无声明的外部资源权限"
      }
    />
  );
}
