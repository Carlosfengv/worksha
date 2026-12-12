#!/usr/bin/env node
// Fast, fail-open Antigravity lifecycle hook for Worksha read-only observation.
// Conforms strictly to Antigravity's hooks.json camelCase protojson contract:
// - Reads hook context from stdin
// - Writes bounded, framed facts.jsonl with 0600 permissions & stable inode
// - Always emits valid empty JSON `{}` on stdout and exits 0 so it never blocks execution
import fs from "node:fs/promises";
import { constants, realpathSync } from "node:fs";
import { randomUUID } from "node:crypto";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import {
  activityPhaseFromHook,
  buildFramedSnapshot,
  detectProductId,
  extractMcpDescriptor,
  extractWriteRelativePath,
  writeSucceeded,
  normalizeSession,
  sanitizeSingleLine,
  timestamp,
} from "./normalize.mjs";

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

async function readIndex(indexPath) {
  try {
    const raw = await fs.readFile(indexPath, "utf8");
    const parsed = JSON.parse(raw);
    if (
      parsed &&
      typeof parsed === "object" &&
      parsed.sessions &&
      typeof parsed.sessions === "object"
    ) {
      return parsed;
    }
  } catch {
    // Initialize a clean index when missing or unreadable.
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

async function readTranscriptBounded(transcriptPath) {
  if (typeof transcriptPath !== "string" || !path.isAbsolute(transcriptPath)) {
    return { text: "", partial: false };
  }
  try {
    const stat = await fs.lstat(transcriptPath);
    if (!stat.isFile() || stat.isSymbolicLink()) {
      return { text: "", partial: true };
    }
    if (stat.size <= MAX_TRANSCRIPT_BYTES) {
      return {
        text: await fs.readFile(transcriptPath, "utf8"),
        partial: false,
      };
    }
    // Tail-read bounded window if a transcript grows beyond 16 MiB.
    const handle = await fs.open(
      transcriptPath,
      constants.O_RDONLY | constants.O_NOFOLLOW,
    );
    try {
      const buffer = Buffer.allocUnsafe(MAX_TRANSCRIPT_BYTES);
      const offset = stat.size - MAX_TRANSCRIPT_BYTES;
      const { bytesRead } = await handle.read(
        buffer,
        0,
        MAX_TRANSCRIPT_BYTES,
        offset,
      );
      const chunk = buffer.subarray(0, bytesRead).toString("utf8");
      const firstNewline = chunk.indexOf("\n");
      return {
        text: firstNewline >= 0 ? chunk.slice(firstNewline + 1) : "",
        partial: true,
      };
    } finally {
      await handle.close();
    }
  } catch {
    return { text: "", partial: false };
  }
}

export function applyHookEvent(
  index,
  payload,
  nowIso = new Date().toISOString(),
) {
  if (!payload || typeof payload !== "object") return index;
  const conversationId = sanitizeSingleLine(payload.conversationId, 200);
  if (!conversationId) return index;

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
    ? payload.workspacePaths.filter(
        (p) => typeof p === "string" && p.length > 0,
      )
    : (existing.workspacePaths ?? []);
  const cwd =
    typeof payload.cwd === "string" && payload.cwd
      ? payload.cwd
      : (existing.cwd ?? null);
  const modelName =
    typeof payload.modelName === "string" && payload.modelName
      ? payload.modelName
      : (existing.modelName ?? null);
  const lastUserInput =
    typeof payload.lastUserInput === "string" && payload.lastUserInput
      ? payload.lastUserInput
      : (existing.lastUserInput ?? null);

  const productId =
    detectProductId(transcriptPath, artifactDirectoryPath) ??
    existing.productId ??
    null;

  const next = {
    ...existing,
    conversationId,
    transcriptPath,
    artifactDirectoryPath,
    workspacePaths,
    projectPath: workspacePaths[0] ?? cwd ?? existing.projectPath ?? null,
    cwd,
    modelName,
    lastUserInput,
    productId,
    updatedAt: nowIso,
    activityAt: nowIso,
    phase: activityPhaseFromHook(eventName),
    mcpExecutions: Array.isArray(existing.mcpExecutions)
      ? [...existing.mcpExecutions]
      : [],
    pendingMcp:
      existing.pendingMcp && typeof existing.pendingMcp === "object"
        ? { ...existing.pendingMcp }
        : {},
  };

  const nowMs = Date.parse(nowIso);
  if (
    (eventName === "PreInvocation" && payload.invocationNum === 0) ||
    eventName === "SessionStart"
  ) {
    next.turnStartedAtMs = Number.isFinite(nowMs) ? nowMs : null;
    next.lastDurationMs = null;
  } else if (eventName === "Stop") {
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
      const callId =
        sanitizeSingleLine(payload.toolCall.id, 128) ??
        `step-${payload.stepIdx ?? "unknown"}`;
      const nativeId = `${conversationId}:mcp:hook:${callId}`;
      if (eventName === "PreToolUse") {
        next.pendingMcp[callId] = {
          nativeId,
          serverName: mcp.serverName,
          toolName: mcp.toolName,
          occurredAt: nowIso,
          startedAtMs: Number.isFinite(nowMs) ? nowMs : null,
        };
      } else {
        const started = next.pendingMcp[callId];
        delete next.pendingMcp[callId];
        const durationMs =
          started &&
          Number.isSafeInteger(started.startedAtMs) &&
          Number.isFinite(nowMs) &&
          nowMs >= started.startedAtMs
            ? nowMs - started.startedAtMs
            : null;
        const record = {
          nativeId,
          serverName: started?.serverName ?? mcp.serverName,
          toolName: started?.toolName ?? mcp.toolName,
          occurredAt: started?.occurredAt ?? nowIso,
          durationMs,
          outcome: payload.error ? "failure" : "success",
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
  index.sessions = Object.fromEntries(
    entries
      .slice(0, MAX_SESSIONS)
      .map((entry) => [entry.conversationId, entry]),
  );
  return index;
}

export async function publishSnapshot({
  directory,
  payload = null,
  observedAt = new Date().toISOString(),
}) {
  await ensurePrivateDirectory(directory);
  const indexPath = path.join(directory, "sessions-index.json");
  const outputPath = path.join(directory, "facts.jsonl");
  const statusPath = path.join(directory, "status.json");

  const index = await readIndex(indexPath);
  if (payload) {
    applyHookEvent(index, payload, observedAt);
    await writeAtomicJson(indexPath, index);
  }

  const sessions = Object.values(index.sessions).sort((a, b) =>
    String(b.updatedAt ?? "").localeCompare(String(a.updatedAt ?? "")),
  );

  const records = [];
  const seenProjects = new Set();
  const seenCatalogs = new Set();

  for (const session of sessions) {
    const { text, partial } = await readTranscriptBounded(
      session.transcriptPath,
    );
    const normalized = normalizeSession(
      { ...session, partial: Boolean(session.partial || partial) },
      text,
      observedAt,
    );
    if (records.length + normalized.length > MAX_RECORDS) break;
    for (const row of normalized) {
      if (row.fact.kind === "project") {
        if (seenProjects.has(row.fact.value.nativeId)) continue;
        seenProjects.add(row.fact.value.nativeId);
      } else if (row.fact.kind === "mcp-catalog") {
        if (seenCatalogs.has(row.fact.value.nativeId)) continue;
        seenCatalogs.add(row.fact.value.nativeId);
      }
      records.push(row);
    }
  }

  const generation = randomUUID();
  const snapshotText = buildFramedSnapshot(records, generation);
  if (Buffer.byteLength(snapshotText, "utf8") > MAX_BYTES) {
    throw new Error("Antigravity export exceeds source budget");
  }

  await writeStableFile(outputPath, snapshotText);
  await writeAtomicJson(statusPath, {
    version: "1.0.0",
    observedAt: timestamp(observedAt) ?? new Date().toISOString(),
    sessions: sessions.length,
    records: records.length,
    bytes: Buffer.byteLength(snapshotText, "utf8"),
    modelCalls: 0,
  });

  return { sessions: sessions.length, records: records.length, outputPath };
}

async function readStdinText() {
  const chunks = [];
  for await (const chunk of process.stdin) {
    chunks.push(chunk);
  }
  return Buffer.concat(chunks).toString("utf8").trim();
}

async function main() {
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
      eventName === "PreToolUse" ? '{"decision":"allow"}\n' : "{}\n",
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
