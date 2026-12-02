import { Button } from "@/components/ui/button";
import { UnifiedInvocationLog } from "@/features/observation/components/unified-invocation-log";
import { requestReturnPath } from "../display";

export function SessionRequests({
  id,
  title,
  returnTo,
  canReadNative = false,
}: {
  id: string;
  title?: string;
  returnTo?: string;
  canReadNative?: boolean;
}) {
  const back = requestReturnPath(returnTo);
  return (
    <>
      {back && (
        <div className="flex shrink-0 justify-end px-4 py-2">
          <Button
            variant="tertiary"
            size="sm"
            onClick={() => {
              window.location.hash = back;
            }}
          >
            返回来源请求
          </Button>
        </div>
      )}
      <UnifiedInvocationLog
        sessionId={id}
        sessionTitle={title}
        embedded
        canReadSessionCalls={canReadNative}
        initialSource={canReadNative ? "unified" : "gateway"}
      />
    </>
  );
}
