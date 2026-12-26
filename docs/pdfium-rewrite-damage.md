# Moving or deleting an object damages the rest of the page

This is in the app as shipped, not only in the drawing-move work.

## Which operations

| Operation | Result on the fixture |
|---|---|
| `object_edit::move_object` | damages |
| `object_edit::delete_object` | damages |
| adding a rectangle (`add_rect`) | no damage |
| duplicate, replace framed picture | not tested |
| text nudge (rewrites the stream with `lopdf`) | no damage |

Cause: `PDFium` regenerates the whole content stream it changed, and does not
write back everything it read. Seen on builds 8218 (pinned) and 8230.

## What is lost

* gradient (`sh`) and inline image (`BI … EI`): removed
* CMYK, spot-colour and pattern fills: turn black
* character and word spacing (`Tc`, `Tw`): dropped, so words move

Kept on the same page: TJ kerning, transparency and blend mode, dashes, clip,
marked content, invisible (`Tr 3`) text.

It also adds entries to the page's `/Resources` dictionary in place, including
one that other pages share.

## Reproduce

Fixture: `core/tests/fixtures/rewrite_damage.pdf` (synthetic, plain ASCII, one
feature per row; pages 1 and 2 share `/Resources`).

    cargo test -p rustynotes-core --test pdfium_rewrite_damage              # passes: damage present
    cargo test -p rustynotes-core --test pdfium_rewrite_damage -- --ignored # fails until fixed
    DAMAGE_OUT=/tmp cargo test -p rustynotes-core --test pdfium_rewrite_damage
    python3 docs/poppler_rows.py core/tests/fixtures/rewrite_damage.pdf /tmp/shipped_move.pdf

## Poppler evidence

Moving only the orange bar 300 points to the right:

    changed rows: ['Tc/Tw spacing', 'gradient', 'CMYK fill', 'spot colour fill', 'inline image', 'pattern fill', 'orange bar']
    words moved or gone: [('out', 111.028), ('words', 150.38), ('here', 211.61)]

Deleting it gives the same list. Only `orange bar` should be in it.

## The drawing move

`pdf::drawing_move` does not use the rewrite. The same move of the orange bar
through it gives, in Poppler, `changed rows: ['orange bar']` and no word moved.
