import { Handle } from "@xyflow/react";
import {
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type ComponentProps,
} from "react";
import { useMediaQuery } from "@/hooks/use-media-query";
import { wireTravelMs } from "./wire-power";

// The .05 and .95 crossings on typical routes are the centers of
// the two 140ms rim transitions. Preserve pending arrivals on fast toggles.
export function ConnectionPort({
  listening,
  ...props
}: ComponentProps<typeof Handle> & { listening: boolean }) {
  const target = props.type === "target";
  const reduced = useMediaQuery("(prefers-reduced-motion: reduce)");
  const [arrived, setArrived] = useState(false);
  const timers = useRef(new Set<number>());
  useEffect(() => {
    const pending = timers.current;
    return () => {
      for (const id of pending) window.clearTimeout(id);
      pending.clear();
    };
  }, [reduced, target]);
  useEffect(() => {
    if (!target || reduced) {
      setArrived(listening);
      return;
    }
    if (!listening && !timers.current.size && !arrived) return;
    const id = window.setTimeout(
      () => {
        timers.current.delete(id);
        setArrived(listening);
      },
      wireTravelMs * 0.95 - 70,
    );
    timers.current.add(id);
    // Queue each emission once. Delivery updates only the receiving rim.
  }, [target, reduced, listening]);
  const lit = target && !reduced ? arrived : listening;
  const handle = useRef<HTMLDivElement>(null);
  const { position, style } = props;
  useLayoutEffect(() => {
    const port = handle.current;
    const card = port?.closest<HTMLElement>(".tunnel-card");
    if (!lit || !port || !card) return;
    const horizontal = position === "top" || position === "bottom";
    // The glow is painted in a frame rotated to face the outgoing wire.
    const reverse = position === "bottom" || position === "left";
    const measure = () => {
      const bounds = card.getBoundingClientRect();
      const dot = port.getBoundingClientRect();
      const length = horizontal ? card.offsetWidth : card.offsetHeight;
      const screenLength = horizontal ? bounds.width : bounds.height;
      if (!length || !screenLength) return;
      const center = horizontal
        ? dot.left + dot.width / 2 - bounds.left
        : dot.top + dot.height / 2 - bounds.top;
      const along = (center * length) / screenLength;
      const radius =
        parseFloat(getComputedStyle(card).borderTopLeftRadius) || 0;
      const start = Math.max(0, along - radius);
      const end = Math.max(0, length - along - radius);
      port.style.setProperty("--rim-before", (reverse ? end : start) + "px");
      port.style.setProperty("--rim-after", (reverse ? start : end) + "px");
    };
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(card);
    if (port.offsetParent && port.offsetParent !== card)
      observer.observe(port.offsetParent);
    return () => observer.disconnect();
  }, [lit, position, style?.left, style?.top]);
  return <Handle {...props} ref={handle} data-listening={lit || undefined} />;
}
