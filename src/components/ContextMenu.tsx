import { useEffect, useLayoutEffect, useRef, useState } from 'react';
import { Icon } from './Icon';
import type { IconName } from './Icon';

export type MenuItem = {
  id: string;
  label: string;
  icon?: IconName;
  shortcut?: string;
  onSelect: () => void;
};

export interface ContextMenuProps {
  /** Where the pointer was, in viewport pixels. */
  x: number;
  y: number;
  label: string;
  items: MenuItem[];
  onClose: () => void;
}

/**
 * The app's own context menu. It opens at the pointer and flips inward when it
 * would run off an edge, so it never hangs half off the window.
 */
export function ContextMenu({ x, y, label, items, onClose }: ContextMenuProps) {
  const ref = useRef<HTMLDivElement | null>(null);
  const [spot, setSpot] = useState({ left: x, top: y });

  useLayoutEffect(() => {
    const box = ref.current?.getBoundingClientRect();
    if (!box) return;
    const margin = 8;
    const left = x + box.width + margin > window.innerWidth ? x - box.width : x;
    const top = y + box.height + margin > window.innerHeight ? y - box.height : y;
    setSpot({
      left: Math.max(margin, Math.min(left, window.innerWidth - box.width - margin)),
      top: Math.max(margin, Math.min(top, window.innerHeight - box.height - margin)),
    });
  }, [x, y, items.length]);

  useEffect(() => {
    const away = (event: MouseEvent) => {
      if (!ref.current?.contains(event.target as Node)) onClose();
    };
    const esc = (event: KeyboardEvent) => {
      if (event.key === 'Escape') onClose();
    };
    const scroll = () => onClose();
    document.addEventListener('mousedown', away);
    document.addEventListener('keydown', esc);
    window.addEventListener('resize', scroll);
    window.addEventListener('scroll', scroll, true);
    return () => {
      document.removeEventListener('mousedown', away);
      document.removeEventListener('keydown', esc);
      window.removeEventListener('resize', scroll);
      window.removeEventListener('scroll', scroll, true);
    };
  }, [onClose]);

  return (
    <div
      ref={ref}
      className="menu"
      role="menu"
      aria-label={label}
      style={{ left: `${spot.left}px`, top: `${spot.top}px` }}
    >
      {items.map((item) => (
        <button
          key={item.id}
          type="button"
          className="menu__item"
          role="menuitem"
          onClick={() => {
            item.onSelect();
            onClose();
          }}
        >
          {item.icon && <Icon name={item.icon} />}
          <span className="menu__label">{item.label}</span>
          {item.shortcut && <span className="menu__key">{item.shortcut}</span>}
        </button>
      ))}
    </div>
  );
}
