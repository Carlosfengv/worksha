import { useLayoutEffect, useRef, useState } from "react";

// The sidebar and workspace panes can resize without resizing the window.
export function useMcpTableWidth() {
  const ref = useRef<HTMLDivElement>(null);
  const [compact, setCompact] = useState(false);
  useLayoutEffect(() => {
    const node = ref.current;
    if (!node) return;
    const measure = () => setCompact(node.clientWidth < 800);
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(node);
    return () => observer.disconnect();
  }, []);
  return { ref, compact };
}
