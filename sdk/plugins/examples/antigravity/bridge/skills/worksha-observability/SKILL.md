---
name: worksha-observability
description: >-
  Explains how the read-only Worksha (Local Agent) observability bridge plugin
  works in Antigravity, where its snapshots are written, and how to inspect or
  disable it safely.
---

# Worksha Read-Only Observability Bridge

This plugin publishes a read-only, bounded snapshot of Antigravity lifecycle
events and transcripts for **Worksha (Local Agent)** to observe.

## Compliance & Privacy Boundaries

- **Read-only observation only**: Does not modify Antigravity model settings,
  authentication, keychains, or execution permissions.
- **No tool arguments or tool outputs**: Records only session metadata, bounded
  recent user/assistant text (last 40 messages, 4,096 chars max), model token
  counts, activity phases, and MCP tool names/outcomes/durations.
- **Fail-open hooks**: All `hooks.json` handlers emit `{}` and exit `0` so they
  never block or alter the agent loop.
- **Private local storage**: Exports to
  `~/.local/share/local-agent/antigravity/facts.jsonl` (directory `0700`, file
  `0600`), unless overridden via `WORKSHA_ANTIGRAVITY_EXPORT_DIR`.

## Inspecting or Disabling

- Inspect export status at `~/.local/share/local-agent/antigravity/status.json`.
- Disable via Antigravity Settings → Plugins or `agy plugin disable worksha-readonly-bridge`.
- Worksha stops reading immediately when the plugin or file grant is revoked in
  Worksha.
