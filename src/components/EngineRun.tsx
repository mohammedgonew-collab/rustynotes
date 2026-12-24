/**
 * The engine's own words, set as their own LTR run.
 *
 * Every message from the Rust side is English. Dropped inline into an Arabic
 * sentence it reorders the words around it and moves the full stop to the
 * wrong end, because the two directions are resolved as one paragraph. An
 * isolated LTR run keeps the engine's text reading left to right, keeps our
 * sentence reading right to left, and keeps each one's punctuation with it.
 */
export function EngineRun({ text, className }: { text: string; className?: string }) {
  if (!text) return null;
  return (
    <bdi className={className ? `engine-run ${className}` : 'engine-run'} dir="ltr">
      {text}
    </bdi>
  );
}
