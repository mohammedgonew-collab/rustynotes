import { useEffect, useRef } from 'react';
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
   * that paper is not one flat colour. Null draws no patch at all: the old glyphs
   * stay visible under the editor, which is a smaller wrong than a patch of the
   * wrong colour or a patch that spills past the box.
   */
  patchColour: string | null;
  /** Where the caret starts inside the text, in characters. */
  caret: number;
  value: string;
  busy: boolean;
  onChange: (value: string) => void;
  onCommit: () => void;
  onCancel: () => void;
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
  caret,
  value,
  busy,
  onChange,
  onCommit,
  onCancel,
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
  }, [caret]);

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
      {patchColour ? (
        <span
          className="inline-edit__patch"
          aria-hidden="true"
          style={{ background: patchColour }}
        />
      ) : null}
      <textarea
        ref={inputRef}
        rows={1}
        spellCheck={false}
        className="inline-edit__input"
        dir="auto"
        value={value}
        disabled={busy}
        aria-label={value}
        style={{
          fontSize: `${fontPx}px`,
          lineHeight: `${boxHeight}px`,
          fontFamily,
          fontWeight,
          fontStyle,
        }}
        onChange={(event) => onChange(event.target.value)}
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
        }}
        onBlur={() => onCommit()}
      />
    </div>
  );
}
