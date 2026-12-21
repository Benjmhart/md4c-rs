# Upstream source

- Project: [mity/md4c](https://github.com/mity/md4c) — MD4C: Markdown parser for C
  (used by Qt's QTextDocument Markdown support and by mity's other projects).
- Pinned commit: `f9e5eb232b95b737373ae706648cb75bd259ed1a`
  (2026-10-19)
- URL: <https://github.com/mity/md4c/commit/f9e5eb232b95b737373ae706648cb75bd259ed1a>
- License: MIT (see `upstream/LICENSE.md`), Copyright © 2016-2026 Martin Mitáš.

The copy in `upstream/` is byte-for-byte unmodified:

- `upstream/src/md4c.c`, `md4c.h`, `md4c-html.c`, `md4c-html.h`,
  `entity.c`, `entity.h` — the parser, HTML renderer and entity table.
- `upstream/test/*.txt` — the CommonMark spec and the extension specs
  (`spec.txt`, `spec-tables.txt`, `spec-strikethrough.txt`, …), plus
  `regressions.txt` and `coverage.txt`.
- `upstream/test/pathological-tests.py` — the pathological-input list
  (reproduced in Rust by `tests/fuzz.rs`).

The C sources are used only as the behavioral reference and to build the C
side of the differential test oracle; the safe Rust library does not link to
or include them.
