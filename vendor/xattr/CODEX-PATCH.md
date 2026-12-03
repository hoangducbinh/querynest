# xattr 0.2.3 compatibility patch

Source: crates.io `xattr` 0.2.3 (MIT / Apache-2.0).

GPUI 0.2.2 pulls this version through `gpui_http_client` and `zed-async-tar`.
Recent `libc` releases removed the Linux/Android `ENOATTR` alias. Use `ENODATA`
on these platforms for missing extended attributes; keep `ENOATTR` on macOS/BSD.

Upstream reports:
- https://github.com/zed-industries/zed/issues/67211
- https://github.com/rust-lang/libc/issues/1356

`src/util.rs` tests verify that a missing attribute becomes `None`, while other
errors continue to propagate. No public API or attribute operation is changed.
