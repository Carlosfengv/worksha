import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import type { ServiceVerificationSummary } from "../verification";

export function ServiceVerificationAlert({
  summary,
}: {
  summary: ServiceVerificationSummary | null;
}) {
  if (!summary || summary.warnings.length === 0) return null;
  return (
    <Alert status="warning" role="status">
      <AlertTitle>
        {summary.passed === 0
          ? "本次模型验证均未通过"
          : `部分模型未通过可用性验证（${summary.passed}/${summary.total} 可用）`}
      </AlertTitle>
      <AlertDescription className="space-y-1.5">
        <ul className="list-disc space-y-0.5 pl-4 text-label">
          {summary.warnings.map((warning) => (
            <li key={`${warning.modelId}:${warning.modelName}`}>
              {warning.modelName}：{warning.message}
            </li>
          ))}
        </ul>
        <p className="text-label text-fg-muted">
          仅当服务允许回退且有已验证的可用模型时，才能在首选暂不可用时继续接入。
        </p>
      </AlertDescription>
    </Alert>
  );
}
