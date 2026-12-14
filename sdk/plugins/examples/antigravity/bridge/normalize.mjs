// Google Antigravity official hooks.json & transcript.jsonl read-only normalizer.
// Produces Worksha (Local Agent) domain fact records without persisting credentials,
// raw tool arguments, or tool output payloads.
import { createHash } from "node:crypto";

export const PLUGIN_ID = "net.worksha.antigravity.source";
export const PRODUCTS = {
  app: `${PLUGIN_ID}:app`,
  cli: `${PLUGIN_ID}:cli`,
  ide: `${PLUGIN_ID}:ide`,
};

const MAX_U64 = 18446744073709551615n;

export function sanitizeSingleLine(value, maxBytes) {
  if (typeof value !== "string") return null;
  const cleaned = value
    .replace(/[\u0000-\u001f\u007f]+/g, " ")
    .replace(/\s+/g, " ")
    .trim();
  if (!cleaned) return null;
  if (Buffer.byteLength(cleaned, "utf8") <= maxBytes) return cleaned;
  let result = "";
  for (const ch of cleaned) {
    if (Buffer.byteLength(result + ch, "utf8") > maxBytes) break;
    result += ch;
  }
  return result.trim() || null;
}

export function decimal(value) {
  if (typeof value === "bigint") {
    return value >= 0n && value <= MAX_U64 ? value.toString() : null;
  }
  return Number.isSafeInteger(value) && value >= 0 ? String(value) : null;
}

export function timestamp(value) {
  if (value === null || value === undefined || value === "") return null;
  const ms = typeof value === "number" ? value : Date.parse(value);
  if (!Number.isFinite(ms)) return null;
  const iso = new Date(ms).toISOString();
  return iso.length <= 40 ? iso : null;
}

export function unknownUsage() {
  return {
    inputTokens: null,
    outputTokens: null,
    cachedInputTokens: null,
    cacheWriteInputTokens: null,
    reasoningOutputTokens: null,
    totalTokens: null,
  };
}

// Antigravity transcript.jsonl records uncached `input_tokens` and `cache_read_tokens`
// separately, whereas Worksha enforces `cachedInputTokens <= inputTokens`.
export function usageFromStep(step) {
  const usage = unknownUsage();
  if (!step || typeof step !== "object") return usage;
  const uncachedInput = decimal(step.input_tokens ?? step.inputTokens);
  const cachedInput = decimal(step.cache_read_tokens ?? step.cacheReadTokens);
  const cacheWrite = decimal(step.cache_write_tokens ?? step.cacheWriteTokens);
  const output = decimal(step.output_tokens ?? step.outputTokens);
  const reasoning = decimal(
    step.thinking_tokens ?? step.reasoning_output_tokens,
  );

  if (cachedInput !== null) usage.cachedInputTokens = cachedInput;
  if (cacheWrite !== null) usage.cacheWriteInputTokens = cacheWrite;
  if (output !== null) usage.outputTokens = output;

  if (
    uncachedInput !== null &&
    (cachedInput !== null ||
      (step.cache_read_tokens == null && step.cacheReadTokens == null))
  ) {
    const totalInput = BigInt(uncachedInput) + BigInt(cachedInput ?? "0");
    usage.inputTokens = totalInput <= MAX_U64 ? totalInput.toString() : null;
  }

  if (
    reasoning !== null &&
    (usage.outputTokens === null ||
      BigInt(reasoning) <= BigInt(usage.outputTokens))
  ) {
    usage.reasoningOutputTokens = reasoning;
  }

  if (usage.inputTokens !== null && usage.outputTokens !== null) {
    const total = BigInt(usage.inputTokens) + BigInt(usage.outputTokens);
    if (total <= MAX_U64) usage.totalTokens = total.toString();
  }
  return usage;
}

// Product surface attribution follows Antigravity's documented product-specific paths:
// - antigravity/     -> Antigravity App (2.0)
// - antigravity-cli/ -> Antigravity CLI
// - antigravity-ide/ -> Antigravity IDE
function productIdsForPaths(transcriptPath, artifactDirectoryPath) {
  const candidates = [transcriptPath, artifactDirectoryPath].filter(
    (item) => typeof item === "string" && item.length > 0,
  );
  const matched = new Set();
  for (const raw of candidates) {
    const normalized = raw.replaceAll("\\", "/");
    if (/(?:^|\/)antigravity-cli(?:\/|$)/.test(normalized)) {
      matched.add(PRODUCTS.cli);
    } else if (/(?:^|\/)antigravity-ide(?:\/|$)/.test(normalized)) {
      matched.add(PRODUCTS.ide);
    } else if (/(?:^|\/)antigravity(?:\/|$)/.test(normalized)) {
      matched.add(PRODUCTS.app);
    }
  }
  return [...matched];
}

export function detectProductId(...paths) {
  const matches = productIdsForPaths(...paths);
  return matches.length === 1 ? matches[0] : null;
}

export function extractUserRequestText(raw) {
  if (typeof raw !== "string") return null;
  const tagMatch = raw.match(/<USER_REQUEST>\s*([\s\S]*?)\s*<\/USER_REQUEST>/);
  const text = tagMatch ? tagMatch[1] : raw;
  const trimmed = text.trim();
  return trimmed || null;
}

export function activityPhaseFromHook(hookEventName, fullyIdle) {
  switch (hookEventName) {
    case "PreInvocation":
      return "thinking";
    case "PreToolUse":
      return "tool";
    case "SessionStart":
    case "PostToolUse":
    case "PostInvocation":
      return "running";
    case "Stop":
      return fullyIdle === true
        ? "idle"
        : fullyIdle === false
          ? "running"
          : "unknown";
    default:
      return "unknown";
  }
}

function parseJsonStringValue(value) {
  if (typeof value !== "string") return null;
  const trimmed = value.trim();
  if (!trimmed) return null;
  if (trimmed.startsWith('"') && trimmed.endsWith('"')) {
    try {
      const parsed = JSON.parse(trimmed);
      if (typeof parsed === "string") return parsed;
    } catch {
      // Keep raw string when not a JSON-encoded literal.
    }
  }
  return trimmed;
}

export function extractMcpDescriptor(toolName, args) {
  if (typeof toolName !== "string" || !toolName) return null;
  if (toolName === "call_mcp_tool") {
    const serverName = sanitizeSingleLine(
      parseJsonStringValue(args?.ServerName ?? args?.serverName),
      200,
    );
    const targetTool = sanitizeSingleLine(
      parseJsonStringValue(args?.ToolName ?? args?.toolName),
      200,
    );
    const displayTool =
      serverName && targetTool
        ? sanitizeSingleLine(`${serverName}/${targetTool}`, 200)
        : (targetTool ?? "call_mcp_tool");
    return {
      serverName,
      toolName: displayTool ?? "call_mcp_tool",
    };
  }
  const prefixed = toolName.match(/^mcp__([A-Za-z0-9_-]{1,64})__(.+)$/);
  if (prefixed) {
    const serverName = sanitizeSingleLine(prefixed[1], 200);
    const cleanTool = sanitizeSingleLine(toolName, 200);
    if (!cleanTool) return null;
    return { serverName, toolName: cleanTool };
  }
  // Eager MCP names do not escape underscores in either component.
  if (/^mcp_[A-Za-z0-9.-][A-Za-z0-9_.-]*_[A-Za-z0-9_.-]+$/.test(toolName)) {
    return { serverName: null, toolName: sanitizeSingleLine(toolName, 200) };
  }
  return null;
}

export function mcpId(conversationId, id) {
  if (typeof id !== "string" || !id.trim() || id.length > 256) return null;
  return (
    "mcp:" +
    createHash("sha256")
      .update(JSON.stringify([conversationId, id]))
      .digest("hex")
  );
}

const WRITE_TOOL_NAMES = new Set([
  "write_file",
  "edit_file",
  "write_to_file",
  "replace_file_content",
  "multi_replace_file_content",
  "create_file",
  "Write",
  "Edit",
  "MultiEdit",
  "NotebookEdit",
  "apply_patch",
]);

export function extractWriteRelativePath(toolName, args, projectPath) {
  if (typeof toolName !== "string" || !projectPath) return null;
  const shortName = toolName.includes(":")
    ? toolName.slice(toolName.lastIndexOf(":") + 1)
    : toolName.includes(".")
      ? toolName.slice(toolName.lastIndexOf(".") + 1)
      : toolName;
  if (!WRITE_TOOL_NAMES.has(shortName)) return null;
  const rawPath =
    parseJsonStringValue(
      args?.Path ??
        args?.TargetFile ??
        args?.file_path ??
        args?.filePath ??
        args?.path ??
        args?.notebook_path,
    ) ?? null;
  if (!rawPath) return null;
  const normalizedRoot = projectPath.replaceAll("\\", "/").replace(/\/+$/, "");
  const normalizedTarget = rawPath.replaceAll("\\", "/");
  let rel = null;
  if (normalizedTarget.startsWith(`${normalizedRoot}/`)) {
    rel = normalizedTarget.slice(normalizedRoot.length + 1);
  } else if (!normalizedTarget.startsWith("/")) {
    rel = normalizedTarget;
  }
  if (!rel) return null;
  rel = sanitizeSingleLine(rel, 1024);
  if (
    !rel ||
    rel.startsWith("/") ||
    rel.includes("\\") ||
    rel.includes(":") ||
    rel.split("/").some((seg) => seg === "" || seg === "." || seg === "..")
  ) {
    return null;
  }
  return rel;
}

export function parseTranscriptText(text) {
  if (typeof text !== "string" || !text.trim()) {
    return { steps: [], partial: false };
  }
  const steps = [];
  const positions = new Map();
  let partial = false;
  for (const line of text.split(/\r?\n/)) {
    const trimmed = line.trim();
    if (!trimmed) continue;
    try {
      const parsed = JSON.parse(trimmed);
      if (parsed && typeof parsed === "object" && !Array.isArray(parsed)) {
        // A replay may contain identical rows or a fork which reuses step IDs.
        const index = parsed.step_index;
        if (Number.isSafeInteger(index) && index >= 0) {
          const previous = positions.get(index);
          if (previous !== undefined) {
            if (JSON.stringify(steps[previous]) === JSON.stringify(parsed))
              continue;
            partial = true;
            for (const removed of steps.splice(previous))
              positions.delete(removed.step_index);
          }
          positions.set(index, steps.length);
        }
        steps.push(parsed);
      } else {
        partial = true;
      }
    } catch {
      partial = true;
    }
  }
  return { steps, partial };
}

function toolFailed(value) {
  return (
    value?.success === false ||
    value?.ok === false ||
    Boolean(value?.error || value?.isError || value?.is_error) ||
    Number(value?.exitCode ?? value?.exit_code ?? 0) !== 0 ||
    /^(failed|failure|cancelled|canceled|denied|rejected|error)$/i.test(
      value?.status ?? "",
    )
  );
}

function stripAntigravityHeader(raw) {
  if (typeof raw !== "string") return "";
  const lines = raw.split(/\r?\n/);
  let idx = 0;
  while (
    idx < lines.length &&
    /^(Created At|Completed At):\s+/i.test(lines[idx].trim())
  ) {
    idx++;
  }
  return lines.slice(idx).join("\n").trim();
}

function matchesWritePath(raw, project, relative) {
  if (!project || !relative) return false;
  const path = raw
    .trim()
    .replaceAll("\\", "/")
    .replace(/^([`"'])(.+)\1$/, "$2");
  return (
    path === relative || path === `${project.replace(/\/+$/, "")}/${relative}`
  );
}

// A positional GENERIC result can support a source report only when it names
// the requested file. A contradictory path or failure vetoes even success:true.
export function writeSucceeded(value, project, relative, requirePath = false) {
  let success = false;
  let matched = false;
  function consistent(item) {
    if (typeof item === "string") {
      const body = stripAntigravityHeader(item);
      if (
        /^(?:error|failed|failure|encountered error|permission|denied|rejected|cancelled|canceled|made\s+0+\s+replacements?|applied\s+0+\s+edits?)\b/im.test(
          body,
        )
      ) {
        return false;
      }
      const edits = body.match(
        /^(?:Made\s+\d+\s+replacements?|Applied\s+\d+\s+edits?(?:\s+\([^)]*\))?)\s+in\s+([^\r\n]+)/i,
      );
      const write = body.match(
        /^(?:created file|overwrote file|appended to file|file (?:created|updated) successfully|wrote(?: \d+ bytes? to)?)\b(?:[ \t]+(?:at|to)\b)?[ \t:]*([^\r\n]*)/i,
      );
      if (edits || write) {
        const path = edits?.[1] ?? write[1];
        if (path && !matchesWritePath(path, project, relative)) return false;
        matched ||= Boolean(path);
        success = true;
      }
      return true;
    }
    if (!item || typeof item !== "object") return true;
    if (Array.isArray(item)) return item.every(consistent);
    if (toolFailed(item)) return false;
    for (const key of ["path", "filePath", "file_path", "TargetFile", "Path"]) {
      if (
        typeof item[key] === "string" &&
        !matchesWritePath(item[key], project, relative)
      ) {
        return false;
      }
    }
    success ||=
      item.success === true || item.ok === true || item.status === "SUCCESS";
    return [
      item.metadata,
      item.result,
      item.toolResult,
      item.output,
      item.content,
      item.text,
    ].every(consistent);
  }
  return consistent(value) && success && (!requirePath || matched);
}

function outcomeOfStep(step) {
  const status =
    typeof step?.status === "string" ? step.status.toUpperCase() : "";
  if (step?.error) return "failure";
  if (status === "DONE" || status === "SUCCESS" || status === "COMPLETED") {
    return "success";
  }
  if (status === "ERROR" || status === "FAILED" || status === "CANCELED") {
    return "failure";
  }
  return "unknown";
}

function sumUsage(responses) {
  const summary = unknownUsage();
  if (!responses.length) return summary;
  for (const key of Object.keys(summary)) {
    const values = responses.map((row) => row.fact.value.usage[key]);
    if (values.every((value) => value !== null)) {
      const total = values.reduce((acc, value) => acc + BigInt(value), 0n);
      if (total <= MAX_U64) summary[key] = total.toString();
    }
  }
  return summary;
}

export function normalizeSession(
  sessionState,
  transcriptText,
  observedAt,
  prefix = null,
) {
  const conversationId = sanitizeSingleLine(sessionState?.conversationId, 200);
  if (!conversationId) return [];

  const productIds = [
    ...new Set(
      [
        ...productIdsForPaths(
          sessionState.transcriptPath,
          sessionState.artifactDirectoryPath,
        ),
        ...(Array.isArray(sessionState.productIds)
          ? sessionState.productIds
          : []),
        sessionState.productId,
      ].filter((id) => Object.values(PRODUCTS).includes(id)),
    ),
  ];
  const productId = productIds.length === 1 ? productIds[0] : null;
  const { steps, partial: parsePartial } =
    typeof transcriptText === "string"
      ? parseTranscriptText(transcriptText)
      : transcriptText;
  const partial = Boolean(sessionState.partial || parsePartial);

  const projectPath = sanitizeSingleLine(
    sessionState.projectPath ??
      sessionState.workspacePaths?.[0] ??
      sessionState.cwd,
    2048,
  );
  const projectId = projectPath
    ? `cwd:${createHash("sha256").update(projectPath).digest("hex")}`
    : null;

  const previous = prefix?.find((row) => row.fact.kind === "session");
  const conversation = previous ? [...previous.conversation] : [];
  const responses = prefix?.filter((row) => row.fact.kind === "response") ?? [];
  const writes = [];
  const toolResults = new Map();
  const receipts = new Map();
  const callCounts = new Map();
  for (const item of sessionState.writeReceipts ?? []) {
    if (item?.id && item.project === projectPath) receipts.set(item.id, item);
  }
  for (const step of steps) {
    if (step.type === "PLANNER_RESPONSE" && Array.isArray(step.tool_calls)) {
      for (const call of step.tool_calls) {
        const id = call?.id ?? call?.call_id;
        if (id) callCounts.set(id, (callCounts.get(id) ?? 0) + 1);
      }
    }
    if (step.type !== "TOOL_RESULT" || !step.tool_call_id) continue;
    const id = step.tool_call_id;
    if (!toolResults.has(id)) toolResults.set(id, []);
    toolResults.get(id).push(step);
  }
  const mcpById = new Map();
  const plannedMcp = new Map();
  const mcpCatalogs = new Map();

  let createdAt = timestamp(
    previous?.fact.value.createdAt ?? sessionState.createdAt,
  );
  let updatedAt = timestamp(sessionState.updatedAt);
  let firstUserPrompt = previous?.fact.value.title ?? null;
  // A step is a message or a model invocation. Multiple invocations can
  // belong to the same explicit user turn, including tool-only responses.
  let turn = previous?.activityTiming ? { ...previous.activityTiming } : null;

  const updateBounds = (iso) => {
    if (!iso) return;
    if (!createdAt || iso < createdAt) createdAt = iso;
    if (!updatedAt || iso > updatedAt) updatedAt = iso;
  };

  for (let i = 0; i < steps.length; i++) {
    const step = steps[i];
    const stepIndex = Number.isSafeInteger(step.step_index)
      ? String(step.step_index)
      : "line-" + i;
    const at = timestamp(step.created_at);
    updateBounds(at);

    if (step.type === "USER_INPUT" && step.source === "USER_EXPLICIT") {
      turn = {
        messageNativeId: stepIndex,
        messageStartedAtMs: at ? Date.parse(at) : null,
        model: null,
        outputTokens: null,
      };
      const text = extractUserRequestText(step.content);
      if (text) {
        firstUserPrompt ??= text;
        conversation.push({
          id: stepIndex,
          nativeId: stepIndex,
          turnId: stepIndex,
          kind: "message",
          role: "user",
          status: "recorded",
          text: text.toWellFormed(),
          input: null,
          output: null,
          model: null,
          responseId: null,
          usage: null,
        });
      }
      continue;
    }

    if (step.type === "PLANNER_RESPONSE") {
      const responseId = `${conversationId}:response:${stepIndex}`;
      const model = sanitizeSingleLine(step.model, 200);
      const usage = usageFromStep(step);
      if (turn) turn.model = model;
      responses.push({
        fact: {
          kind: "response",
          value: {
            nativeId: responseId,
            sessionRef: conversationId,
            productId,
            occurredAt: at,
            model,
            outcome: outcomeOfStep(step),
            usage,
            reportedResponseId: null,
            durationMs: null,
          },
        },
      });

      const content =
        typeof step.content === "string" ? step.content.trim() : "";
      conversation.push({
        id: stepIndex,
        nativeId: stepIndex,
        turnId: turn?.messageNativeId ?? stepIndex,
        kind: "message",
        role: "assistant",
        status: "recorded",
        text: content.toWellFormed() || null,
        input: null,
        output: null,
        model,
        responseId,
        usage,
      });

      if (Array.isArray(step.tool_calls)) {
        // Real Antigravity transcripts omit tool call IDs and record 1-to-1
        // positional `GENERIC` result steps immediately after `PLANNER_RESPONSE`.
        const genericResults = [];
        for (let k = 0; k <= step.tool_calls.length; k++) {
          const candidate = steps[i + 1 + k];
          if (candidate?.type === "GENERIC") {
            genericResults.push(candidate);
          } else {
            break;
          }
        }
        for (
          let callIndex = 0;
          callIndex < step.tool_calls.length;
          callIndex++
        ) {
          const call = step.tool_calls[callIndex];
          const id = call?.id ?? call?.call_id;
          const relPath = extractWriteRelativePath(
            call?.name,
            call?.args,
            projectPath,
          );
          if (
            relPath &&
            !toolFailed(call) &&
            !toolFailed(step) &&
            outcomeOfStep(step) !== "failure"
          ) {
            const hook = receipts.get(id);
            const results = toolResults.get(id) ?? [];
            const unique =
              typeof id === "string" && id.trim() && callCounts.get(id) === 1;
            const confirmed =
              unique &&
              (!hook ||
                (hook.ok &&
                  hook.tool === call.name &&
                  hook.path === relPath)) &&
              (hook || results.length > 0) &&
              results.every(
                (result) =>
                  (!result.tool_name || result.tool_name === call.name) &&
                  writeSucceeded(result, projectPath, relPath),
              );
            const generic =
              !id && genericResults.length === step.tool_calls.length
                ? genericResults[callIndex]
                : null;
            const reported =
              generic &&
              !generic.tool_call_id &&
              (!generic.tool_name || generic.tool_name === call.name) &&
              outcomeOfStep(generic) === "success" &&
              writeSucceeded(generic, projectPath, relPath, true);
            const occurredAt = confirmed
              ? (timestamp(results.at(-1)?.created_at) ?? timestamp(hook?.at))
              : reported
                ? timestamp(generic.created_at)
                : null;
            if (occurredAt) {
              const row = {
                fact: {
                  kind: "write",
                  value: {
                    nativeId: `${conversationId}:write:step:${stepIndex}:${callIndex}`,
                    sessionRef: conversationId,
                    projectRef: projectId,
                    responseRef: responseId,
                    relativePath: relPath,
                    occurredAt,
                    outcome: "success",
                  },
                },
              };
              if (confirmed) {
                const callKey = createHash("sha256")
                  .update(JSON.stringify([conversationId, id]))
                  .digest("hex");
                row.writeReceipt = {
                  version: 1,
                  request: {
                    sessionRef: conversationId,
                    projectRef: projectId,
                    callKey,
                    tool: call.name,
                    relativePath: relPath,
                  },
                  result: {
                    kind: results.length ? "tool-result" : "post-tool-use",
                    sessionRef: conversationId,
                    callKey,
                    success: true,
                    occurredAt,
                  },
                };
              }
              writes.push(row);
            }
          }
          const mcp = extractMcpDescriptor(call?.name, call?.args);
          if (!mcp) continue;
          const nativeId = mcpId(conversationId, id);
          let serverRef = null;
          if (mcp.serverName) {
            serverRef = `mcp-server:${createHash("sha256").update(mcp.serverName).digest("hex").slice(0, 24)}`;
            if (!mcpCatalogs.has(serverRef)) {
              mcpCatalogs.set(serverRef, {
                fact: {
                  kind: "mcp-catalog",
                  value: {
                    nativeId: serverRef,
                    serverName: mcp.serverName,
                    toolNames: null,
                  },
                },
              });
            }
          }
          // A plan alone is not proof of execution. Only link unambiguous calls.
          if (!nativeId || callCounts.get(id) !== 1) continue;
          const plan = {
            nativeId,
            serverRef,
            sessionRef: conversationId,
            responseRef: responseId,
            toolName: mcp.toolName,
            occurredAt: at,
            durationMs: null,
          };
          plannedMcp.set(nativeId, plan);
          const results = toolResults.get(id);
          if (
            !results?.length ||
            results.some((r) => r.tool_name && r.tool_name !== call.name)
          )
            continue;
          const outcome = results.some(
            (r) => toolFailed(r) || outcomeOfStep(r) === "failure",
          )
            ? "failure"
            : results.every(
                  (r) =>
                    r.success === true ||
                    r.ok === true ||
                    outcomeOfStep(r) === "success",
                )
              ? "success"
              : "unknown";
          mcpById.set(nativeId, {
            ...plan,
            outcome,
            occurredAt: timestamp(results.at(-1).created_at) ?? at,
          });
        }
      }
    }
  }

  // PostToolUse confirms execution. Preserve the response association when
  // the transcript and the hook describe the same call.
  if (Array.isArray(sessionState.mcpExecutions)) {
    for (const item of sessionState.mcpExecutions) {
      const legacy = conversationId + ":mcp:hook:";
      const nativeId = item?.nativeId?.startsWith(legacy)
        ? mcpId(conversationId, item.nativeId.slice(legacy.length))
        : sanitizeSingleLine(item?.nativeId, 256);
      const toolName = sanitizeSingleLine(item?.toolName, 200);
      if (!nativeId || !toolName) continue;
      let serverRef = null;
      const serverName = sanitizeSingleLine(item?.serverName, 200);
      if (serverName) {
        serverRef = `mcp-server:${createHash("sha256").update(serverName).digest("hex").slice(0, 24)}`;
        if (!mcpCatalogs.has(serverRef)) {
          mcpCatalogs.set(serverRef, {
            fact: {
              kind: "mcp-catalog",
              value: {
                nativeId: serverRef,
                serverName,
                toolNames: null,
              },
            },
          });
        }
      }
      const outcome =
        item.outcome === "success" || item.outcome === "failure"
          ? item.outcome
          : "unknown";
      const plan = plannedMcp.get(nativeId);
      const previous = mcpById.get(nativeId);
      const mismatch =
        plan && (plan.toolName !== toolName || plan.serverRef !== serverRef);
      mcpById.set(nativeId, {
        nativeId,
        serverRef,
        sessionRef: conversationId,
        responseRef: mismatch ? null : (plan?.responseRef ?? null),
        toolName,
        occurredAt: timestamp(item.occurredAt),
        durationMs: decimal(item.durationMs),
        outcome: mismatch
          ? "unknown"
          : previous?.outcome === "failure"
            ? "failure"
            : outcome,
      });
    }
  }

  // Fallback conversation entry from hook metadata when transcript is not yet flushed.
  if (conversation.length === 0) {
    const fallbackPrompt = extractUserRequestText(sessionState.lastUserInput);
    if (fallbackPrompt) {
      firstUserPrompt ??= fallbackPrompt;
      conversation.push({
        id: "hook-last-input",
        nativeId: "hook-last-input",
        turnId: "hook-last-input",
        kind: "message",
        role: "user",
        status: "recorded",
        text: fallbackPrompt.toWellFormed(),
        input: null,
        output: null,
        model: null,
        responseId: null,
        usage: null,
      });
    }
  }

  const title = sessionState.metadataOnly
    ? "Antigravity " + conversationId.slice(0, 12)
    : (sanitizeSingleLine(
        sessionState.title ?? firstUserPrompt ?? sessionState.lastUserInput,
        500,
      ) ?? `Antigravity ${conversationId.slice(0, 12)}`);

  const phase =
    typeof sessionState.phase === "string" &&
    ["thinking", "generating", "tool", "idle", "unknown", "running"].includes(
      sessionState.phase,
    )
      ? sessionState.phase
      : "idle";

  const activityAt =
    timestamp(sessionState.activityAt) ?? updatedAt ?? timestamp(observedAt);
  updateBounds(activityAt);

  const facts = [];
  if (projectPath && projectId) {
    const segments = projectPath.split("/").filter(Boolean);
    const projectName =
      sanitizeSingleLine(segments.at(-1) ?? projectPath, 200) ?? "workspace";
    facts.push({
      fact: {
        kind: "project",
        value: {
          nativeId: projectId,
          name: projectName,
          pathHint: projectPath,
        },
      },
    });
  }

  facts.push(...mcpCatalogs.values());
  // A turn may span many pages. Keep its measurements independent of paging.
  const timing =
    !sessionState.metadataOnly &&
    turn &&
    conversation.some(
      (e) => e.role === "user" && e.nativeId === turn.messageNativeId,
    )
      ? turn
      : null;
  if (timing) {
    const calls = conversation.filter(
      (e) => e.role === "assistant" && e.turnId === timing.messageNativeId,
    );
    if (
      !partial &&
      calls.length &&
      calls.every((e) => e.usage.outputTokens != null)
    ) {
      const output = calls.reduce(
        (n, e) => n + BigInt(e.usage.outputTokens),
        0n,
      );
      timing.outputTokens = output <= MAX_U64 ? String(output) : null;
    } else timing.outputTokens = null;
  }

  facts.push({
    fact: {
      kind: "session",
      value: {
        nativeId: conversationId,
        productIds,
        unknownClient: productIds.length === 0,
        title,
        createdAt,
        updatedAt,
        projectRef: projectId,
        usage: partial ? unknownUsage() : sumUsage(responses),
        partial,
      },
    },
    conversation: sessionState.metadataOnly ? [] : conversation,
    ...(timing ? { activityTiming: timing } : {}),
  });

  facts.push(...responses);
  facts.push(...writes);

  for (const execution of mcpById.values()) {
    facts.push({ fact: { kind: "mcp-execution", value: execution } });
  }

  facts.push({
    fact: {
      kind: "activity",
      value: {
        nativeId: `${conversationId}:activity`,
        sessionRef: conversationId,
        responseRef: null,
        occurredAt: activityAt,
        phase,
        durationMs:
          phase === "idle" ? decimal(sessionState.lastDurationMs) : null,
      },
    },
  });

  return facts;
}

export function buildFramedSnapshot(records, generation) {
  const header = JSON.stringify({
    snapshot: generation,
    records: records.length,
    conversationPages: 1,
  });
  const footer = JSON.stringify({ commit: generation });
  return (
    [header, ...records.map((record) => JSON.stringify(record)), footer].join(
      "\n",
    ) + "\n"
  );
}
