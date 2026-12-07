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
          ? "模型可用性验证均未通过（已继续接入）"
          : `部分模型未通过可用性验证（${summary.passed}/${summary.total} 可用，已继续接入）`}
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
          已保留接入流程，运行期会按路由策略自动处理或回退。
        </p>
      </AlertDescription>
    </Alert>
  );
}
