import React, { useCallback, useEffect, useId, useRef, useState } from 'react';
import { HelpCircle } from 'lucide-react';

const SUPPORTS_HINT = (() => {
  if (typeof document === 'undefined') return false;
  try {
    const probe = document.createElement('div') as HTMLElement & { popover?: string };
    probe.popover = 'hint';
    return probe.popover === 'hint';
  } catch {
    return false;
  }
})();

export const HoverTip: React.FC<{
  trigger: React.ReactNode;
  ariaLabel: string;
  title?: string;
  children: React.ReactNode;
  triggerAsWrapper?: boolean;
}> = ({ trigger, ariaLabel, title, children, triggerAsWrapper = false }) => {
  const tipId = useId();
  const anchorRef = useRef<HTMLDivElement | null>(null);
  const popRef = useRef<HTMLDivElement | null>(null);
  const closeTimerRef = useRef<number | null>(null);
  const pointerDownRef = useRef(false);
  const [open, setOpen] = useState(false);
  const [coords, setCoords] = useState<{ top: number; left: number }>({ top: 0, left: 0 });

  const clearTimer = () => {
    if (closeTimerRef.current !== null) {
      window.clearTimeout(closeTimerRef.current);
      closeTimerRef.current = null;
    }
  };

  const updateCoords = useCallback(() => {
    const el = anchorRef.current;
    if (!el) return;
    const rect = el.getBoundingClientRect();
    const maxLeft = Math.max(12, window.innerWidth - 332);
    const left = Math.min(Math.max(12, rect.left), maxLeft);
    const spaceBelow = window.innerHeight - rect.bottom;
    const top =
      spaceBelow < 160 && rect.top > 180 ? Math.max(12, rect.top - 140) : rect.bottom + 6;
    setCoords({ top, left });
  }, []);

  const showTip = useCallback(() => {
    clearTimer();
    updateCoords();
    const pop = popRef.current as (HTMLDivElement & { showPopover?: () => void }) | null;
    if (pop?.showPopover) {
      try {
        if (!pop.matches(':popover-open')) {
          pop.showPopover();
        }
      } catch {
        // ignore if detached
      }
    }
    setOpen(true);
  }, [updateCoords]);

  const hideTipNow = useCallback(() => {
    clearTimer();
    const pop = popRef.current as (HTMLDivElement & { hidePopover?: () => void }) | null;
    if (pop?.hidePopover) {
      try {
        if (pop.matches(':popover-open')) {
          pop.hidePopover();
        }
      } catch {
        // ignore
      }
    }
    setOpen(false);
  }, []);

  const scheduleHide = useCallback(() => {
    clearTimer();
    closeTimerRef.current = window.setTimeout(() => {
      hideTipNow();
    }, 120);
  }, [hideTipNow]);

  useEffect(() => {
    const pop = popRef.current;
    if (!pop) return;
    const onToggle = (e: Event) => {
      const te = e as ToggleEvent;
      setOpen(te.newState === 'open');
    };
    pop.addEventListener('toggle', onToggle);
    return () => {
      pop.removeEventListener('toggle', onToggle);
      clearTimer();
    };
  }, []);

  return (
    <div
      ref={anchorRef}
      className="inline-flex items-center gap-1"
      onMouseEnter={showTip}
      onMouseLeave={scheduleHide}
    >
      {triggerAsWrapper ? (
        <button
          type="button"
          aria-expanded={open}
          aria-controls={tipId}
          aria-label={ariaLabel}
          onPointerDown={() => {
            pointerDownRef.current = true;
          }}
          onFocus={() => {
            if (!pointerDownRef.current) showTip();
            pointerDownRef.current = false;
          }}
          onBlur={scheduleHide}
          onClick={() => {
            pointerDownRef.current = false;
            if (open) hideTipNow();
            else showTip();
          }}
          onKeyDown={(e) => {
            if (e.key === 'Escape') hideTipNow();
          }}
          className="inline-flex items-center gap-1 text-left bg-transparent border-0 p-0 cursor-help"
        >
          {trigger}
        </button>
      ) : (
        <>
          <span>{trigger}</span>
          <button
            type="button"
            aria-expanded={open}
            aria-controls={tipId}
            aria-label={ariaLabel}
            onPointerDown={() => {
              pointerDownRef.current = true;
            }}
            onFocus={() => {
              if (!pointerDownRef.current) showTip();
              pointerDownRef.current = false;
            }}
            onBlur={scheduleHide}
            onClick={() => {
              pointerDownRef.current = false;
              if (open) hideTipNow();
              else showTip();
            }}
            onKeyDown={(e) => {
              if (e.key === 'Escape') hideTipNow();
            }}
            className="inline-flex items-center justify-center w-4 h-4 rounded-[4px] text-[var(--text-muted)] hover:text-[var(--text-primary)] cursor-help shrink-0"
          >
            <HelpCircle size={12} strokeWidth={1.5} aria-hidden="true" />
          </button>
        </>
      )}

      <div
        ref={popRef}
        id={tipId}
        role="tooltip"
        {...({ popover: SUPPORTS_HINT ? 'hint' : 'auto' } as Record<string, string>)}
        onMouseEnter={clearTimer}
        onMouseLeave={scheduleHide}
        style={{
          top: `${coords.top}px`,
          left: `${coords.left}px`,
        }}
        className="workbench-tip fixed m-0 w-[312px] p-3 rounded-[8px] border border-[var(--border-strong)] bg-[var(--bg-surface)] text-[var(--text-secondary)] text-[12px] leading-[18px] font-normal text-left whitespace-normal"
      >
        {title && (
          <div className="text-[12px] font-medium text-[var(--text-primary)] mb-1">{title}</div>
        )}
        {children}
      </div>
    </div>
  );
};

export const ColumnHeaderHelp: React.FC<{
  label: string;
  description: string;
  details?: string[];
}> = ({ label, description, details }) => (
  <HoverTip
    trigger={<span className="inline-flex items-center gap-1 cursor-help">{label}</span>}
    ariaLabel={`Explain ${label} column`}
    title={label}
  >
    <p className="m-0 text-[12px] text-[var(--text-secondary)]">{description}</p>
    {details && details.length > 0 && (
      <ul className="mt-1.5 mb-0 pl-4 space-y-0.5 text-[11px] text-[var(--text-muted)]">
        {details.map((d) => (
          <li key={d}>{d}</li>
        ))}
      </ul>
    )}
  </HoverTip>
);
