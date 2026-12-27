# md4c-rs

Safe Rust port of Martin Mitáš's [MD4C](https://github.com/mity/md4c)
CommonMark/Markdown parser — the C parser used by Qt's Markdown support.

`#![forbid(unsafe_code)]`, no dependencies. The parser (`md_parse`) and HTML
renderer (`md_html`) reproduce MD4C byte-for-byte: block and inline parsing,
every `MD_FLAG_*` extension (tables, strikethrough, task lists, permissive
autolinks, LaTeX math, wiki links, underline, the `MD_FLAG_NOHTML*` flags,
footnotes, admonitions, spoilers, superscript/subscript, highlight, insert,
hard/soft breaks, preserve-blank-lines, collapse-whitespace, …), the
`MD_TEXT*`/callback visitor API and the entity table.

```rust
let html = md4c_rs::to_html(b"Hello *world*", md4c_rs::MD_DIALECT_COMMONMARK, 0).unwrap();
assert_eq!(html, b"<p>Hello <em>world</em></p>\n");
```

`parse` and `to_html` return `Result<_, MdError>` instead of a raw C `int`:
`Ok(())` / `Ok(html)` on success, `Err(MdError::Aborted(value))` when a
visitor callback aborts with `value`, and an `MdError::OutOfMemory` variant
that exists for C API parity but is never produced by the safe Rust port.

Input is treated as raw bytes, exactly like C `md_parse`: invalid UTF-8 is
not rejected. Raw invalid bytes are passed through verbatim in the event
stream and in HTML text output; numeric entity references that decode to an
invalid codepoint are rendered as U+FFFD, exactly as in C. This is covered by
a named differential test against the C oracle.

See `PORTING.md` for the porting notes, security model and CVE status, and
`UPSTREAM.md` for the pinned upstream commit. The C sources are preserved
unmodified in `upstream/` and used only as the differential-test oracle.

## Credits

The original MD4C C sources are Copyright © 2016-2026 Martin Mitáš, MIT
licensed (see `upstream/LICENSE.md` and `LICENSE`). Qt's Markdown support and
many other projects rely on MD4C to parse untrusted Markdown in C; this crate
is an md4c-compatible, C-differential-tested safe Rust replacement.

## Running the tests

The differential oracle compiles the vendored upstream C with the system C
compiler and the system headers, nothing else. `CC`/`CFLAGS`/`CPPFLAGS`/`AR`
are honoured from the environment.

```
CI=1 cargo test --all-targets -j 2
cargo clippy --all-targets -- -D warnings
cargo fmt --check
```

A missing C compiler or oracle fails the build/tests; there is no silent skip.
Library users who do not want gcc at build time should use
`default-features = false` (the default `c-oracle` feature exists only for the
differential test oracle).

The C oracle comparisons assume a signed `char` (as on x86-64 Linux); on platforms where `char` is unsigned
(e.g. aarch64 Linux) the C side can classify bytes >= 0x80 differently.

## How this port was made

An AI coding agent running a hosted model (DeepSeek) wrote this port, and a separate AI review checked it over three
rounds: no `unsafe` in the library, HTML output and the full callback event stream byte-identical to the unmodified C
original (vendored in `upstream/`) on every upstream spec, regression and coverage example, the upstream pathological
inputs and 50,000 fixed-seed random documents, a near-linear time bound asserted on the pathological inputs, clippy
clean. Issues and corrections are welcome.
