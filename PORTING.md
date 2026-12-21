# Porting notes

## Why this port

MD4C is the Markdown parser used by Qt's `QTextDocument` Markdown support
(among others). It is a single-pass, recursive-descent C parser that is fed
untrusted input (Markdown documents) and runs to completion in C: every block
and inline span is walked through raw pointers, a hand-rolled arena
(`ctx->block_bytes`) and a hand-rolled open-addressing label hash table.
Qt's own Markdown feature docs and MD4C's README both describe it as a
parser for hostile input, and MD4C ships `test/pathological-tests.py`
specifically to exercise the quadratic-input defences.

The safe Rust port removes the memory-safety surface (no raw pointers, no
`malloc`/`realloc`/`free`, no pointer arithmetic) while keeping the exact
behaviour: the parser and HTML renderer are byte-identical to the C for the
full spec corpus, the regression/coverage suites, the pathological inputs and
50,000 fixed-seed random documents (see `tests/`).

The other well-known Rust Markdown crates are
[`pulldown-cmark`](https://crates.io/crates/pulldown-cmark),
[`comrak`](https://crates.io/crates/comrak) and
[`markdown-rs`](https://crates.io/crates/markdown-rs). They are mature and
excellent, but none of them is an MD4C-compatible port: they implement the
CommonMark spec with their own extension sets and their own callbacks. This
crate's angle is narrower and different — an **md4c-compatible,
C-differential-tested safe replacement** that a Qt-adjacent codebase could
drop in while keeping the exact HTML output and `MD_PARSER` callback stream.

## CVE situation

The CVEs below are taken from their NVD records. The bug class, affected
version and function names are as NVD gives them. Fixed-in versions are not
listed.

| CVE | Bug class | Affected (per NVD) | md4c function | Rust counterpart and why the class becomes a bounds-checked path |
|---|---|---|---|---|
| [CVE-2018-11536](https://nvd.nist.gov/vuln/detail/CVE-2018-11536) | heap buffer overflow | before 0.2.5; fixed in a later release | `md_split_simple_pairing_mark` (now `md_split_emph_mark`) | `md_split_emph_mark` splits/clones a `Mark` into a `Vec<Mark>` by index. Every index is bounds-checked, so a bad index is at worst a panic, never a heap overwrite; the arithmetic mirrors C and stays in bounds for every accepted input. |
| [CVE-2018-11545](https://nvd.nist.gov/vuln/detail/CVE-2018-11545) | heap buffer overflow in `md_merge_lines` via `md_is_link_label` (label of only backslash escapes) | 0.2.5; fixed in a later release | `md_merge_lines` / `md_is_link_label` | `md_merge_lines` appends into a `Vec<u8>` (there is no fixed-size `malloc` buffer to overflow), and `md_is_link_label` returns `usize` offsets consumed through slice reads; a malformed label can only fail a bounds check. |
| [CVE-2018-11546](https://nvd.nist.gov/vuln/detail/CVE-2018-11546) | heap over-read, off-by-one | 0.2.5; fixed in a later release | `md_is_named_entity_contents` | The same-named Rust function reads every byte behind `off < max_end && is_alnum(text[off])`, so the off-by-one becomes a short-circuited bounds-checked slice read. |
| [CVE-2018-11547](https://nvd.nist.gov/vuln/detail/CVE-2018-11547) | heap over-read, loop termination | 0.2.5; fixed in a later release | `md_is_link_label` (`md_is_link_reference_definition_helper`) | The Rust `md_is_link_label` guards each step with `off < line_end` and `line_index < lines.len()` before indexing; a label running to EOF exits the loop instead of reading past the line array or the input. |
| [CVE-2018-12102](https://nvd.nist.gov/vuln/detail/CVE-2018-12102) | NULL dereference (`ctx->current_block`) | 0.2.6; fixed in a later release | `md_process_line` | `ctx.current_block` is `Option<usize>`; the ref-definition-stripped setext-underline path checks for `None` after `md_end_current_block` (the C NULL case) and retypes the line instead of dereferencing. |
| [CVE-2018-12112](https://nvd.nist.gov/vuln/detail/CVE-2018-12112) | crash | 0.2.6; fixed in a later release | `md_build_attribute` | `md_build_attribute` builds `Attribute { text, substr_types, substr_offsets }` from `Vec`s with `push`/`extend_from_slice`; the `realloc`/pointer-arithmetic failure mode is gone and entity/escape boundaries are slice reads. |
| [CVE-2020-26148](https://nvd.nist.gov/vuln/detail/CVE-2020-26148) | uninitialised memory / assertion | 0.4.5; fixed in a later release | `md_push_block_bytes` | The block arena is `Vec<Block>`; `push` initialises every `Block` and `Vec` growth cannot leave uninitialised bytes or a stale `current_block` pointer. |
| [CVE-2021-30027](https://nvd.nist.gov/vuln/detail/CVE-2021-30027) | uninitialised memory | 0.4.7; fixed in a later release | `md_analyze_line` | `md_analyze_line` operates on `LineAnalysis` values that derive `Default` (all fields zeroed) and are fully initialised before use, so uninitialised reads are impossible. |

`tests/cve.rs` pins one shape-targeted differential regression per CVE (HTML
plus the full event stream, under parser flags 0 and under every parser flag
set at once). Those tests do **not** reproduce the original crashing inputs —
the records we received did not publish them — they drive the named function
through the described shape and prove the Rust port matches the fixed C
oracle byte-for-byte.

## C-to-Rust mapping

The parser is a faithful line-for-line transliteration of `md4c.c`, the HTML
renderer of `md4c-html.c` and the entity table of `entity.c` (regenerated as
`src/entity_data.rs`). The mechanical substitutions:

| C | Rust |
|---|---|
| `MD_CTX ctx` + `goto abort; ret` | `Ctx` + `Result<(), i32>` internally (`?`), surfaced as `MdError` |
| `const MD_CHAR*` offsets (`CH`, `STR`) | `usize` offsets into `&[u8]` |
| `MD_PARSER` callbacks (`enter_block`, `text`, …) | `MdParser` trait (`types.rs`) |
| `void* detail` casts | typed `BlockDetail` / `SpanDetail` enums |
| `MD_MARK` array + `next`/`prev` indices | `Vec<Mark>` with `i32` indices |
| `MD_BLOCK` + `MD_LINE` arena (`block_bytes`) | `Vec<Block>` with per-block `Vec<Line>` |
| `MD_LABEL_HASH_TABLE` (pointer buckets) | `Vec<Bucket>` of `Vec<usize>` indices |
| `md_memchr` newline scan (SIMD horizon) | plain `while !is_newline` scan |
| `MD_TEMP_BUFFER`/`md_merge_lines` | `Vec<u8>` |
| `MD_ATTRIBUTE` (`NULL` ⟺ size 0) | `Attribute { text: Vec<u8>, … }` |

Behavioural quirks are preserved deliberately, including `md4c`'s NUL-in-code
handling (`md_text_with_null_replacement`) and the fact that the C HTML
renderer's `escape_map` treats byte 0x00 as escapable (its `strchr("\"&'<>", 0)`
matches the NUL terminator) and then drops it. Invalid UTF-8 is decoded the
same way C does: a malformed lead byte falls back to the value of the (signed)
`char` widened to `unsigned`, so bytes >= 0x80 are sign-extended — observable
in emphasis-flanking and label folding — and the named
`invalid_utf8_matches_c` test pins that byte-for-byte.

The only intentional deviations are memory management (`Vec` growth instead of
`realloc`, which cannot fail) and the newline scan (a linear scan instead of
the `memchr` horizon cache; still linear, see below).

## Speed

The table below is printed by
`cargo test --release --test speed -- --nocapture` (release profile, GitHub
dialect, HTML renderer, 10 iterations per size):

| n (bytes) | Rust | C | ratio |
|---|---|---|---|
| 10 000 | 0.0002 s | 0.0001 s | ~1.5x |
| 100 000 | 0.0020 s | 0.0013 s | ~1.6x |
| 1 000 000 | 0.0202 s | 0.0134 s | ~1.5x |

The Rust port is a straight scalar transliteration (no `std::arch`, no SIMD);
the C builds with `-O2`. A ~1.5x gap is expected and is the honest cost of the
safe port.

## Pathological-input bound

`tests/fuzz.rs::pathological_scaling` turns every upstream
`pathological-tests.py` pattern into a document whose byte length is linear in
`n` (repeatable units are repeated; intrinsically quadratic generators such as
the increasing-indent "deeply nested lists" and the increasing-backtick-run
"backticks" pattern are linearised with a fixed depth / bounded run length).
For each pattern it then finds an `n` large enough that parsing takes at least
5 ms, times the Rust parser at `n` and at `8n`, prints
`t(n)`, `t(8n)` and the ratio, and **fails the test if
`t(8n) > 8 * 4 * t(n)`** (near-linear with a 4x slack factor). This is the
assertion the suite actually makes; it is a scaling check, not a wall-clock
target.

## Differential tests

`build.rs` compiles the unmodified `upstream/src/*.c` plus
`tests/support/oracle.c` into a static library (feature `c-oracle`, on by
default; linked only by the integration tests). The oracle exposes both
`md_html` output and the full callback event stream.

- `tests/differential.rs` — every example in every `upstream/test/*.txt`
  spec/regression/coverage file (1054 cases), each with the flags its file
  and per-example `--f…` options imply; Rust HTML **and** events must match C
  byte-for-byte.
- `tests/cve.rs` — the shape-targeted CVE regression tests described in the
  CVE section above, plus the signed-char invalid-UTF-8 cases for the
  `e6141fd` fallback; each is differential (HTML + events) with parser flags 0
  and with every parser flag set.
- `tests/fuzz.rs` — the `pathological-tests.py` inputs (generated in Rust), the
  near-linear scaling assertion above, and 50 000 fixed-seed random documents
  (seed printed on failure) built from md4c's syntax pieces with multi-line
  blocks and real nesting (lists in quotes in lists, fences inside lists,
  tables after paragraphs) plus truncated/bit-flipped/invalid-UTF-8/NUL
  variants, each with a random parser flag set and random `MD_HTML_FLAG_*`
  renderer flags.
- `tests/speed.rs` — prints the speed table (no target).

A missing compiler or oracle fails the build (build.rs panics); the
differential tests never skip and never `#[ignore]`.
