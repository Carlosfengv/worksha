import { useState } from "react";
import { Button } from "@/components/ui/button";

export function MessageText({ text }: { text: string }) {
  const [expanded, setExpanded] = useState(true);
  const long = text.length > 1600;
  const end = /[\uD800-\uDBFF]/.test(text.charAt(1599)) ? 1601 : 1600;
  return (
    <div className="min-w-0 space-y-2">
      {long && (
        <Button
          variant="tertiary"
          aria-expanded={expanded}
          onClick={() => setExpanded((open) => !open)}
        >
          {expanded ? "收起长消息" : "展开完整消息"}
        </Button>
      )}
      <p className="whitespace-pre-wrap wrap-anywhere text-body">
        {expanded || !long ? text : text.slice(0, end) + "…"}
      </p>
    </div>
  );
}
