import { useEffect, useRef } from 'react';

import { edgeArrow } from '../textnav';

export interface InlineTextEditorProps {
  /** The run being edited, in pixels inside the page. */
  left: number;
  top: number;
  width: number;
  height: number;
  /** The run's own font size, already in pixels. */
  fontPx: number;
  /** The run's own face, so the caret looks like the page it sits on. */
  fontFamily: string;
  fontWeight: number;
  fontStyle: 'italic' | 'normal';
  /** True when the box has several lines, so Enter types and Ctrl+Enter saves. */
  multiline: boolean;
  /**
   * The page's own colour behind the box, sampled from the page image, or null when
   * nothing on that page names a colour. Null still draws the patch, in the theme's
   * paper white: a patch of the wrong colour is a rectangle he can see past, and no
   * patch at all is the line drawn twice on its own baseline, which is the fault the
   * editor exists to avoid.
   */
  patchColour: string | null;
  /**
   * False when the caller is painting the page itself behind the box - the strip drawn
   * from a scratch copy with the line's characters cut out. The span then paints
   * nothing at all: its default paper colour would sit on top of that strip and cover
   * the very paper it was drawn to show.
   */
  patchVisible?: boolean;
  /** Where the caret starts inside the text, in characters. */
  caret: number;
  /**
   * Which box this is. The editor stays mounted while he steps from box to box, so
   * this is what tells the caret effect to put the caret down again in the new one.
   */
  focusKey?: number;
  value: string;
  /** True while a write is on the wire. The field stays open and keeps its keys: a
      disabled field dropped every keystroke made during a write, which is how a
      second delete disappeared and Enter after it saved nothing. */
  busy: boolean;
  clearing?: boolean;
  onChange: (value: string, deleting: boolean) => void;
  onCommit: () => void;
  onCancel: () => void;
  /**
   * Up on the first line or Down on the last: a step out of the box, with the caret
   * position it happened at. Anything else stays the field's own caret movement.
   */
  onEdgeArrow?: (step: 'up' | 'down', caret: number) => void;
}

/**
 * Editing in place: the run's own glyphs are covered by a patch of paper and a
 * bare input takes their place, at their size, on their baseline, with the
 * page's ink colour. No border, no background, no shadow: what he sees is the
 * page with a caret in it. Failures are not drawn here: an error laid over the
 * page hides the very line he is fixing. The window shows it at its edge.
 */
export function InlineTextEditor({
  left,
  top,
  width,
  height,
  fontPx,
  fontFamily,
  fontWeight,
  fontStyle,
  multiline,
  patchColour,
  patchVisible = true,
  caret,
  focusKey,
  value,
  busy,
  clearing,
  onChange,
  onCommit,
  onCancel,
  onEdgeArrow,
}: InlineTextEditorProps) {
  const inputRef = useRef<HTMLTextAreaElement | null>(null);
  const boxHeight = Math.max(10, height);
  const boxWidth = Math.max(24, width);

  useEffect(() => {
    const field = inputRef.current;
    if (!field) return;
    const frame = window.requestAnimationFrame(() => {
      field.focus();
      const at = Math.max(0, Math.min(caret, field.value.length));
      field.setSelectionRange(at, at);
    });
    return () => window.cancelAnimationFrame(frame);
  }, [caret, focusKey]);

  /* The box follows the text, not the word that was there before it: a field the
     width of the old run clipped everything longer, so he was writing blind past
     its edge. It grows to the right until it reaches the room it has, then wraps
     onto more lines and grows downwards. */
  useEffect(() => {
    const field = inputRef.current;
    if (!field) return;
    field.style.height = 'auto';
    field.style.height = `${Math.max(boxHeight, field.scrollHeight)}px`;
  }, [value, boxHeight, boxWidth]);

  return (
    <div
      className="inline-edit"
      style={{
        left: `${left}px`,
        top: `${top}px`,
        width: `${boxWidth}px`,
        height: `${boxHeight}px`,
      }}
    >
      {patchVisible ? (
        <span
          className="inline-edit__patch"
          aria-hidden="true"
          style={patchColour ? { background: patchColour } : undefined}
        />
      ) : null}
      <textarea
        ref={inputRef}
        rows={1}
        spellCheck={false}
        className="inline-edit__input"
        dir="auto"
        value={value}
        readOnly={clearing}
        data-busy={busy ? 'true' : 'false'}
        aria-label={value}
        style={{
          fontSize: `${fontPx}px`,
          lineHeight: `${boxHeight}px`,
          fontFamily,
          fontWeight,
          fontStyle,
        }}
        onChange={(event) => onChange(
          event.target.value,
          (event.nativeEvent as InputEvent).inputType?.startsWith('delete') ?? false,
        )}
        onKeyDown={(event) => {
          /* A box of several lines takes Enter as a new line, and saves on Ctrl or
             Cmd with Enter. A single line keeps Enter as save, which is what it was. */
          if (event.key === 'Enter') {
            if (multiline && !event.ctrlKey && !event.metaKey) return;
            event.preventDefault();
            onCommit();
          }
          if (event.key === 'Escape') {
            event.preventDefault();
            onCancel();
          }
          /* Up on the first line and Down on the last leave the box for the one above
             or below it. Inside the line they are the field's own, so the caret moves
             and the page stays where it is. */
          if (event.key === 'ArrowUp' || event.key === 'ArrowDown') {
            const field = event.currentTarget;
            const at = field.selectionStart ?? 0;
            const step = edgeArrow(field.value, at, event.key);
            if (!step) return;
            event.preventDefault();
            onEdgeArrow?.(step, at);
          }
        }}
        onBlur={() => onCommit()}
      />
    </div>
  );
}
