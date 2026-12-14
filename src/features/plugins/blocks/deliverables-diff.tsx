import { useState } from "react";
import { Tabs, TabsList, TabItem } from "@/components/ui/tabs";

type Line = { text: string; before?: number; after?: number };
type Pair = { left?: Line; right?: Line; heading?: string };

// Count only hunk contents. Git's --- / +++ file headers are not edits.
function patchLines(patch: string) {
  let before = 0,
    after = 0,
    started = false;
  const lines: Line[] = [];
  for (const text of patch.split("\n")) {
    const hunk = /^@@ -(\d+)(?:,\d+)? \+(\d+)(?:,\d+)? @@/.exec(text);
    if (hunk) {
      before = Number(hunk[1]);
      after = Number(hunk[2]);
      started = true;
      lines.push({ text });
    } else if (started && text.startsWith("-"))
      lines.push({ text, before: before++ });
    else if (started && text.startsWith("+"))
      lines.push({ text, after: after++ });
    else if (started && text.startsWith(" "))
      lines.push({ text, before: before++, after: after++ });
    else if (started && text) lines.push({ text });
  }
  return lines;
}

// Pair adjacent runs only within a change. Context and hunk markers
// reset the alignment, including when a file has no final newline.
function align(lines: Line[]): Pair[] {
  const rows: Pair[] = [];
  let pending: number | undefined;
  for (const line of lines) {
    if (line.after == null && line.before != null) {
      pending ??= rows.length;
      rows.push({ left: line });
    } else if (line.before == null && line.after != null) {
      if (pending != null && pending < rows.length)
        rows[pending++].right = line;
      else {
        rows.push({ right: line });
        pending = undefined;
      }
    } else {
      pending = undefined;
      rows.push(
        line.before == null
          ? { heading: line.text }
          : { left: line, right: line },
      );
    }
  }
  return rows;
}

function NumberCell({ value }: { value?: number }) {
  return (
    <td
      aria-hidden="true"
      className="w-12 select-none border-r border-border px-2 text-right align-top text-fg-muted"
    >
      {value}
    </td>
  );
}

function CodeCells({ line, side }: { line?: Line; side?: "left" | "right" }) {
  const tone = !line
    ? "bg-surface-base"
    : line.before == null
      ? "bg-success-surface"
      : line.after == null
        ? "bg-danger-surface"
        : "";
  return (
    <>
      {side !== "right" && <NumberCell value={line?.before} />}
      {side !== "left" && <NumberCell value={line?.after} />}
      <td
        className={`whitespace-pre-wrap break-all px-2 align-top text-fg-default ${tone}`}
      >
        {line?.text}
      </td>
    </>
  );
}

export function GitPatch({ patch }: { patch: string }) {
  const [split, setSplit] = useState(false);
  const lines = patchLines(patch);
  // Preserve mode-only changes and unfamiliar patch formats verbatim.
  if (!lines.length || lines.length > 4000)
    return (
      <pre className="mt-3 max-h-[55vh] select-text overflow-auto rounded-lg border border-border p-3 font-mono text-label">
        {patch}
      </pre>
    );
  const rows: Pair[] = split
    ? align(lines)
    : lines.map((line) =>
        line.before == null && line.after == null
          ? { heading: line.text }
          : { left: line },
      );
  return (
    <div className="mt-3 overflow-hidden rounded-lg border border-border">
      <div className="flex flex-wrap items-center justify-between gap-2 border-b border-border bg-surface-base px-3 py-2">
        <div className="flex gap-2 font-mono text-label tabular-nums">
          <span className="text-fg-success">
            +{lines.filter((l) => l.after != null && l.before == null).length}
          </span>
          <span className="text-fg-danger">
            −{lines.filter((l) => l.before != null && l.after == null).length}
          </span>
        </div>
        <Tabs
          variant="segment"
          value={split ? "split" : "unified"}
          onValueChange={(value) => setSplit(value === "split")}
        >
          <TabsList aria-label="差异布局">
            <TabItem value="unified" label="统一" />
            <TabItem value="split" label="并排" />
          </TabsList>
        </Tabs>
      </div>
      <div
        className="max-h-[52vh] select-text overflow-auto"
        tabIndex={0}
        role="region"
        aria-label="文件差异"
      >
        <table
          className={`w-full table-fixed font-mono text-label leading-5 tabular-nums ${split ? "min-w-[36rem]" : ""}`}
        >
          <caption className="sr-only">
            {split
              ? "左侧为修改前，右侧为修改后"
              : "修改前行号、修改后行号及代码"}
          </caption>
          <colgroup>
            <col className="w-12" />
            {!split && <col className="w-12" />}
            <col />
            {split && (
              <>
                <col className="w-12" />
                <col />
              </>
            )}
          </colgroup>
          <tbody>
            {rows.map((row, i) => (
              <tr key={i}>
                {row.heading ? (
                  <td
                    colSpan={split ? 4 : 3}
                    className="break-all bg-info-surface px-3 py-1 text-fg-muted"
                  >
                    {row.heading}
                  </td>
                ) : (
                  <>
                    <CodeCells
                      line={row.left}
                      side={split ? "left" : undefined}
                    />
                    {split && <CodeCells line={row.right} side="right" />}
                  </>
                )}
              </tr>
            ))}
          </tbody>
        </table>
      </div>
    </div>
  );
}
