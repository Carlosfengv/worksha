import type { Usage } from "@/shared/types/usage";

export interface UsageBreakdown {
  uncachedInput: number;
  cachedInput: number;
  cacheWriteInput: number;
  output: number;
  total: number;
}

/**
 * Single-record cache read ratio (`cachedInputTokens / inputTokens`).
 * Returns `null` when either field is missing, input is 0, or cached exceeds input.
 */
export function usageCacheRatio(
  usage: Usage | null | undefined,
): number | null {
  if (!usage) return null;
  const { inputTokens, cachedInputTokens } = usage;
  if (
    inputTokens == null ||
    cachedInputTokens == null ||
    !Number.isFinite(inputTokens) ||
    !Number.isFinite(cachedInputTokens) ||
    inputTokens <= 0 ||
    cachedInputTokens < 0 ||
    cachedInputTokens > inputTokens
  ) {
    return null;
  }
  return cachedInputTokens / inputTokens;
}

export function formatCacheRatio(
  ratio: number | null | undefined,
  digits = 1,
): string {
  if (ratio == null || !Number.isFinite(ratio)) return "未知";
  return `${(ratio * 100).toFixed(digits)}%`;
}

/**
 * Decomposes normalized `Usage` (where cached read/write are subsets of input)
 * into non-overlapping segments for distribution visualization.
 */
export function usageBreakdown(
  usage: Usage | null | undefined,
): UsageBreakdown | null {
  if (!usage) return null;
  const input =
    usage.inputTokens != null && Number.isFinite(usage.inputTokens)
      ? Math.max(0, usage.inputTokens)
      : 0;
  const cached =
    usage.cachedInputTokens != null && Number.isFinite(usage.cachedInputTokens)
      ? Math.min(Math.max(0, usage.cachedInputTokens), input)
      : 0;
  const write =
    usage.cacheWriteInputTokens != null &&
    Number.isFinite(usage.cacheWriteInputTokens)
      ? Math.min(
          Math.max(0, usage.cacheWriteInputTokens),
          Math.max(0, input - cached),
        )
      : 0;
  const uncached = Math.max(0, input - cached - write);
  const output =
    usage.outputTokens != null && Number.isFinite(usage.outputTokens)
      ? Math.max(0, usage.outputTokens)
      : 0;
  const total = uncached + cached + write + output;
  if (total <= 0) return null;
  return {
    uncachedInput: uncached,
    cachedInput: cached,
    cacheWriteInput: write,
    output,
    total,
  };
}
