import { useEffect, useState } from "react";
import { historyMs, windowMs, type Span } from "../call-timeline";

interface Replay {
  spans: Span[];
  end: number;
  cursor: number;
  playing: boolean;
}

export function useTimelinePlayback(live: Span[], now: number) {
  const [replay, setReplay] = useState<Replay | null>(null);
  const playing = replay?.playing ?? false;
  const end = replay?.end ?? now;
  const cursor = replay?.cursor ?? end;
  const spans = replay?.spans ?? live;
  useEffect(() => {
    if (!playing) return;
    let last = performance.now();
    const timer = window.setInterval(() => {
      const next = performance.now();
      const delta = Math.round((next - last) * 3);
      last = next;
      setReplay((r) => {
        if (!r?.playing) return r;
        const cursor = Math.min(r.end, r.cursor + delta);
        return { ...r, cursor, playing: cursor < r.end };
      });
    }, 80);
    return () => window.clearInterval(timer);
  }, [playing]);

  function seek(at: number) {
    setReplay({
      spans,
      end,
      cursor: Math.max(end - windowMs, Math.min(end, at)),
      playing: false,
    });
  }
  // Skip minutes without observations, even after a long idle period.
  const previous = spans.reduce(
    (latest, s) =>
      Math.max(s.start, now - historyMs) < end - windowMs
        ? Math.max(latest, Math.min(end - windowMs, s.end ?? end))
        : latest,
    -Infinity,
  );
  const next = live.reduce(
    (first, s) =>
      (s.end ?? now) > end ? Math.min(first, Math.max(end, s.start)) : first,
    Infinity,
  );
  function move(back: boolean) {
    const anchor = back ? previous : Math.min(now, next + windowMs);
    if (!back && anchor === now) return setReplay(null);
    setReplay({
      spans: back ? spans : live,
      end: anchor,
      cursor: anchor,
      playing: false,
    });
  }
  function toggle() {
    if (playing) return seek(cursor);
    // Start at the first visible activity instead of playing through empty space.
    const anchor =
      previous < end - windowMs &&
      !spans.some((s) => (s.end ?? end) >= end - windowMs)
        ? previous
        : end;
    const first = spans.reduce(
      (at, s) =>
        (s.end ?? end) >= anchor - windowMs && s.start <= anchor
          ? Math.min(at, s.start)
          : at,
      anchor,
    );
    const start =
      cursor >= anchor ? Math.max(anchor - windowMs, first - 500) : cursor;
    setReplay({ spans, end: anchor, cursor: start, playing: true });
  }
  return {
    spans,
    end,
    cursor,
    playing,
    seek,
    toggle,
    move,
    canGoBack: Number.isFinite(previous),
    history: !!replay,
    latest: () => setReplay(null),
  };
}
