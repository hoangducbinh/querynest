This is gpui-component 0.5.1 from crates.io. The patch in
`src/highlighter/highlighter.rs` limits Tree-sitter predicate input to the
matched node's bytes, including the first rope chunk. This lets SQL highlight
queries distinguish keywords and numeric values during parser recovery.

`src/input/search.rs` exposes the editor search bar in find or replace mode.
It keeps a weak reference back to the editor and submits full-document
replacements using UTF-16 offsets, matching the input handler.

`src/input/popovers/completion_menu.rs` uses a compact completion list without
colored badges or a documentation panel. Enter dismisses suggestions and keeps
its normal editor behavior; Tab still accepts the selected suggestion.
`src/input/state.rs` accepts a fully typed snippet abbreviation on Space before
inserting text, preserving ordinary spaces and IME composition.


`src/input/state.rs`, `element.rs`, and `multi_cursor.rs` add code-editor multiple
carets via Cmd/Ctrl/Alt + click. Secondary selections and carets are painted from
visible line layouts. Typing, paste, deletion, and IME composition use one atomic
text/highlighter update over the affected span. Change records retain cursor
snapshots for Undo/Redo; input edits invalidate redo without changing generic tab
history semantics. Normal selection/navigation and Escape collapse the extra
carets; horizontal arrows move all carets. Structural indent/comment commands
return to the primary selection.

Modifier + vertical drag expands a same-column caret set in either direction.
The active caret follows the pointer row, short lines clamp to their content end,
and mouse-up/blur/released-button movement ends the gesture without discarding
carets. Only selected line spans are changed when typing afterward.
