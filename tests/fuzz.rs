//! Pathological-input differential tests and a fixed-seed random document
//! generator. Both compare Rust vs the C oracle (HTML + events). The seed is
//! printed on any failure.

#![allow(unsafe_code)]

mod common;

use common::*;
use md4c_rs::*;

fn check(input: &[u8], parser_flags: u32, renderer_flags: u32) -> Result<(), String> {
    let (rust_h, rust_ret) = rust_html(input, parser_flags, renderer_flags);
    let (c_h, c_ret) = c_html(input, parser_flags, renderer_flags);
    if rust_ret != c_ret || rust_h != c_h {
        return Err(format!(
            "html: ret {rust_ret} vs {c_ret}\nrust {:?}\nc    {:?}",
            String::from_utf8_lossy(&rust_h),
            String::from_utf8_lossy(&c_h)
        ));
    }
    let (rust_e, rust_eret) = rust_events(input, parser_flags);
    let (c_e, c_eret) = c_events(input, parser_flags);
    if rust_eret != c_eret || rust_e != c_e {
        return Err(format!(
            "events: ret {rust_eret} vs {c_eret}\nrust {}\nc    {}",
            String::from_utf8_lossy(&rust_e),
            String::from_utf8_lossy(&c_e)
        ));
    }
    Ok(())
}

#[test]
fn pathological() {
    let n = 65000usize;
    let mut cases: Vec<(Vec<u8>, u32)> = Vec::new();

    cases.push(("abc\0de\0".as_bytes().to_vec(), 0));
    cases.push(("# h1\r\n\r\na\rb\r\n\r- x\r\n- y\r".as_bytes().to_vec(), 0));
    cases.push(("\u{feff}foo".as_bytes().to_vec(), 0));

    let mut s = "*a **a ".repeat(n);
    s.push('b');
    s.push_str(&" a** a*".repeat(n));
    cases.push((s.into_bytes(), 0));

    cases.push(("a_ ".repeat(n).into_bytes(), 0));
    cases.push(("_a ".repeat(n).into_bytes(), 0));
    cases.push(("a***".repeat(n).into_bytes(), 0));
    cases.push(("a]".repeat(n).into_bytes(), 0));
    cases.push(("[a".repeat(n).into_bytes(), 0));
    cases.push(("*a_ ".repeat(50000).into_bytes(), 0));
    cases.push((("a**b".to_string() + &"c* ".repeat(50000)).into_bytes(), 0));
    cases.push(("[ a_".repeat(50000).into_bytes(), 0));
    cases.push(("**x [a*b**c*](d)".as_bytes().to_vec(), 0));
    cases.push((
        ("[".repeat(50000) + "a" + &"]".repeat(50000)).into_bytes(),
        0,
    ));
    cases.push((("> ".repeat(50000) + "a").into_bytes(), 0));
    cases.push((
        (1..1000)
            .map(|x| format!("e{}", "`".repeat(x)))
            .collect::<String>()
            .into_bytes(),
        0,
    ));
    cases.push(("[t](/u) ".repeat(50000).into_bytes(), 0));
    cases.push(("[![img](url[)]() ".repeat(50000).into_bytes(), 0));
    cases.push((
        ("[".repeat(50000)
            + "![img](/url"
            + &"[".repeat(50000)
            + ")](/outer)"
            + &"]".repeat(49999))
            .into_bytes(),
        0,
    ));
    cases.push(("<>".repeat(50000).into_bytes(), 0));
    cases.push((("x".to_string() + &"<?".repeat(50000)).into_bytes(), 0));
    cases.push((
        ("x".to_string() + &"<![CDATA[".repeat(50000)).into_bytes(),
        0,
    ));
    cases.push(("\\``".repeat(50000).into_bytes(), 0));
    cases.push(("[ (](".repeat(50000).into_bytes(), 0));
    cases.push((("* ".repeat(50000) + "a").into_bytes(), 0));
    cases.push((
        ("[".repeat(50000) + &"]".repeat(50000) + "\n\n[a]: /b").into_bytes(),
        0,
    ));
    cases.push((
        ("www._".repeat(50000) + "x").into_bytes(),
        MD_FLAG_PERMISSIVEWWWAUTOLINKS,
    ));
    cases.push(("]([\n".repeat(50000).into_bytes(), 0));
    cases.push((
        ("[x]: ".to_string() + &"x".repeat(50000) + &"\n[x]".repeat(50000)).into_bytes(),
        0,
    ));
    cases.push((
        ("[^na]:\n\n".to_string() + &"[^".repeat(50000) + "x" + &"]".repeat(50000)).into_bytes(),
        MD_FLAG_FOOTNOTES,
    ));
    cases.push((
        ("- ".repeat(50000) + "x\n" + &"\n".repeat(50000)).into_bytes(),
        0,
    ));
    cases.push((
        ("- ".repeat(50000) + "x\n" + &"\n  \n".repeat(50000)).into_bytes(),
        0,
    ));
    cases.push((
        (1..20000 * 16)
            .map(|x| format!("[{x}]: u\n"))
            .collect::<String>()
            .into_bytes()
            .into_iter()
            .chain("[0] ".repeat(20000).into_bytes())
            .collect(),
        0,
    ));
    cases.push((
        (0..1000)
            .map(|x| format!("{}* a\n", "  ".repeat(x)))
            .collect::<String>()
            .into_bytes(),
        0,
    ));
    cases.push((
        ("th|".repeat(10000) + "\n" + &"-|".repeat(10000) + "\n" + &"td\n".repeat(10000))
            .into_bytes(),
        MD_FLAG_TABLES,
    ));
    cases.push((
        ("www.xx.xx#(".repeat(20000) + "[x]()").into_bytes(),
        MD_FLAG_PERMISSIVEAUTOLINKS,
    ));

    for (input, flags) in cases {
        check(&input, flags, 0).unwrap_or_else(|e| panic!("pathological case failed: {e}"));
    }
    check("\u{feff}foo".as_bytes(), 0, MD_HTML_FLAG_SKIP_UTF8_BOM)
        .unwrap_or_else(|e| panic!("pathological U+FEFF BOM skip case failed: {e}"));
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: usize) -> usize {
        if n == 0 {
            0
        } else {
            (self.next() % n as u64) as usize
        }
    }
}

const ALL_FLAGS: &[u32] = &[
    MD_FLAG_COLLAPSEWHITESPACE,
    MD_FLAG_PERMISSIVEATXHEADERS,
    MD_FLAG_PERMISSIVEURLAUTOLINKS,
    MD_FLAG_PERMISSIVEEMAILAUTOLINKS,
    MD_FLAG_NOINDENTEDCODEBLOCKS,
    MD_FLAG_NOHTMLBLOCKS,
    MD_FLAG_NOHTMLSPANS,
    MD_FLAG_TABLES,
    MD_FLAG_STRIKETHROUGH,
    MD_FLAG_PERMISSIVEWWWAUTOLINKS,
    MD_FLAG_TASKLISTS,
    MD_FLAG_LATEXMATHSPANS,
    MD_FLAG_WIKILINKS,
    MD_FLAG_UNDERLINE,
    MD_FLAG_HARD_SOFT_BREAKS,
    MD_FLAG_SPOILERS,
    MD_FLAG_SUPERSCRIPTS,
    MD_FLAG_SUBSCRIPTS,
    MD_FLAG_ADMONITIONS,
    MD_FLAG_FOOTNOTES,
    MD_FLAG_HIGHLIGHT,
    MD_FLAG_PRESERVEBLANKLINES,
    MD_FLAG_INSERT,
];

const RENDERER_FLAGS: &[u32] = &[
    MD_HTML_FLAG_DEBUG,
    MD_HTML_FLAG_VERBATIM_ENTITIES,
    MD_HTML_FLAG_SKIP_UTF8_BOM,
    MD_HTML_FLAG_XHTML,
];

fn word(rng: &mut Rng) -> Vec<u8> {
    let alphabet = b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
    let mut out = Vec::new();
    for _ in 0..1 + rng.below(8) {
        out.push(alphabet[rng.below(alphabet.len())]);
    }
    out
}

fn push_word(rng: &mut Rng, out: &mut Vec<u8>) {
    out.extend_from_slice(&word(rng));
}

fn push_plain_words(rng: &mut Rng, out: &mut Vec<u8>) {
    let n = 1 + rng.below(4);
    for w in 0..n {
        push_word(rng, out);
        if w + 1 < n {
            out.push(b' ');
        }
    }
}

fn push_inline(rng: &mut Rng, out: &mut Vec<u8>) {
    match rng.below(16) {
        0 => push_plain_words(rng, out),
        1 => {
            out.push(b'`');
            push_word(rng, out);
            out.push(b'`');
        }
        2 => {
            out.push(b'*');
            push_word(rng, out);
            out.push(b'*');
        }
        3 => {
            out.extend_from_slice(b"**");
            push_word(rng, out);
            out.extend_from_slice(b"**");
        }
        4 => {
            out.extend_from_slice(b"~~");
            push_word(rng, out);
            out.extend_from_slice(b"~~");
        }
        5 => {
            out.push(b'[');
            push_word(rng, out);
            out.extend_from_slice(b"](http://x.com)");
        }
        6 => out.extend_from_slice(b"![alt](img.png)"),
        7 => out.extend_from_slice(b"<http://z.com>"),
        8 => {
            let e: &[u8] = [b"&amp;" as &[u8], b"&#123;", b"&#x41;", b"&ouml;"][rng.below(4)];
            out.extend_from_slice(e);
        }
        9 => {
            out.extend_from_slice(b"<em>");
            push_word(rng, out);
            out.extend_from_slice(b"</em>");
        }
        10 => {
            out.push(b'$');
            push_word(rng, out);
            out.push(b'$');
        }
        11 => {
            out.extend_from_slice(b"[^");
            push_word(rng, out);
            out.push(b']');
        }
        12 => out.extend_from_slice(b"[[wiki|target]]"),
        13 => {
            out.push(b'_');
            push_word(rng, out);
            out.push(b'_');
        }
        14 => {
            out.extend_from_slice(b"`");
            push_word(rng, out);
            out.push(b'`');
        }
        15 => out.push(b'.'),
        _ => {}
    }
}

fn push_paragraph(rng: &mut Rng, out: &mut Vec<u8>) {
    let lines = 1 + rng.below(3);
    for l in 0..lines {
        let words = 1 + rng.below(5);
        for w in 0..words {
            push_inline(rng, out);
            if w + 1 < words {
                out.push(b' ');
            }
        }
        if l + 1 < lines {
            match rng.below(3) {
                0 => out.extend_from_slice(b"  \n"),
                _ => out.push(b'\n'),
            }
        }
    }
}

fn push_heading(rng: &mut Rng, out: &mut Vec<u8>) {
    let level = 1 + rng.below(6);
    for _ in 0..level {
        out.push(b'#');
    }
    out.push(b' ');
    push_plain_words(rng, out);
}

fn push_fence(rng: &mut Rng, out: &mut Vec<u8>) {
    let c = b"`~"[rng.below(2)];
    let run = 3 + rng.below(3);
    let open: Vec<u8> = std::iter::repeat(c).take(run).collect();
    out.extend_from_slice(&open);
    out.push(b' ');
    push_word(rng, out);
    out.push(b'\n');
    let lines = 1 + rng.below(3);
    for _ in 0..lines {
        push_plain_words(rng, out);
        out.push(b'\n');
    }
    out.extend_from_slice(&open);
    out.push(b'\n');
}

fn push_table(rng: &mut Rng, out: &mut Vec<u8>) {
    let cols = 2 + rng.below(3);
    for _ in 0..cols {
        out.extend_from_slice(b"| ");
        push_word(rng, out);
        out.push(b' ');
    }
    out.push(b'|');
    out.push(b'\n');
    for _ in 0..cols {
        out.extend_from_slice(b"| --- ");
    }
    out.push(b'|');
    out.push(b'\n');
    let rows = 1 + rng.below(3);
    for _ in 0..rows {
        for _ in 0..cols {
            out.extend_from_slice(b"| ");
            push_word(rng, out);
            out.push(b' ');
        }
        out.push(b'|');
        out.push(b'\n');
    }
}

fn append_prefixed(out: &mut Vec<u8>, prefix: &[u8], block: &[u8]) {
    let mut at_line_start = true;
    for &b in block {
        if at_line_start {
            out.extend_from_slice(prefix);
            at_line_start = false;
        }
        out.push(b);
        if b == b'\n' {
            at_line_start = true;
        }
    }
}

fn push_list(rng: &mut Rng, depth: usize, out: &mut Vec<u8>) {
    let ordered = rng.below(3) == 0;
    let items = 1 + rng.below(3);
    for i in 0..items {
        if ordered {
            out.extend_from_slice(format!("{}. ", i + 1).as_bytes());
        } else {
            let mark = b"-*+"[rng.below(3)];
            out.push(mark);
            out.push(b' ');
        }
        match rng.below(7) {
            0 => push_plain_words(rng, out),
            1 => push_paragraph(rng, out),
            2 if depth < 3 => {
                out.push(b'\n');
                let mut nested = Vec::new();
                push_list(rng, depth + 1, &mut nested);
                append_prefixed(out, b"  ", &nested);
            }
            3 if depth < 3 => {
                out.push(b'\n');
                let mut fence = Vec::new();
                push_fence(rng, &mut fence);
                append_prefixed(out, b"  ", &fence);
            }
            4 if depth < 3 => {
                out.push(b'\n');
                let mut quote = Vec::new();
                push_blockquote(rng, depth + 1, &mut quote);
                append_prefixed(out, b"  ", &quote);
            }
            5 => out.extend_from_slice(b"[ ]"),
            _ => push_plain_words(rng, out),
        }
        out.push(b'\n');
    }
}

fn push_blockquote(rng: &mut Rng, depth: usize, out: &mut Vec<u8>) {
    let mut inner = Vec::new();
    if rng.below(2) == 0 && depth < 3 {
        push_list(rng, depth + 1, &mut inner);
    } else {
        push_paragraph(rng, &mut inner);
    }
    append_prefixed(out, b"> ", &inner);
}

fn push_block(rng: &mut Rng, depth: usize, out: &mut Vec<u8>) {
    if depth >= 3 {
        push_paragraph(rng, out);
        return;
    }
    match rng.below(14) {
        0 => push_paragraph(rng, out),
        1 => push_heading(rng, out),
        2 => push_list(rng, depth, out),
        3 => push_blockquote(rng, depth, out),
        4 => push_fence(rng, out),
        5 => push_table(rng, out),
        6 => {
            out.extend_from_slice(b"<div>");
            push_word(rng, out);
            out.extend_from_slice(b"</div>");
        }
        7 => out.extend_from_slice(b"<!-- comment -->"),
        8 => out.extend_from_slice(b"---"),
        9 => {
            push_paragraph(rng, out);
            out.extend_from_slice(b"\n\n");
            push_table(rng, out);
        }
        10 => {
            let label = word(rng);
            out.push(b'[');
            push_word(rng, out);
            out.extend_from_slice(b"][");
            out.extend_from_slice(&label);
            out.push(b']');
            out.extend_from_slice(b"\n\n[");
            out.extend_from_slice(&label);
            out.extend_from_slice(b"]: http://y.com");
        }
        11 => {
            let label = word(rng);
            out.extend_from_slice(b"[^");
            out.extend_from_slice(&label);
            out.extend_from_slice(b"]: note ");
            push_word(rng, out);
            out.extend_from_slice(b"\n\n[^");
            out.extend_from_slice(&label);
            out.push(b']');
        }
        12 => out.extend_from_slice(b"***"),
        13 => push_plain_words(rng, out),
        _ => {}
    }
}

#[test]
fn random_differential() {
    const COUNT: usize = 50_000;
    let seed = 0x4D44_4334_5152_5343u64; // "MD4CQRSC"
    let mut rng = Rng(seed);
    let started = std::time::Instant::now();

    for i in 0..COUNT {
        let mut doc: Vec<u8> = Vec::new();
        let blocks = 1 + rng.below(10);
        for b in 0..blocks {
            push_block(&mut rng, 0, &mut doc);
            if b + 1 < blocks {
                match rng.below(4) {
                    0 => doc.extend_from_slice(b"\n\n"),
                    1 => doc.extend_from_slice(b"\r\n\r\n"),
                    2 => doc.extend_from_slice(b"\n\r\n"),
                    _ => doc.extend_from_slice(b"\n\n"),
                }
            }
        }

        // Sometimes start with a UTF-8 BOM so MD_HTML_FLAG_SKIP_UTF8_BOM is
        // meaningfully exercised.
        if rng.below(8) == 0 {
            let mut with_bom = b"\xef\xbb\xbf".to_vec();
            with_bom.extend_from_slice(&doc);
            doc = with_bom;
        }

        // Truncated / bit-flipped variants.
        match rng.below(10) {
            0 => {
                let at = rng.below(doc.len().max(1));
                doc.truncate(at);
            }
            1 => {
                for _ in 0..1 + rng.below(3) {
                    if !doc.is_empty() {
                        let at = rng.below(doc.len());
                        doc[at] ^= 1 << rng.below(8);
                    }
                }
            }
            2 => {
                // Invalid UTF-8.
                doc.extend_from_slice(&[0xff, 0xfe, 0x80]);
            }
            3 => {
                doc.push(b'\0');
            }
            _ => {}
        }

        let mut flags = 0u32;
        for &f in ALL_FLAGS {
            if rng.below(4) == 0 {
                flags |= f;
            }
        }
        let mut renderer_flags = 0u32;
        for &f in RENDERER_FLAGS {
            if rng.below(3) == 0 {
                renderer_flags |= f;
            }
        }

        if let Err(e) = check(&doc, flags, renderer_flags) {
            panic!(
                "random differential failed at case {i} (seed {seed:#x}), flags {flags:#x}, renderer_flags {renderer_flags:#x}, input {:?}: {e}",
                String::from_utf8_lossy(&doc)
            );
        }
    }

    eprintln!(
        "random_differential: {COUNT} cases in {:.1}s",
        started.elapsed().as_secs_f64()
    );
}

/* ---------------- Pathological-input scaling assertion ------------------ */

struct NullVisitor;

impl MdParser for NullVisitor {}

fn parse_time(input: &[u8], flags: u32) -> f64 {
    let mut visitor = NullVisitor;
    let start = std::time::Instant::now();
    let _ = md4c_rs::parse(input, flags, &mut visitor);
    start.elapsed().as_secs_f64()
}

fn best_time(input: &[u8], flags: u32) -> f64 {
    let mut best = f64::INFINITY;
    for _ in 0..3 {
        best = best.min(parse_time(input, flags));
    }
    best
}

fn rep(unit: &'static [u8], n: usize) -> Vec<u8> {
    unit.repeat(n)
}

fn nested_strong_emph(n: usize) -> Vec<u8> {
    let mut out = b"*a **a ".repeat(n);
    out.push(b'b');
    out.extend_from_slice(&b" a** a*".repeat(n));
    out
}

fn multiple_of_three(n: usize) -> Vec<u8> {
    let mut out = b"a**b".to_vec();
    out.extend_from_slice(&b"c* ".repeat(n));
    out
}

fn hard_link_emph(n: usize) -> Vec<u8> {
    b"**x [a*b**c*](d)\n".repeat(n)
}

fn nested_brackets(n: usize) -> Vec<u8> {
    let mut out = b"[".repeat(n);
    out.push(b'a');
    out.extend_from_slice(&b"]".repeat(n));
    out
}

fn nested_block_quotes(n: usize) -> Vec<u8> {
    let mut out = b"> ".repeat(n);
    out.push(b'a');
    out
}

fn backticks(n: usize) -> Vec<u8> {
    // Linear-size variant of the upstream backticks pattern (run lengths stay
    // bounded 1..=32 so the document grows with n, not with n^2).
    let mut out = Vec::with_capacity(n * 20);
    for i in 0..n {
        out.push(b'e');
        let run = 1 + (i % 32);
        out.resize(out.len() + run, b'`');
    }
    out
}

fn disabled_bracket_openers(n: usize) -> Vec<u8> {
    let mut out = b"[".repeat(n);
    out.extend_from_slice(b"![img](/url");
    out.extend_from_slice(&b"[".repeat(n));
    out.extend_from_slice(b")](/outer)");
    out.extend_from_slice(&b"]".repeat(n.saturating_sub(1)));
    out
}

fn many_references(n: usize) -> Vec<u8> {
    let mut out = String::new();
    for i in 0..n {
        out.push_str(&format!("[{i}]: u\n"));
    }
    out.push_str(&"[0] ".repeat(n));
    out.into_bytes()
}

fn deeply_nested_lists(n: usize) -> Vec<u8> {
    // A fixed-depth (32) nested-list chunk repeated n times: the document
    // size is linear in n while still exercising deep list container nesting.
    let mut chunk = String::new();
    for depth in 0..32 {
        for _ in 0..depth {
            chunk.push_str("  ");
        }
        chunk.push_str("* a\n");
    }
    chunk.repeat(n).into_bytes()
}

fn nested_invalid_link_refs(n: usize) -> Vec<u8> {
    let mut out = b"[".repeat(n);
    out.extend_from_slice(&b"]".repeat(n));
    out.extend_from_slice(b"\n\n[a]: /b");
    out
}

fn broken_permissive_autolinks(n: usize) -> Vec<u8> {
    let mut out = b"www._".repeat(n);
    out.push(b'x');
    out
}

fn huge_table(n: usize) -> Vec<u8> {
    let mut out = String::new();
    out.push_str(&"th|".repeat(n));
    out.push('\n');
    out.push_str(&"-|".repeat(n));
    out.push('\n');
    out.push_str(&"td\n".repeat(n));
    out.into_bytes()
}

fn nested_footnotes(n: usize) -> Vec<u8> {
    let mut out = b"[^na]:\n\n".to_vec();
    out.extend_from_slice(&b"[^".repeat(n));
    out.push(b'x');
    out.extend_from_slice(&b"]".repeat(n));
    out
}

fn implicit_nested_blocks(n: usize) -> Vec<u8> {
    let mut out = b"- ".repeat(n);
    out.extend_from_slice(b"x\n");
    out.extend_from_slice(&b"\n".repeat(n));
    out
}

fn implicit_nested_blocks_alt(n: usize) -> Vec<u8> {
    let mut out = b"- ".repeat(n);
    out.extend_from_slice(b"x\n");
    out.extend_from_slice(&b"\n  \n".repeat(n));
    out
}

fn invalid_autolinks(n: usize) -> Vec<u8> {
    let mut out = b"www.xx.xx#(".repeat(n);
    out.extend_from_slice(b"[x]()");
    out
}

/// Every upstream `pathological-tests.py` pattern, scaled to a document whose
/// size is linear in `n`. For each one the Rust parser is timed at `n` and
/// `8n`; `t(8n)` must stay within `8 * 4 * t(n)` (near-linear with slack).
type TimingCase = (&'static str, fn(usize) -> Vec<u8>, u32);

#[test]
fn pathological_scaling() {
    let cases: Vec<TimingCase> = vec![
        ("U+0000", |n| rep(b"abc\0de\0", n), 0),
        (
            "CR and CR+LF line endings",
            |n| rep(b"# h1\r\n\r\na\rb\r\n\r- x\r\n- y\r", n),
            0,
        ),
        ("U+FEFF", |n| rep("\u{feff}foo".as_bytes(), n), 0),
        ("nested strong emph", nested_strong_emph, 0),
        ("many emph closers with no openers", |n| rep(b"a_ ", n), 0),
        ("many emph openers with no closers", |n| rep(b"_a ", n), 0),
        (
            "many 3-emph openers with no closers",
            |n| rep(b"a***", n),
            0,
        ),
        ("many link closers with no openers", |n| rep(b"a]", n), 0),
        ("many link openers with no closers", |n| rep(b"[a", n), 0),
        ("mismatched openers and closers", |n| rep(b"*a_ ", n), 0),
        ("openers and closers multiple of 3", multiple_of_three, 0),
        ("link openers and emph closers", |n| rep(b"[ a_", n), 0),
        ("hard link/emph case", hard_link_emph, 0),
        ("nested brackets", nested_brackets, 0),
        ("nested block quotes", nested_block_quotes, 0),
        ("backticks", backticks, 0),
        ("many links", |n| rep(b"[t](/u) ", n), 0),
        (
            "many images with brackets in URLs",
            |n| rep(b"[![img](url[)]() ", n),
            0,
        ),
        ("many disabled bracket openers", disabled_bracket_openers, 0),
        ("many references", many_references, 0),
        ("deeply nested lists", deeply_nested_lists, 0),
        ("many html openers and closers", |n| rep(b"<>", n), 0),
        (
            "many html proc. inst. openers",
            |n| {
                let mut out = b"x".to_vec();
                out.extend_from_slice(&b"<?".repeat(n));
                out
            },
            0,
        ),
        (
            "many html CDATA openers",
            |n| {
                let mut out = b"x".to_vec();
                out.extend_from_slice(&b"<![CDATA[".repeat(n));
                out
            },
            0,
        ),
        ("many backticks and escapes", |n| rep(b"\\``", n), 0),
        ("many broken link titles", |n| rep(b"[ (](", n), 0),
        (
            "broken thematic break",
            |n| {
                let mut out = b"* ".repeat(n);
                out.push(b'a');
                out
            },
            0,
        ),
        (
            "nested invalid link references",
            nested_invalid_link_refs,
            0,
        ),
        (
            "many broken permissive autolinks",
            broken_permissive_autolinks,
            MD_FLAG_PERMISSIVEWWWAUTOLINKS,
        ),
        ("huge table", huge_table, MD_FLAG_TABLES),
        ("many broken links", |n| rep(b"]([\n", n), 0),
        (
            "many link ref. def. instantiations",
            |n| {
                let mut out = b"[x]: ".to_vec();
                out.extend_from_slice(&b"x".repeat(n));
                out.extend_from_slice(b"\n");
                out.extend_from_slice(&b"[x]".repeat(n));
                out
            },
            0,
        ),
        (
            "many nested footnotes references",
            nested_footnotes,
            MD_FLAG_FOOTNOTES,
        ),
        ("many implicit nested blocks", implicit_nested_blocks, 0),
        (
            "many implicit nested blocks, alternating blank lines",
            implicit_nested_blocks_alt,
            0,
        ),
        (
            "many invalid autolinks",
            invalid_autolinks,
            MD_FLAG_PERMISSIVEAUTOLINKS,
        ),
    ];

    let mut failures = Vec::new();
    for (name, gen, flags) in cases {
        let mut n = 32usize;
        let mut input = gen(n);
        while best_time(&input, flags) < 0.005 && n < (1usize << 24) {
            n *= 2;
            input = gen(n);
        }

        let t_n = best_time(&input, flags);
        let big = gen(n * 8);
        let t_8n = best_time(&big, flags);

        let ratio = t_8n / t_n.max(f64::MIN_POSITIVE);
        println!(
            "pathological-scaling {name}: n={n} t(n)={t_n:.6}s t(8n)={t_8n:.6}s ratio={ratio:.2}"
        );
        if ratio > 8.0 * 4.0 {
            failures.push(format!(
                "{name}: ratio {ratio:.2} (t(n)={t_n:.6}s t(8n)={t_8n:.6}s)"
            ));
        }
    }

    assert!(
        failures.is_empty(),
        "super-linear parse time detected:\n{}",
        failures.join("\n")
    );
}
