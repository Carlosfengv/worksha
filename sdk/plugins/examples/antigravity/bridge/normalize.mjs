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
const MAX_CONVERSATION_MESSAGES = 40;
const MAX_MESSAGE_CHARS = 4096;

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
  const reasoning = decimal(step.thinking_tokens ?? step.reasoning_output_tokens);

  if (cachedInput !== null) usage.cachedInputTokens = cachedInput;
  if (cacheWrite !== null) usage.cacheWriteInputTokens = cacheWrite;
  if (output !== null) usage.outputTokens = output;

  if (uncachedInput !== null) {
    const totalInput = BigInt(uncachedInput) + BigInt(cachedInput ?? "0");
    usage.inputTokens = totalInput <= MAX_U64 ? totalInput.toString() : null;
  } else if (cachedInput !== null) {
    usage.inputTokens = cachedInput;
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
export function detectProductId(transcriptPath, artifactDirectoryPath) {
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
  return matched.size === 1 ? [...matched][0] : null;
}

export function extractUserRequestText(raw) {
  if (typeof raw !== "string") return null;
  const tagMatch = raw.match(/<USER_REQUEST>\s*([\s\S]*?)\s*<\/USER_REQUEST>/);
  const text = tagMatch ? tagMatch[1] : raw;
  const trimmed = text.trim();
  return trimmed || null;
}

export function activityPhaseFromHook(hookEventName) {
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
      return "idle";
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
        : targetTool ?? "call_mcp_tool";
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
  return null;
}

export function parseTranscriptText(text) {
  if (typeof text !== "string" || !text.trim()) {
    return { steps: [], partial: false };
  }
  const steps = [];
  let partial = false;
  for (const line of text.split(/\r?\n/)) {
    const trimmed = line.trim();
    if (!trimmed) continue;
    try {
      const parsed = JSON.parse(trimmed);
      if (parsed && typeof parsed === "object" && !Array.isArray(parsed)) {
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

function outcomeOfStep(step) {
  const status = typeof step?.status === "string" ? step.status.toUpperCase() : "";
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

export function normalizeSession(sessionState, transcriptText, observedAt) {
  const conversationId = sanitizeSingleLine(sessionState?.conversationId, 200);
  if (!conversationId) return [];

  const productId =
    sessionState.productId ??
    detectProductId(
      sessionState.transcriptPath,
      sessionState.artifactDirectoryPath,
    );
  const { steps, partial: parsePartial } = parseTranscriptText(transcriptText);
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

  const conversation = [];
  const responses = [];
  const mcpById = new Map();
  const mcpCatalogs = new Map();

  let createdAt = timestamp(sessionState.createdAt);
  let updatedAt = timestamp(sessionState.updatedAt);
  let firstUserPrompt = null;

  const updateBounds = (iso) => {
    if (!iso) return;
    if (!createdAt || iso < createdAt) createdAt = iso;
    if (!updatedAt || iso > updatedAt) updatedAt = iso;
  };

  for (let i = 0; i < steps.length; i++) {
    const step = steps[i];
    const stepIndex = Number.isSafeInteger(step.step_index)
      ? String(step.step_index)
      : String(i);
    const at = timestamp(step.created_at);
    updateBounds(at);

    if (step.type === "USER_INPUT" && step.source === "USER_EXPLICIT") {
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
          text: text.slice(0, MAX_MESSAGE_CHARS),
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
      const model = sanitizeSingleLine(
        step.model ?? sessionState.modelName,
        200,
      );
      const usage = usageFromStep(step);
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

      if (typeof step.content === "string" && step.content.trim()) {
        conversation.push({
          id: stepIndex,
          nativeId: stepIndex,
          turnId: stepIndex,
          kind: "message",
          role: "assistant",
          status: "recorded",
          text: step.content.trim().slice(0, MAX_MESSAGE_CHARS),
          input: null,
          output: null,
          model,
          responseId,
          usage: null,
        });
      }

      if (Array.isArray(step.tool_calls)) {
        for (let callIndex = 0; callIndex < step.tool_calls.length; callIndex++) {
          const call = step.tool_calls[callIndex];
          const mcp = extractMcpDescriptor(call?.name, call?.args);
          if (!mcp) continue;
          const nativeId = `${conversationId}:mcp:step:${stepIndex}:${callIndex}`;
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
          mcpById.set(nativeId, {
            nativeId,
            serverRef,
            sessionRef: conversationId,
            responseRef: responseId,
            toolName: mcp.toolName,
            occurredAt: at,
            durationMs: null,
            outcome: "unknown",
          });
        }
      }
    }
  }

  // Merge hook-observed MCP executions (which carry exact duration and outcome
  // without persisting private tool input or output payloads).
  if (Array.isArray(sessionState.mcpExecutions)) {
    for (const item of sessionState.mcpExecutions) {
      const nativeId = sanitizeSingleLine(item?.nativeId, 256);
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
      mcpById.set(nativeId, {
        nativeId,
        serverRef,
        sessionRef: conversationId,
        responseRef: null,
        toolName,
        occurredAt: timestamp(item.occurredAt),
        durationMs: decimal(item.durationMs),
        outcome,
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
        text: fallbackPrompt.slice(0, MAX_MESSAGE_CHARS),
        input: null,
        output: null,
        model: null,
        responseId: null,
        usage: null,
      });
    }
  }

  const title =
    sanitizeSingleLine(
      sessionState.title ?? firstUserPrompt ?? sessionState.lastUserInput,
      500,
    ) ?? `Antigravity ${conversationId.slice(0, 12)}`;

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

  facts.push({
    fact: {
      kind: "session",
      value: {
        nativeId: conversationId,
        productIds: productId ? [productId] : [],
        unknownClient: productId === null,
        title,
        createdAt,
        updatedAt,
        projectRef: projectId,
        usage: partial ? unknownUsage() : sumUsage(responses),
        partial,
      },
    },
    conversation: conversation.slice(-MAX_CONVERSATION_MESSAGES),
  });

  facts.push(...responses);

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
  });
  const footer = JSON.stringify({ commit: generation });
  return (
    [header, ...records.map((record) => JSON.stringify(record)), footer].join(
      "\n",
    ) + "\n"
  );
}
