import { useState } from "react";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";

export interface ConfigDiffRevision {
  id: string;
  label: string;
  content: string;
}

export function ConfigDiffPreview({
  title,
  filename,
  revisions,
}: {
  title: string;
  filename: string;
  revisions: ConfigDiffRevision[];
}) {
  const [selectedId, setSelectedId] = useState(
    revisions[revisions.length - 1]?.id ?? "",
  );
  const [copied, setCopied] = useState(false);
  const active =
    revisions.find((revision) => revision.id === selectedId) ??
    revisions[revisions.length - 1];

  const handleCopy = async () => {
    if (!active) return;
    try {
      await navigator.clipboard.writeText(active.content);
      setCopied(true);
      window.setTimeout(() => setCopied(false), 1600);
    } catch {
      setCopied(false);
    }
  };

  return (
    <section
      aria-label={title}
      className="overflow-hidden rounded-lg border border-border bg-surface-base"
    >
      <header className="flex flex-wrap items-center justify-between gap-2 border-b border-border-subtle bg-surface-raised px-3 py-2">
        <div className="flex min-w-0 items-center gap-2">
          <span className="truncate text-label font-medium text-fg-default">
            {title}
          </span>
          <Badge size="sm" status="neutral" className="font-mono">
            {filename}
          </Badge>
        </div>
        <div className="flex items-center gap-1.5">
          {revisions.map((revision) => (
            <Button
              key={revision.id}
              size="xs"
              variant={revision.id === active?.id ? "secondary" : "tertiary"}
              onClick={() => setSelectedId(revision.id)}
            >
              {revision.label}
            </Button>
          ))}
          <Button
            size="xs"
            variant="tertiary"
            onClick={() => void handleCopy()}
          >
            {copied ? "已复制" : "复制"}
          </Button>
        </div>
      </header>
      <pre className="max-h-56 overflow-auto px-3 py-2.5 font-mono text-label text-fg-default">
        <code>{active?.content ?? ""}</code>
      </pre>
    </section>
  );
}
