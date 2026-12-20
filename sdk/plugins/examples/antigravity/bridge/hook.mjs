#!/usr/bin/env node
// Fast, fail-open Antigravity lifecycle hook for Worksha read-only observation.
// Conforms strictly to Antigravity's hooks.json camelCase protojson contract:
// - Reads hook context from stdin
// - Writes bounded, framed facts.jsonl with 0600 permissions & stable inode
// - Acknowledges Stop without requesting continuation; never changes tool policy.
import fs from "node:fs/promises";
import { constants, realpathSync } from "node:fs";
import { createHash, randomUUID } from "node:crypto";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import {
  activityPhaseFromHook,
  buildFramedSnapshot,
  PRODUCTS,
  detectProductId,
  extractMcpDescriptor,
  extractWriteRelativePath,
  writeSucceeded,
  normalizeSession,
  parseTranscriptText,
  mcpId,
  unknownUsage,
  sanitizeSingleLine,
  timestamp,
} from "./normalize.mjs";

const VERSION = "1.4.0";
const MAX_SESSIONS = 64;
const MAX_MCP_PER_SESSION = 64;
const MAX_RECORDS = 4096;
const MAX_BYTES = 8 * 1024 * 1024;
const MAX_TRANSCRIPT_BYTES = 16 * 1024 * 1024;

export function resolveOutputDirectory(env = process.env) {
  const configured = env.WORKSHA_ANTIGRAVITY_EXPORT_DIR;
  if (configured && path.isAbsolute(configured)) return configured;
  return path.join(
    os.homedir(),
    ".local",
    "share",
    "local-agent",
    "antigravity",
  );
}

async function ensurePrivateDirectory(directory) {
  await fs.mkdir(directory, { recursive: true, mode: 0o700 });
  const stat = await fs.lstat(directory);
  if (
    !stat.isDirectory() ||
    stat.isSymbolicLink() ||
    (typeof process.getuid === "function" && stat.uid !== process.getuid()) ||
    (stat.mode & 0o077) !== 0
  ) {
    throw new Error("Invalid export directory");
  }
}

async function writeStableFile(filePath, text) {
  const existing = await fs.lstat(filePath).catch((error) => {
    if (error.code !== "ENOENT") throw error;
    return null;
  });
  if (
    existing &&
    (!existing.isFile() ||
      existing.isSymbolicLink() ||
      existing.nlink !== 1 ||
      (typeof process.getuid === "function" &&
        existing.uid !== process.getuid()))
  ) {
    throw new Error("Invalid export file");
  }
  const flags =
    constants.O_RDWR |
    constants.O_NOFOLLOW |
    (existing ? 0 : constants.O_CREAT | constants.O_EXCL);
  const handle = await fs.open(filePath, flags, 0o600);
  try {
    const opened = await handle.stat();
    if (
      !opened.isFile() ||
      opened.nlink !== 1 ||
      (typeof process.getuid === "function" &&
        opened.uid !== process.getuid()) ||
      (opened.mode & 0o077) !== 0 ||
      (existing && (existing.dev !== opened.dev || existing.ino !== opened.ino))
    ) {
      throw new Error("Export file identity changed");
    }
    const bytes = Buffer.from(text, "utf8");
    await handle.write(bytes, 0, bytes.length, 0);
    await handle.truncate(bytes.length);
    await handle.sync();
  } finally {
    await handle.close();
  }
}

async function readPrivateFile(filename) {
  const file = await fs.open(
    filename,
    constants.O_RDONLY | constants.O_NOFOLLOW | constants.O_NONBLOCK,
  );
  try {
    const stat = await file.stat();
    if (
      !stat.isFile() ||
      stat.nlink !== 1 ||
      stat.size > MAX_BYTES ||
      stat.mode & 0o077 ||
      stat.uid !== process.getuid()
    )
      throw new Error("Invalid private file");
    return await file.readFile("utf8");
  } finally {
    await file.close();
  }
}

async function readIndex(indexPath) {
  try {
    const raw = await readPrivateFile(indexPath);
    const parsed = JSON.parse(raw);
    if (
      parsed &&
      typeof parsed === "object" &&
      parsed.sessions &&
      typeof parsed.sessions === "object"
    ) {
      return parsed;
    }
    throw new Error("Invalid session index");
  } catch (error) {
    if (error.code !== "ENOENT") throw error;
  }
  return { version: 1, sessions: {} };
}

async function writeAtomicJson(filePath, value) {
  const tempPath = `${filePath}.${randomUUID()}.tmp`;
  await fs.writeFile(tempPath, JSON.stringify(value) + "\n", {
    mode: 0o600,
    flag: "wx",
  });
  await fs.rename(tempPath, filePath);
}

// Only expand the literal home prefix used by the Hooks examples. Never
// evaluate a shell expression, another user's home or a relative traversal.
function hookPath(value) {
  if (typeof value !== "string" || !value.startsWith("~/")) return value;
  if (value.split("/").includes("..")) return null;
  return path.join(os.homedir(), value.slice(2));
}

async function readTranscriptBounded(transcriptPath) {
  if (typeof transcriptPath !== "string" || !path.isAbsolute(transcriptPath)) {
    return { text: "", partial: true };
  }
  try {
    const stat = await fs.lstat(transcriptPath);
    if (!stat.isFile() || stat.isSymbolicLink()) {
      return { text: "", partial: true };
    }
    // Tail-read bounded window if a transcript grows beyond 16 MiB.
    const handle = await fs.open(
      transcriptPath,
      constants.O_RDONLY | constants.O_NOFOLLOW,
    );
    try {
      const opened = await handle.stat();
      if (
        opened.ino !== stat.ino ||
        opened.dev !== stat.dev ||
        !opened.isFile()
      )
        return { text: "", partial: true };
      const size = Math.min(opened.size, MAX_TRANSCRIPT_BYTES);
      const buffer = Buffer.allocUnsafe(size);
      const offset = opened.size - size;
      const { bytesRead } = await handle.read(buffer, 0, size, offset);
      const chunk = buffer.subarray(0, bytesRead).toString("utf8");
      if (!offset) return { text: chunk, partial: bytesRead !== size };
      const firstNewline = chunk.indexOf("\n");
      return {
        text: firstNewline >= 0 ? chunk.slice(firstNewline + 1) : "",
        partial: true,
      };
    } finally {
      await handle.close();
    }
  } catch {
    return { text: "", partial: true };
  }
}

// A global plugin can receive hooks from any client. Check each path so
// conflicting evidence never turns an IDE transcript into an App/CLI import.
function hasIdePath(session) {
  return (
    detectProductId(session?.transcriptPath) === PRODUCTS.ide ||
    detectProductId(session?.artifactDirectoryPath) === PRODUCTS.ide
  );
}

function isArchivedIde(session) {
  return session?.productId === PRODUCTS.ide || hasIdePath(session);
}

export function applyHookEvent(
  index,
  payload,
  nowIso = new Date().toISOString(),
) {
  if (!payload || typeof payload !== "object") return index;
  const conversationId = sanitizeSingleLine(payload.conversationId, 200);
  if (!conversationId || Object.hasOwn(Object.prototype, conversationId))
    return index;
  if (hasIdePath(payload) || isArchivedIde(index.sessions[conversationId]))
    return index;

  const existing = index.sessions[conversationId] ?? {
    conversationId,
    createdAt: nowIso,
    updatedAt: nowIso,
    phase: "idle",
    mcpExecutions: [],
    pendingMcp: {},
  };

  const eventName =
    typeof payload.hookEventName === "string" ? payload.hookEventName : "";
  const transcriptPath =
    typeof payload.transcriptPath === "string" && payload.transcriptPath
      ? payload.transcriptPath
      : (existing.transcriptPath ?? null);
  const artifactDirectoryPath =
    typeof payload.artifactDirectoryPath === "string" &&
    payload.artifactDirectoryPath
      ? payload.artifactDirectoryPath
      : (existing.artifactDirectoryPath ?? null);
  const workspacePaths = Array.isArray(payload.workspacePaths)
    ? payload.workspacePaths
        .map(hookPath)
        .filter((p) => typeof p === "string" && p.length > 0)
    : (existing.workspacePaths ?? []);
  const cwd =
    typeof payload.cwd === "string" && payload.cwd
      ? hookPath(payload.cwd)
      : (existing.cwd ?? null);
  const productId =
    detectProductId(transcriptPath, artifactDirectoryPath) ??
    existing.productId ??
    null;

  const next = {
    ...existing,
    conversationId,
    transcriptPath: hookPath(transcriptPath),
    artifactDirectoryPath: hookPath(artifactDirectoryPath),
    workspacePaths,
    projectPath: workspacePaths[0] ?? cwd ?? existing.projectPath ?? null,
    cwd,
    productId,
    updatedAt: nowIso,
    activityAt: nowIso,
    phase: activityPhaseFromHook(eventName, payload.fullyIdle),
    mcpExecutions: Array.isArray(existing.mcpExecutions)
      ? [...existing.mcpExecutions]
      : [],
    pendingMcp:
      existing.pendingMcp && typeof existing.pendingMcp === "object"
        ? { ...existing.pendingMcp }
        : {},
  };

  delete next.lastUserInput;
  delete next.modelName;
  const nowMs = Date.parse(nowIso);
  if (
    (eventName === "PreInvocation" && payload.invocationNum === 0) ||
    eventName === "SessionStart"
  ) {
    next.turnStartedAtMs = Number.isFinite(nowMs) ? nowMs : null;
    next.lastDurationMs = null;
  } else if (eventName === "Stop" && payload.fullyIdle === true) {
    if (
      Number.isSafeInteger(existing.turnStartedAtMs) &&
      Number.isFinite(nowMs) &&
      nowMs >= existing.turnStartedAtMs
    ) {
      next.lastDurationMs = nowMs - existing.turnStartedAtMs;
    }
    next.turnStartedAtMs = null;
  }

  if (
    (eventName === "PreToolUse" || eventName === "PostToolUse") &&
    payload.toolCall &&
    typeof payload.toolCall === "object"
  ) {
    if (eventName === "PostToolUse") {
      const id =
        typeof payload.toolCall.id === "string" &&
        payload.toolCall.id.trim() &&
        payload.toolCall.id.length <= 256
          ? payload.toolCall.id
          : null;
      if (id) {
        const tool = payload.toolCall.name;
        const relative = extractWriteRelativePath(
          tool,
          payload.toolCall.args,
          next.projectPath,
        );
        if (relative) {
          const existing = next.writeReceipts ?? [];
          next.writeReceipts = [
            ...existing.filter((item) => item.id !== id),
            {
              id,
              tool,
              path: relative,
              project: next.projectPath,
              at: nowIso,
              ok:
                writeSucceeded(payload, next.projectPath, relative) &&
                !existing.some(
                  (item) =>
                    item.id === id &&
                    (!item.ok ||
                      item.tool !== tool ||
                      item.path !== relative ||
                      item.project !== next.projectPath),
                ),
            },
          ].slice(-256);
        }
      }
    }
    const mcp = extractMcpDescriptor(
      payload.toolCall.name,
      payload.toolCall.args,
    );
    if (mcp) {
      const nativeId =
        mcpId(conversationId, payload.toolCall.id) ??
        (Number.isSafeInteger(payload.stepIdx) && payload.stepIdx >= 0
          ? mcpId(conversationId, "step-" + payload.stepIdx)
          : null);
      if (!nativeId) {
        next.partial = true;
      } else if (eventName === "PreToolUse") {
        next.pendingMcp[nativeId] = {
          nativeId,
          serverName: mcp.serverName,
          toolName: mcp.toolName,
          occurredAt: nowIso,
          startedAtMs: Number.isFinite(nowMs) ? nowMs : null,
        };
      } else {
        const started = next.pendingMcp[nativeId];
        delete next.pendingMcp[nativeId];
        const durationMs =
          started &&
          Number.isSafeInteger(started.startedAtMs) &&
          Number.isFinite(nowMs) &&
          nowMs >= started.startedAtMs
            ? nowMs - started.startedAtMs
            : null;
        const prior = next.mcpExecutions.find(
          (item) => item.nativeId === nativeId,
        );
        const record = {
          nativeId,
          serverName: started?.serverName ?? mcp.serverName,
          toolName: started?.toolName ?? mcp.toolName,
          occurredAt: started?.occurredAt ?? prior?.occurredAt ?? nowIso,
          durationMs: durationMs ?? prior?.durationMs ?? null,
          outcome:
            payload.error || prior?.outcome === "failure"
              ? "failure"
              : "success",
        };
        next.mcpExecutions = [
          ...next.mcpExecutions.filter((item) => item.nativeId !== nativeId),
          record,
        ].slice(-MAX_MCP_PER_SESSION);
      }
    }
  }

  index.sessions[conversationId] = next;

  // Keep only the most recently active MAX_SESSIONS entries.
  const entries = Object.values(index.sessions).sort((a, b) =>
    String(b.updatedAt ?? "").localeCompare(String(a.updatedAt ?? "")),
  );
  if (entries.length > MAX_SESSIONS) index.evicted = true;
  index.sessions = Object.fromEntries(
    entries
      .slice(0, MAX_SESSIONS)
      .map((entry) => [entry.conversationId, entry]),
  );
  return index;
}

// Budget whole related groups so an oversized session cannot hide other sessions
// or leave an execution or write pointing at a missing response.
function fitSession(rows, recordLimit, byteLimit, bodies) {
  const session = rows.find((row) => row.fact.kind === "session");
  const fixed = rows.filter((row) =>
    ["session", "activity", "project"].includes(row.fact.kind),
  );
  const catalogs = new Map();
  const byResponse = new Map();
  const responses = [];
  for (const row of rows) {
    const { kind, value } = row.fact;
    if (kind === "mcp-catalog") catalogs.set(value.nativeId, row);
    if (kind === "response") responses.push(row);
    if (kind === "write" || kind === "mcp-execution") {
      const key = value.responseRef;
      if (!byResponse.has(key)) byResponse.set(key, []);
      byResponse.get(key).push(row);
    }
  }
  const size = (row) => Buffer.byteLength(JSON.stringify(row)) + 1;
  // Reserve space for facts before fitting optional message bodies. A long
  // response must not evict its own measurements or leave a dangling link.
  const conversation = session.conversation;
  session.conversation = [];
  let bytes = fixed.reduce((n, row) => n + size(row), 0);
  let partial = false;
  const details = [];
  const chosenCatalogs = new Set();
  const add = (row) => {
    const catalog = catalogs.get(row.fact.value.serverRef);
    const needs = catalog && !chosenCatalogs.has(catalog);
    const cost = size(row) + (needs ? size(catalog) : 0);
    if (
      bytes + cost > byteLimit ||
      fixed.length + details.length + chosenCatalogs.size + (needs ? 2 : 1) >
        recordLimit
    ) {
      partial = true;
      return false;
    }
    if (needs) chosenCatalogs.add(catalog);
    details.push(row);
    bytes += cost;
    return true;
  };
  for (const row of (byResponse.get(null) ?? []).reverse()) add(row);
  const kept = new Set();
  for (const response of responses.reverse()) {
    if (!add(response)) break;
    const id = response.fact.value.nativeId;
    kept.add(id);
    for (const detail of (byResponse.get(id) ?? []).reverse()) add(detail);
  }
  // Stage at most one frame of text across *all* sessions. Finalize it
  // after every session's facts have been charged to the shared budget.
  const candidates = [];
  for (let i = conversation.length - 1; i >= 0; i--) {
    const event = conversation[i];
    if (event.responseId && !kept.has(event.responseId)) continue;
    const cost = size(event);
    if (cost > bodies.remaining) {
      partial = true;
      break;
    }
    bodies.remaining -= cost;
    candidates.push({ event, cost });
  }
  bodies.groups.push({ session, candidates });
  if (partial) {
    session.fact.value.partial = true;
    if (kept.size !== responses.length)
      session.fact.value.usage = unknownUsage();
    if (session.activityTiming && kept.size !== responses.length)
      session.activityTiming.outputTokens = null;
  }
  return [...fixed, ...chosenCatalogs, ...details.reverse()];
}

function fitBodies(groups, remaining, index) {
  for (const { session, candidates } of groups) {
    for (const { event, cost } of candidates) {
      if (cost > remaining) {
        session.fact.value.partial = true;
        index.sessions[session.fact.value.nativeId].stamp = null;
        break;
      }
      remaining -= cost;
      session.conversation.push(event);
    }
    session.conversation.reverse();
    if (
      session.activityTiming &&
      !session.conversation.some(
        (e) =>
          e.role === "user" &&
          e.nativeId === session.activityTiming.messageNativeId,
      )
    )
      delete session.activityTiming;
  }
}

const hash = (text) => createHash("sha256").update(text).digest("hex");

// Reuse a complete, verified prefix only for strictly ordered message logs.
// Tool receipts can resolve earlier plans, so they always trigger a full replay.
function parseChanges(session, text, previous, partial) {
  const cursor = session.cursor;
  delete session.cursor;
  const identity = JSON.stringify([
    session.transcriptPath,
    session.artifactDirectoryPath,
    session.projectPath,
    session.productId,
  ]);
  let prefix = null;
  let parsed;
  let high = -1;
  const simple = (step) =>
    Number.isSafeInteger(step.step_index) &&
    step.step_index >= 0 &&
    (step.type === "USER_INPUT" ||
      // App and CLI insert this timestamp-only (for Worksha) step before a reply.
      (step.type === "SYSTEM_MESSAGE" &&
        step.source === "SYSTEM_SDK" &&
        step.status === "DONE") ||
      (step.type === "PLANNER_RESPONSE" && !step.tool_calls?.length));
  if (
    !partial &&
    previous &&
    cursor &&
    session.stamp &&
    cursor.identity === identity &&
    text.length >= cursor.length &&
    hash(text.slice(0, cursor.length)) === cursor.digest
  ) {
    const delta = parseTranscriptText(text.slice(cursor.length));
    if (
      delta.steps.every((step) => simple(step) && step.step_index > cursor.high)
    ) {
      prefix = previous;
      high = cursor.high;
      parsed = delta;
    }
  }
  parsed ??= parseTranscriptText(text);
  if (
    !partial &&
    !parsed.partial &&
    text.endsWith("\n") &&
    parsed.steps.every(simple) &&
    (prefix ||
      parsed.steps.some(
        (step) => step.type === "USER_INPUT" && step.source === "USER_EXPLICIT",
      ))
  ) {
    for (const step of parsed.steps) high = Math.max(high, step.step_index);
    session.cursor = {
      length: text.length,
      digest: hash(text),
      identity,
      high,
    };
  }
  return { parsed, prefix };
}

// The framed export itself is the cache: no extra transcript or tool content on disk.
async function previousSessions(index, outputPath) {
  const groups = new Map();
  if (!index.snapshotHash || ![VERSION, "1.2.0"].includes(index.bridgeVersion))
    return groups;
  try {
    const text = await readPrivateFile(outputPath);
    if (hash(text) !== index.snapshotHash) return groups;
    const rows = text
      .trimEnd()
      .split("\n")
      .slice(1, -1)
      .map((line) => JSON.parse(line));
    const shared = new Map();
    for (const row of rows) {
      const { kind, value } = row.fact;
      if (kind === "mcp-catalog" || kind === "project") {
        shared.set(value.nativeId, row);
        continue;
      }
      const id = kind === "session" ? value.nativeId : value.sessionRef;
      if (!groups.has(id)) groups.set(id, []);
      groups.get(id).push(row);
    }
    for (const [id, group] of groups) {
      // On upgrade rebuild every supported client from its own transcript.
      // Preserve verified frozen IDE rows without ever reopening an IDE log.
      if (
        index.bridgeVersion !== VERSION &&
        !isArchivedIde(index.sessions[id])
      ) {
        groups.delete(id);
        continue;
      }
      const refs = new Set(
        group.map(
          (row) => row.fact.value.projectRef ?? row.fact.value.serverRef,
        ),
      );
      for (const ref of refs) if (shared.has(ref)) group.push(shared.get(ref));
    }
  } catch {
    groups.clear();
  }
  return groups;
}

async function transcriptStamp(filename) {
  if (!filename || !path.isAbsolute(filename)) return null;
  try {
    const stat = await fs.lstat(filename, { bigint: true });
    if (!stat.isFile()) return null;
    return [stat.dev, stat.ino, stat.size, stat.mtimeNs, stat.ctimeNs].join(
      ":",
    );
  } catch {
    return null;
  }
}

export async function publishSnapshot(options) {
  if (hasIdePath(options.payload)) return;
  const { directory } = options;
  await ensurePrivateDirectory(directory);
  // Separate hook processes may finish at once. Serialize read/merge/publish.
  const lock = path.join(directory, ".publishing");
  const deadline = Date.now() + 2500;
  for (;;) {
    try {
      await fs.mkdir(lock, { mode: 0o700 });
      break;
    } catch (error) {
      if (error.code !== "EEXIST" || Date.now() >= deadline) throw error;
      const stat = await fs.lstat(lock).catch(() => null);
      if (stat?.isDirectory() && Date.now() - stat.mtimeMs > 30000) {
        await fs.rmdir(lock).catch(() => {});
      }
      await new Promise((resolve) => setTimeout(resolve, 25));
    }
  }
  try {
    return await publishLocked(options);
  } finally {
    await fs.rmdir(lock);
  }
}

async function publishLocked({
  directory,
  payload = null,
  observedAt = new Date().toISOString(),
  metadataOnly = process.env.WORKSHA_ANTIGRAVITY_METADATA_ONLY === "1",
}) {
  const indexPath = path.join(directory, "sessions-index.json");
  const outputPath = path.join(directory, "facts.jsonl");
  const statusPath = path.join(directory, "status.json");
  const index = await readIndex(indexPath);
  if (payload) {
    const id = sanitizeSingleLine(payload.conversationId, 200);
    if (id && isArchivedIde(index.sessions[id])) return;
    applyHookEvent(index, payload, observedAt);
  }
  const previous =
    index.metadataOnly === metadataOnly
      ? await previousSessions(index, outputPath)
      : new Map();
  // Never reopen an old IDE transcript on --sync or another client's hook.
  // Only a verified, already exported group in the same privacy mode may remain.
  const sessions = Object.values(index.sessions)
    .filter((session) => {
      delete session.lastUserInput;
      delete session.modelName;
      if (!isArchivedIde(session) || previous.has(session.conversationId))
        return true;
      index.evicted = true;
      return false;
    })
    .sort((a, b) =>
      String(b.updatedAt ?? "").localeCompare(String(a.updatedAt ?? "")),
    );
  const records = [];
  const shared = new Set();
  let remaining = MAX_BYTES - 512;
  const bodies = { remaining, groups: [] };
  let reused = 0;
  let incremental = 0;
  for (const [position, session] of sessions.entries()) {
    session.transcriptPath = hookPath(session.transcriptPath);
    const current = payload?.conversationId === session.conversationId;
    const archived = isArchivedIde(session);
    const stamp = archived
      ? null
      : await transcriptStamp(session.transcriptPath);
    let normalized;
    if (archived || (!current && stamp && stamp === session.stamp)) {
      normalized = previous.get(session.conversationId);
    }
    if (!normalized) {
      const { text, partial } = await readTranscriptBounded(
        session.transcriptPath,
      );
      const { parsed, prefix } = parseChanges(
        session,
        text,
        previous.get(session.conversationId),
        partial,
      );
      if (prefix) incremental++;
      normalized = normalizeSession(
        {
          ...session,
          metadataOnly,
          partial: Boolean(session.partial || partial),
          lastUserInput:
            current &&
            !metadataOnly &&
            typeof payload.lastUserInput === "string"
              ? payload.lastUserInput
              : null,
        },
        parsed,
        observedAt,
        prefix,
      );
    } else {
      reused++;
    }
    const later = sessions.length - position - 1;
    const fitted = fitSession(
      normalized,
      MAX_RECORDS - records.length - later * 4,
      remaining - later * 16384 - 512,
      bodies,
    );
    const summary = fitted.find((row) => row.fact.kind === "session");
    session.stamp = summary.fact.value.partial ? null : stamp;
    for (const row of fitted) {
      if (row.fact.kind === "project" || row.fact.kind === "mcp-catalog") {
        if (shared.has(row.fact.value.nativeId)) continue;
        shared.add(row.fact.value.nativeId);
      }
      records.push(row);
      remaining -= Buffer.byteLength(JSON.stringify(row)) + 1;
    }
  }
  fitBodies(bodies.groups, remaining, index);
  const snapshotText = buildFramedSnapshot(records, randomUUID());
  const bytes = Buffer.byteLength(snapshotText);
  if (bytes > MAX_BYTES || records.length > MAX_RECORDS)
    throw new Error("Antigravity export exceeds source budget");
  index.snapshotHash = hash(snapshotText);
  index.bridgeVersion = VERSION;
  index.metadataOnly = metadataOnly;
  if (Buffer.byteLength(JSON.stringify(index)) >= MAX_BYTES)
    throw new Error("Session index exceeds budget");
  await writeAtomicJson(indexPath, index);
  await writeStableFile(outputPath, snapshotText);
  await writeAtomicJson(statusPath, {
    version: VERSION,
    observedAt: timestamp(observedAt) ?? new Date().toISOString(),
    sessions: sessions.length,
    records: records.length,
    bytes,
    metadataOnly,
    historyTruncated: index.evicted === true,
    partialSessions: records.filter(
      (r) => r.fact.kind === "session" && r.fact.value.partial,
    ).length,
    modelCalls: records.filter((r) => r.fact.kind === "response").length,
  });
  return {
    sessions: sessions.length,
    records: records.length,
    outputPath,
    reused,
    incremental,
  };
}

async function readStdinText() {
  const chunks = [];
  let size = 0;
  for await (const chunk of process.stdin) {
    size += chunk.length;
    if (size > MAX_BYTES) throw new Error("Hook input exceeds budget");
    chunks.push(chunk);
  }
  return Buffer.concat(chunks).toString("utf8").trim();
}

// Opt-in Antigravity CLI status line. Never copy the input object: it also
// contains account, workspace and conversation information.
function quotaBuckets(quota, observedAtMs) {
  if (!quota || typeof quota !== "object" || Array.isArray(quota)) return;
  const entries = Object.entries(quota);
  if (entries.length > 128) return;
  return entries.flatMap(([id, bucket]) => {
    if (
      !/^[A-Za-z0-9._:/-]{1,120}$/.test(id) ||
      !bucket ||
      typeof bucket !== "object"
    )
      return [];
    const {
      remaining_fraction: fraction,
      remaining_amount: amount,
      reset_time: reset,
      reset_in_seconds: seconds,
    } = bucket;
    const at =
      typeof reset === "string" && reset.length <= 40 ? Date.parse(reset) : NaN;
    const relative =
      Number.isSafeInteger(seconds) && seconds >= 0
        ? observedAtMs + seconds * 1000
        : NaN;
    const deadline = at > 0 ? at : relative;
    return [
      {
        id,
        remaining:
          Number.isFinite(fraction) && fraction >= 0 && fraction <= 1
            ? fraction
            : null,
        amount: Number.isSafeInteger(amount) && amount >= 0 ? amount : null,
        reset:
          deadline > 0 && Number.isFinite(new Date(deadline).getTime())
            ? new Date(deadline).toISOString()
            : null,
        disabled: bucket.disabled === true,
      },
    ];
  });
}

export function statusLineSample(
  input,
  observedAtMs = Date.now(),
  includeQuota = false,
) {
  const count = (value) =>
    Number.isSafeInteger(value) && value >= 0 && value <= 1_000_000
      ? value
      : null;
  const context = input?.context_window;
  const capacity = context?.context_window_size;
  const used = context?.used_percentage;
  const agents = Array.isArray(input?.subagents) ? input.subagents : null;
  const cost = input?.cost?.total_usd;
  return {
    observedAtMs,
    usedPercent:
      context?.current_usage &&
      Number.isSafeInteger(capacity) &&
      capacity > 0 &&
      Number.isFinite(used) &&
      used >= 0 &&
      used <= 100
        ? used
        : null,
    runningAgents: agents
      ? count(agents.filter((a) => a?.status === "running").length)
      : null,
    completedAgents: agents
      ? count(agents.filter((a) => a?.status === "completed").length)
      : null,
    backgroundTasks: count(input?.task_count ?? 0),
    confirmationPending: input?.tool_confirmation_pending === true,
    estimatedUsd: Number.isFinite(cost) && cost >= 0 ? cost : null,
    ...(includeQuota
      ? { quota: quotaBuckets(input?.quota, observedAtMs) }
      : {}),
  };
}

async function main() {
  if (process.argv.includes("--status-line")) {
    try {
      const input = JSON.parse(await readStdinText());
      if (!input || typeof input !== "object" || !input.conversation_id) return;
      const includeQuota = process.argv.includes("--quota");
      const { quota, ...sample } = statusLineSample(
        input,
        Date.now(),
        includeQuota,
      );
      const directory = resolveOutputDirectory();
      await ensurePrivateDirectory(directory);
      await writeAtomicJson(path.join(directory, "cli-status.json"), sample);
      if (includeQuota) {
        await writeAtomicJson(path.join(directory, "cli-quota.json"), {
          observedAtMs: sample.observedAtMs,
          buckets: quota ?? [],
        });
      }
      process.stdout.write(
        "Worksha · " +
          (sample.usedPercent === null
            ? "上下文未知"
            : "上下文 " +
              sample.usedPercent.toLocaleString("zh-CN", {
                maximumFractionDigits: 2,
              }) +
              "%") +
          "\n",
      );
    } catch {
      // The CLI keeps its built-in status line if this optional export fails.
    }
    return;
  }
  const syncOnly = process.argv.includes("--sync");
  const directory = resolveOutputDirectory(process.env);
  let eventName = "";
  try {
    let payload = null;
    if (!syncOnly) {
      const raw = await readStdinText();
      if (raw) {
        payload = JSON.parse(raw);
        if (typeof payload?.hookEventName === "string") {
          eventName = payload.hookEventName;
        }
      }
    }
    await publishSnapshot({ directory, payload });
  } catch {
    // Strictly fail-open: never block or alter Antigravity's execution loop.
  }
  if (!syncOnly) {
    process.stdout.write(
      eventName === "Stop" || process.argv.includes("--stop")
        ? '{"decision":"stop"}\n'
        : "{}\n",
    );
  }
}

function isDirectEntry() {
  if (!process.argv[1]) return false;
  try {
    return (
      realpathSync(fileURLToPath(import.meta.url)) ===
      realpathSync(path.resolve(process.argv[1]))
    );
  } catch {
    return false;
  }
}

if (isDirectEntry()) {
  await main();
}
