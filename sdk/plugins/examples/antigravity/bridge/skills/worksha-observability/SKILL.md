---
name: worksha-observability
description: >-
  Explains how the read-only Worksha observability bridge plugin
  works in Antigravity, where its snapshots are written, and how to inspect or
  disable it safely.
---

# Worksha Read-Only Observability Bridge

This plugin publishes a read-only, bounded snapshot of Antigravity lifecycle
events and transcripts for **Worksha** to observe.

Version 1.3.0 groups model invocations under the latest explicit user input.
Worksha reads up to 40 events per page and continues oversized messages
across pages. A response without text can still report usage.
Worksha can compare CLI history IDs on demand, preview one selected rule
as inert text and export a read-only task handoff for manual MCP setup.
These actions require user interaction in Worksha.

## Compliance & Privacy Boundaries

- **Read-only observation only**: Does not modify Antigravity model settings,
  authentication, keychains, or execution permissions.
- **No tool arguments or tool outputs**. Records only session metadata,
  user/assistant text within the 8 MiB snapshot budget, model token
  counts, activity phases, and MCP tool names/outcomes/durations.
- **Observation only**. The bridge does not register PreToolUse. Stop returns a non-continuation decision. Other registered handlers return empty JSON. Missing tool times stay unknown.
- **Metadata only**. Set `WORKSHA_ANTIGRAVITY_METADATA_ONLY=1` in Antigravity's environment to omit message text and prompt-derived titles on the next successful export.
- **Optional CLI indicators**. A separately configured status line exports numeric context, task, agent and cost indicators plus confirmation state and observation time. Since 1.4.0, adding `--quota` explicitly exports quota bucket IDs, remaining amounts or fractions, disabled state and reset times to `cli-quota.json`. Worksha can query the signed official CLI manually or, with separate permission, while in the foreground until the app exits.
- **Private local storage**: Exports to
  `~/.local/share/local-agent/antigravity/facts.jsonl` (directory `0700`, file
  `0600`), unless overridden via `WORKSHA_ANTIGRAVITY_EXPORT_DIR`.

## Inspecting or Disabling

- Inspect export status at `~/.local/share/local-agent/antigravity/status.json`.
- Disable via Antigravity Settings → Plugins or `agy plugin disable worksha-readonly-bridge`.
- Revoking the file grant stops Worksha reads. Disable this plugin and restore any separately configured status line to stop local exports.
