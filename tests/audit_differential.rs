//! Fixed-seed differential fuzz suite covering every public entry point
//! (`parse`, `to_html`, `entity_lookup`), all 23 parser flags, all 4 HTML
//! renderer flags, mutations (truncation, bit flips, NUL injection, invalid
//! UTF-8, Unicode punctuation/whitespace/case folding, BOM, CR/CRLF), deep
//! nesting, large inputs, callback aborts, and attribute/detail invariants.

#![allow(unsafe_code)]

mod common;

use common::*;
use md4c_rs::*;
use std::time::{Duration, Instant};

const SEED: u64 = 0xA0D1_7F02_5EED_0065;
const PER_INPUT_LIMIT: Duration = Duration::from_secs(1);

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

const ALL_PARSER_FLAGS: u32 = MD_FLAG_COLLAPSEWHITESPACE
    | MD_FLAG_PERMISSIVEATXHEADERS
    | MD_FLAG_PERMISSIVEURLAUTOLINKS
    | MD_FLAG_PERMISSIVEEMAILAUTOLINKS
    | MD_FLAG_NOINDENTEDCODEBLOCKS
    | MD_FLAG_NOHTMLBLOCKS
    | MD_FLAG_NOHTMLSPANS
    | MD_FLAG_TABLES
    | MD_FLAG_STRIKETHROUGH
    | MD_FLAG_PERMISSIVEWWWAUTOLINKS
    | MD_FLAG_TASKLISTS
    | MD_FLAG_LATEXMATHSPANS
    | MD_FLAG_WIKILINKS
    | MD_FLAG_UNDERLINE
    | MD_FLAG_HARD_SOFT_BREAKS
    | MD_FLAG_SPOILERS
    | MD_FLAG_SUPERSCRIPTS
    | MD_FLAG_SUBSCRIPTS
    | MD_FLAG_ADMONITIONS
    | MD_FLAG_FOOTNOTES
    | MD_FLAG_HIGHLIGHT
    | MD_FLAG_PRESERVEBLANKLINES
    | MD_FLAG_INSERT;

const RENDERER_FLAGS: &[u32] = &[
    MD_HTML_FLAG_DEBUG,
    MD_HTML_FLAG_VERBATIM_ENTITIES,
    MD_HTML_FLAG_SKIP_UTF8_BOM,
    MD_HTML_FLAG_XHTML,
];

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

    fn chance(&mut self, num: usize, den: usize) -> bool {
        self.below(den) < num
    }
}

fn hex_encode(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        use std::fmt::Write;
        let _ = write!(&mut s, "{b:02x}");
    }
    s
}

struct InvariantVisitor {
    rec: RecordingVisitor,
    invariant_err: Option<String>,
}

impl InvariantVisitor {
    fn new() -> Self {
        Self {
            rec: RecordingVisitor::new(),
            invariant_err: None,
        }
    }

    fn check_attr(&mut self, ctx: &str, a: &Attribute) {
        if a.text.is_empty() {
            if !a.substr_offsets.is_empty() && a.substr_offsets != [0] && a.substr_offsets != [0, 0]
            {
                self.invariant_err = Some(format!(
                    "{ctx}: empty attr has unexpected offsets {:?}",
                    a.substr_offsets
                ));
            }
            return;
        }
        if a.substr_offsets.len() != a.substr_types.len() + 1 {
            self.invariant_err = Some(format!(
                "{ctx}: offsets len {} != types len {} + 1",
                a.substr_offsets.len(),
                a.substr_types.len()
            ));
            return;
        }
        if a.substr_offsets[0] != 0 {
            self.invariant_err = Some(format!("{ctx}: first offset {} != 0", a.substr_offsets[0]));
            return;
        }
        if *a.substr_offsets.last().unwrap() != a.text.len() {
            self.invariant_err = Some(format!(
                "{ctx}: last offset {} != text.len() {}",
                a.substr_offsets.last().unwrap(),
                a.text.len()
            ));
            return;
        }
        for w in a.substr_offsets.windows(2) {
            if w[0] > w[1] {
                self.invariant_err = Some(format!(
                    "{ctx}: offsets not monotonic: {:?}",
                    a.substr_offsets
                ));
                return;
            }
        }
    }

    fn check_block_detail(&mut self, ty: BlockType, detail: &BlockDetail) {
        let ok = matches!(
            (ty, detail),
            (BlockType::Doc, BlockDetail::None)
                | (BlockType::Quote, BlockDetail::None)
                | (BlockType::Ul, BlockDetail::Ul(_))
                | (BlockType::Ol, BlockDetail::Ol(_))
                | (BlockType::Li, BlockDetail::Li(_))
                | (BlockType::Hr, BlockDetail::None)
                | (BlockType::H, BlockDetail::H(_))
                | (BlockType::Code, BlockDetail::Code(_))
                | (BlockType::Html, BlockDetail::None)
                | (BlockType::P, BlockDetail::None)
                | (BlockType::Table, BlockDetail::Table(_))
                | (BlockType::Thead, BlockDetail::None)
                | (BlockType::Tbody, BlockDetail::None)
                | (BlockType::Tr, BlockDetail::None)
                | (BlockType::Th, BlockDetail::Td(_))
                | (BlockType::Td, BlockDetail::Td(_))
                | (BlockType::FootnoteDefSection, BlockDetail::None)
                | (BlockType::FootnoteDef, BlockDetail::FootnoteDef(_))
                | (BlockType::Admonition, BlockDetail::Admonition(_))
                | (BlockType::Blank, BlockDetail::Blank(_))
        );
        if !ok && self.invariant_err.is_none() {
            self.invariant_err = Some(format!(
                "block detail mismatch: ty={ty:?} detail={detail:?}"
            ));
        }
        match detail {
            BlockDetail::Code(d) => {
                self.check_attr("code.info", &d.info);
                self.check_attr("code.lang", &d.lang);
            }
            BlockDetail::Admonition(d) => self.check_attr("admonition.type", &d.type_),
            BlockDetail::FootnoteDef(d) => self.check_attr("footnote_def.label", &d.label),
            BlockDetail::H(d) if !(1..=6).contains(&d.level) => {
                self.invariant_err = Some(format!("heading level out of range: {}", d.level));
            }
            _ => {}
        }
    }

    fn check_span_detail(&mut self, ty: SpanType, detail: &SpanDetail) {
        let ok = matches!(
            (ty, detail),
            (SpanType::Em, SpanDetail::None)
                | (SpanType::Strong, SpanDetail::None)
                | (SpanType::A, SpanDetail::A(_))
                | (SpanType::Img, SpanDetail::Img(_))
                | (SpanType::Code, SpanDetail::None)
                | (SpanType::Ins, SpanDetail::None)
                | (SpanType::Del, SpanDetail::None)
                | (SpanType::Latexmath, SpanDetail::None)
                | (SpanType::LatexmathDisplay, SpanDetail::None)
                | (SpanType::Wikilink, SpanDetail::Wikilink(_))
                | (SpanType::U, SpanDetail::None)
                | (SpanType::Spoiler, SpanDetail::None)
                | (SpanType::Superscript, SpanDetail::None)
                | (SpanType::Subscript, SpanDetail::None)
                | (SpanType::FootnoteRef, SpanDetail::FootnoteRef(_))
                | (SpanType::Mark, SpanDetail::None)
        );
        if !ok && self.invariant_err.is_none() {
            self.invariant_err = Some(format!("span detail mismatch: ty={ty:?} detail={detail:?}"));
        }
        match detail {
            SpanDetail::A(d) => {
                self.check_attr("a.href", &d.href);
                self.check_attr("a.title", &d.title);
            }
            SpanDetail::Img(d) => {
                self.check_attr("img.src", &d.src);
                self.check_attr("img.title", &d.title);
            }
            SpanDetail::Wikilink(d) => self.check_attr("wikilink.target", &d.target),
            SpanDetail::FootnoteRef(d) => self.check_attr("footnote_ref.label", &d.label),
            SpanDetail::None => {}
        }
    }
}

impl MdParser for InvariantVisitor {
    fn enter_block(&mut self, ty: BlockType, detail: &BlockDetail) -> i32 {
        self.check_block_detail(ty, detail);
        self.rec.enter_block(ty, detail)
    }
    fn leave_block(&mut self, ty: BlockType, detail: &BlockDetail) -> i32 {
        self.check_block_detail(ty, detail);
        self.rec.leave_block(ty, detail)
    }
    fn enter_span(&mut self, ty: SpanType, detail: &SpanDetail) -> i32 {
        self.check_span_detail(ty, detail);
        self.rec.enter_span(ty, detail)
    }
    fn leave_span(&mut self, ty: SpanType, detail: &SpanDetail) -> i32 {
        self.check_span_detail(ty, detail);
        self.rec.leave_span(ty, detail)
    }
    fn text<'a>(&mut self, ty: TextType, text: &'a [u8]) -> i32 {
        self.rec.text(ty, text)
    }
}

fn check_case(case_idx: usize, bucket: &str, input: &[u8], pf: u32, rf: u32) {
    let t0 = Instant::now();
    let (rh, rr) = rust_html(input, pf, rf);
    let html_dt = t0.elapsed();
    if html_dt > PER_INPUT_LIMIT {
        panic!(
            "seed={SEED:#x} case={case_idx} bucket={bucket} entry=to_html timeout {:?} pf={pf:#x} rf={rf:#x} hex={}",
            html_dt,
            hex_encode(input)
        );
    }
    let (ch, cr) = c_html(input, pf, rf);
    if rr != cr || rh != ch {
        panic!(
            "seed={SEED:#x} case={case_idx} bucket={bucket} entry=to_html pf={pf:#x} rf={rf:#x} hex={}\nret: rust={rr} c={cr}\nrust: {:?}\nc:    {:?}",
            hex_encode(input),
            String::from_utf8_lossy(&rh),
            String::from_utf8_lossy(&ch)
        );
    }

    let t1 = Instant::now();
    let mut vis = InvariantVisitor::new();
    let rer = match md4c_rs::parse(input, pf, &mut vis) {
        Ok(()) => 0,
        Err(MdError::Aborted(v)) => v,
        Err(MdError::OutOfMemory) => -1,
    };
    let parse_dt = t1.elapsed();
    if parse_dt > PER_INPUT_LIMIT {
        panic!(
            "seed={SEED:#x} case={case_idx} bucket={bucket} entry=parse timeout {:?} pf={pf:#x} rf={rf:#x} hex={}",
            parse_dt,
            hex_encode(input)
        );
    }
    if let Some(err) = vis.invariant_err {
        panic!(
            "seed={SEED:#x} case={case_idx} bucket={bucket} entry=parse invariant pf={pf:#x} hex={}: {err}",
            hex_encode(input)
        );
    }
    let (ce, cer) = c_events(input, pf);
    if rer != cer || vis.rec.out != ce {
        panic!(
            "seed={SEED:#x} case={case_idx} bucket={bucket} entry=parse pf={pf:#x} hex={}\nret: rust={rer} c={cer}\nrust: {}\nc:    {}",
            hex_encode(input),
            String::from_utf8_lossy(&vis.rec.out),
            String::from_utf8_lossy(&ce)
        );
    }
}

fn rand_parser_flags(rng: &mut Rng) -> u32 {
    match rng.below(10) {
        0 => 0,
        1 => ALL_PARSER_FLAGS,
        2 => MD_DIALECT_GITHUB,
        3 => {
            let mut f = 0u32;
            for &bit in ALL_FLAGS {
                if rng.chance(1, 2) {
                    f |= bit;
                }
            }
            if rng.chance(1, 4) {
                f |= 0x80 | (1 << 24) | (1 << 31);
            }
            f
        }
        _ => {
            let mut f = 0u32;
            for &bit in ALL_FLAGS {
                if rng.chance(1, 3) {
                    f |= bit;
                }
            }
            f
        }
    }
}

fn rand_renderer_flags(rng: &mut Rng) -> u32 {
    let mut rf = 0u32;
    for &bit in RENDERER_FLAGS {
        if rng.chance(1, 3) {
            rf |= bit;
        }
    }
    if rng.chance(1, 20) {
        rf |= 0x10 | (1 << 31);
    }
    rf
}

fn push_word(rng: &mut Rng, out: &mut Vec<u8>) {
    const ALPHA: &[u8] = b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
    let n = 1 + rng.below(6);
    for _ in 0..n {
        out.push(ALPHA[rng.below(ALPHA.len())]);
    }
}

fn push_entity(rng: &mut Rng, out: &mut Vec<u8>) {
    const ENTS: &[&[u8]] = &[
        b"&amp;",
        b"&lt;",
        b"&gt;",
        b"&quot;",
        b"&copy;",
        b"&ouml;",
        b"&AElig;",
        b"&nbsp;",
        b"&#35;",
        b"&#0;",
        b"&#x0;",
        b"&#x41;",
        b"&#xd800;",
        b"&#xdfff;",
        b"&#x110000;",
        b"&#9999999;",
        b"&notanent;",
        b"&amp",
        b"&",
    ];
    out.extend_from_slice(ENTS[rng.below(ENTS.len())]);
}

fn push_unicode_piece(rng: &mut Rng, out: &mut Vec<u8>) {
    const PIECES: &[&[u8]] = &[
        "\u{00a1}".as_bytes(),
        "\u{2000}".as_bytes(),
        "\u{00df}".as_bytes(),
        "\u{0130}".as_bytes(),
        "\u{fb00}".as_bytes(),
        "\u{0158}".as_bytes(),
        "\u{13142}".as_bytes(),
        "\u{00a0}".as_bytes(),
        b"\xff",
        b"\x80",
        b"\xc0\xaf",
        b"\xed\xa0\x80",
        b"\xf4\x90\x80\x80",
        b"\xff\xfe",
        b"\0",
    ];
    out.extend_from_slice(PIECES[rng.below(PIECES.len())]);
}

fn push_inline_rich(rng: &mut Rng, out: &mut Vec<u8>, depth: usize) {
    if depth >= 3 {
        push_word(rng, out);
        return;
    }
    match rng.below(34) {
        0 => push_word(rng, out),
        1 => {
            out.push(b'*');
            push_inline_rich(rng, out, depth + 1);
            out.push(b'*');
        }
        2 => {
            out.extend_from_slice(b"**");
            push_inline_rich(rng, out, depth + 1);
            out.extend_from_slice(b"**");
        }
        3 => {
            out.extend_from_slice(b"***");
            push_inline_rich(rng, out, depth + 1);
            out.extend_from_slice(b"***");
        }
        4 => {
            out.push(b'_');
            push_inline_rich(rng, out, depth + 1);
            out.push(b'_');
        }
        5 => {
            out.extend_from_slice(b"__");
            push_inline_rich(rng, out, depth + 1);
            out.extend_from_slice(b"__");
        }
        6 => {
            out.push(b'~');
            push_inline_rich(rng, out, depth + 1);
            out.push(b'~');
        }
        7 => {
            out.extend_from_slice(b"~~");
            push_inline_rich(rng, out, depth + 1);
            out.extend_from_slice(b"~~");
        }
        8 => {
            out.extend_from_slice(b"~~~");
            push_inline_rich(rng, out, depth + 1);
            out.extend_from_slice(b"~~~");
        }
        9 => {
            out.push(b'^');
            push_inline_rich(rng, out, depth + 1);
            out.push(b'^');
        }
        10 => {
            out.extend_from_slice(b"||");
            push_inline_rich(rng, out, depth + 1);
            out.extend_from_slice(b"||");
        }
        11 => {
            out.extend_from_slice(b"==");
            push_inline_rich(rng, out, depth + 1);
            out.extend_from_slice(b"==");
        }
        12 => {
            out.extend_from_slice(b"++");
            push_inline_rich(rng, out, depth + 1);
            out.extend_from_slice(b"++");
        }
        13 => {
            out.push(b'$');
            push_word(rng, out);
            out.push(b'$');
        }
        14 => {
            out.extend_from_slice(b"$$");
            push_word(rng, out);
            out.extend_from_slice(b"$$");
        }
        15 => {
            out.extend_from_slice(b"[[");
            push_word(rng, out);
            if rng.chance(1, 2) {
                out.push(b'|');
                push_inline_rich(rng, out, depth + 1);
            }
            out.extend_from_slice(b"]]");
        }
        16 => {
            out.extend_from_slice(b"[^");
            push_word(rng, out);
            out.push(b']');
        }
        17 => {
            out.push(b'[');
            push_inline_rich(rng, out, depth + 1);
            match rng.below(4) {
                0 => {
                    out.extend_from_slice(b"](https://ex.co/a(b))");
                }
                1 => {
                    out.extend_from_slice(b"](<http://ex.co/a b> \"t ");
                    push_entity(rng, out);
                    out.extend_from_slice(b"\")");
                }
                2 => {
                    out.extend_from_slice(b"](url 'ti\\!tle')");
                }
                _ => {
                    out.extend_from_slice(b"](&amp;\0x (p))");
                }
            }
        }
        18 => {
            out.extend_from_slice(b"![");
            push_inline_rich(rng, out, depth + 1);
            out.extend_from_slice(b"](img.png \"");
            push_entity(rng, out);
            out.extend_from_slice(b"\")");
        }
        19 => {
            let urls: &[&[u8]] = &[
                b"<https://a.b/c>",
                b"<u@e.com>",
                b"http://a.b/c(1).",
                b"https://x.y/z?q=1&r=2,",
                b"www.example.com/p(q)!",
                b"john.doe@example.com;",
                b"john__doe@example.com",
            ];
            out.extend_from_slice(urls[rng.below(urls.len())]);
        }
        20 => {
            let ticks = 1 + rng.below(4);
            for _ in 0..ticks {
                out.push(b'`');
            }
            if rng.chance(1, 2) {
                out.push(b' ');
            }
            push_word(rng, out);
            if rng.chance(1, 3) {
                out.push(b'\0');
            }
            if rng.chance(1, 2) {
                out.push(b' ');
            }
            for _ in 0..ticks {
                out.push(b'`');
            }
        }
        21 => {
            let htmls: &[&[u8]] = &[
                b"<b>x</b>",
                b"<br/>",
                b"<!-- c -->",
                b"<?pi?>",
                b"<![CDATA[z]]>",
                b"<!DECL>",
                b"<a href=\"1\">",
            ];
            out.extend_from_slice(htmls[rng.below(htmls.len())]);
        }
        22 => push_entity(rng, out),
        23 => {
            let esc = b"\\*[]()!_~^|=+`&#<>\n";
            out.push(b'\\');
            out.push(esc[rng.below(esc.len())]);
        }
        24 => out.extend_from_slice(b"  \n"),
        25 => out.push(b'\n'),
        26 => out.extend_from_slice(b"\t  "),
        27 => push_unicode_piece(rng, out),
        28 => {
            // Link ref usage
            out.push(b'[');
            push_word(rng, out);
            match rng.below(3) {
                0 => out.extend_from_slice(b"][r1]"),
                1 => out.extend_from_slice(b"][]"),
                _ => out.push(b']'),
            }
        }
        29 => {
            out.extend_from_slice(b"![nested ![inner](b.png) <em>h</em>  \n&amp;](a.png)");
        }
        30 => {
            out.extend_from_slice(b"[^fn1]");
        }
        31 => out.extend_from_slice(b"\\&amp;"),
        32 => {
            out.extend_from_slice(b"  ");
            push_word(rng, out);
        }
        _ => push_word(rng, out),
    }
}

fn push_paragraph(rng: &mut Rng, out: &mut Vec<u8>) {
    let lines = 1 + rng.below(3);
    for l in 0..lines {
        let items = 1 + rng.below(5);
        for i in 0..items {
            push_inline_rich(rng, out, 0);
            if i + 1 < items && rng.chance(3, 4) {
                out.push(b' ');
            }
        }
        if l + 1 < lines {
            out.push(b'\n');
        }
    }
}

fn push_table(rng: &mut Rng, out: &mut Vec<u8>) {
    let cols = 1 + rng.below(4);
    if rng.chance(1, 2) {
        out.push(b'|');
    }
    for c in 0..cols {
        if c > 0 {
            out.push(b'|');
        }
        out.push(b' ');
        if rng.chance(1, 4) {
            out.extend_from_slice(b"\\|");
        }
        push_inline_rich(rng, out, 1);
        out.push(b' ');
    }
    if rng.chance(1, 2) {
        out.push(b'|');
    }
    out.push(b'\n');
    let aligns: &[&[u8]] = &[b"---", b":---", b":---:", b"---:"];
    for c in 0..cols {
        out.push(b'|');
        out.extend_from_slice(aligns[rng.below(aligns.len())]);
        if c + 1 == cols {
            out.push(b'|');
        }
    }
    out.push(b'\n');
    let rows = rng.below(3);
    for _ in 0..rows {
        let rcols = (cols as isize + rng.below(3) as isize - 1).max(1) as usize;
        for c in 0..rcols {
            if c > 0 || rng.chance(1, 2) {
                out.push(b'|');
            }
            push_inline_rich(rng, out, 2);
        }
        out.push(b'\n');
    }
}

fn append_prefixed(out: &mut Vec<u8>, prefix: &[u8], body: &[u8]) {
    let mut start = true;
    for &b in body {
        if start {
            out.extend_from_slice(prefix);
            start = false;
        }
        out.push(b);
        if b == b'\n' {
            start = true;
        }
    }
}

fn push_block(rng: &mut Rng, depth: usize, out: &mut Vec<u8>) {
    if depth >= 3 {
        push_paragraph(rng, out);
        return;
    }
    match rng.below(18) {
        0 => push_paragraph(rng, out),
        1 => {
            // ATX heading
            let lvl = 1 + rng.below(7);
            for _ in 0..lvl {
                out.push(b'#');
            }
            if rng.chance(3, 4) {
                out.push(b' ');
            }
            push_inline_rich(rng, out, 1);
            if rng.chance(1, 3) {
                out.extend_from_slice(b" ###");
            }
        }
        2 => {
            // Setext heading
            push_inline_rich(rng, out, 1);
            out.push(b'\n');
            let ch = if rng.chance(1, 2) { b'=' } else { b'-' };
            for _ in 0..1 + rng.below(5) {
                out.push(ch);
            }
        }
        3 => {
            // Unordered / task list
            let mark = b"-*+"[rng.below(3)];
            let items = 1 + rng.below(3);
            for i in 0..items {
                out.push(mark);
                out.push(b' ');
                match rng.below(5) {
                    0 => out.extend_from_slice(b"[ ] "),
                    1 => out.extend_from_slice(b"[x] "),
                    2 => out.extend_from_slice(b"[X] "),
                    3 => out.extend_from_slice(b"[y] "),
                    _ => {}
                }
                if rng.chance(1, 3) && depth < 2 {
                    let mut inner = Vec::new();
                    push_block(rng, depth + 1, &mut inner);
                    out.push(b'\n');
                    append_prefixed(out, b"  ", &inner);
                } else {
                    push_inline_rich(rng, out, 1);
                }
                if i + 1 < items {
                    out.push(b'\n');
                    if rng.chance(1, 3) {
                        out.push(b'\n');
                    }
                }
            }
        }
        4 => {
            // Ordered list
            let delim = if rng.chance(1, 2) { b'.' } else { b')' };
            let start = match rng.below(5) {
                0 => 0u64,
                1 => 1,
                2 => 42,
                3 => 999_999_999,
                _ => rng.below(10) as u64,
            };
            let items = 1 + rng.below(2);
            for i in 0..items {
                out.extend_from_slice(format!("{}{} ", start + i as u64, delim as char).as_bytes());
                push_inline_rich(rng, out, 1);
                if i + 1 < items {
                    out.push(b'\n');
                }
            }
        }
        5 => {
            // Blockquote
            let mut inner = Vec::new();
            push_block(rng, depth + 1, &mut inner);
            append_prefixed(out, b"> ", &inner);
        }
        6 => {
            // Admonition
            const KINDS: &[&[u8]] = &[
                b"NOTE",
                b"TIP",
                b"IMPORTANT",
                b"WARNING",
                b"CAUTION",
                b"note",
                b"CUSTOM",
            ];
            out.extend_from_slice(b"> [!");
            out.extend_from_slice(KINDS[rng.below(KINDS.len())]);
            out.extend_from_slice(b"]\n");
            let mut inner = Vec::new();
            push_block(rng, depth + 1, &mut inner);
            append_prefixed(out, b"> ", &inner);
        }
        7 => {
            // Fenced code block
            let ch = if rng.chance(1, 2) { b'`' } else { b'~' };
            let run = 3 + rng.below(3);
            let fence = vec![ch; run];
            out.extend_from_slice(&fence);
            match rng.below(4) {
                0 => out.extend_from_slice(b"rust extra"),
                1 => out.extend_from_slice(b"language-py"),
                2 => {
                    push_entity(rng, out);
                    out.extend_from_slice(b" \\!info");
                }
                _ => out.extend_from_slice(b"a\0b"),
            }
            out.push(b'\n');
            push_word(rng, out);
            out.push(b'\n');
            out.extend_from_slice(&fence);
        }
        8 => {
            // Indented code block
            out.extend_from_slice(b"    code ");
            push_word(rng, out);
            out.push(b'\n');
            out.extend_from_slice(b"\tline2");
        }
        9 => {
            // HTML block types 1..7
            const HBLOCKS: &[&[u8]] = &[
                b"<script>\nalert(1)\n</script>",
                b"<!-- comment\nline2 -->",
                b"<?xml version=\"1\"?>",
                b"<!DOCTYPE html>",
                b"<![CDATA[abc]]>",
                b"<div>\nhello\n</div>",
                b"<custom attr=\"val\">",
            ];
            out.extend_from_slice(HBLOCKS[rng.below(HBLOCKS.len())]);
        }
        10 => push_table(rng, out),
        11 => {
            // Footnote def + optional ref
            let lbl = if rng.chance(1, 2) {
                b"fn1".to_vec()
            } else {
                let mut w = Vec::new();
                push_word(rng, &mut w);
                w
            };
            out.extend_from_slice(b"[^");
            out.extend_from_slice(&lbl);
            out.extend_from_slice(b"]: ");
            push_inline_rich(rng, out, 1);
            if rng.chance(1, 2) {
                out.extend_from_slice(b"\n\nsee [^");
                out.extend_from_slice(&lbl);
                out.push(b']');
            }
        }
        12 => {
            // Link reference definition
            out.extend_from_slice(b"[");
            if rng.chance(1, 3) {
                out.extend_from_slice(b"r1");
            } else {
                out.extend_from_slice(b"\\\n\\\\");
            }
            out.extend_from_slice(b"]: ");
            match rng.below(3) {
                0 => out.extend_from_slice(b"<https://ex.co> \"title\""),
                1 => out.extend_from_slice(b"/url 'single'"),
                _ => out.extend_from_slice(b"/u (paren)"),
            }
        }
        13 => {
            const HRS: &[&[u8]] = &[b"---", b"***", b"___", b"- - -", b"  * * *"];
            out.extend_from_slice(HRS[rng.below(HRS.len())]);
        }
        14 => {
            // Blank line runs with spaces/tabs
            let n = 1 + rng.below(4);
            for _ in 0..n {
                if rng.chance(1, 2) {
                    out.extend_from_slice(b"  \t");
                }
                out.push(b'\n');
            }
        }
        15 => {
            out.extend_from_slice(b"[^r1]\n\n[^r1]: body\n  cont");
        }
        16 => {
            out.extend_from_slice(b"[^c1]: see [^c2]\n[^c2]: see [^c1]\n\n[^c1]");
        }
        _ => push_paragraph(rng, out),
    }
}

fn mutate(rng: &mut Rng, doc: &mut Vec<u8>) {
    if rng.chance(1, 8) {
        let mut with_bom = b"\xef\xbb\xbf".to_vec();
        with_bom.extend_from_slice(doc);
        *doc = with_bom;
    }
    if rng.chance(1, 5) {
        let mut converted = Vec::with_capacity(doc.len() + 8);
        let cr = rng.chance(1, 3);
        for &b in doc.iter() {
            if b == b'\n' {
                if cr {
                    converted.push(b'\r');
                } else {
                    converted.extend_from_slice(b"\r\n");
                }
            } else {
                converted.push(b);
            }
        }
        *doc = converted;
    }
    match rng.below(10) {
        0 | 1 => {
            if !doc.is_empty() {
                let at = rng.below(doc.len());
                doc.truncate(at);
            }
        }
        2 | 3 => {
            let flips = 1 + rng.below(8);
            for _ in 0..flips {
                if !doc.is_empty() {
                    let at = rng.below(doc.len());
                    doc[at] ^= 1 << rng.below(8);
                }
            }
        }
        4 => {
            let at = rng.below(doc.len() + 1);
            doc.insert(at, b'\0');
        }
        5 => {
            let at = rng.below(doc.len() + 1);
            let mut tmp = Vec::new();
            push_unicode_piece(rng, &mut tmp);
            doc.splice(at..at, tmp);
        }
        _ => {}
    }
}

#[test]
fn audit_fuzz_50k() {
    let mut rng = Rng(SEED);
    let started = Instant::now();
    let mut total = 0usize;

    // Bucket A: exhaustive micro-inputs.
    for pf in [0, ALL_PARSER_FLAGS, MD_DIALECT_GITHUB] {
        for rf in 0..16u32 {
            check_case(total, "A-empty", b"", pf, rf);
            total += 1;
        }
    }
    for b in 0u8..=255 {
        for pf in [0, ALL_PARSER_FLAGS] {
            check_case(total, "A-1byte", &[b], pf, 0);
            total += 1;
        }
    }
    let specials: &[&[u8]] = &[
        b"\xef\xbb\xbf",
        b"\xef\xbb",
        b"\xef",
        b"\0\0\0",
        b"\r\n\r\n\r",
        b"0) a",
        b"999999999. a",
        b"1000000000. a",
        b"99999999999999999999. a",
        b"######",
        b"> [!NOTE]",
        b"[^a]:",
        b"[a]:",
    ];
    for &s in specials {
        for pf in [0, ALL_PARSER_FLAGS, 0x80, 1 << 24, u32::MAX] {
            for rf in [0, MD_HTML_FLAG_SKIP_UTF8_BOM, 0x10, u32::MAX] {
                check_case(total, "A-special", s, pf, rf);
                total += 1;
            }
        }
    }

    // Bucket B: rich structured documents covering all 23 parser flags + mutations.
    for _ in 0..35_000 {
        let mut doc = Vec::new();
        let blocks = 1 + rng.below(6);
        for b in 0..blocks {
            push_block(&mut rng, 0, &mut doc);
            if b + 1 < blocks {
                let sep = match rng.below(4) {
                    0 => b"\n\n" as &[u8],
                    1 => b"\n",
                    2 => b"\n\n\n",
                    _ => b"\r\n\r\n",
                };
                doc.extend_from_slice(sep);
            }
        }
        if rng.chance(3, 5) {
            mutate(&mut rng, &mut doc);
        }
        let pf = rand_parser_flags(&mut rng);
        let rf = rand_renderer_flags(&mut rng);
        check_case(total, "B-structured", &doc, pf, rf);
        total += 1;
    }

    // Bucket C: deep nesting & large-input stress cases.
    let mut stress: Vec<(Vec<u8>, u32)> = Vec::new();
    for depth in [40usize, 80, 120, 200] {
        stress.push((format!("{}x", "> ".repeat(depth)).into_bytes(), 0));
        stress.push((
            format!("{}* x", "  ".repeat(depth)).into_bytes(),
            ALL_PARSER_FLAGS,
        ));
        stress.push((
            format!("{}x{}", "[".repeat(depth), "]".repeat(depth)).into_bytes(),
            ALL_PARSER_FLAGS,
        ));
        stress.push((
            format!("{}x{}", "![".repeat(depth), "](u)".repeat(depth)).into_bytes(),
            ALL_PARSER_FLAGS,
        ));
        stress.push((
            format!("{}x{}", "*".repeat(depth), "*".repeat(depth)).into_bytes(),
            0,
        ));
        stress.push((
            format!("{}x{}", "||".repeat(depth), "||".repeat(depth)).into_bytes(),
            MD_FLAG_SPOILERS,
        ));
        stress.push((
            format!("{}x{}", "==".repeat(depth), "==".repeat(depth)).into_bytes(),
            MD_FLAG_HIGHLIGHT,
        ));
        stress.push((
            format!("{}x{}", "++".repeat(depth), "++".repeat(depth)).into_bytes(),
            MD_FLAG_INSERT,
        ));
        stress.push((
            format!("{}x{}", "~".repeat(depth), "~".repeat(depth)).into_bytes(),
            MD_FLAG_SUBSCRIPTS | MD_FLAG_STRIKETHROUGH,
        ));
        stress.push((
            format!("{}x{}", "^".repeat(depth), "^".repeat(depth)).into_bytes(),
            MD_FLAG_SUPERSCRIPTS,
        ));
        stress.push((
            format!("{}x{}", "_".repeat(depth), "_".repeat(depth)).into_bytes(),
            MD_FLAG_UNDERLINE,
        ));
        let mut fn_chain = String::new();
        for i in 0..depth {
            fn_chain.push_str(&format!("[^f{i}]: [^f{}]\n", i + 1));
        }
        fn_chain.push_str(&format!("[^f{depth}]: end\n\n[^f0]\n"));
        stress.push((fn_chain.into_bytes(), MD_FLAG_FOOTNOTES));
    }
    // Large inputs (10 KB - 150 KB).
    stress.push((
        "|a|b|\n|-|-|\n|1|2|\n".repeat(1000).into_bytes(),
        MD_FLAG_TABLES,
    ));
    stress.push((
        format!(
            "{}\n{}\n",
            (0..500)
                .map(|i| format!("[^{i}]: body {i}\n"))
                .collect::<String>(),
            (0..500).map(|i| format!("[^{i}] ")).collect::<String>()
        )
        .into_bytes(),
        MD_FLAG_FOOTNOTES,
    ));
    stress.push((
        "# h\n\n> [!NOTE]\n> *a* **b** ~~c~~ `d` ==e== ++f++ ||g||\n\n"
            .repeat(1000)
            .into_bytes(),
        ALL_PARSER_FLAGS,
    ));
    stress.push(("a".repeat(100_000).into_bytes(), 0));
    stress.push((
        format!("[{}]({})", "a".repeat(20_000), "b".repeat(20_000)).into_bytes(),
        0,
    ));
    stress.push((
        format!("&{};", "a".repeat(10_000)).into_bytes(),
        ALL_PARSER_FLAGS,
    ));
    for (doc, pf) in stress {
        let rf = rand_renderer_flags(&mut rng);
        check_case(total, "C-stress", &doc, pf, rf);
        total += 1;
    }

    // Bucket D: pure byte-soup / adversarial punctuation soup.
    const SOUP: &[u8] = b"*_~^|=+[]()<>`\\&#;:!-./?@$'\"\t\r\n\0abcXYZ019 \x80\x81\xc0\xc2\xa1\xed\xa0\x80\xef\xbb\xbf\xf4\x90\xfe\xff";
    for _ in 0..15_000 {
        let len = rng.below(257);
        let mut doc = Vec::with_capacity(len);
        for _ in 0..len {
            if rng.chance(1, 10) {
                doc.push(rng.below(256) as u8);
            } else {
                doc.push(SOUP[rng.below(SOUP.len())]);
            }
        }
        let pf = rand_parser_flags(&mut rng);
        let rf = rand_renderer_flags(&mut rng);
        check_case(total, "D-soup", &doc, pf, rf);
        total += 1;
    }

    assert!(total >= 50_000, "expected >= 50,000 cases, ran {total}");
    eprintln!(
        "audit_fuzz_50k: {total} cases in {:.1}s (seed {SEED:#x})",
        started.elapsed().as_secs_f64()
    );
}

#[test]
fn audit_fuzz_callback_aborts() {
    let mut rng = Rng(SEED ^ 0xAB04_7F00);
    let started = Instant::now();
    let codes = [1, -1, 42, -7, i32::MAX, i32::MIN];

    for i in 0..1_000usize {
        let mut doc = Vec::new();
        let blocks = 1 + rng.below(5);
        for b in 0..blocks {
            push_block(&mut rng, 0, &mut doc);
            if b + 1 < blocks {
                doc.extend_from_slice(b"\n\n");
            }
        }
        if rng.chance(1, 2) {
            mutate(&mut rng, &mut doc);
        }
        let pf = rand_parser_flags(&mut rng);
        let (full, rr) = rust_events(&doc, pf);
        assert_eq!(rr, 0, "seed={SEED:#x} abort case {i} full parse failed");
        let n_events = full.iter().filter(|&&b| b == b'\n').count();
        if n_events == 0 {
            continue;
        }
        let abort_at = 1 + rng.below(n_events);
        let abort_code = codes[rng.below(codes.len())];
        let (re, rret) = rust_events_abort(&doc, pf, abort_at, abort_code);
        let (ce, cret) = c_events_abort(&doc, pf, abort_at, abort_code);
        if rret != cret || re != ce {
            panic!(
                "seed={SEED:#x} abort case {i} pf={pf:#x} abort_at={abort_at} code={abort_code} hex={}\nret: rust={rret} c={cret}\nrust: {}\nc:    {}",
                hex_encode(&doc),
                String::from_utf8_lossy(&re),
                String::from_utf8_lossy(&ce)
            );
        }
    }

    eprintln!(
        "audit_fuzz_callback_aborts: 1000 cases in {:.1}s",
        started.elapsed().as_secs_f64()
    );
}

#[test]
fn audit_fuzz_entity_lookup() {
    let mut rng = Rng(SEED ^ 0xE171_71F0);
    let src = std::fs::read_to_string("upstream/src/entity.c").expect("read entity.c");
    let mut real_names: Vec<Vec<u8>> = Vec::new();
    for line in src.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("{ \"") {
            if let Some(end) = rest.find('"') {
                let name = &rest[..end];
                if name.starts_with('&') && name.ends_with(';') {
                    real_names.push(name.as_bytes().to_vec());
                }
            }
        }
    }
    assert!(!real_names.is_empty(), "failed to parse entity names");

    for i in 0..5_000usize {
        let mut q = Vec::new();
        if rng.chance(1, 2) {
            q = real_names[rng.below(real_names.len())].clone();
            // Mutate body byte (never introducing NUL or removing trailing ';').
            if q.len() > 2 && rng.chance(4, 5) {
                let idx = 1 + rng.below(q.len() - 2);
                match rng.below(3) {
                    0 => q[idx] ^= 0x20, // flip ASCII case
                    1 => {
                        let mut b = 1 + rng.below(255) as u8;
                        if b == b';' {
                            b = b'x';
                        }
                        q[idx] = b;
                    }
                    _ => {
                        q.push(b'x');
                    }
                }
            }
        } else {
            q.push(b'&');
            let len = rng.below(64);
            for _ in 0..len {
                let mut b = 1 + rng.below(255) as u8;
                if b == b';' {
                    b = b'a';
                }
                q.push(b);
            }
            q.push(b';');
        }
        let rust = md4c_rs::entity_lookup(&q);
        let c = c_entity_lookup(&q);
        if rust != c {
            panic!(
                "seed={SEED:#x} entity case {i} hex={}: rust={rust:?} c={c:?}",
                hex_encode(&q)
            );
        }
    }
}
