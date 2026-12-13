import { useCallback, useEffect, useRef, useState, type ReactNode } from 'react';

interface ScrollAreaProps {
  children: ReactNode;
  className?: string;
  viewportClassName?: string;
}

export function ScrollArea({ children, className, viewportClassName }: ScrollAreaProps) {
  const viewportRef = useRef<HTMLDivElement | null>(null);
  const contentRef = useRef<HTMLDivElement | null>(null);
  const trackRef = useRef<HTMLDivElement | null>(null);
  const [metrics, setMetrics] = useState({ visible: false, height: 0, top: 0 });
  const [scrolling, setScrolling] = useState(false);
  const [dragging, setDragging] = useState(false);
  const hideTimerRef = useRef<number | null>(null);
  const rafRef = useRef<number | null>(null);
  const dragStartRef = useRef<{
    clientY: number;
    scrollTop: number;
    maxScroll: number;
    maxThumbTop: number;
  } | null>(null);

  const recalc = useCallback(() => {
    const vp = viewportRef.current;
    if (!vp) return;
    const { scrollHeight, clientHeight, scrollTop } = vp;
    // Guard against 0-height during dialog close transitions so we never cause a mid-exit React repaint
    if (clientHeight <= 0) return;
    if (scrollHeight <= clientHeight + 1) {
      setMetrics((prev) => (prev.visible ? { visible: false, height: 0, top: 0 } : prev));
      return;
    }
    const trackH = Math.max(1, clientHeight - 12);
    const thumbH = Math.max(36, Math.round((clientHeight / scrollHeight) * trackH));
    const maxScroll = Math.max(1, scrollHeight - clientHeight);
    const maxThumbTop = Math.max(1, trackH - thumbH);
    const thumbTop = Math.round((scrollTop / maxScroll) * maxThumbTop);
    setMetrics((prev) =>
      prev.visible && prev.height === thumbH && prev.top === thumbTop
        ? prev
        : { visible: true, height: thumbH, top: thumbTop },
    );
  }, []);

  const scheduleRecalc = useCallback(() => {
    if (rafRef.current !== null) return;
    rafRef.current = requestAnimationFrame(() => {
      rafRef.current = null;
      recalc();
    });
  }, [recalc]);

  useEffect(() => {
    const vp = viewportRef.current;
    const content = contentRef.current;
    if (!vp || !content) return;
    recalc();

    const ro = new ResizeObserver(scheduleRecalc);
    ro.observe(vp);
    ro.observe(content);

    return () => {
      ro.disconnect();
      if (rafRef.current !== null) cancelAnimationFrame(rafRef.current);
      if (hideTimerRef.current) window.clearTimeout(hideTimerRef.current);
    };
  }, [recalc, scheduleRecalc]);

  const handleScroll = () => {
    recalc();
    setScrolling(true);
    if (hideTimerRef.current) window.clearTimeout(hideTimerRef.current);
    hideTimerRef.current = window.setTimeout(() => setScrolling(false), 750);
  };

  const handleThumbDown = (e: React.PointerEvent<HTMLDivElement>) => {
    e.preventDefault();
    e.stopPropagation();
    const vp = viewportRef.current;
    if (!vp) return;
    e.currentTarget.setPointerCapture(e.pointerId);
    const trackH = Math.max(1, vp.clientHeight - 12);
    dragStartRef.current = {
      clientY: e.clientY,
      scrollTop: vp.scrollTop,
      maxScroll: Math.max(1, vp.scrollHeight - vp.clientHeight),
      maxThumbTop: Math.max(1, trackH - metrics.height),
    };
    setDragging(true);
  };

  const handleThumbMove = (e: React.PointerEvent<HTMLDivElement>) => {
    const drag = dragStartRef.current;
    const vp = viewportRef.current;
    if (!drag || !vp) return;
    const dy = e.clientY - drag.clientY;
    const ratio = dy / drag.maxThumbTop;
    vp.scrollTop = drag.scrollTop + ratio * drag.maxScroll;
  };

  const handleThumbUp = () => {
    dragStartRef.current = null;
    setDragging(false);
  };

  const handleTrackClick = (e: React.MouseEvent<HTMLDivElement>) => {
    if (e.target !== trackRef.current) return;
    const vp = viewportRef.current;
    const track = trackRef.current;
    if (!vp || !track) return;
    const rect = track.getBoundingClientRect();
    const clickY = e.clientY - rect.top - metrics.height / 2;
    const maxThumbTop = Math.max(1, rect.height - metrics.height);
    const ratio = Math.max(0, Math.min(1, clickY / maxThumbTop));
    vp.scrollTo({ top: ratio * (vp.scrollHeight - vp.clientHeight), behavior: 'smooth' });
  };

  return (
    <div className={className ? `af-scroll-area ${className}` : 'af-scroll-area'}>
      <div ref={viewportRef} className="af-scroll-viewport" onScroll={handleScroll}>
        <div ref={contentRef} className={viewportClassName}>
          {children}
        </div>
      </div>
      {metrics.visible && (
        <div
          ref={trackRef}
          className={`af-scrollbar-track ${scrolling || dragging ? 'is-active' : ''}`}
          aria-hidden="true"
          onClick={handleTrackClick}
        >
          <div
            className="af-scrollbar-thumb"
            style={{
              height: `${metrics.height}px`,
              transform: `translateY(${metrics.top}px)`,
            }}
            onPointerDown={handleThumbDown}
            onPointerMove={handleThumbMove}
            onPointerUp={handleThumbUp}
            onPointerCancel={handleThumbUp}
          />
        </div>
      )}
    </div>
  );
}
