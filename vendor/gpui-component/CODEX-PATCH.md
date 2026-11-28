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
