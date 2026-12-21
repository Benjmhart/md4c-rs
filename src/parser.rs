//! The Markdown parser — a faithful safe-Rust transliteration of `md4c.c`.
//!
//! The original C code is a single-pass, recursive-descent CommonMark parser
//! with a visitor API (`MD_PARSER`). This module keeps the same structure,
//! function names and control flow; `MD_CTX*` becomes `Ctx`, the C `goto
//! abort; ret` error handling becomes `Result<(), i32>`, arena offsets become
//! `Vec` indices and the `void*` callback detail becomes typed enums.

#![forbid(unsafe_code)]
// The parser is a faithful line-for-line transliteration of md4c.c; the C
// code's helper set, field set and "assign then overwrite" patterns carry
// over and trip these lints. They are pinned here so the `-D warnings` gate
// stays meaningful.
#![allow(dead_code)]
#![allow(unused_variables)]
#![allow(unused_mut)]
#![allow(unused_assignments)]

use crate::types::*;
use crate::unicode::*;

type R = Result<(), i32>;

const CODESPAN_MARK_MAXLEN: usize = 32;

/* Mark flags. */
const MD_MARK_POTENTIAL_OPENER: u8 = 0x01;
const MD_MARK_POTENTIAL_CLOSER: u8 = 0x02;
const MD_MARK_OPENER: u8 = 0x04;
const MD_MARK_CLOSER: u8 = 0x08;
const MD_MARK_RESOLVED: u8 = 0x10;
const MD_MARK_EMPH_OC: u8 = 0x20;
const MD_MARK_EMPH_MOD3_0: u8 = 0x40;
const MD_MARK_EMPH_MOD3_1: u8 = 0x80;
const MD_MARK_EMPH_MOD3_2: u8 = 0x40 | 0x80;
const MD_MARK_EMPH_MOD3_MASK: u8 = 0x40 | 0x80;
const MD_MARK_AUTOLINK: u8 = 0x20;
const MD_MARK_AUTOLINK_MISSING_MAILTO: u8 = 0x40;
const MD_MARK_VALIDPERMISSIVEAUTOLINK: u8 = 0x20;
const MD_MARK_BRACKET_CANBEIMAGE: u8 = 0x20;
const MD_MARK_BRACKET_HASNESTED: u8 = 0x40;
const MD_MARK_BRACKET_FOOTNOTEREF: u8 = 0x80;
const MD_MARK_DUMMY_BRACKET_CONSUMED: u8 = 0x20;

const MD_BLOCK_CONTAINER_OPENER: u8 = 0x01;
const MD_BLOCK_CONTAINER_CLOSER: u8 = 0x02;
const MD_BLOCK_CONTAINER: u8 = MD_BLOCK_CONTAINER_OPENER | MD_BLOCK_CONTAINER_CLOSER;
const MD_BLOCK_LOOSE_LIST: u8 = 0x04;
const MD_BLOCK_SETEXT_HEADER: u8 = 0x08;

const MD_BUILD_ATTR_NO_ESCAPES: u32 = 0x0001;

const MD_FNV1A_BASE: u32 = 2166136261;
const MD_FNV1A_PRIME: u32 = 16777619;

/* Line types. */
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum LineType {
    Blank,
    Hr,
    Atxheader,
    Setextheader,
    Setextunderline,
    Indentedcode,
    Fencedcode,
    Html,
    Text,
    Table,
    Tableunderline,
}

#[derive(Clone, Copy, Debug, Default)]
struct Line {
    beg: usize,
    end: usize,
}

#[derive(Clone, Copy, Debug, Default)]
struct VerbatimLine {
    beg: usize,
    end: usize,
    indent: i32,
}

#[derive(Clone, Copy, Debug)]
struct LineAnalysis {
    ltype: LineType,
    data: u32,
    enforce_new_block: bool,
    beg: usize,
    end: usize,
    indent: u32,
}

impl Default for LineAnalysis {
    fn default() -> LineAnalysis {
        LineAnalysis {
            ltype: LineType::Blank,
            data: 0,
            enforce_new_block: false,
            beg: 0,
            end: 0,
            indent: 0,
        }
    }
}

#[derive(Clone, Debug)]
struct Block {
    btype: BlockType,
    flags: u8,
    data: u32,
    n_lines: u32,
    lines: Vec<Line>,
    vlines: Vec<VerbatimLine>,
}

#[derive(Clone, Copy, Debug, Default)]
struct Container {
    ch: u8,
    is_loose: bool,
    is_task: bool,
    is_admonition: bool,
    admonition_type: u8,
    start: u32,
    mark_indent: u32,
    contents_indent: u32,
    block_byte_off: usize,
    li_block_byte_end: usize,
    li_has_content: bool,
    task_mark_off: usize,
}

/// A label string. Borrowed labels point into the input; owned labels are the
/// result of `md_merge_lines` over multiline reference/footnote labels.
#[derive(Clone, Debug)]
enum Label {
    Borrowed(usize, usize),
    Owned(Vec<u8>),
}

#[derive(Clone, Debug)]
struct RefDef {
    label: Label,
    hash: u32,
    title: Label,
    dest_beg: usize,
    dest_end: usize,
}

#[derive(Clone, Debug)]
struct FootnoteDef {
    label: Label,
    hash: u32,
    index: u32,
    ref_count: u32,
    content_lines: Vec<Line>,
}

#[derive(Clone, Debug)]
struct Mark {
    beg: usize,
    end: usize,
    prev: i32,
    next: i32,
    ch: u8,
    flags: u8,
    title: Option<Label>,
}

impl Default for Mark {
    fn default() -> Mark {
        Mark {
            beg: 0,
            end: 0,
            prev: -1,
            next: -1,
            ch: 0,
            flags: 0,
            title: None,
        }
    }
}

#[derive(Clone, Debug)]
enum Bucket {
    Empty,
    Single(usize),
    List(Vec<usize>),
}

#[derive(Clone, Copy, Debug)]
struct FoldInfoBuf {
    codepoints: [u32; 3],
    n_codepoints: usize,
}

impl Default for FoldInfoBuf {
    fn default() -> FoldInfoBuf {
        FoldInfoBuf {
            codepoints: [0, 0, 0],
            n_codepoints: 0,
        }
    }
}

struct Ctx<'a> {
    text: &'a [u8],
    size: usize,
    parser: &'a mut dyn MdParser,
    flags: u32,

    cr_horizon: usize,
    lf_horizon: usize,

    buffer: Vec<u8>,

    ref_defs: Vec<RefDef>,
    ref_def_buckets: Vec<Bucket>,
    max_ref_def_output: usize,

    footnotes: Vec<FootnoteDef>,
    footnote_buckets: Vec<Bucket>,
    next_footnote_index: u32,
    footnote_order: Vec<usize>,

    marks: Vec<Mark>,
    mark_char_map: [u8; 256],
    opener_stacks: [i32; 20],

    n_table_cell_boundaries: i32,
    table_cell_boundaries_head: i32,
    table_cell_boundaries_tail: i32,

    unresolved_link_head: i32,
    unresolved_link_tail: i32,

    html_comment_horizon: usize,
    html_proc_instr_horizon: usize,
    html_decl_horizon: usize,
    html_cdata_horizon: usize,
    permissive_autolink_tail_horizon: usize,

    blocks: Vec<Block>,
    current_block: Option<usize>,
    n_blank_lines: u32,
    containers: Vec<Container>,
    code_indent_offset: u32,

    code_fence_length: usize,
    html_block_type: i32,
    last_line_has_list_loosening_effect: bool,
    consecutive_blank_lines: i32,
    last_n_implicit_parents_beg: i32,
    last_n_implicit_parents_end: i32,
}

/* ---------------- ASCII character predicates (over offsets/bytes) --------- */

#[inline]
fn is_blank(b: u8) -> bool {
    b == b' ' || b == b'\t'
}
#[inline]
fn is_newline(b: u8) -> bool {
    b == b'\r' || b == b'\n'
}
#[inline]
fn is_whitespace(b: u8) -> bool {
    is_blank(b) || b == 0x0b || b == 0x0c
}
#[inline]
fn is_cntrl(b: u8) -> bool {
    b <= 31 || b == 127
}
#[inline]
fn is_cntrl_or_whitespace(b: u8) -> bool {
    b <= 32 || b == 127
}
#[inline]
fn is_punct(b: u8) -> bool {
    (33..=47).contains(&b)
        || (58..=64).contains(&b)
        || (91..=96).contains(&b)
        || (123..=126).contains(&b)
}
#[inline]
fn is_upper(b: u8) -> bool {
    (b'A'..=b'Z').contains(&b)
}
#[inline]
fn is_lower(b: u8) -> bool {
    (b'a'..=b'z').contains(&b)
}
#[inline]
fn is_alpha(b: u8) -> bool {
    is_upper(b) || is_lower(b)
}
#[inline]
fn is_digit(b: u8) -> bool {
    (b'0'..=b'9').contains(&b)
}
#[inline]
fn is_xdigit(b: u8) -> bool {
    is_digit(b) || (b'A'..=b'F').contains(&b) || (b'a'..=b'f').contains(&b)
}
#[inline]
fn is_alnum(b: u8) -> bool {
    is_alpha(b) || is_digit(b)
}

fn ascii_case_eq(s1: &[u8], s2: &[u8], n: usize) -> bool {
    for i in 0..n {
        let mut c1 = s1[i];
        let mut c2 = s2[i];
        if is_lower(c1) {
            c1 -= b'a' - b'A';
        }
        if is_lower(c2) {
            c2 -= b'a' - b'A';
        }
        if c1 != c2 {
            return false;
        }
    }
    true
}

fn ascii_eq(s1: &[u8], s2: &[u8], n: usize) -> bool {
    s1[..n] == s2[..n]
}

fn fnv1a(mut hash: u32, data: &[u8]) -> u32 {
    for &b in data {
        hash ^= b as u32;
        hash = hash.wrapping_mul(MD_FNV1A_PRIME);
    }
    hash
}

fn label_slice<'x>(label: &'x Label, text: &'x [u8]) -> &'x [u8] {
    match label {
        Label::Borrowed(b, l) => &text[*b..*b + *l],
        Label::Owned(v) => v.as_slice(),
    }
}

fn skip_unicode_whitespace(label: &[u8], mut off: usize, size: usize) -> usize {
    while off < size {
        let (cp, char_size) = decode_utf8(label, off);
        if !is_unicode_whitespace(cp) && label[off] != b'\r' && label[off] != b'\n' {
            break;
        }
        off += char_size;
    }
    off
}

fn label_hash(label: &[u8]) -> u32 {
    let mut hash = MD_FNV1A_BASE;
    let mut off = skip_unicode_whitespace(label, 0, label.len());
    while off < label.len() {
        let (codepoint, char_size) = decode_utf8(label, off);
        let is_ws = is_unicode_whitespace(codepoint) || label[off] == b'\r' || label[off] == b'\n';
        if is_ws {
            let c = b' ' as u32;
            hash = fnv1a(hash, &c.to_ne_bytes());
            off = skip_unicode_whitespace(label, off, label.len());
        } else {
            let fi = get_unicode_fold_info(codepoint);
            for i in 0..fi.n_codepoints {
                hash = fnv1a(hash, &fi.codepoints[i].to_ne_bytes());
            }
            off += char_size;
        }
    }
    hash
}

fn label_cmp_load_fold_info(label: &[u8], off: usize, fi: &mut FoldInfoBuf) -> usize {
    if off >= label.len() {
        fi.codepoints[0] = b' ' as u32;
        fi.n_codepoints = 1;
        return skip_unicode_whitespace(label, off, label.len());
    }
    let (codepoint, char_size) = decode_utf8(label, off);
    let off = off + char_size;
    if is_unicode_whitespace(codepoint) {
        fi.codepoints[0] = b' ' as u32;
        fi.n_codepoints = 1;
        return skip_unicode_whitespace(label, off, label.len());
    }
    let f = get_unicode_fold_info(codepoint);
    fi.codepoints = f.codepoints;
    fi.n_codepoints = f.n_codepoints;
    off
}

/// Mirrors `md_label_cmp`: returns `b - a` comparison of the first differing
/// (folded, whitespace-collapsed) codepoint.
fn label_cmp(a: &[u8], b: &[u8]) -> i32 {
    let mut a_off = skip_unicode_whitespace(a, 0, a.len());
    let mut b_off = skip_unicode_whitespace(b, 0, b.len());
    let mut a_fi = FoldInfoBuf::default();
    let mut b_fi = FoldInfoBuf::default();
    let mut a_fi_off = 0usize;
    let mut b_fi_off = 0usize;

    while a_off < a.len()
        || a_fi_off < a_fi.n_codepoints
        || b_off < b.len()
        || b_fi_off < b_fi.n_codepoints
    {
        if a_fi_off >= a_fi.n_codepoints {
            a_fi_off = 0;
            a_off = label_cmp_load_fold_info(a, a_off, &mut a_fi);
        }
        if b_fi_off >= b_fi.n_codepoints {
            b_fi_off = 0;
            b_off = label_cmp_load_fold_info(b, b_off, &mut b_fi);
        }
        let cmp = b_fi.codepoints[b_fi_off] as i64 - a_fi.codepoints[a_fi_off] as i64;
        if cmp != 0 {
            return cmp as i32;
        }
        a_fi_off += 1;
        b_fi_off += 1;
    }
    0
}

impl<'a> Ctx<'a> {
    #[inline]
    fn ch(&self, off: usize) -> u8 {
        self.text[off]
    }

    #[inline]
    fn str_(&self, off: usize) -> &'a [u8] {
        &self.text[off..]
    }

    #[inline]
    fn is_unicode_whitespace_at(&self, off: usize) -> bool {
        let (cp, _) = decode_utf8(self.text, off);
        is_unicode_whitespace(cp)
    }

    #[inline]
    fn is_unicode_whitespace_before(&self, off: usize) -> bool {
        is_unicode_whitespace(decode_utf8_before(self.text, off))
    }

    #[inline]
    fn is_unicode_punct_at(&self, off: usize) -> bool {
        let (cp, _) = decode_utf8(self.text, off);
        is_unicode_punct(cp)
    }

    #[inline]
    fn is_unicode_punct_before(&self, off: usize) -> bool {
        is_unicode_punct(decode_utf8_before(self.text, off))
    }
}

/* ---------------- Callback helpers (the C MD_* macros) ------------------ */

fn md_text(ctx: &mut Ctx, ty: TextType, off: usize, size: usize) -> R {
    if size > 0 {
        let text = &ctx.text[off..off + size];
        let parser = &mut ctx.parser;
        let ret = parser.text(ty, text);
        if ret != 0 {
            return Err(ret);
        }
    }
    Ok(())
}

fn md_text_slice(ctx: &mut Ctx, ty: TextType, text: &[u8]) -> R {
    if !text.is_empty() {
        let parser = &mut ctx.parser;
        let ret = parser.text(ty, text);
        if ret != 0 {
            return Err(ret);
        }
    }
    Ok(())
}

fn md_text_with_null_replacement(ctx: &mut Ctx, ty: TextType, str_: &[u8]) -> R {
    let mut off = 0usize;
    let mut s = str_;
    let mut size = str_.len();
    loop {
        while off < size && s[off] != b'\0' {
            off += 1;
        }
        if off > 0 {
            let t = &s[..off];
            let parser = &mut ctx.parser;
            let ret = parser.text(ty, t);
            if ret != 0 {
                return Err(ret);
            }
            s = &s[off..];
            size -= off;
            off = 0;
        }
        if off >= size {
            return Ok(());
        }
        let parser = &mut ctx.parser;
        let ret = parser.text(TextType::Nullchar, &[]);
        if ret != 0 {
            return Err(ret);
        }
        off += 1;
    }
}

fn md_text_nullchar(ctx: &mut Ctx) -> R {
    // MD4C reports NUL characters as MD_TEXT_NULLCHAR with a size of 1 and an
    // empty string (see MD_TEXT(MD_TEXT_NULLCHAR, "", 1)); the size-0 early
    // return of md_text must not suppress this callback.
    let parser = &mut ctx.parser;
    let ret = parser.text(TextType::Nullchar, &[]);
    if ret != 0 {
        return Err(ret);
    }
    Ok(())
}

fn md_enter_block(ctx: &mut Ctx, ty: BlockType, detail: &BlockDetail) -> R {
    let parser = &mut ctx.parser;
    let ret = parser.enter_block(ty, detail);
    if ret != 0 {
        return Err(ret);
    }
    Ok(())
}

fn md_leave_block(ctx: &mut Ctx, ty: BlockType, detail: &BlockDetail) -> R {
    let parser = &mut ctx.parser;
    let ret = parser.leave_block(ty, detail);
    if ret != 0 {
        return Err(ret);
    }
    Ok(())
}

fn md_enter_span(ctx: &mut Ctx, ty: SpanType, detail: &SpanDetail) -> R {
    let parser = &mut ctx.parser;
    let ret = parser.enter_span(ty, detail);
    if ret != 0 {
        return Err(ret);
    }
    Ok(())
}

fn md_leave_span(ctx: &mut Ctx, ty: SpanType, detail: &SpanDetail) -> R {
    let parser = &mut ctx.parser;
    let ret = parser.leave_span(ty, detail);
    if ret != 0 {
        return Err(ret);
    }
    Ok(())
}

/* ---------------- Miscellaneous helpers ---------------------------------- */

fn md_lookup_line(off: usize, lines: &[Line]) -> Option<usize> {
    if lines.is_empty() {
        return None;
    }
    let mut lo = 0usize;
    let mut hi = lines.len() - 1;
    while lo <= hi {
        let pivot = (lo + hi) / 2;
        let line = &lines[pivot];
        if off < line.beg {
            if hi == 0 || lines[hi - 1].end < off {
                return Some(pivot);
            }
            hi = pivot - 1;
        } else if off > line.end {
            lo = pivot + 1;
        } else {
            return Some(pivot);
        }
    }
    None
}

fn md_merge_lines(ctx: &Ctx, beg: usize, end: usize, lines: &[Line], repl: u8, out: &mut Vec<u8>) {
    out.clear();
    let mut line_index = 0usize;
    let mut off = beg;
    loop {
        let line = &lines[line_index];
        let mut line_end = line.end;
        if end < line_end {
            line_end = end;
        }
        while off < line_end {
            out.push(ctx.ch(off));
            off += 1;
        }
        if off >= end {
            return;
        }
        out.push(repl);
        line_index += 1;
        off = lines[line_index].beg;
    }
}

fn md_merge_lines_alloc(ctx: &Ctx, beg: usize, end: usize, lines: &[Line], repl: u8) -> Vec<u8> {
    let mut out = Vec::with_capacity(end - beg);
    md_merge_lines(ctx, beg, end, lines, repl, &mut out);
    out
}

/* ---------------- Recognizing raw HTML ----------------------------------- */

fn md_is_html_tag(
    ctx: &Ctx,
    lines: Option<&[Line]>,
    beg: usize,
    max_end: usize,
    p_end: &mut usize,
) -> bool {
    let mut attr_state: i32;
    let mut off = beg;
    let mut line_index = 0usize;
    let mut line_end = match lines {
        Some(l) if !l.is_empty() => l[0].end,
        _ => ctx.size,
    };
    let n_lines = lines.map_or(0, |l| l.len());

    if ctx.ch(beg) != b'<' {
        return false;
    }
    if off + 1 >= line_end {
        return false;
    }
    off += 1;

    attr_state = 0;
    if ctx.ch(off) == b'/' {
        attr_state = -1;
        off += 1;
    }

    if off >= line_end || !is_alpha(ctx.ch(off)) {
        return false;
    }
    off += 1;
    while off < line_end && (is_alnum(ctx.ch(off)) || ctx.ch(off) == b'-') {
        off += 1;
    }

    loop {
        while off < line_end && !is_newline(ctx.ch(off)) {
            if attr_state > 40 {
                if attr_state == 41
                    && (is_blank(ctx.ch(off))
                        || matches!(ctx.ch(off), b'"' | b'\'' | b'=' | b'<' | b'>' | b'`'))
                {
                    attr_state = 0;
                    off -= 1;
                } else if (attr_state == 42 && ctx.ch(off) == b'\'')
                    || (attr_state == 43 && ctx.ch(off) == b'"')
                {
                    attr_state = 0;
                }
                off += 1;
            } else if is_whitespace(ctx.ch(off)) {
                if attr_state == 0 {
                    attr_state = 1;
                }
                off += 1;
            } else if attr_state <= 2 && ctx.ch(off) == b'>' {
                off += 1;
                if off > max_end {
                    return false;
                }
                *p_end = off;
                return true;
            } else if attr_state <= 2
                && ctx.ch(off) == b'/'
                && off + 1 < line_end
                && ctx.ch(off + 1) == b'>'
            {
                off += 2;
                if off > max_end {
                    return false;
                }
                *p_end = off;
                return true;
            } else if (attr_state == 1 || attr_state == 2)
                && (is_alpha(ctx.ch(off)) || ctx.ch(off) == b'_' || ctx.ch(off) == b':')
            {
                off += 1;
                while off < line_end
                    && (is_alnum(ctx.ch(off)) || matches!(ctx.ch(off), b'_' | b'.' | b':' | b'-'))
                {
                    off += 1;
                }
                attr_state = 2;
            } else if attr_state == 2 && ctx.ch(off) == b'=' {
                off += 1;
                attr_state = 3;
            } else if attr_state == 3 {
                if ctx.ch(off) == b'"' {
                    attr_state = 43;
                } else if ctx.ch(off) == b'\'' {
                    attr_state = 42;
                } else if !matches!(ctx.ch(off), b'"' | b'\'' | b'=' | b'<' | b'>' | b'`')
                    && !is_newline(ctx.ch(off))
                {
                    attr_state = 41;
                } else {
                    return false;
                }
                off += 1;
            } else {
                return false;
            }
        }

        if n_lines == 0 {
            return false;
        }
        line_index += 1;
        if line_index >= n_lines {
            return false;
        }
        let lines = lines.unwrap();
        off = lines[line_index].beg;
        line_end = lines[line_index].end;
        if attr_state == 0 || attr_state == 41 {
            attr_state = 1;
        }
        if off >= max_end {
            return false;
        }
    }
}

fn md_scan_for_html_closer(
    text: &[u8],
    str_: &[u8],
    lines: &[Line],
    beg: usize,
    max_end: usize,
    p_end: &mut usize,
    p_scan_horizon: &mut usize,
) -> bool {
    let mut off = beg;
    let mut line_index = 0usize;
    let len = str_.len();

    if off < *p_scan_horizon && *p_scan_horizon >= max_end.saturating_sub(len) {
        return false;
    }

    loop {
        while off + len <= lines[line_index].end && off + len <= max_end {
            if ascii_eq(&text[off..], str_, len) {
                *p_end = off + len;
                return true;
            }
            off += 1;
        }
        line_index += 1;
        if off >= max_end || line_index >= lines.len() {
            *p_scan_horizon = off;
            return false;
        }
        off = lines[line_index].beg;
    }
}

fn md_is_html_comment(
    ctx: &mut Ctx,
    lines: &[Line],
    beg: usize,
    max_end: usize,
    p_end: &mut usize,
) -> bool {
    let mut off = beg;
    if ctx.ch(beg) != b'<' {
        return false;
    }
    if off + 4 >= lines[0].end {
        return false;
    }
    if ctx.ch(off + 1) != b'!' || ctx.ch(off + 2) != b'-' || ctx.ch(off + 3) != b'-' {
        return false;
    }
    off += 2;
    let text = ctx.text;
    md_scan_for_html_closer(
        text,
        b"-->",
        lines,
        off,
        max_end,
        p_end,
        &mut ctx.html_comment_horizon,
    )
}

fn md_is_html_processing_instruction(
    ctx: &mut Ctx,
    lines: &[Line],
    beg: usize,
    max_end: usize,
    p_end: &mut usize,
) -> bool {
    let mut off = beg;
    if off + 2 >= lines[0].end {
        return false;
    }
    if ctx.ch(off + 1) != b'?' {
        return false;
    }
    off += 2;
    let text = ctx.text;
    md_scan_for_html_closer(
        text,
        b"?>",
        lines,
        off,
        max_end,
        p_end,
        &mut ctx.html_proc_instr_horizon,
    )
}

fn md_is_html_declaration(
    ctx: &mut Ctx,
    lines: &[Line],
    beg: usize,
    max_end: usize,
    p_end: &mut usize,
) -> bool {
    let mut off = beg;
    if off + 2 >= lines[0].end {
        return false;
    }
    if ctx.ch(off + 1) != b'!' {
        return false;
    }
    off += 2;
    if off >= lines[0].end || !is_alpha(ctx.ch(off)) {
        return false;
    }
    off += 1;
    while off < lines[0].end && is_alpha(ctx.ch(off)) {
        off += 1;
    }
    let text = ctx.text;
    md_scan_for_html_closer(
        text,
        b">",
        lines,
        off,
        max_end,
        p_end,
        &mut ctx.html_decl_horizon,
    )
}

fn md_is_html_cdata(
    ctx: &mut Ctx,
    lines: &[Line],
    beg: usize,
    max_end: usize,
    p_end: &mut usize,
) -> bool {
    const OPEN: &[u8] = b"<![CDATA[";
    let mut off = beg;
    if off + OPEN.len() >= lines[0].end {
        return false;
    }
    if !ascii_eq(&ctx.str_(off), OPEN, OPEN.len()) {
        return false;
    }
    off += OPEN.len();
    let text = ctx.text;
    md_scan_for_html_closer(
        text,
        b"]]>",
        lines,
        off,
        max_end,
        p_end,
        &mut ctx.html_cdata_horizon,
    )
}

fn md_is_html_any(
    ctx: &mut Ctx,
    lines: &[Line],
    beg: usize,
    max_end: usize,
    p_end: &mut usize,
) -> bool {
    if ctx.ch(beg) != b'<' {
        return false;
    }
    md_is_html_tag(ctx, Some(lines), beg, max_end, p_end)
        || md_is_html_comment(ctx, lines, beg, max_end, p_end)
        || md_is_html_processing_instruction(ctx, lines, beg, max_end, p_end)
        || md_is_html_declaration(ctx, lines, beg, max_end, p_end)
        || md_is_html_cdata(ctx, lines, beg, max_end, p_end)
}

/* ---------------- Recognizing entities ----------------------------------- */

fn md_is_hex_entity_contents(text: &[u8], beg: usize, max_end: usize, p_end: &mut usize) -> bool {
    let mut off = beg;
    while off < max_end && is_xdigit(text[off]) && off - beg <= 8 {
        off += 1;
    }
    if 1 <= off - beg && off - beg <= 6 {
        *p_end = off;
        true
    } else {
        false
    }
}

fn md_is_dec_entity_contents(text: &[u8], beg: usize, max_end: usize, p_end: &mut usize) -> bool {
    let mut off = beg;
    while off < max_end && is_digit(text[off]) && off - beg <= 8 {
        off += 1;
    }
    if 1 <= off - beg && off - beg <= 7 {
        *p_end = off;
        true
    } else {
        false
    }
}

fn md_is_named_entity_contents(text: &[u8], beg: usize, max_end: usize, p_end: &mut usize) -> bool {
    let mut off = beg;
    if off < max_end && is_alpha(text[off]) {
        off += 1;
    } else {
        return false;
    }
    while off < max_end && is_alnum(text[off]) && off - beg <= 48 {
        off += 1;
    }
    if 2 <= off - beg && off - beg <= 48 {
        *p_end = off;
        true
    } else {
        false
    }
}

fn md_is_entity_str(text: &[u8], beg: usize, max_end: usize, p_end: &mut usize) -> bool {
    let mut off = beg;
    if text[off] != b'&' {
        return false;
    }
    off += 1;
    let is_contents;
    if off + 2 < max_end && text[off] == b'#' && (text[off + 1] == b'x' || text[off + 1] == b'X') {
        is_contents = md_is_hex_entity_contents(text, off + 2, max_end, &mut off);
    } else if off + 1 < max_end && text[off] == b'#' {
        is_contents = md_is_dec_entity_contents(text, off + 1, max_end, &mut off);
    } else {
        is_contents = md_is_named_entity_contents(text, off, max_end, &mut off);
    }

    if is_contents && off < max_end && text[off] == b';' {
        *p_end = off + 1;
        true
    } else {
        false
    }
}

fn md_is_entity(ctx: &Ctx, beg: usize, max_end: usize, p_end: &mut usize) -> bool {
    md_is_entity_str(ctx.text, beg, max_end, p_end)
}

/* ---------------- Attribute management ---------------------------------- */

fn md_build_attribute(ctx: &Ctx, raw_text: &[u8], flags: u32, attr: &mut Attribute) -> R {
    let raw_size = raw_text.len();
    let is_trivial = !raw_text
        .iter()
        .any(|&c| c == b'\\' || c == b'&' || c == b'\0');

    if is_trivial {
        attr.text = raw_text.to_vec();
        attr.substr_types = vec![TextType::Normal];
        attr.substr_offsets = vec![0, raw_size];
        return Ok(());
    }

    let mut text: Vec<u8> = Vec::with_capacity(raw_size);
    let mut substr_types: Vec<TextType> = Vec::new();
    let mut substr_offsets: Vec<usize> = Vec::new();
    let mut raw_off = 0usize;
    let mut off = 0usize;

    while raw_off < raw_size {
        if raw_text[raw_off] == b'\0' {
            substr_types.push(TextType::Nullchar);
            substr_offsets.push(off);
            text.push(raw_text[raw_off]);
            off += 1;
            raw_off += 1;
            continue;
        }

        if raw_text[raw_off] == b'&' {
            let mut ent_end = 0usize;
            if md_is_entity_str(raw_text, raw_off, raw_size, &mut ent_end) {
                substr_types.push(TextType::Entity);
                substr_offsets.push(off);
                text.extend_from_slice(&raw_text[raw_off..ent_end]);
                off += ent_end - raw_off;
                raw_off = ent_end;
                continue;
            }
        }

        if substr_types.is_empty() || substr_types.last() != Some(&TextType::Normal) {
            substr_types.push(TextType::Normal);
            substr_offsets.push(off);
        }

        if flags & MD_BUILD_ATTR_NO_ESCAPES == 0
            && raw_text[raw_off] == b'\\'
            && raw_off + 1 < raw_size
            && (is_punct(raw_text[raw_off + 1]) || is_newline(raw_text[raw_off + 1]))
        {
            raw_off += 1;
        }

        text.push(raw_text[raw_off]);
        off += 1;
        raw_off += 1;
    }

    substr_offsets.push(off);
    attr.text = text;
    attr.substr_types = substr_types;
    attr.substr_offsets = substr_offsets;
    Ok(())
}

fn md_enter_leave_span_a(
    ctx: &mut Ctx,
    enter: bool,
    ty: SpanType,
    dest: &[u8],
    is_autolink: bool,
    title: &[u8],
) -> R {
    let mut href = Attribute::default();
    let mut title_attr = Attribute::default();
    md_build_attribute(
        ctx,
        dest,
        if is_autolink {
            MD_BUILD_ATTR_NO_ESCAPES
        } else {
            0
        },
        &mut href,
    )?;
    md_build_attribute(ctx, title, 0, &mut title_attr)?;
    let detail = if ty == SpanType::Img {
        SpanDetail::Img(ImgDetail {
            src: href,
            title: title_attr,
        })
    } else {
        SpanDetail::A(ADetail {
            href,
            title: title_attr,
            is_autolink,
        })
    };
    if enter {
        md_enter_span(ctx, ty, &detail)
    } else {
        md_leave_span(ctx, ty, &detail)
    }
}

fn md_enter_leave_span_wikilink(ctx: &mut Ctx, enter: bool, target: &[u8]) -> R {
    let mut det = WikilinkDetail::default();
    md_build_attribute(ctx, target, 0, &mut det.target)?;
    let detail = SpanDetail::Wikilink(det);
    if enter {
        md_enter_span(ctx, SpanType::Wikilink, &detail)
    } else {
        md_leave_span(ctx, SpanType::Wikilink, &detail)
    }
}

fn md_enter_leave_span_footnote_ref(ctx: &mut Ctx, id: u32, ref_id: u32, label: &[u8]) -> R {
    let mut det = FootnoteRefDetail {
        id,
        ref_id,
        label: Attribute::default(),
    };
    md_build_attribute(ctx, label, 0, &mut det.label)?;
    let detail = SpanDetail::FootnoteRef(det);
    md_enter_span(ctx, SpanType::FootnoteRef, &detail)?;
    md_leave_span(ctx, SpanType::FootnoteRef, &detail)
}

/* ---------------- Label hashtable ---------------------------------------- */

trait LabelDef {
    fn hash(&self) -> u32;
    fn label<'x>(&'x self, text: &'x [u8]) -> &'x [u8];
}

impl LabelDef for RefDef {
    fn hash(&self) -> u32 {
        self.hash
    }
    fn label<'x>(&'x self, text: &'x [u8]) -> &'x [u8] {
        label_slice(&self.label, text)
    }
}

impl LabelDef for FootnoteDef {
    fn hash(&self) -> u32 {
        self.hash
    }
    fn label<'x>(&'x self, text: &'x [u8]) -> &'x [u8] {
        label_slice(&self.label, text)
    }
}

fn label_hash_entry_cmp<T: LabelDef>(
    defs: &[T],
    text: &[u8],
    a: usize,
    b: usize,
) -> std::cmp::Ordering {
    let ha = defs[a].hash();
    let hb = defs[b].hash();
    if ha < hb {
        std::cmp::Ordering::Less
    } else if ha > hb {
        std::cmp::Ordering::Greater
    } else {
        label_cmp(defs[a].label(text), defs[b].label(text)).cmp(&0)
    }
}

fn md_build_label_hashtable<T: LabelDef>(defs: &[T], buckets: &mut Vec<Bucket>, text: &[u8]) -> R {
    let n_defs = defs.len();
    if n_defs == 0 {
        return Ok(());
    }
    let n_buckets = n_defs * 5 / 4;
    buckets.clear();
    buckets.resize(n_buckets, Bucket::Empty);

    for i in 0..n_defs {
        let hash = defs[i].hash();
        let b = (hash as usize) % n_buckets;
        enum Action {
            SetSingle(usize),
            ToList(Vec<usize>),
            Push(usize),
            Skip,
        }
        let action = match &buckets[b] {
            Bucket::Empty => Action::SetSingle(i),
            Bucket::Single(old) => {
                let old = *old;
                if label_cmp(defs[i].label(text), defs[old].label(text)) == 0 {
                    Action::Skip
                } else {
                    Action::ToList(vec![old, i])
                }
            }
            Bucket::List(_) => Action::Push(i),
        };
        match action {
            Action::SetSingle(x) => buckets[b] = Bucket::Single(x),
            Action::ToList(v) => buckets[b] = Bucket::List(v),
            Action::Push(x) => {
                if let Bucket::List(l) = &mut buckets[b] {
                    l.push(x);
                }
            }
            Action::Skip => {}
        }
    }

    for bucket in buckets.iter_mut() {
        if let Bucket::List(list) = bucket {
            list.sort_by(|&a, &b| {
                let ha = defs[a].hash();
                let hb = defs[b].hash();
                if ha != hb {
                    ha.cmp(&hb)
                } else {
                    let c = label_cmp(defs[a].label(text), defs[b].label(text));
                    if c != 0 {
                        c.cmp(&0)
                    } else {
                        a.cmp(&b)
                    }
                }
            });
            for j in 1..list.len() {
                if label_hash_entry_cmp(defs, text, list[j - 1], list[j])
                    == std::cmp::Ordering::Equal
                {
                    list[j] = list[j - 1];
                }
            }
        }
    }

    Ok(())
}

fn md_lookup_label_hashtable<T: LabelDef>(
    defs: &[T],
    buckets: &[Bucket],
    text: &[u8],
    label: &[u8],
) -> Option<usize> {
    if buckets.is_empty() {
        return None;
    }
    let hash = label_hash(label);
    let b = (hash as usize) % buckets.len();
    match &buckets[b] {
        Bucket::Empty => None,
        Bucket::Single(i) => {
            let i = *i;
            if defs[i].hash() == hash && label_cmp(defs[i].label(text), label) == 0 {
                Some(i)
            } else {
                None
            }
        }
        Bucket::List(list) => {
            let idx = list.binary_search_by(|&e| {
                let he = defs[e].hash();
                if he < hash {
                    std::cmp::Ordering::Less
                } else if he > hash {
                    std::cmp::Ordering::Greater
                } else {
                    label_cmp(defs[e].label(text), label).cmp(&0)
                }
            });
            idx.ok().map(|i| list[i])
        }
    }
}

fn md_add_ref_def(ctx: &mut Ctx, label: Label) -> usize {
    let hash = label_hash(label_slice(&label, ctx.text));
    ctx.ref_defs.push(RefDef {
        label,
        hash,
        title: Label::Borrowed(0, 0),
        dest_beg: 0,
        dest_end: 0,
    });
    ctx.ref_defs.len() - 1
}

fn md_add_footnote_def(ctx: &mut Ctx, label: Label) -> usize {
    let hash = label_hash(label_slice(&label, ctx.text));
    ctx.footnotes.push(FootnoteDef {
        label,
        hash,
        index: 0,
        ref_count: 0,
        content_lines: Vec::new(),
    });
    ctx.footnotes.len() - 1
}

/* ---------------- Footnote definitions ----------------------------------- */

fn md_is_footnote_label(ctx: &Ctx, beg: usize, p_end: &mut usize) -> bool {
    let mut end = beg;
    while end < ctx.size
        && end - beg <= 75
        && !is_whitespace(ctx.ch(end))
        && !matches!(ctx.ch(end), b'[' | b']')
    {
        end += 1;
    }
    if end - beg > 0 && end < ctx.size && ctx.ch(end) == b']' {
        *p_end = end;
        true
    } else {
        false
    }
}

fn md_is_footnote_definition(ctx: &mut Ctx, lines: &[Line]) -> Result<i32, i32> {
    let mut off;
    let label_beg;
    let mut label_end = 0usize;
    let mut n_content_lines;
    let n_lines = lines.len();

    off = lines[0].beg;
    if ctx.ch(off) != b'[' || ctx.ch(off + 1) != b'^' {
        return Ok(0);
    }
    off += 2;
    label_beg = off;
    if !md_is_footnote_label(ctx, label_beg, &mut label_end) {
        return Ok(0);
    }
    off = label_end;

    if off >= lines[0].end || ctx.ch(off) != b']' {
        return Ok(0);
    }
    off += 1;
    if off >= lines[0].end || ctx.ch(off) != b':' {
        return Ok(0);
    }
    off += 1;
    while off < lines[0].end && is_whitespace(ctx.ch(off)) {
        off += 1;
    }

    let mut n = 1usize;
    while n < n_lines {
        let def_off = lines[n].beg;
        if def_off + 3 < lines[n].end && ctx.ch(def_off) == b'[' && ctx.ch(def_off + 1) == b'^' {
            let mut tmp = def_off + 2;
            while tmp < lines[n].end
                && ctx.ch(tmp) != b']'
                && !is_whitespace(ctx.ch(tmp))
                && ctx.ch(tmp) != b'['
            {
                tmp += 1;
            }
            if tmp > def_off + 2
                && tmp + 1 < lines[n].end
                && ctx.ch(tmp) == b']'
                && ctx.ch(tmp + 1) == b':'
            {
                break;
            }
        }
        n += 1;
    }

    n_content_lines = if off >= lines[0].end && n > 1 {
        n - 1
    } else {
        n
    };
    let mut content_lines = Vec::with_capacity(n_content_lines);
    if n_content_lines < n {
        content_lines.extend_from_slice(&lines[1..n]);
    } else {
        content_lines.push(Line {
            beg: off,
            end: lines[0].end,
        });
        if n > 1 {
            content_lines.extend_from_slice(&lines[1..n]);
        }
    }

    let idx = md_add_footnote_def(ctx, Label::Borrowed(label_beg, label_end - label_beg));
    ctx.footnotes[idx].content_lines = content_lines;

    Ok(n as i32)
}

fn md_lookup_footnote_def<'x>(ctx: &'x Ctx, label: &[u8]) -> Option<usize> {
    md_lookup_label_hashtable(&ctx.footnotes, &ctx.footnote_buckets, ctx.text, label)
}

/* ---------------- Recognizing links -------------------------------------- */

struct LinkAttr {
    dest_beg: usize,
    dest_end: usize,
    title: Label,
}

struct LinkLabel {
    end: usize,
    beg_line_index: usize,
    end_line_index: usize,
    contents_beg: usize,
    contents_end: usize,
}

fn md_is_link_label(ctx: &Ctx, lines: &[Line], beg: usize) -> Option<LinkLabel> {
    let mut off = beg;
    let mut contents_beg = 0usize;
    let mut contents_end = 0usize;
    let mut beg_line_index = 0usize;
    let mut line_index = 0usize;
    let mut len = 0i32;

    if ctx.ch(off) != b'[' {
        return None;
    }
    off += 1;

    loop {
        let line_end = lines[line_index].end;
        while off < line_end {
            if ctx.ch(off) == b'\\'
                && off + 1 < ctx.size
                && (is_punct(ctx.ch(off + 1)) || is_newline(ctx.ch(off + 1)))
            {
                if contents_end == 0 {
                    contents_beg = off;
                    beg_line_index = line_index;
                }
                contents_end = off + 2;
                off += 2;
            } else if ctx.ch(off) == b'[' {
                return None;
            } else if ctx.ch(off) == b']' {
                if contents_beg < contents_end {
                    return Some(LinkLabel {
                        end: off + 1,
                        beg_line_index,
                        end_line_index: line_index,
                        contents_beg,
                        contents_end,
                    });
                } else {
                    return None;
                }
            } else {
                let (codepoint, char_size) = decode_utf8(ctx.text, off);
                if !is_unicode_whitespace(codepoint) {
                    if contents_end == 0 {
                        contents_beg = off;
                        beg_line_index = line_index;
                    }
                    contents_end = off + char_size;
                }
                off += char_size;
            }
            len += 1;
            if len > 999 {
                return None;
            }
        }
        line_index += 1;
        len += 1;
        if line_index < lines.len() {
            off = lines[line_index].beg;
        } else {
            break;
        }
    }
    None
}

fn md_is_link_destination_a(
    ctx: &Ctx,
    beg: usize,
    max_end: usize,
) -> Option<(usize, usize, usize)> {
    let mut off = beg;
    if off >= max_end || ctx.ch(off) != b'<' {
        return None;
    }
    off += 1;
    while off < max_end {
        if ctx.ch(off) == b'\\' && off + 1 < max_end && is_punct(ctx.ch(off + 1)) {
            off += 2;
            continue;
        }
        if is_newline(ctx.ch(off)) || ctx.ch(off) == b'<' {
            return None;
        }
        if ctx.ch(off) == b'>' {
            return Some((off + 1, beg + 1, off));
        }
        off += 1;
    }
    None
}

fn md_is_link_destination_b(
    ctx: &Ctx,
    beg: usize,
    max_end: usize,
) -> Option<(usize, usize, usize)> {
    let mut off = beg;
    let mut parenthesis_level = 0i32;
    while off < max_end {
        if ctx.ch(off) == b'\\' && off + 1 < max_end && is_punct(ctx.ch(off + 1)) {
            off += 2;
            continue;
        }
        if is_cntrl_or_whitespace(ctx.ch(off)) {
            break;
        }
        if ctx.ch(off) == b'(' {
            parenthesis_level += 1;
            if parenthesis_level > 32 {
                return None;
            }
        } else if ctx.ch(off) == b')' {
            if parenthesis_level == 0 {
                break;
            }
            parenthesis_level -= 1;
        }
        off += 1;
    }
    if parenthesis_level != 0 || off == beg {
        return None;
    }
    Some((off, beg, off))
}

fn md_is_link_destination(ctx: &Ctx, beg: usize, max_end: usize) -> Option<(usize, usize, usize)> {
    if ctx.ch(beg) == b'<' {
        md_is_link_destination_a(ctx, beg, max_end)
    } else {
        md_is_link_destination_b(ctx, beg, max_end)
    }
}

struct LinkTitle {
    end: usize,
    beg_line_index: usize,
    end_line_index: usize,
    contents_beg: usize,
    contents_end: usize,
}

fn md_is_link_title(ctx: &Ctx, lines: &[Line], beg: usize) -> Option<LinkTitle> {
    let mut off = beg;
    let mut line_index = 0usize;
    let closer_char;

    while off < lines[line_index].end && is_whitespace(ctx.ch(off)) {
        off += 1;
    }
    if off >= lines[line_index].end {
        line_index += 1;
        if line_index >= lines.len() {
            return None;
        }
        off = lines[line_index].beg;
    }
    if off == beg {
        return None;
    }
    let beg_line_index = line_index;

    closer_char = match ctx.ch(off) {
        b'"' => b'"',
        b'\'' => b'\'',
        b'(' => b')',
        _ => return None,
    };
    off += 1;
    let contents_beg = off;

    while line_index < lines.len() {
        let line_end = lines[line_index].end;
        while off < line_end {
            if ctx.ch(off) == b'\\'
                && off + 1 < ctx.size
                && (is_punct(ctx.ch(off + 1)) || is_newline(ctx.ch(off + 1)))
            {
                off += 1;
            } else if ctx.ch(off) == closer_char {
                return Some(LinkTitle {
                    end: off + 1,
                    beg_line_index,
                    end_line_index: line_index,
                    contents_beg,
                    contents_end: off,
                });
            } else if closer_char == b')' && ctx.ch(off) == b'(' {
                return None;
            }
            off += 1;
        }
        line_index += 1;
    }
    None
}

fn md_is_link_reference_definition(ctx: &mut Ctx, lines: &[Line]) -> Result<i32, i32> {
    let mut label_contents_line_index = 0usize;
    let mut line_index = 0usize;
    let mut title_contents_line_index = 0usize;
    let mut tmp_line_index = 0usize;
    let label_is_multiline;
    let title_is_multiline;
    let mut off;

    let label = match md_is_link_label(ctx, lines, lines[0].beg) {
        Some(l) => l,
        None => return Ok(0),
    };
    off = label.end;
    label_contents_line_index = label.beg_line_index;
    line_index = label.end_line_index;
    label_is_multiline = label_contents_line_index != line_index;

    if off >= lines[line_index].end || ctx.ch(off) != b':' {
        return Ok(0);
    }
    off += 1;

    while off < lines[line_index].end && is_whitespace(ctx.ch(off)) {
        off += 1;
    }
    if off >= lines[line_index].end {
        line_index += 1;
        if line_index >= lines.len() {
            return Ok(0);
        }
        off = lines[line_index].beg;
    }

    let dest = match md_is_link_destination(ctx, off, lines[line_index].end) {
        Some(d) => d,
        None => return Ok(0),
    };
    off = dest.0;
    let dest_contents_beg = dest.1;
    let dest_contents_end = dest.2;

    let mut title_contents_beg;
    let mut title_contents_end;
    if let Some(title) = md_is_link_title(ctx, &lines[line_index..], off) {
        let tmp = line_index + title.end_line_index;
        if title.end >= lines[tmp].end {
            title_is_multiline = title.end_line_index != title.beg_line_index;
            title_contents_line_index = title.beg_line_index + line_index;
            line_index += title.end_line_index;
            title_contents_beg = title.contents_beg;
            title_contents_end = title.contents_end;
        } else {
            title_is_multiline = false;
            title_contents_beg = off;
            title_contents_end = off;
            title_contents_line_index = 0;
        }
        off = title.end;
    } else {
        title_is_multiline = false;
        title_contents_beg = off;
        title_contents_end = off;
        title_contents_line_index = 0;
    }

    if off < lines[line_index].end {
        return Ok(0);
    }

    let def_idx = if label_is_multiline {
        let merged = md_merge_lines_alloc(
            ctx,
            label.contents_beg,
            label.contents_end,
            &lines[label_contents_line_index..],
            b' ',
        );
        md_add_ref_def(ctx, Label::Owned(merged))
    } else {
        md_add_ref_def(
            ctx,
            Label::Borrowed(label.contents_beg, label.contents_end - label.contents_beg),
        )
    };

    if title_is_multiline {
        let merged = md_merge_lines_alloc(
            ctx,
            title_contents_beg,
            title_contents_end,
            &lines[title_contents_line_index..],
            b'\n',
        );
        ctx.ref_defs[def_idx].title = Label::Owned(merged);
    } else {
        ctx.ref_defs[def_idx].title =
            Label::Borrowed(title_contents_beg, title_contents_end - title_contents_beg);
    }
    ctx.ref_defs[def_idx].dest_beg = dest_contents_beg;
    ctx.ref_defs[def_idx].dest_end = dest_contents_end;

    Ok(line_index as i32 + 1)
}

fn md_is_link_reference(ctx: &mut Ctx, lines: &[Line], beg: usize, end: usize) -> Option<LinkAttr> {
    if ctx.max_ref_def_output == 0 {
        return None;
    }
    let mut beg = beg;
    let mut end = end;
    beg += if ctx.ch(beg) == b'!' { 2 } else { 1 };
    end -= 1;

    let beg_line = md_lookup_line(beg, lines).unwrap_or(0);
    let is_multiline = end > lines[beg_line].end;

    let label = if is_multiline {
        Label::Owned(md_merge_lines_alloc(
            ctx,
            beg,
            end,
            &lines[beg_line..],
            b' ',
        ))
    } else {
        Label::Borrowed(beg, end - beg)
    };

    let label = label_slice(&label, ctx.text);
    let def = md_lookup_label_hashtable(&ctx.ref_defs, &ctx.ref_def_buckets, ctx.text, label);

    let attr = def.map(|d| {
        let title = ctx.ref_defs[d].title.clone();
        LinkAttr {
            dest_beg: ctx.ref_defs[d].dest_beg,
            dest_end: ctx.ref_defs[d].dest_end,
            title,
        }
    });

    if let Some(d) = def {
        let def = &ctx.ref_defs[d];
        let est = label_slice(&def.label, ctx.text).len()
            + label_slice(&def.title, ctx.text).len()
            + (def.dest_end - def.dest_beg);
        if est < ctx.max_ref_def_output {
            ctx.max_ref_def_output -= est;
            return attr;
        } else {
            ctx.max_ref_def_output = 0;
            return None;
        }
    }
    None
}

fn md_is_inline_link_spec(
    ctx: &mut Ctx,
    lines: &[Line],
    beg: usize,
    p_end: &mut usize,
) -> Option<LinkAttr> {
    let mut line_index = 0usize;
    let mut off = beg;

    line_index = md_lookup_line(off, lines).unwrap_or(0);

    if ctx.ch(off) != b'(' {
        return None;
    }
    off += 1;

    while off < lines[line_index].end && is_whitespace(ctx.ch(off)) {
        off += 1;
    }
    if off >= lines[line_index].end && (off >= ctx.size || is_newline(ctx.ch(off))) {
        line_index += 1;
        if line_index >= lines.len() {
            return None;
        }
        off = lines[line_index].beg;
    }

    if off < ctx.size && ctx.ch(off) == b')' {
        off += 1;
        *p_end = off;
        return Some(LinkAttr {
            dest_beg: off - 1,
            dest_end: off - 1,
            title: Label::Borrowed(0, 0),
        });
    }

    let dest = md_is_link_destination(ctx, off, lines[line_index].end)?;
    off = dest.0;
    let dest_beg = dest.1;
    let dest_end = dest.2;

    let mut title_contents_beg;
    let mut title_contents_end;
    let title_is_multiline;
    let mut title_contents_line_index;
    if let Some(title) = md_is_link_title(ctx, &lines[line_index..], off) {
        title_is_multiline = title.end_line_index != title.beg_line_index;
        title_contents_line_index = title.beg_line_index + line_index;
        line_index += title.end_line_index;
        title_contents_beg = title.contents_beg;
        title_contents_end = title.contents_end;
        off = title.end;
    } else {
        title_is_multiline = false;
        title_contents_beg = off;
        title_contents_end = off;
        title_contents_line_index = 0;
    }

    while off < lines[line_index].end && is_whitespace(ctx.ch(off)) {
        off += 1;
    }
    if off >= lines[line_index].end {
        line_index += 1;
        if line_index >= lines.len() {
            return None;
        }
        off = lines[line_index].beg;
    }
    if ctx.ch(off) != b')' {
        return None;
    }
    off += 1;

    let title = if title_contents_beg >= title_contents_end {
        Label::Borrowed(0, 0)
    } else if !title_is_multiline {
        Label::Borrowed(title_contents_beg, title_contents_end - title_contents_beg)
    } else {
        Label::Owned(md_merge_lines_alloc(
            ctx,
            title_contents_beg,
            title_contents_end,
            &lines[title_contents_line_index..],
            b'\n',
        ))
    };

    *p_end = off;
    Some(LinkAttr {
        dest_beg,
        dest_end,
        title,
    })
}

/* ---------------- Mark stack helpers ------------------------------------- */

fn md_emph_stack_index(ch: u8, flags: u8) -> usize {
    let base = if ch == b'*' { 0 } else { 6 };
    let mut idx = base;
    if flags & MD_MARK_EMPH_OC != 0 {
        idx += 3;
    }
    idx += match flags & MD_MARK_EMPH_MOD3_MASK {
        MD_MARK_EMPH_MOD3_0 => 0,
        MD_MARK_EMPH_MOD3_1 => 1,
        MD_MARK_EMPH_MOD3_2 => 2,
        _ => unreachable!(),
    };
    idx
}

fn md_opener_stack_index(ctx: &Ctx, mark_index: usize) -> usize {
    let mark = &ctx.marks[mark_index];
    match mark.ch {
        b'*' | b'_' => md_emph_stack_index(mark.ch, mark.flags),
        b'~' => {
            if mark.end - mark.beg == 1 {
                12
            } else {
                13
            }
        }
        b'^' => 17,
        b'|' => 16,
        b'=' => 18,
        b'+' => 19,
        _ => unreachable!(),
    }
}

fn md_add_mark(ctx: &mut Ctx) -> usize {
    ctx.marks.push(Mark::default());
    ctx.marks.len() - 1
}

fn md_mark_stack_push(ctx: &mut Ctx, stack: usize, mark_index: usize) {
    ctx.marks[mark_index].next = ctx.opener_stacks[stack];
    ctx.opener_stacks[stack] = mark_index as i32;
}

fn md_mark_stack_pop(ctx: &mut Ctx, stack: usize) -> i32 {
    let top = ctx.opener_stacks[stack];
    if top >= 0 {
        ctx.opener_stacks[stack] = ctx.marks[top as usize].next;
    }
    top
}

fn md_resolve_range(ctx: &mut Ctx, opener_index: usize, closer_index: usize) {
    ctx.marks[opener_index].next = closer_index as i32;
    ctx.marks[closer_index].prev = opener_index as i32;
    ctx.marks[opener_index].flags |= MD_MARK_OPENER | MD_MARK_RESOLVED;
    ctx.marks[closer_index].flags |= MD_MARK_CLOSER | MD_MARK_RESOLVED;
}

fn md_pop_openers(ctx: &mut Ctx, opener_index: i32) {
    for i in 0..20 {
        while ctx.opener_stacks[i] >= opener_index {
            md_mark_stack_pop(ctx, i);
        }
    }
}

fn md_disable_marks(ctx: &mut Ctx, mark_index0: usize, mark_index1: usize) {
    for i in mark_index0..mark_index1 {
        ctx.marks[i].ch = b'D';
        ctx.marks[i].flags = 0;
    }
}

fn md_build_mark_char_map(ctx: &mut Ctx) {
    ctx.mark_char_map = [0u8; 256];
    ctx.mark_char_map[b'\\' as usize] = 1;
    ctx.mark_char_map[b'*' as usize] = 1;
    ctx.mark_char_map[b'_' as usize] = 1;
    ctx.mark_char_map[b'`' as usize] = 1;
    ctx.mark_char_map[b'&' as usize] = 1;
    ctx.mark_char_map[b';' as usize] = 1;
    ctx.mark_char_map[b'<' as usize] = 1;
    ctx.mark_char_map[b'>' as usize] = 1;
    ctx.mark_char_map[b'[' as usize] = 1;
    ctx.mark_char_map[b'!' as usize] = 1;
    ctx.mark_char_map[b']' as usize] = 1;
    ctx.mark_char_map[0] = 1;

    if ctx.flags & (MD_FLAG_STRIKETHROUGH | MD_FLAG_SUBSCRIPTS) != 0 {
        ctx.mark_char_map[b'~' as usize] = 1;
    }
    if ctx.flags & MD_FLAG_SUPERSCRIPTS != 0 {
        ctx.mark_char_map[b'^' as usize] = 1;
    }
    if ctx.flags & MD_FLAG_LATEXMATHSPANS != 0 {
        ctx.mark_char_map[b'$' as usize] = 1;
    }
    if ctx.flags & MD_FLAG_HIGHLIGHT != 0 {
        ctx.mark_char_map[b'=' as usize] = 1;
    }
    if ctx.flags & MD_FLAG_INSERT != 0 {
        ctx.mark_char_map[b'+' as usize] = 1;
    }
    if ctx.flags & MD_FLAG_PERMISSIVEEMAILAUTOLINKS != 0 {
        ctx.mark_char_map[b'@' as usize] = 1;
    }
    if ctx.flags & MD_FLAG_PERMISSIVEURLAUTOLINKS != 0 {
        ctx.mark_char_map[b':' as usize] = 1;
    }
    if ctx.flags & MD_FLAG_PERMISSIVEWWWAUTOLINKS != 0 {
        ctx.mark_char_map[b'.' as usize] = 1;
    }
    if ctx.flags & (MD_FLAG_TABLES | MD_FLAG_WIKILINKS | MD_FLAG_SPOILERS) != 0 {
        ctx.mark_char_map[b'|' as usize] = 1;
    }
    if ctx.flags & MD_FLAG_COLLAPSEWHITESPACE != 0 {
        for i in 0..256usize {
            if is_whitespace(i as u8) {
                ctx.mark_char_map[i] = 1;
            }
        }
    }
}

/* ---------------- Code span recognition ---------------------------------- */

fn md_is_code_span(
    ctx: &Ctx,
    lines: &[Line],
    beg: usize,
    opener: &mut Mark,
    closer: &mut Mark,
    last_potential_closers: &mut [usize; CODESPAN_MARK_MAXLEN],
    p_reached_paragraph_end: &mut bool,
) -> bool {
    let opener_beg = beg;
    let mut opener_end;
    let mut closer_beg;
    let mut closer_end = 0usize;
    let mark_len: usize;
    let mut line_end;
    let mut has_space_after_opener;
    let mut has_eol_after_opener;
    let mut has_space_before_closer = false;
    let mut has_eol_before_closer = false;
    let mut has_only_space = true;
    let mut line_index = 0usize;

    line_end = lines[0].end;
    opener_end = opener_beg;
    while opener_end < line_end && ctx.ch(opener_end) == b'`' {
        opener_end += 1;
    }
    has_space_after_opener = opener_end < line_end && ctx.ch(opener_end) == b' ';
    has_eol_after_opener = opener_end == line_end;

    opener.end = opener_end;

    mark_len = opener_end - opener_beg;
    if mark_len > CODESPAN_MARK_MAXLEN {
        return false;
    }

    if last_potential_closers[mark_len - 1] >= lines[lines.len() - 1].end
        || (*p_reached_paragraph_end && last_potential_closers[mark_len - 1] < opener_end)
    {
        return false;
    }

    closer_beg = opener_end;

    loop {
        while closer_beg < line_end && ctx.ch(closer_beg) != b'`' {
            if ctx.ch(closer_beg) != b' ' {
                has_only_space = false;
            }
            closer_beg += 1;
        }
        closer_end = closer_beg;
        while closer_end < line_end && ctx.ch(closer_end) == b'`' {
            closer_end += 1;
        }

        if closer_end - closer_beg == mark_len {
            has_space_before_closer =
                closer_beg > lines[line_index].beg && ctx.ch(closer_beg - 1) == b' ';
            has_eol_before_closer = closer_beg == lines[line_index].beg;
            break;
        }

        if closer_end - closer_beg > 0 {
            has_only_space = false;
            if closer_end - closer_beg < CODESPAN_MARK_MAXLEN {
                if closer_beg > last_potential_closers[closer_end - closer_beg - 1] {
                    last_potential_closers[closer_end - closer_beg - 1] = closer_beg;
                }
            }
        }

        if closer_end >= line_end {
            line_index += 1;
            if line_index >= lines.len() {
                *p_reached_paragraph_end = true;
                return false;
            }
            line_end = lines[line_index].end;
            closer_beg = lines[line_index].beg;
        } else {
            closer_beg = closer_end;
        }
    }

    let mut closer_beg = closer_beg;
    let mut opener_end = opener_end;
    if !has_only_space
        && (has_space_after_opener || has_eol_after_opener)
        && (has_space_before_closer || has_eol_before_closer)
    {
        if has_space_after_opener {
            opener_end += 1;
        } else {
            opener_end = lines[1].beg;
        }

        if has_space_before_closer {
            closer_beg -= 1;
        } else {
            closer_beg = lines[line_index - 1].end;
            while closer_beg < ctx.size && is_blank(ctx.ch(closer_beg)) {
                closer_beg += 1;
            }
        }
    }

    opener.ch = b'`';
    opener.beg = opener_beg;
    opener.end = opener_end;
    opener.flags = MD_MARK_POTENTIAL_OPENER;
    closer.ch = b'`';
    closer.beg = closer_beg;
    closer.end = closer_end;
    closer.flags = MD_MARK_POTENTIAL_CLOSER;
    true
}

/* ---------------- Autolinks ----------------------------------------------- */

fn md_is_autolink_uri(ctx: &Ctx, beg: usize, max_end: usize, p_end: &mut usize) -> bool {
    let mut off = beg + 1;
    if ctx.ch(beg) != b'<' {
        return false;
    }
    if off >= max_end || !is_alnum(ctx.ch(off)) {
        return false;
    }
    off += 1;
    loop {
        if off >= max_end {
            return false;
        }
        if off - beg > 32 {
            return false;
        }
        if ctx.ch(off) == b':' && off - beg >= 3 {
            break;
        }
        if !is_alnum(ctx.ch(off))
            && ctx.ch(off) != b'+'
            && ctx.ch(off) != b'-'
            && ctx.ch(off) != b'.'
        {
            return false;
        }
        off += 1;
    }

    while off < max_end && ctx.ch(off) != b'>' {
        if is_cntrl_or_whitespace(ctx.ch(off)) || ctx.ch(off) == b'<' {
            return false;
        }
        off += 1;
    }
    if off >= max_end {
        return false;
    }
    *p_end = off + 1;
    true
}

fn md_is_autolink_email(ctx: &Ctx, beg: usize, max_end: usize, p_end: &mut usize) -> bool {
    let mut off = beg + 1;
    let mut label_len;

    if ctx.ch(beg) != b'<' {
        return false;
    }

    while off < max_end
        && (is_alnum(ctx.ch(off))
            || matches!(
                ctx.ch(off),
                b'.' | b'!'
                    | b'#'
                    | b'$'
                    | b'%'
                    | b'&'
                    | b'\''
                    | b'*'
                    | b'+'
                    | b'/'
                    | b'='
                    | b'?'
                    | b'^'
                    | b'_'
                    | b'`'
                    | b'{'
                    | b'|'
                    | b'}'
                    | b'~'
                    | b'-'
            ))
    {
        off += 1;
    }
    if off <= beg + 1 {
        return false;
    }

    if off >= max_end || ctx.ch(off) != b'@' {
        return false;
    }
    off += 1;

    label_len = 0i32;
    while off < max_end {
        if is_alnum(ctx.ch(off)) || (ctx.ch(off) == b'-' && label_len > 0) {
            label_len += 1;
        } else if ctx.ch(off) == b'.' && label_len > 0 && ctx.ch(off - 1) != b'-' {
            label_len = 0;
        } else {
            break;
        }
        if label_len > 63 {
            return false;
        }
        off += 1;
    }

    if label_len <= 0 || off >= max_end || ctx.ch(off) != b'>' || ctx.ch(off - 1) == b'-' {
        return false;
    }
    *p_end = off + 1;
    true
}

fn md_is_autolink(
    ctx: &Ctx,
    beg: usize,
    max_end: usize,
    p_end: &mut usize,
    p_missing_mailto: &mut bool,
) -> bool {
    if md_is_autolink_uri(ctx, beg, max_end, p_end) {
        *p_missing_mailto = false;
        return true;
    }
    if md_is_autolink_email(ctx, beg, max_end, p_end) {
        *p_missing_mailto = true;
        return true;
    }
    false
}

/* ---------------- Mark collection (inline phase 1) ----------------------- */

fn add_mark_full(ctx: &mut Ctx, ch: u8, beg: usize, end: usize, flags: u8) -> usize {
    let idx = md_add_mark(ctx);
    ctx.marks[idx].beg = beg;
    ctx.marks[idx].end = end;
    ctx.marks[idx].prev = -1;
    ctx.marks[idx].next = -1;
    ctx.marks[idx].ch = ch;
    ctx.marks[idx].flags = flags;
    idx
}

fn md_collect_marks(ctx: &mut Ctx, lines: &[Line], table_mode: bool) -> R {
    let mut line_index = 0usize;
    let n_lines = lines.len();
    let mut codespan_last_potential_closers: [usize; CODESPAN_MARK_MAXLEN] =
        [0; CODESPAN_MARK_MAXLEN];
    let mut codespan_scanned_till_paragraph_end = false;

    while line_index < n_lines {
        let mut line = &lines[line_index];
        let mut off = line.beg;

        loop {
            let ch: u8;

            // Loop-unrolled skip over non-mark characters.
            while off + 3 < line.end
                && ctx.mark_char_map[ctx.ch(off) as usize] == 0
                && ctx.mark_char_map[ctx.ch(off + 1) as usize] == 0
                && ctx.mark_char_map[ctx.ch(off + 2) as usize] == 0
                && ctx.mark_char_map[ctx.ch(off + 3) as usize] == 0
            {
                off += 4;
            }
            while off < line.end && ctx.mark_char_map[ctx.ch(off) as usize] == 0 {
                off += 1;
            }

            if off >= line.end {
                break;
            }

            ch = ctx.ch(off);

            /* Backslash escape. */
            if ch == b'\\'
                && off + 1 < ctx.size
                && (is_punct(ctx.ch(off + 1)) || is_newline(ctx.ch(off + 1)))
            {
                if !is_newline(ctx.ch(off + 1)) || line_index + 1 < n_lines {
                    add_mark_full(ctx, ch, off, off + 2, MD_MARK_RESOLVED);
                }
                off += 2;
                continue;
            }

            /* Potential emphasis. */
            if ch == b'*' || ch == b'_' {
                let mut tmp = off + 1;
                let left_level: i32;
                let right_level: i32;

                while tmp < line.end && ctx.ch(tmp) == ch {
                    tmp += 1;
                }

                if off == line.beg || ctx.is_unicode_whitespace_before(off) {
                    left_level = 0;
                } else if ctx.is_unicode_punct_before(off) {
                    left_level = 1;
                } else {
                    left_level = 2;
                }

                if tmp == line.end || ctx.is_unicode_whitespace_at(tmp) {
                    right_level = 0;
                } else if ctx.is_unicode_punct_at(tmp) {
                    right_level = 1;
                } else {
                    right_level = 2;
                }

                let mut left_level = left_level;
                let mut right_level = right_level;
                if ch == b'_' && left_level == 2 && right_level == 2 {
                    left_level = 0;
                    right_level = 0;
                }

                if left_level != 0 || right_level != 0 {
                    let mut flags = 0u8;
                    if left_level > 0 && left_level >= right_level {
                        flags |= MD_MARK_POTENTIAL_CLOSER;
                    }
                    if right_level > 0 && right_level >= left_level {
                        flags |= MD_MARK_POTENTIAL_OPENER;
                    }
                    if flags == (MD_MARK_POTENTIAL_OPENER | MD_MARK_POTENTIAL_CLOSER) {
                        flags |= MD_MARK_EMPH_OC;
                    }

                    flags |= match (tmp - off) % 3 {
                        0 => MD_MARK_EMPH_MOD3_0,
                        1 => MD_MARK_EMPH_MOD3_1,
                        _ => MD_MARK_EMPH_MOD3_2,
                    };

                    add_mark_full(ctx, ch, off, tmp, flags);

                    off += 1;
                    while off < tmp {
                        add_mark_full(ctx, b'D', off, off, 0);
                        off += 1;
                    }
                    continue;
                }

                off = tmp;
                continue;
            }

            /* Potential code span. */
            if ch == b'`' {
                let mut opener = Mark::default();
                let mut closer = Mark::default();
                let is_code_span = md_is_code_span(
                    ctx,
                    &lines[line_index..],
                    off,
                    &mut opener,
                    &mut closer,
                    &mut codespan_last_potential_closers,
                    &mut codespan_scanned_till_paragraph_end,
                );
                if is_code_span {
                    add_mark_full(ctx, opener.ch, opener.beg, opener.end, opener.flags);
                    add_mark_full(ctx, closer.ch, closer.beg, closer.end, closer.flags);
                    let n = ctx.marks.len();
                    md_resolve_range(ctx, n - 2, n - 1);
                    off = closer.end;
                    if off > line.end {
                        line_index = md_lookup_line(off, lines).unwrap_or(line_index);
                        line = &lines[line_index];
                    }
                    continue;
                }
                off = opener.end;
                continue;
            }

            /* Potential entity start. */
            if ch == b'&' {
                add_mark_full(ctx, ch, off, off + 1, MD_MARK_POTENTIAL_OPENER);
                off += 1;
                continue;
            }

            /* Potential entity end. */
            if ch == b';' {
                if let Some(last) = ctx.marks.last() {
                    if last.ch == b'&' {
                        add_mark_full(ctx, ch, off, off + 1, MD_MARK_POTENTIAL_CLOSER);
                    }
                }
                off += 1;
                continue;
            }

            /* Potential autolink or raw HTML. */
            if ch == b'<' {
                if ctx.flags & MD_FLAG_NOHTMLSPANS == 0 {
                    let mut html_end = 0usize;
                    let is_html = md_is_html_any(
                        ctx,
                        &lines[line_index..],
                        off,
                        lines[n_lines - 1].end,
                        &mut html_end,
                    );
                    if is_html {
                        add_mark_full(ctx, b'<', off, off, MD_MARK_OPENER | MD_MARK_RESOLVED);
                        add_mark_full(
                            ctx,
                            b'>',
                            html_end,
                            html_end,
                            MD_MARK_CLOSER | MD_MARK_RESOLVED,
                        );
                        let n = ctx.marks.len();
                        ctx.marks[n - 2].next = (n - 1) as i32;
                        ctx.marks[n - 1].prev = (n - 2) as i32;
                        off = html_end;
                        if off > line.end {
                            line_index = md_lookup_line(off, lines).unwrap_or(line_index);
                            line = &lines[line_index];
                        }
                        continue;
                    }
                }

                let mut autolink_end = 0usize;
                let mut missing_mailto = false;
                let is_autolink = md_is_autolink(
                    ctx,
                    off,
                    lines[n_lines - 1].end,
                    &mut autolink_end,
                    &mut missing_mailto,
                );
                if is_autolink {
                    let mut flags = MD_MARK_RESOLVED | MD_MARK_AUTOLINK;
                    if missing_mailto {
                        flags |= MD_MARK_AUTOLINK_MISSING_MAILTO;
                    }
                    add_mark_full(ctx, b'<', off, off + 1, MD_MARK_OPENER | flags);
                    add_mark_full(
                        ctx,
                        b'>',
                        autolink_end - 1,
                        autolink_end,
                        MD_MARK_CLOSER | flags,
                    );
                    let n = ctx.marks.len();
                    ctx.marks[n - 2].next = (n - 1) as i32;
                    ctx.marks[n - 1].prev = (n - 2) as i32;
                    off = autolink_end;
                    continue;
                }

                off += 1;
                continue;
            }

            /* Potential link/image/footnote. */
            if ch == b'[' || (ch == b'!' && off + 1 < line.end && ctx.ch(off + 1) == b'[') {
                if ch == b'!' {
                    add_mark_full(
                        ctx,
                        ch,
                        off + 1,
                        off + 2,
                        MD_MARK_POTENTIAL_OPENER | MD_MARK_BRACKET_CANBEIMAGE,
                    );
                    off += 2;
                } else {
                    add_mark_full(ctx, ch, off, off + 1, MD_MARK_POTENTIAL_OPENER);
                    off += 1;
                }
                add_mark_full(ctx, b'D', off, off, 0);
                add_mark_full(ctx, b'D', off, off, 0);
                continue;
            }
            if ch == b']' {
                add_mark_full(ctx, ch, off, off + 1, MD_MARK_POTENTIAL_CLOSER);
                off += 1;
                continue;
            }

            /* Permissive e-mail autolink. */
            if ch == b'@' {
                if line.beg + 1 <= off
                    && is_alnum(ctx.ch(off - 1))
                    && off + 3 < line.end
                    && is_alnum(ctx.ch(off + 1))
                {
                    add_mark_full(ctx, ch, off, off + 1, MD_MARK_POTENTIAL_OPENER);
                    add_mark_full(ctx, b'D', line.beg, line.end, 0);
                }
                off += 1;
                continue;
            }

            /* Permissive URL autolink. */
            if ch == b':' {
                const SCHEMES: [(&[u8], &[u8]); 3] =
                    [(b"http", b"//"), (b"https", b"//"), (b"ftp", b"//")];
                for (scheme, suffix) in SCHEMES {
                    if line.beg + scheme.len() <= off
                        && ascii_eq(&ctx.str_(off - scheme.len()), scheme, scheme.len())
                        && off + 1 + suffix.len() < line.end
                        && ascii_eq(&ctx.str_(off + 1), suffix, suffix.len())
                    {
                        add_mark_full(
                            ctx,
                            ch,
                            off - scheme.len(),
                            off + 1 + suffix.len(),
                            MD_MARK_POTENTIAL_OPENER,
                        );
                        add_mark_full(ctx, b'D', line.beg, line.end, 0);
                        off += 1 + suffix.len();
                        break;
                    }
                }
                off += 1;
                continue;
            }

            /* Permissive WWW autolink. */
            if ch == b'.' {
                if line.beg + 3 <= off
                    && ascii_eq(&ctx.str_(off - 3), b"www", 3)
                    && (off - 3 == line.beg
                        || ctx.is_unicode_whitespace_before(off - 3)
                        || ctx.is_unicode_punct_before(off - 3))
                {
                    add_mark_full(ctx, ch, off - 3, off + 1, MD_MARK_POTENTIAL_OPENER);
                    add_mark_full(ctx, b'D', line.beg, line.end, 0);
                    off += 1;
                    continue;
                }
                off += 1;
                continue;
            }

            /* Pipes: table cells, wiki-links, spoilers. */
            if ch == b'|' {
                let mut tmp = off + 1;
                while tmp < line.end && ctx.ch(tmp) == ch {
                    tmp += 1;
                }
                if table_mode
                    || (tmp - off == 1 && ctx.flags & MD_FLAG_WIKILINKS != 0)
                    || (tmp - off == 2 && ctx.flags & MD_FLAG_SPOILERS != 0)
                {
                    add_mark_full(
                        ctx,
                        ch,
                        off,
                        tmp,
                        MD_MARK_POTENTIAL_OPENER | MD_MARK_POTENTIAL_CLOSER,
                    );
                }
                off = tmp;
                continue;
            }

            /* Superscript/highlight/insert. */
            if matches!(ch, b'=' | b'+' | b'^') {
                let mut tmp = off + 1;
                while tmp < line.end && ctx.ch(tmp) == ch {
                    tmp += 1;
                }
                if (matches!(ch, b'=' | b'+') && tmp - off == 2) || (ch == b'^' && tmp - off == 1) {
                    let mut flags = MD_MARK_POTENTIAL_OPENER | MD_MARK_POTENTIAL_CLOSER;
                    if tmp >= line.end || ctx.is_unicode_whitespace_at(tmp) {
                        flags &= !MD_MARK_POTENTIAL_OPENER;
                    }
                    if off == line.beg || ctx.is_unicode_whitespace_before(off) {
                        flags &= !MD_MARK_POTENTIAL_CLOSER;
                    }
                    if flags != 0 {
                        add_mark_full(ctx, ch, off, tmp, flags);
                    }
                }
                off = tmp;
                continue;
            }

            /* Strikethrough/subscript. */
            if ch == b'~' {
                let mut tmp = off + 1;
                while tmp < line.end && ctx.ch(tmp) == ch {
                    tmp += 1;
                }
                if tmp - off == 1 && ctx.flags & MD_FLAG_SUBSCRIPTS != 0 {
                    let mut flags = MD_MARK_POTENTIAL_OPENER | MD_MARK_POTENTIAL_CLOSER;
                    if tmp >= line.end || ctx.is_unicode_whitespace_at(tmp) {
                        flags &= !MD_MARK_POTENTIAL_OPENER;
                    }
                    if off == line.beg || ctx.is_unicode_whitespace_before(off) {
                        flags &= !MD_MARK_POTENTIAL_CLOSER;
                    }
                    if flags != 0 {
                        add_mark_full(ctx, ch, off, tmp, flags);
                    }
                } else if tmp - off <= 2 && ctx.flags & MD_FLAG_STRIKETHROUGH != 0 {
                    let mut flags = MD_MARK_POTENTIAL_OPENER | MD_MARK_POTENTIAL_CLOSER;
                    if off > line.beg
                        && !ctx.is_unicode_whitespace_before(off)
                        && !ctx.is_unicode_punct_before(off)
                    {
                        flags &= !MD_MARK_POTENTIAL_OPENER;
                    }
                    if tmp < line.end
                        && !ctx.is_unicode_whitespace_at(tmp)
                        && !ctx.is_unicode_punct_at(tmp)
                    {
                        flags &= !MD_MARK_POTENTIAL_CLOSER;
                    }
                    if flags != 0 {
                        add_mark_full(ctx, ch, off, tmp, flags);
                    }
                }
                off = tmp;
                continue;
            }

            /* Latex math. */
            if ch == b'$' {
                let mut tmp = off + 1;
                while tmp < line.end && ctx.ch(tmp) == ch {
                    tmp += 1;
                }
                if tmp - off <= 2 {
                    let mut flags = MD_MARK_POTENTIAL_OPENER | MD_MARK_POTENTIAL_CLOSER;
                    if off > line.beg
                        && !ctx.is_unicode_whitespace_before(off)
                        && !ctx.is_unicode_punct_before(off)
                    {
                        flags &= !MD_MARK_POTENTIAL_OPENER;
                    }
                    if tmp < line.end
                        && !ctx.is_unicode_whitespace_at(tmp)
                        && !ctx.is_unicode_punct_at(tmp)
                    {
                        flags &= !MD_MARK_POTENTIAL_CLOSER;
                    }
                    if flags != 0 {
                        add_mark_full(ctx, ch, off, tmp, flags);
                    }
                }
                off = tmp;
                continue;
            }

            /* Collapse whitespace. */
            if is_whitespace(ch) {
                let mut tmp = off + 1;
                while tmp < line.end && is_whitespace(ctx.ch(tmp)) {
                    tmp += 1;
                }
                if tmp - off > 1 || ch != b' ' {
                    add_mark_full(ctx, ch, off, tmp, MD_MARK_RESOLVED);
                }
                off = tmp;
                continue;
            }

            /* NUL character. */
            if ch == b'\0' {
                add_mark_full(ctx, ch, off, off + 1, MD_MARK_RESOLVED);
                off += 1;
                continue;
            }

            off += 1;
        }

        line_index += 1;
    }

    add_mark_full(ctx, 127, ctx.size, ctx.size, MD_MARK_RESOLVED);
    Ok(())
}

/* ---------------- Inline analysis (phase 2) ------------------------------ */

fn md_analyze_bracket(ctx: &mut Ctx, mark_index: usize) {
    if ctx.marks[mark_index].flags & MD_MARK_POTENTIAL_OPENER != 0 {
        if ctx.opener_stacks[14] >= 0 {
            let top = ctx.opener_stacks[14] as usize;
            ctx.marks[top].flags |= MD_MARK_BRACKET_HASNESTED;
        }
        ctx.marks[mark_index + 1].next = ctx.opener_stacks[14];
        md_mark_stack_push(ctx, 14, mark_index);
        return;
    }
    if ctx.opener_stacks[14] >= 0 {
        let opener_index = md_mark_stack_pop(ctx, 14);
        ctx.marks[opener_index as usize].next = mark_index as i32;
        ctx.marks[mark_index].prev = opener_index;
        if ctx.unresolved_link_tail >= 0 {
            ctx.marks[ctx.unresolved_link_tail as usize].next = mark_index as i32;
        } else {
            ctx.unresolved_link_head = mark_index as i32;
        }
        ctx.unresolved_link_tail = mark_index as i32;
        ctx.marks[mark_index].next = -1;
    }
}

fn md_bracket_opener(ctx: &mut Ctx, opener_index: i32) -> i32 {
    let mut index = opener_index;
    while index >= 0
        && (ctx.marks[index as usize].ch == b'D'
            || ctx.marks[index as usize + 1].flags & MD_MARK_DUMMY_BRACKET_CONSUMED != 0)
    {
        index = ctx.marks[index as usize + 1].next;
    }
    let mut oi = opener_index;
    while oi != index {
        let parent = ctx.marks[oi as usize + 1].next;
        ctx.marks[oi as usize + 1].next = index;
        oi = parent;
    }
    index
}

fn md_resolve_bracket_footnote(
    ctx: &mut Ctx,
    opener_index: usize,
    closer_index: usize,
    last_link_beg: &mut usize,
    last_link_end: &mut usize,
    p_closer_index: &mut i32,
) -> bool {
    if ctx.flags & MD_FLAG_FOOTNOTES == 0 {
        return false;
    }
    if ctx.marks[opener_index].ch != b'['
        || ctx.marks[opener_index].end >= ctx.size
        || ctx.ch(ctx.marks[opener_index].end) != b'^'
    {
        return false;
    }

    let closer_index = ctx.marks[opener_index].next as usize;

    let label_beg = ctx.marks[opener_index].end + 1;
    let mut label_end = 0usize;
    if !md_is_footnote_label(ctx, label_beg, &mut label_end)
        || label_end != ctx.marks[closer_index].beg
    {
        return false;
    }
    if label_beg >= label_end {
        return false;
    }

    let def_idx = {
        let label = &ctx.text[label_beg..label_end];
        md_lookup_label_hashtable(&ctx.footnotes, &ctx.footnote_buckets, ctx.text, label)
    };
    let def_idx = match def_idx {
        Some(d) => d,
        None => return false,
    };

    ctx.marks[opener_index].end = label_beg;

    if ctx.footnotes[def_idx].index == 0 {
        ctx.next_footnote_index += 1;
        ctx.footnotes[def_idx].index = ctx.next_footnote_index;
        if !ctx.footnote_order.is_empty() {
            ctx.footnote_order[(ctx.footnotes[def_idx].index - 1) as usize] = def_idx;
        }
    }
    ctx.footnotes[def_idx].ref_count += 1;

    let index_mark = opener_index + 1;
    ctx.marks[index_mark].beg = ctx.footnotes[def_idx].index as usize;
    ctx.marks[index_mark].end = ctx.footnotes[def_idx].ref_count as usize;

    ctx.marks[opener_index].flags |=
        MD_MARK_OPENER | MD_MARK_RESOLVED | MD_MARK_BRACKET_FOOTNOTEREF;
    ctx.marks[closer_index].flags |=
        MD_MARK_CLOSER | MD_MARK_RESOLVED | MD_MARK_BRACKET_FOOTNOTEREF;
    *last_link_beg = ctx.marks[opener_index].beg;
    *last_link_end = ctx.marks[closer_index].end;
    *p_closer_index = ctx.marks[closer_index].next;
    true
}

fn md_resolve_bracket_wikilink(
    ctx: &mut Ctx,
    lines: &[Line],
    opener_index: usize,
    closer_index: usize,
    next_opener: Option<usize>,
    next_closer: Option<usize>,
    last_link_beg: &mut usize,
    last_link_end: &mut usize,
    p_closer_index: &mut i32,
) -> bool {
    if ctx.flags & MD_FLAG_WIKILINKS == 0 {
        return false;
    }

    let opener = &ctx.marks[opener_index];
    if opener.ch != b'['
        || opener.end - opener.beg != 1
        || next_opener.is_none()
        || ctx.marks[next_opener.unwrap()].ch != b'['
        || ctx.marks[next_opener.unwrap()].end - ctx.marks[next_opener.unwrap()].beg != 1
        || next_closer.is_none()
        || ctx.marks[next_closer.unwrap()].ch != b']'
        || ctx.marks[next_closer.unwrap()].end - ctx.marks[next_closer.unwrap()].beg != 1
    {
        return false;
    }

    let no = next_opener.unwrap();
    let nc = next_closer.unwrap();
    if ctx.marks[no].beg != opener.beg.wrapping_sub(1)
        || ctx.marks[nc].beg != ctx.marks[closer_index].beg + 1
    {
        return false;
    }

    let mut delim: Option<usize> = None;
    let mut delim_index = opener_index + 1;
    while delim_index < closer_index {
        let m = &ctx.marks[delim_index];
        if m.ch == b'|' && m.end - m.beg == 1 && m.flags & MD_MARK_RESOLVED == 0 {
            delim = Some(delim_index);
            break;
        }
        if m.ch != b'D' {
            if m.beg - opener.end > 100 {
                break;
            }
            if m.flags & MD_MARK_OPENER != 0 {
                delim_index = m.next as usize;
            }
        }
        delim_index += 1;
    }

    let dest_beg = opener.end;
    let dest_end = match delim {
        Some(d) => ctx.marks[d].beg,
        None => ctx.marks[closer_index].beg,
    };
    if dest_end - dest_beg == 0 || dest_end - dest_beg > 100 {
        return false;
    }
    for off in dest_beg..dest_end {
        if is_newline(ctx.ch(off)) {
            return false;
        }
    }

    md_pop_openers(ctx, opener_index as i32);

    if let Some(d) = delim {
        if ctx.marks[d].end < ctx.marks[closer_index].beg {
            md_disable_marks(ctx, opener_index + 1, delim_index);
            ctx.marks[d].flags |= MD_MARK_RESOLVED;
            ctx.marks[opener_index].end = ctx.marks[d].beg;
        } else {
            md_disable_marks(ctx, opener_index + 1, closer_index);
            ctx.marks[closer_index].beg = ctx.marks[d].beg;
        }
    }

    ctx.marks[opener_index].beg = ctx.marks[no].beg;
    ctx.marks[closer_index].end = ctx.marks[nc].end;
    md_resolve_range(ctx, opener_index, closer_index);

    *last_link_beg = ctx.marks[opener_index].beg;
    *last_link_end = ctx.marks[closer_index].end;

    if delim.is_some() {
        md_analyze_link_contents(ctx, lines, delim_index + 1, closer_index);
    }

    *p_closer_index = ctx.marks[nc].next;
    true
}

fn md_resolve_bracket_link(
    ctx: &mut Ctx,
    lines: &[Line],
    opener_index: usize,
    closer_index: usize,
    next_opener: Option<usize>,
    next_closer: Option<usize>,
    p_next_index: &mut i32,
    last_link_beg: &mut usize,
    last_link_end: &mut usize,
    last_img_beg: &mut usize,
    last_img_end: &mut usize,
) -> R {
    let mut attr: Option<LinkAttr> = None;

    let is_full_ref = match (next_opener, next_closer) {
        (Some(no), Some(_)) => ctx.marks[no].beg == ctx.marks[closer_index].end,
        _ => false,
    };

    if is_full_ref {
        let no = next_opener.unwrap();
        let nc = next_closer.unwrap();
        if ctx.marks[nc].beg > ctx.marks[closer_index].end + 1 {
            if ctx.marks[no].flags & MD_MARK_BRACKET_HASNESTED == 0 {
                attr = md_is_link_reference(ctx, lines, ctx.marks[no].beg, ctx.marks[nc].end);
            }
        } else if ctx.marks[opener_index].flags & MD_MARK_BRACKET_HASNESTED == 0 {
            attr = md_is_link_reference(
                ctx,
                lines,
                ctx.marks[opener_index].beg,
                ctx.marks[closer_index].end,
            );
        }

        if attr.is_some() {
            ctx.marks[closer_index].end = ctx.marks[nc].end;
            *p_next_index = ctx.marks[*p_next_index as usize].next;
            md_disable_marks(ctx, no, nc + 1);
        }
    } else {
        if ctx.marks[closer_index].end < ctx.size && ctx.ch(ctx.marks[closer_index].end) == b'(' {
            let mut inline_link_end = usize::MAX;
            let mut following_mark_index = closer_index + 1;
            attr = md_is_inline_link_spec(
                ctx,
                lines,
                ctx.marks[closer_index].end,
                &mut inline_link_end,
            );

            if attr.is_some() {
                while following_mark_index < ctx.marks.len() {
                    let mark = &ctx.marks[following_mark_index];
                    if mark.beg >= inline_link_end {
                        break;
                    }
                    if (mark.flags & (MD_MARK_OPENER | MD_MARK_RESOLVED))
                        == (MD_MARK_OPENER | MD_MARK_RESOLVED)
                    {
                        if ctx.marks[mark.next as usize].beg >= inline_link_end {
                            attr = None;
                            break;
                        }
                        following_mark_index = mark.next as usize + 1;
                    } else {
                        following_mark_index += 1;
                    }
                }
            }

            if attr.is_some() {
                ctx.marks[closer_index].end = inline_link_end;
                md_disable_marks(ctx, closer_index + 1, following_mark_index);
            }
        }

        if attr.is_none() {
            if ctx.marks[opener_index].flags & MD_MARK_BRACKET_HASNESTED == 0 {
                attr = md_is_link_reference(
                    ctx,
                    lines,
                    ctx.marks[opener_index].beg,
                    ctx.marks[closer_index].end,
                );
            }
        }
    }

    if let Some(a) = attr {
        let title_size = label_slice(&a.title, ctx.text).len();
        ctx.marks[opener_index].flags |= MD_MARK_OPENER | MD_MARK_RESOLVED;
        ctx.marks[closer_index].flags |= MD_MARK_CLOSER | MD_MARK_RESOLVED;
        ctx.marks[opener_index + 1].beg = a.dest_beg;
        ctx.marks[opener_index + 1].end = a.dest_end;
        ctx.marks[opener_index + 2].title = Some(a.title);
        ctx.marks[opener_index + 2].prev = title_size as i32;

        if ctx.marks[opener_index].ch == b'[' {
            *last_link_beg = ctx.marks[opener_index].beg;
            *last_link_end = ctx.marks[closer_index].end;
        } else {
            *last_img_beg = ctx.marks[opener_index].beg;
            *last_img_end = ctx.marks[closer_index].end;
        }

        md_analyze_link_contents(ctx, lines, opener_index + 1, closer_index);

        if ctx.flags & MD_FLAG_PERMISSIVEAUTOLINKS != 0 {
            let mut first_nested = opener_index + 1;
            while first_nested < ctx.marks.len()
                && ctx.marks[first_nested].ch == b'D'
                && first_nested < closer_index
            {
                first_nested += 1;
            }
            if first_nested < ctx.marks.len()
                && ctx.marks[first_nested].flags & MD_MARK_RESOLVED != 0
                && ctx.marks[first_nested].beg == ctx.marks[opener_index].end
                && matches!(ctx.marks[first_nested].ch, b'@' | b':' | b'.')
            {
                let nxt = ctx.marks[first_nested].next;
                if nxt >= 0 && ctx.marks[nxt as usize].end == ctx.marks[closer_index].beg {
                    ctx.marks[first_nested].ch = b'D';
                    ctx.marks[first_nested].flags &= !MD_MARK_RESOLVED;
                    ctx.marks[nxt as usize].ch = b'D';
                    ctx.marks[nxt as usize].flags &= !MD_MARK_RESOLVED;
                }
            }
        }
    }

    Ok(())
}

fn md_resolve_brackets(ctx: &mut Ctx, lines: &[Line]) -> R {
    let mut closer_index = ctx.unresolved_link_head;
    let mut last_link_beg = 0usize;
    let mut last_link_end = 0usize;
    let mut last_img_beg = 0usize;
    let mut last_img_end = 0usize;

    while closer_index >= 0 {
        let ci = closer_index as usize;
        let opener_index = md_bracket_opener(ctx, ctx.marks[ci].prev);
        let mut next_index = ctx.marks[ci].next;

        if ctx.marks[ci].ch == b'D' || opener_index < 0 {
            closer_index = next_index;
            continue;
        }

        let oi = opener_index as usize;
        ctx.marks[oi].next = ci as i32;
        ctx.marks[ci].prev = opener_index;
        ctx.marks[oi + 1].flags |= MD_MARK_DUMMY_BRACKET_CONSUMED;

        let mut next_opener: Option<usize> = None;
        let mut next_closer: Option<usize> = None;
        if next_index >= 0 {
            let ni = next_index as usize;
            next_closer = Some(ni);
            let next_opener_index = md_bracket_opener(ctx, ctx.marks[ni].prev);
            if next_opener_index >= 0 && ctx.marks[ni].ch != b'D' {
                next_opener = Some(next_opener_index as usize);
            }
        }

        if ctx.marks[oi].flags & MD_MARK_BRACKET_CANBEIMAGE != 0 {
            ctx.marks[oi].ch = b'!';
            ctx.marks[oi].beg = ctx.marks[oi].beg.wrapping_sub(1);
        }

        if (ctx.marks[oi].beg < last_link_beg && ctx.marks[ci].end < last_link_end)
            || (ctx.marks[oi].beg < last_img_beg && ctx.marks[ci].end < last_img_end)
            || (ctx.marks[oi].beg < last_link_end && ctx.marks[oi].ch != b'!')
        {
            closer_index = next_index;
            continue;
        }

        if md_resolve_bracket_footnote(
            ctx,
            oi,
            ci,
            &mut last_link_beg,
            &mut last_link_end,
            &mut closer_index,
        ) {
            continue;
        }

        if md_resolve_bracket_wikilink(
            ctx,
            lines,
            oi,
            ci,
            next_opener,
            next_closer,
            &mut last_link_beg,
            &mut last_link_end,
            &mut closer_index,
        ) {
            continue;
        }

        md_resolve_bracket_link(
            ctx,
            lines,
            oi,
            ci,
            next_opener,
            next_closer,
            &mut next_index,
            &mut last_link_beg,
            &mut last_link_end,
            &mut last_img_beg,
            &mut last_img_end,
        )?;

        closer_index = next_index;
    }

    Ok(())
}

fn md_analyze_entity(ctx: &mut Ctx, mark_index: usize) {
    if mark_index + 1 >= ctx.marks.len() {
        return;
    }
    if ctx.marks[mark_index + 1].ch != b';' {
        return;
    }
    let mut off = 0usize;
    if md_is_entity(
        ctx,
        ctx.marks[mark_index].beg,
        ctx.marks[mark_index + 1].end,
        &mut off,
    ) {
        md_resolve_range(ctx, mark_index, mark_index + 1);
        ctx.marks[mark_index].end = ctx.marks[mark_index + 1].end;
    }
}

fn md_analyze_table_cell_boundary(ctx: &mut Ctx, mark_index: usize) {
    let mark_beg = ctx.marks[mark_index].beg;
    let mark_end = ctx.marks[mark_index].end;
    if ctx.flags & MD_FLAG_SPOILERS != 0 && mark_end - mark_beg == 2 {
        return;
    }
    ctx.marks[mark_index].flags |= MD_MARK_RESOLVED;
    ctx.marks[mark_index].next = -1;
    if ctx.table_cell_boundaries_head < 0 {
        ctx.table_cell_boundaries_head = mark_index as i32;
    } else {
        ctx.marks[ctx.table_cell_boundaries_tail as usize].next = mark_index as i32;
    }
    ctx.table_cell_boundaries_tail = mark_index as i32;
    ctx.n_table_cell_boundaries += (mark_end - mark_beg) as i32;
}

fn md_split_emph_mark(ctx: &mut Ctx, mark_index: usize, n: usize) -> usize {
    let mark_end = ctx.marks[mark_index].end;
    let mark_beg = ctx.marks[mark_index].beg;
    let new_mark_index = mark_index + (mark_end - mark_beg - n);
    let mut copy = ctx.marks[mark_index].clone();
    let new_beg = mark_end - n;
    ctx.marks[mark_index].end = new_beg;
    copy.beg = new_beg;
    ctx.marks[new_mark_index] = copy;
    new_mark_index
}

fn md_analyze_emph(ctx: &mut Ctx, mark_index: usize) {
    let mark = &ctx.marks[mark_index];
    if mark.flags & MD_MARK_POTENTIAL_CLOSER != 0 {
        let mut opener: Option<usize> = None;
        let mut opener_index = 0usize;
        let mut opener_stacks: [usize; 6] = [0; 6];
        let mut n_opener_stacks = 0usize;
        let flags = mark.flags;
        let ch = mark.ch;

        opener_stacks[n_opener_stacks] =
            md_emph_stack_index(ch, MD_MARK_EMPH_MOD3_0 | MD_MARK_EMPH_OC);
        n_opener_stacks += 1;
        if flags & MD_MARK_EMPH_MOD3_MASK != MD_MARK_EMPH_MOD3_2 {
            opener_stacks[n_opener_stacks] =
                md_emph_stack_index(ch, MD_MARK_EMPH_MOD3_1 | MD_MARK_EMPH_OC);
            n_opener_stacks += 1;
        }
        if flags & MD_MARK_EMPH_MOD3_MASK != MD_MARK_EMPH_MOD3_1 {
            opener_stacks[n_opener_stacks] =
                md_emph_stack_index(ch, MD_MARK_EMPH_MOD3_2 | MD_MARK_EMPH_OC);
            n_opener_stacks += 1;
        }
        opener_stacks[n_opener_stacks] = md_emph_stack_index(ch, MD_MARK_EMPH_MOD3_0);
        n_opener_stacks += 1;
        if flags & MD_MARK_EMPH_OC == 0 || flags & MD_MARK_EMPH_MOD3_MASK != MD_MARK_EMPH_MOD3_2 {
            opener_stacks[n_opener_stacks] = md_emph_stack_index(ch, MD_MARK_EMPH_MOD3_1);
            n_opener_stacks += 1;
        }
        if flags & MD_MARK_EMPH_OC == 0 || flags & MD_MARK_EMPH_MOD3_MASK != MD_MARK_EMPH_MOD3_1 {
            opener_stacks[n_opener_stacks] = md_emph_stack_index(ch, MD_MARK_EMPH_MOD3_2);
            n_opener_stacks += 1;
        }

        for i in 0..n_opener_stacks {
            let top = ctx.opener_stacks[opener_stacks[i]];
            if top >= 0 {
                let m = &ctx.marks[top as usize];
                if opener.is_none() || m.end > ctx.marks[opener.unwrap()].end {
                    opener_index = top as usize;
                    opener = Some(top as usize);
                }
            }
        }

        if let Some(oi) = opener {
            let opener_size = ctx.marks[oi].end - ctx.marks[oi].beg;
            let closer_size = mark.end - mark.beg;
            let stack = md_opener_stack_index(ctx, oi);

            let resolve_idx;
            if opener_size > closer_size {
                resolve_idx = md_split_emph_mark(ctx, oi, closer_size);
                md_mark_stack_push(ctx, stack, resolve_idx);
            } else {
                resolve_idx = oi;
                if opener_size < closer_size {
                    md_split_emph_mark(ctx, mark_index, closer_size - opener_size);
                }
            }

            md_pop_openers(ctx, resolve_idx as i32);
            md_resolve_range(ctx, resolve_idx, mark_index);
            return;
        }
    }

    if ctx.marks[mark_index].flags & MD_MARK_POTENTIAL_OPENER != 0 {
        let stack = md_emph_stack_index(ctx.marks[mark_index].ch, ctx.marks[mark_index].flags);
        md_mark_stack_push(ctx, stack, mark_index);
    }
}

fn md_analyze_generic(ctx: &mut Ctx, mark_index: usize) {
    let stack = md_opener_stack_index(ctx, mark_index);
    if ctx.marks[mark_index].flags & MD_MARK_POTENTIAL_CLOSER != 0 && ctx.opener_stacks[stack] >= 0
    {
        let opener_index = ctx.opener_stacks[stack] as usize;
        md_pop_openers(ctx, opener_index as i32);
        md_resolve_range(ctx, opener_index, mark_index);
        return;
    }
    if ctx.marks[mark_index].flags & MD_MARK_POTENTIAL_OPENER != 0 {
        md_mark_stack_push(ctx, stack, mark_index);
    }
}

fn md_analyze_dollar(ctx: &mut Ctx, mark_index: usize) {
    if ctx.marks[mark_index].flags & MD_MARK_POTENTIAL_CLOSER != 0 && ctx.opener_stacks[15] >= 0 {
        let opener_index = ctx.opener_stacks[15] as usize;
        let opener_size = ctx.marks[opener_index].end - ctx.marks[opener_index].beg;
        let closer_size = ctx.marks[mark_index].end - ctx.marks[mark_index].beg;
        if opener_size == closer_size {
            md_pop_openers(ctx, opener_index as i32);
            md_disable_marks(ctx, opener_index + 1, mark_index);
            md_resolve_range(ctx, opener_index, mark_index);
            ctx.opener_stacks[15] = -1;
            return;
        }
    }
    if ctx.marks[mark_index].flags & MD_MARK_POTENTIAL_OPENER != 0 {
        md_mark_stack_push(ctx, 15, mark_index);
    }
}

fn md_scan_left_for_resolved_mark(
    ctx: &Ctx,
    mark_from: i32,
    off: usize,
    p_cursor: &mut i32,
) -> Option<usize> {
    let mut i = mark_from;
    while i >= 0 {
        let mark = &ctx.marks[i as usize];
        if mark.ch == b'D' || mark.beg > off {
            i -= 1;
            continue;
        }
        if mark.beg <= off && off < mark.end && mark.flags & MD_MARK_RESOLVED != 0 {
            *p_cursor = i;
            return Some(i as usize);
        }
        if mark.end <= off {
            *p_cursor = i;
            return None;
        }
        i -= 1;
    }
    *p_cursor = -1;
    None
}

fn md_scan_right_for_resolved_mark(
    ctx: &Ctx,
    mark_from: i32,
    off: usize,
    p_cursor: &mut i32,
) -> Option<usize> {
    let mut i = mark_from;
    while i < ctx.marks.len() as i32 {
        let mark = &ctx.marks[i as usize];
        if mark.ch == b'D' || mark.end <= off {
            i += 1;
            continue;
        }
        if mark.beg <= off && off < mark.end && mark.flags & MD_MARK_RESOLVED != 0 {
            *p_cursor = i;
            return Some(i as usize);
        }
        if mark.beg > off {
            *p_cursor = i;
            return None;
        }
        i += 1;
    }
    *p_cursor = i;
    None
}

fn md_analyze_permissive_autolink_segment(
    ctx: &Ctx,
    off: usize,
    end: usize,
    p_end: &mut usize,
    scan_backwards: bool,
    component_delim: u8,
    word_extra: &[u8],
    word_delims: &[u8],
    p_cursor: &mut i32,
) -> i32 {
    let mut n_components = 0i32;
    let mut n_open_brackets = 0i32;
    let mut seen_word_delim = true;
    let mut seen_component_delim = true;
    let mut component_beg = off;
    let mut off = off;

    while off != end {
        if scan_backwards {
            off -= 1;
        }

        if !is_alnum(ctx.ch(off)) && !is_whitespace(ctx.ch(off)) {
            let resolved = if !scan_backwards {
                md_scan_right_for_resolved_mark(ctx, *p_cursor, off, p_cursor)
            } else {
                md_scan_left_for_resolved_mark(ctx, *p_cursor, off, p_cursor)
            };
            if resolved.is_some() {
                if scan_backwards {
                    off += 1;
                }
                break;
            }
        }

        if !scan_backwards {
            if ctx.ch(off) == b'(' {
                n_open_brackets += 1;
            } else if ctx.ch(off) == b')' {
                if n_open_brackets <= 0 {
                    break;
                }
                n_open_brackets -= 1;
            }
        }

        if is_alnum(ctx.ch(off)) || word_extra.contains(&ctx.ch(off)) {
            seen_word_delim = false;
            seen_component_delim = false;
        } else {
            if seen_word_delim {
                break;
            }
            if word_delims.contains(&ctx.ch(off)) {
                seen_word_delim = true;
            } else if component_delim != 0 && ctx.ch(off) == component_delim {
                if seen_component_delim {
                    break;
                }
                seen_component_delim = true;
                component_beg = off;
                n_components += 1;
            } else {
                if scan_backwards {
                    off += 1;
                }
                break;
            }
        }

        if !scan_backwards {
            off += 1;
        }
    }

    if off != component_beg && (seen_word_delim || seen_component_delim) {
        off = if scan_backwards { off + 1 } else { off - 1 };
    }

    if off != component_beg {
        n_components += 1;
    }

    if n_open_brackets != 0 {
        return -1;
    }

    *p_end = off;
    n_components
}

fn md_analyze_permissive_autolink(ctx: &mut Ctx, mark_index: usize) {
    let opener = &ctx.marks[mark_index];
    let line_beg = ctx.marks[mark_index + 1].beg;
    let line_end = ctx.marks[mark_index + 1].end;
    let mut beg = opener.beg;
    let mut end = opener.end;
    let opener_ch = opener.ch;
    let mut left_cursor: i32 = mark_index as i32;
    let mut right_cursor: i32 = mark_index as i32;
    let mut tail_trimmed = false;

    if opener_ch == b'@' {
        if md_analyze_permissive_autolink_segment(
            ctx,
            beg,
            line_beg,
            &mut beg,
            true,
            0,
            b"",
            b".-_+",
            &mut left_cursor,
        ) < 1
        {
            return;
        }

        if beg >= 7 && ascii_eq(&ctx.str_(beg - 7), b"mailto:", 7) {
            beg -= 7;
        } else if beg >= 5 && ascii_eq(&ctx.str_(beg - 5), b"xmpp:", 5) {
            beg -= 5;
        } else {
            ctx.marks[mark_index].flags |= MD_MARK_AUTOLINK_MISSING_MAILTO;
        }
    }

    if beg > line_beg
        && !ctx.is_unicode_whitespace_before(beg)
        && !matches!(ctx.ch(beg - 1), b'(' | b'{' | b'[')
    {
        let mark = md_scan_left_for_resolved_mark(ctx, left_cursor, beg - 1, &mut left_cursor);
        if mark.is_none() || ctx.marks[mark.unwrap()].flags & MD_MARK_OPENER == 0 {
            return;
        }
    }

    if md_analyze_permissive_autolink_segment(
        ctx,
        end,
        line_end,
        &mut end,
        false,
        b'.',
        b"",
        b"-_",
        &mut right_cursor,
    ) < (if opener_ch == b':' { 1 } else { 2 })
    {
        return;
    }

    if opener_ch != b'@' {
        if end + 1 < line_end && ctx.ch(end) == b':' && is_digit(ctx.ch(end + 1)) {
            end += 2;
            while end < line_end && is_digit(ctx.ch(end)) {
                end += 1;
            }
        }
    }

    if end < ctx.permissive_autolink_tail_horizon {
        return;
    }

    if opener_ch != b'@' && end < line_end && matches!(ctx.ch(end), b'/' | b'?' | b'#') {
        let tail_beg = end;
        let mut off = end;
        let scan_end;
        let mut n_open_parens = 0i32;
        let mut n_close_parens = 0i32;
        let mut n_open_brackets = 0i32;
        let mut n_close_brackets = 0i32;
        let mut n_open_braces = 0i32;
        let mut n_close_braces = 0i32;
        while off < line_end {
            let (codepoint, char_size) = decode_utf8(ctx.text, off);
            if is_unicode_whitespace(codepoint)
                || codepoint == b'<' as u32
                || codepoint < 0x20
                || codepoint == 0x7f
            {
                break;
            }
            if codepoint >= 128 {
                off += char_size;
                continue;
            }

            if !is_alnum(ctx.ch(off)) {
                if let Some(m) =
                    md_scan_right_for_resolved_mark(ctx, right_cursor, off, &mut right_cursor)
                {
                    let mark = &ctx.marks[m];
                    if mark.ch == b'&' || (mark.ch == b'\\' && !is_newline(ctx.ch(mark.beg + 1))) {
                        off = mark.end;
                        continue;
                    }
                    break;
                }
            }

            match ctx.ch(off) {
                b'(' => n_open_parens += 1,
                b')' => n_close_parens += 1,
                b'[' => n_open_brackets += 1,
                b']' => n_close_brackets += 1,
                b'{' => n_open_braces += 1,
                b'}' => n_close_braces += 1,
                _ => {}
            }
            off += 1;
        }
        scan_end = off;

        let mut cursor = right_cursor;
        while off > tail_beg {
            let mark = md_scan_left_for_resolved_mark(ctx, cursor, off - 1, &mut cursor);
            let is_terminal_punct = matches!(
                ctx.ch(off - 1),
                b'?' | b'!' | b'.' | b',' | b':' | b';' | b'*' | b'_' | b'~' | b'\'' | b'"'
            );

            if let Some(m) = mark {
                let mut m = m;
                if ctx.marks[m].ch == b';' {
                    m = ctx.marks[m].prev as usize;
                }
                if ctx.marks[m].ch == b'&' || is_terminal_punct {
                    off = ctx.marks[m].beg;
                } else {
                    break;
                }
            } else if ctx.ch(off - 1) == b')' && n_close_parens > n_open_parens {
                n_close_parens -= 1;
                off -= 1;
            } else if ctx.ch(off - 1) == b']' && n_close_brackets > n_open_brackets {
                n_close_brackets -= 1;
                off -= 1;
            } else if ctx.ch(off - 1) == b'}' && n_close_braces > n_open_braces {
                n_close_braces -= 1;
                off -= 1;
            } else if is_terminal_punct {
                off -= 1;
            } else {
                break;
            }
        }
        end = off;
        tail_trimmed = end < scan_end;
    }

    if !tail_trimmed
        && end < line_end
        && !ctx.is_unicode_whitespace_at(end)
        && !matches!(
            ctx.ch(end),
            b')' | b'}' | b']' | b'.' | b'!' | b'?' | b',' | b';'
        )
        && !(opener_ch != b'@'
            && matches!(ctx.ch(end), b':' | b'*' | b'_' | b'~' | b'\'' | b'"' | b'<'))
    {
        let mark = md_scan_right_for_resolved_mark(ctx, right_cursor, end, &mut right_cursor);
        if mark.is_none() || ctx.marks[mark.unwrap()].flags & MD_MARK_CLOSER == 0 {
            ctx.permissive_autolink_tail_horizon = end;
            return;
        }
    }

    ctx.marks[mark_index].beg = beg;
    ctx.marks[mark_index].end = beg;
    ctx.marks[mark_index + 1].beg = end;
    ctx.marks[mark_index + 1].end = end;
    ctx.marks[mark_index + 1].ch = opener_ch;
    md_resolve_range(ctx, mark_index, mark_index + 1);
}

fn md_analyze_marks(
    ctx: &mut Ctx,
    lines: &[Line],
    mark_beg: usize,
    mark_end: usize,
    mark_chars: &[u8],
    noskip_mark_chars: Option<&[u8]>,
) {
    let mut i = mark_beg;
    let mut last_end = lines[0].beg;

    while i < mark_end {
        let mark = &ctx.marks[i];

        if mark.flags & MD_MARK_RESOLVED != 0 {
            if mark.flags & MD_MARK_OPENER != 0
                && (noskip_mark_chars.is_none() || !noskip_mark_chars.unwrap().contains(&mark.ch))
            {
                i = mark.next as usize + 1;
            } else {
                i += 1;
            }
            continue;
        }

        if !mark_chars.contains(&mark.ch) {
            i += 1;
            continue;
        }

        if mark.beg < last_end {
            i += 1;
            continue;
        }

        match mark.ch {
            b'[' | b'!' | b']' => md_analyze_bracket(ctx, i),
            b'&' => md_analyze_entity(ctx, i),
            b'_' | b'*' => md_analyze_emph(ctx, i),
            b'$' => md_analyze_dollar(ctx, i),
            b'.' | b':' | b'@' => md_analyze_permissive_autolink(ctx, i),
            b'|' => {
                if mark.end - mark.beg == 2 {
                    md_analyze_generic(ctx, i);
                }
            }
            b'~' | b'^' | b'=' | b'+' => md_analyze_generic(ctx, i),
            _ => {}
        }

        if ctx.marks[i].flags & MD_MARK_RESOLVED != 0 {
            if ctx.marks[i].flags & MD_MARK_OPENER != 0 {
                last_end = ctx.marks[ctx.marks[i].next as usize].end;
            } else {
                last_end = ctx.marks[i].end;
            }
        }

        i += 1;
    }
}

fn md_analyze_link_contents(ctx: &mut Ctx, lines: &[Line], mark_beg: usize, mark_end: usize) {
    let mut emph_mark_types = Vec::with_capacity(16);
    emph_mark_types.push(b'&');
    emph_mark_types.push(b'*');
    emph_mark_types.push(b'_');
    if ctx.flags & MD_FLAG_LATEXMATHSPANS != 0 {
        emph_mark_types.push(b'$');
    }
    if ctx.flags & MD_FLAG_HIGHLIGHT != 0 {
        emph_mark_types.push(b'=');
    }
    if ctx.flags & MD_FLAG_INSERT != 0 {
        emph_mark_types.push(b'+');
    }
    if ctx.flags & MD_FLAG_SPOILERS != 0 {
        emph_mark_types.push(b'|');
    }
    if ctx.flags & MD_FLAG_SUPERSCRIPTS != 0 {
        emph_mark_types.push(b'^');
    }
    if ctx.flags & (MD_FLAG_STRIKETHROUGH | MD_FLAG_SUBSCRIPTS) != 0 {
        emph_mark_types.push(b'~');
    }
    md_analyze_marks(ctx, lines, mark_beg, mark_end, &emph_mark_types, None);

    if ctx.flags & MD_FLAG_PERMISSIVEAUTOLINKS != 0 {
        let mut autolink_mark_types = Vec::with_capacity(16);
        if ctx.flags & MD_FLAG_PERMISSIVEEMAILAUTOLINKS != 0 {
            autolink_mark_types.push(b'@');
        }
        if ctx.flags & MD_FLAG_PERMISSIVEURLAUTOLINKS != 0 {
            autolink_mark_types.push(b':');
        }
        if ctx.flags & MD_FLAG_PERMISSIVEWWWAUTOLINKS != 0 {
            autolink_mark_types.push(b'.');
        }
        md_analyze_marks(
            ctx,
            lines,
            mark_beg,
            mark_end,
            &autolink_mark_types,
            Some(&emph_mark_types),
        );
    }

    for i in 0..20 {
        ctx.opener_stacks[i] = -1;
    }
}

fn md_analyze_inlines(ctx: &mut Ctx, lines: &[Line], table_mode: bool) -> R {
    ctx.marks.clear();
    for i in 0..20 {
        ctx.opener_stacks[i] = -1;
    }

    md_collect_marks(ctx, lines, table_mode)?;

    md_analyze_marks(ctx, lines, 0, ctx.marks.len(), b"[]!", None);
    md_resolve_brackets(ctx, lines)?;
    ctx.opener_stacks[14] = -1;
    ctx.unresolved_link_head = -1;
    ctx.unresolved_link_tail = -1;

    if table_mode {
        ctx.n_table_cell_boundaries = 0;
        for i in 0..ctx.marks.len() {
            if ctx.marks[i].flags & MD_MARK_RESOLVED == 0 && ctx.marks[i].ch == b'|' {
                md_analyze_table_cell_boundary(ctx, i);
            }
        }
        return Ok(());
    }

    md_analyze_link_contents(ctx, lines, 0, ctx.marks.len());
    Ok(())
}

/* ---------------- Inline rendering (phase 3) ----------------------------- */

fn md_process_inlines(ctx: &mut Ctx, lines: &[Line]) -> R {
    let mut text_type = TextType::Normal;
    let mut line_idx = 0usize;
    let mut off = lines[0].beg;
    let end = lines[lines.len() - 1].end;
    let mut enforce_hardbreak = false;

    let mut mark_idx = 0usize;
    while ctx.marks[mark_idx].flags & MD_MARK_RESOLVED == 0 {
        mark_idx += 1;
    }

    loop {
        let mark_beg = ctx.marks[mark_idx].beg;
        let tmp = if lines[line_idx].end < mark_beg {
            lines[line_idx].end
        } else {
            mark_beg
        };
        if tmp > off {
            md_text(ctx, text_type, off, tmp - off)?;
            off = tmp;
        }

        if off >= mark_beg {
            let ch = ctx.marks[mark_idx].ch;
            let flags = ctx.marks[mark_idx].flags;
            let mark_end = ctx.marks[mark_idx].end;
            match ch {
                b'\\' => {
                    if is_newline(ctx.ch(ctx.marks[mark_idx].beg + 1)) {
                        enforce_hardbreak = true;
                    } else {
                        md_text(ctx, text_type, ctx.marks[mark_idx].beg + 1, 1)?;
                    }
                }
                b' ' => {
                    md_text_slice(ctx, text_type, b" ")?;
                }
                b'`' => {
                    if flags & MD_MARK_OPENER != 0 {
                        md_enter_span(ctx, SpanType::Code, &SpanDetail::None)?;
                        text_type = TextType::Code;
                    } else {
                        md_leave_span(ctx, SpanType::Code, &SpanDetail::None)?;
                        text_type = TextType::Normal;
                    }
                }
                b'_' if ctx.flags & MD_FLAG_UNDERLINE != 0 => {
                    let mut o = off;
                    if flags & MD_MARK_OPENER != 0 {
                        while o < mark_end {
                            md_enter_span(ctx, SpanType::U, &SpanDetail::None)?;
                            o += 1;
                        }
                    } else {
                        while o < mark_end {
                            md_leave_span(ctx, SpanType::U, &SpanDetail::None)?;
                            o += 1;
                        }
                    }
                }
                b'_' | b'*' => {
                    let mut o = off;
                    if flags & MD_MARK_OPENER != 0 {
                        if (mark_end - o) % 2 != 0 {
                            md_enter_span(ctx, SpanType::Em, &SpanDetail::None)?;
                            o += 1;
                        }
                        while o + 1 < mark_end {
                            md_enter_span(ctx, SpanType::Strong, &SpanDetail::None)?;
                            o += 2;
                        }
                    } else {
                        while o + 1 < mark_end {
                            md_leave_span(ctx, SpanType::Strong, &SpanDetail::None)?;
                            o += 2;
                        }
                        if (mark_end - o) % 2 != 0 {
                            md_leave_span(ctx, SpanType::Em, &SpanDetail::None)?;
                            o += 1;
                        }
                    }
                }
                b'~' => {
                    if mark_end - ctx.marks[mark_idx].beg == 1
                        && ctx.flags & MD_FLAG_SUBSCRIPTS != 0
                    {
                        if flags & MD_MARK_OPENER != 0 {
                            md_enter_span(ctx, SpanType::Subscript, &SpanDetail::None)?;
                        } else {
                            md_leave_span(ctx, SpanType::Subscript, &SpanDetail::None)?;
                        }
                    } else if flags & MD_MARK_OPENER != 0 {
                        md_enter_span(ctx, SpanType::Del, &SpanDetail::None)?;
                    } else {
                        md_leave_span(ctx, SpanType::Del, &SpanDetail::None)?;
                    }
                }
                b'^' => {
                    if flags & MD_MARK_OPENER != 0 {
                        md_enter_span(ctx, SpanType::Superscript, &SpanDetail::None)?;
                    } else {
                        md_leave_span(ctx, SpanType::Superscript, &SpanDetail::None)?;
                    }
                }
                b'|' => {
                    if mark_end - ctx.marks[mark_idx].beg == 2 {
                        if flags & MD_MARK_OPENER != 0 {
                            md_enter_span(ctx, SpanType::Spoiler, &SpanDetail::None)?;
                        } else {
                            md_leave_span(ctx, SpanType::Spoiler, &SpanDetail::None)?;
                        }
                    }
                }
                b'=' => {
                    if mark_end - ctx.marks[mark_idx].beg == 2 {
                        if flags & MD_MARK_OPENER != 0 {
                            md_enter_span(ctx, SpanType::Mark, &SpanDetail::None)?;
                        } else {
                            md_leave_span(ctx, SpanType::Mark, &SpanDetail::None)?;
                        }
                    }
                }
                b'+' => {
                    if mark_end - ctx.marks[mark_idx].beg == 2 {
                        if flags & MD_MARK_OPENER != 0 {
                            md_enter_span(ctx, SpanType::Ins, &SpanDetail::None)?;
                        } else {
                            md_leave_span(ctx, SpanType::Ins, &SpanDetail::None)?;
                        }
                    }
                }
                b'$' => {
                    if flags & MD_MARK_OPENER != 0 {
                        let ty = if (mark_end - off) % 2 != 0 {
                            SpanType::Latexmath
                        } else {
                            SpanType::LatexmathDisplay
                        };
                        md_enter_span(ctx, ty, &SpanDetail::None)?;
                        text_type = TextType::Latexmath;
                    } else {
                        let ty = if (mark_end - off) % 2 != 0 {
                            SpanType::Latexmath
                        } else {
                            SpanType::LatexmathDisplay
                        };
                        md_leave_span(ctx, ty, &SpanDetail::None)?;
                        text_type = TextType::Normal;
                    }
                }
                b'[' | b'!' | b']' => {
                    let opener_idx = if ch != b']' {
                        mark_idx
                    } else {
                        ctx.marks[mark_idx].prev as usize
                    };
                    let closer_idx = ctx.marks[opener_idx].next as usize;
                    let opener_ch = ctx.marks[opener_idx].ch;
                    let opener_beg = ctx.marks[opener_idx].beg;
                    let opener_end = ctx.marks[opener_idx].end;
                    let closer_beg = ctx.marks[closer_idx].beg;
                    let closer_end = ctx.marks[closer_idx].end;
                    let closer_ch = ctx.marks[closer_idx].ch;

                    if ctx.marks[opener_idx].flags & MD_MARK_BRACKET_FOOTNOTEREF != 0 {
                        let index_mark = opener_idx + 1;
                        let id = ctx.marks[index_mark].beg as u32;
                        let ref_id = ctx.marks[index_mark].end as u32;
                        let label = ctx.text[opener_end..closer_beg].to_vec();
                        md_enter_leave_span_footnote_ref(ctx, id, ref_id, &label)?;
                        ctx.marks[mark_idx].end = closer_end;
                    } else if opener_ch == b'['
                        && closer_ch == b']'
                        && opener_end - opener_beg >= 2
                        && closer_end - closer_beg >= 2
                    {
                        let has_label = opener_end - opener_beg > 2;
                        let target_sz = if has_label {
                            opener_end - (opener_beg + 2)
                        } else {
                            closer_beg - opener_end
                        };
                        let target = if has_label {
                            ctx.text[opener_beg + 2..opener_beg + 2 + target_sz].to_vec()
                        } else {
                            ctx.text[opener_end..opener_end + target_sz].to_vec()
                        };
                        md_enter_leave_span_wikilink(ctx, ch != b']', &target)?;
                    } else {
                        let dest_mark = opener_idx + 1;
                        let title_mark = opener_idx + 2;
                        let dest_beg = ctx.marks[dest_mark].beg;
                        let dest_end = ctx.marks[dest_mark].end;
                        let title_label = ctx.marks[title_mark]
                            .title
                            .clone()
                            .unwrap_or(Label::Borrowed(0, 0));
                        let title = label_slice(&title_label, ctx.text).to_vec();
                        let dest = ctx.text[dest_beg..dest_end].to_vec();
                        let ty = if opener_ch == b'!' {
                            SpanType::Img
                        } else {
                            SpanType::A
                        };
                        md_enter_leave_span_a(ctx, ch != b']', ty, &dest, false, &title)?;
                    }

                    if ch == b']' {
                        while ctx.marks[mark_idx].end > lines[line_idx].end {
                            line_idx += 1;
                        }
                    }
                }
                b'<' | b'>' => {
                    if flags & MD_MARK_AUTOLINK == 0 {
                        if flags & MD_MARK_OPENER != 0 {
                            text_type = TextType::Html;
                        } else {
                            text_type = TextType::Normal;
                        }
                    } else {
                        // Autolink.
                        let opener_idx = if flags & MD_MARK_OPENER != 0 {
                            mark_idx
                        } else {
                            ctx.marks[mark_idx].prev as usize
                        };
                        let closer_idx = ctx.marks[opener_idx].next as usize;
                        let opener_ch = ctx.marks[opener_idx].ch;
                        let opener_end = ctx.marks[opener_idx].end;
                        let closer_beg = ctx.marks[closer_idx].beg;
                        let opener_flags = ctx.marks[opener_idx].flags;

                        if flags & MD_MARK_OPENER != 0 {
                            ctx.marks[closer_idx].flags |= MD_MARK_VALIDPERMISSIVEAUTOLINK;
                        }

                        let mut dest = ctx.text[opener_end..closer_beg].to_vec();
                        if opener_ch == b'.'
                            || (matches!(opener_ch, b'@' | b'<')
                                && opener_flags & MD_MARK_AUTOLINK_MISSING_MAILTO != 0)
                        {
                            let prefix: &[u8] = if opener_ch == b'.' {
                                b"http://"
                            } else {
                                b"mailto:"
                            };
                            let mut newdest = Vec::with_capacity(prefix.len() + dest.len());
                            newdest.extend_from_slice(prefix);
                            newdest.extend_from_slice(&dest);
                            dest = newdest;
                        }

                        if ctx.marks[closer_idx].flags & MD_MARK_VALIDPERMISSIVEAUTOLINK != 0 {
                            md_enter_leave_span_a(
                                ctx,
                                flags & MD_MARK_OPENER != 0,
                                SpanType::A,
                                &dest,
                                true,
                                &[],
                            )?;
                        }
                    }
                }
                b'@' | b':' | b'.' => {
                    let opener_idx = if flags & MD_MARK_OPENER != 0 {
                        mark_idx
                    } else {
                        ctx.marks[mark_idx].prev as usize
                    };
                    let closer_idx = ctx.marks[opener_idx].next as usize;
                    let opener_ch = ctx.marks[opener_idx].ch;
                    let opener_end = ctx.marks[opener_idx].end;
                    let closer_beg = ctx.marks[closer_idx].beg;
                    let opener_flags = ctx.marks[opener_idx].flags;

                    if flags & MD_MARK_OPENER != 0 {
                        ctx.marks[closer_idx].flags |= MD_MARK_VALIDPERMISSIVEAUTOLINK;
                    }

                    let mut dest = ctx.text[opener_end..closer_beg].to_vec();
                    if opener_ch == b'.'
                        || (matches!(opener_ch, b'@' | b'<')
                            && opener_flags & MD_MARK_AUTOLINK_MISSING_MAILTO != 0)
                    {
                        let prefix: &[u8] = if opener_ch == b'.' {
                            b"http://"
                        } else {
                            b"mailto:"
                        };
                        let mut newdest = Vec::with_capacity(prefix.len() + dest.len());
                        newdest.extend_from_slice(prefix);
                        newdest.extend_from_slice(&dest);
                        dest = newdest;
                    }

                    if ctx.marks[closer_idx].flags & MD_MARK_VALIDPERMISSIVEAUTOLINK != 0 {
                        md_enter_leave_span_a(
                            ctx,
                            flags & MD_MARK_OPENER != 0,
                            SpanType::A,
                            &dest,
                            true,
                            &[],
                        )?;
                    }
                }
                b'&' => {
                    md_text(
                        ctx,
                        TextType::Entity,
                        ctx.marks[mark_idx].beg,
                        mark_end - ctx.marks[mark_idx].beg,
                    )?;
                }
                b'\0' => {
                    md_text_nullchar(ctx)?;
                }
                127 => {
                    return Ok(());
                }
                _ => {}
            }

            off = ctx.marks[mark_idx].end;
            mark_idx += 1;
            while ctx.marks[mark_idx].flags & MD_MARK_RESOLVED == 0 || ctx.marks[mark_idx].beg < off
            {
                mark_idx += 1;
            }
        }

        if off >= lines[line_idx].end {
            if off >= end {
                break;
            }

            if text_type == TextType::Code || text_type == TextType::Latexmath {
                let tmp = off;
                while off < ctx.size && is_blank(ctx.ch(off)) {
                    off += 1;
                }
                if off > tmp {
                    md_text(ctx, text_type, tmp, off - tmp)?;
                }
                if off < ctx.marks[mark_idx].beg && is_newline(ctx.ch(off)) {
                    md_text_slice(ctx, text_type, b" ")?;
                }
            } else if text_type == TextType::Html {
                let mut tmp = off;
                while tmp < end && is_blank(ctx.ch(tmp)) {
                    tmp += 1;
                }
                if tmp > off {
                    md_text(ctx, TextType::Html, off, tmp - off)?;
                }
                md_text_slice(ctx, TextType::Html, b"\n")?;
            } else {
                let mut break_type = TextType::Softbr;
                if text_type == TextType::Normal {
                    if enforce_hardbreak || ctx.flags & MD_FLAG_HARD_SOFT_BREAKS != 0 {
                        break_type = TextType::Br;
                    } else {
                        while off < ctx.size && is_blank(ctx.ch(off)) {
                            off += 1;
                        }
                        if off >= lines[line_idx].end + 2
                            && ctx.ch(off - 2) == b' '
                            && ctx.ch(off - 1) == b' '
                            && is_newline(ctx.ch(off))
                        {
                            break_type = TextType::Br;
                        }
                    }
                }
                md_text_slice(ctx, break_type, b"\n")?;
            }

            line_idx += 1;
            if off < lines[line_idx].beg {
                off = lines[line_idx].beg;
            }
            enforce_hardbreak = false;
        }
    }

    Ok(())
}

/* ---------------- Processing tables -------------------------------------- */

fn md_analyze_table_alignment(ctx: &Ctx, beg: usize, end: usize, align: &mut [Align]) {
    const ALIGN_MAP: [Align; 4] = [Align::Default, Align::Left, Align::Right, Align::Center];
    let mut off = beg;
    let mut i = 0usize;
    while i < align.len() {
        let mut index = 0usize;
        while off < end && ctx.ch(off) != b'-' {
            off += 1;
        }
        if off > beg && ctx.ch(off - 1) == b':' {
            index |= 1;
        }
        while off < end && ctx.ch(off) == b'-' {
            off += 1;
        }
        if off < end && ctx.ch(off) == b':' {
            index |= 2;
        }
        align[i] = ALIGN_MAP[index];
        i += 1;
    }
}

fn md_process_table_cell(
    ctx: &mut Ctx,
    cell_type: BlockType,
    align: Align,
    mut beg: usize,
    mut end: usize,
) -> R {
    while beg < end && is_whitespace(ctx.ch(beg)) {
        beg += 1;
    }
    while end > beg && is_whitespace(ctx.ch(end - 1)) {
        end -= 1;
    }
    let det = TdDetail { align };
    let line = [Line { beg, end }];
    md_enter_block(ctx, cell_type, &BlockDetail::Td(det))?;
    md_process_normal_block_contents(ctx, &line)?;
    md_leave_block(ctx, cell_type, &BlockDetail::Td(det))
}

fn md_process_table_row(
    ctx: &mut Ctx,
    cell_type: BlockType,
    beg: usize,
    end: usize,
    align: &[Align],
) -> R {
    let col_count = align.len();
    let line = [Line { beg, end }];
    md_analyze_inlines(ctx, &line, true)?;

    let mut cell_begs = Vec::with_capacity(ctx.n_table_cell_boundaries as usize + 2);
    let mut last_mark: Option<usize> = None;

    if ctx.table_cell_boundaries_head < 0
        || ctx.marks[ctx.table_cell_boundaries_head as usize].beg > beg
    {
        cell_begs.push(beg);
    }
    let mut i = ctx.table_cell_boundaries_head;
    while i >= 0 {
        let mark = &ctx.marks[i as usize];
        let span = mark.end - mark.beg;
        for k in 0..span {
            cell_begs.push(mark.beg + k + 1);
        }
        last_mark = Some(i as usize);
        i = mark.next;
    }
    if last_mark.is_none() || ctx.marks[last_mark.unwrap()].end < end {
        cell_begs.push(end + 1);
    }

    md_enter_block(ctx, BlockType::Tr, &BlockDetail::None)?;
    let j = cell_begs.len();
    let mut c = 0usize;
    while c < j.saturating_sub(1) && c < col_count {
        md_process_table_cell(ctx, cell_type, align[c], cell_begs[c], cell_begs[c + 1] - 1)?;
        c += 1;
    }
    while c < col_count {
        md_process_table_cell(ctx, cell_type, align[c], 0, 0)?;
        c += 1;
    }
    md_leave_block(ctx, BlockType::Tr, &BlockDetail::None)?;

    ctx.table_cell_boundaries_head = -1;
    ctx.table_cell_boundaries_tail = -1;
    Ok(())
}

fn md_process_table_block_contents(ctx: &mut Ctx, col_count: usize, lines: &[Line]) -> R {
    let mut align = vec![Align::Default; col_count];
    md_analyze_table_alignment(ctx, lines[1].beg, lines[1].end, &mut align);

    md_enter_block(ctx, BlockType::Thead, &BlockDetail::None)?;
    md_process_table_row(ctx, BlockType::Th, lines[0].beg, lines[0].end, &align)?;
    md_leave_block(ctx, BlockType::Thead, &BlockDetail::None)?;

    if lines.len() > 2 {
        md_enter_block(ctx, BlockType::Tbody, &BlockDetail::None)?;
        for line_index in 2..lines.len() {
            md_process_table_row(
                ctx,
                BlockType::Td,
                lines[line_index].beg,
                lines[line_index].end,
                &align,
            )?;
        }
        md_leave_block(ctx, BlockType::Tbody, &BlockDetail::None)?;
    }
    Ok(())
}

/* ---------------- Processing blocks -------------------------------------- */

fn md_process_normal_block_contents(ctx: &mut Ctx, lines: &[Line]) -> R {
    md_analyze_inlines(ctx, lines, false)?;
    md_process_inlines(ctx, lines)
}

fn md_process_verbatim_block_contents(
    ctx: &mut Ctx,
    text_type: TextType,
    lines: &[VerbatimLine],
) -> R {
    const INDENT_CHUNK: &[u8] = b"                ";
    for line in lines {
        let mut indent = line.indent;
        while indent > INDENT_CHUNK.len() as i32 {
            md_text_slice(ctx, text_type, INDENT_CHUNK)?;
            indent -= INDENT_CHUNK.len() as i32;
        }
        if indent > 0 {
            md_text_slice(ctx, text_type, &INDENT_CHUNK[..indent as usize])?;
        }
        md_text_with_null_replacement(ctx, text_type, &ctx.text[line.beg..line.end])?;
        md_text_slice(ctx, text_type, b"\n")?;
    }
    Ok(())
}

fn md_is_verbatim_line_blank(ctx: &Ctx, line: &VerbatimLine) -> bool {
    let mut off = line.beg;
    while off < line.end && is_blank(ctx.ch(off)) {
        off += 1;
    }
    off == line.end
}

fn md_process_code_block_contents(ctx: &mut Ctx, is_fenced: bool, lines: &[VerbatimLine]) -> R {
    let mut start = 0usize;
    let mut n = lines.len();
    if is_fenced {
        start = 1;
        n -= 1;
    } else {
        while n > 0 && md_is_verbatim_line_blank(ctx, &lines[start]) {
            start += 1;
            n -= 1;
        }
        while n > 0 && md_is_verbatim_line_blank(ctx, &lines[start + n - 1]) {
            n -= 1;
        }
    }
    if n == 0 {
        return Ok(());
    }
    md_process_verbatim_block_contents(ctx, TextType::Code, &lines[start..start + n])
}

fn md_setup_fenced_code_detail(ctx: &Ctx, fence_line: &VerbatimLine) -> Result<CodeDetail, i32> {
    let mut beg = fence_line.beg;
    let mut end = fence_line.end;
    let fence_ch = ctx.ch(fence_line.beg);

    while beg < ctx.size && ctx.ch(beg) == fence_ch {
        beg += 1;
    }
    while beg < ctx.size && ctx.ch(beg) == b' ' {
        beg += 1;
    }
    while end > beg && ctx.ch(end - 1) == b' ' {
        end -= 1;
    }

    let mut det = CodeDetail::default();
    md_build_attribute(ctx, &ctx.text[beg..end], 0, &mut det.info)?;
    let mut lang_end = beg;
    while lang_end < end && !is_whitespace(ctx.ch(lang_end)) {
        lang_end += 1;
    }
    md_build_attribute(ctx, &ctx.text[beg..lang_end], 0, &mut det.lang)?;
    det.fence_char = fence_ch;
    Ok(det)
}

fn md_process_leaf_block(ctx: &mut Ctx, block: &mut Block, is_in_tight_list: bool) -> R {
    if block.btype == BlockType::Table {
        let n_cols = block.data as usize;
        let n_rows = block.n_lines as usize;
        if n_cols > 32 && n_rows > 4096 / n_cols {
            let mut table_input_size = n_rows;
            for line in &block.lines {
                table_input_size += line.end - line.beg;
            }
            if table_input_size / n_cols < n_rows / 4 {
                block.btype = BlockType::P;
            }
        }
    }

    let mut code_detail: Option<CodeDetail> = None;
    let mut detail = BlockDetail::None;
    match block.btype {
        BlockType::H => {
            detail = BlockDetail::H(HDetail { level: block.data });
        }
        BlockType::Code => {
            if block.data != 0 {
                code_detail = Some(md_setup_fenced_code_detail(ctx, &block.vlines[0])?);
                detail = BlockDetail::Code(code_detail.clone().unwrap());
            } else {
                detail = BlockDetail::Code(CodeDetail::default());
            }
        }
        BlockType::Table => {
            detail = BlockDetail::Table(TableDetail {
                col_count: block.data,
                head_row_count: 1,
                body_row_count: block.n_lines - 2,
            });
        }
        BlockType::Blank => {
            detail = BlockDetail::Blank(BlankDetail {
                line_count: block.data,
            });
        }
        _ => {}
    }

    if !is_in_tight_list || block.btype != BlockType::P {
        md_enter_block(ctx, block.btype, &detail)?;
    }

    match block.btype {
        BlockType::Hr | BlockType::Blank => {}
        BlockType::Code => md_process_code_block_contents(ctx, block.data != 0, &block.vlines)?,
        BlockType::Html => md_process_verbatim_block_contents(ctx, TextType::Html, &block.vlines)?,
        BlockType::Table => {
            md_process_table_block_contents(ctx, block.data as usize, &block.lines)?
        }
        _ => md_process_normal_block_contents(ctx, &block.lines)?,
    }

    if !is_in_tight_list || block.btype != BlockType::P {
        md_leave_block(ctx, block.btype, &detail)?;
    }
    Ok(())
}

const MD_ADMONITION_TAGS: [&str; 5] = ["note", "tip", "important", "warning", "caution"];

fn md_process_all_blocks(ctx: &mut Ctx) -> R {
    let mut loose_stack: Vec<bool> = Vec::new();
    let blocks = std::mem::take(&mut ctx.blocks);

    for mut block in blocks {
        let mut detail = BlockDetail::None;
        match block.btype {
            BlockType::Ul => {
                detail = BlockDetail::Ul(UlDetail {
                    is_tight: block.flags & MD_BLOCK_LOOSE_LIST == 0,
                    mark: block.data as u8,
                });
            }
            BlockType::Ol => {
                detail = BlockDetail::Ol(OlDetail {
                    start: block.n_lines,
                    is_tight: block.flags & MD_BLOCK_LOOSE_LIST == 0,
                    mark_delimiter: block.data as u8,
                });
            }
            BlockType::Li => {
                detail = BlockDetail::Li(LiDetail {
                    is_task: block.data != 0,
                    task_mark: block.data as u8,
                    task_mark_offset: block.n_lines as usize,
                });
            }
            BlockType::Admonition => {
                let tag = MD_ADMONITION_TAGS[block.data as usize];
                detail = BlockDetail::Admonition(AdmonitionDetail {
                    type_: Attribute {
                        text: tag.as_bytes().to_vec(),
                        substr_types: vec![TextType::Normal],
                        substr_offsets: vec![0, tag.len()],
                    },
                });
            }
            _ => {}
        }

        if block.flags & MD_BLOCK_CONTAINER != 0 {
            if block.flags & MD_BLOCK_CONTAINER_CLOSER != 0 {
                md_leave_block(ctx, block.btype, &detail)?;
                if matches!(
                    block.btype,
                    BlockType::Ul | BlockType::Ol | BlockType::Quote | BlockType::Admonition
                ) {
                    loose_stack.pop();
                }
            }
            if block.flags & MD_BLOCK_CONTAINER_OPENER != 0 {
                md_enter_block(ctx, block.btype, &detail)?;
                if matches!(block.btype, BlockType::Ul | BlockType::Ol) {
                    loose_stack.push(block.flags & MD_BLOCK_LOOSE_LIST != 0);
                } else if matches!(block.btype, BlockType::Quote | BlockType::Admonition) {
                    loose_stack.push(true);
                }
            }
        } else {
            let is_in_tight_list = loose_stack.last().map_or(false, |&loose| !loose);
            md_process_leaf_block(ctx, &mut block, is_in_tight_list)?;
        }
    }

    Ok(())
}

/* ---------------- Grouping lines into blocks ------------------------------ */

fn md_start_new_block(ctx: &mut Ctx, line: &LineAnalysis) -> R {
    let btype = match line.ltype {
        LineType::Hr => BlockType::Hr,
        LineType::Atxheader | LineType::Setextheader => BlockType::H,
        LineType::Fencedcode | LineType::Indentedcode => BlockType::Code,
        LineType::Text => BlockType::P,
        LineType::Html => BlockType::Html,
        _ => unreachable!(),
    };
    ctx.blocks.push(Block {
        btype,
        flags: 0,
        data: line.data,
        n_lines: 0,
        lines: Vec::new(),
        vlines: Vec::new(),
    });
    ctx.current_block = Some(ctx.blocks.len() - 1);
    Ok(())
}

fn md_add_line_into_current_block(ctx: &mut Ctx, analysis: &LineAnalysis) -> R {
    let idx = ctx.current_block.unwrap();
    let block = &mut ctx.blocks[idx];
    if block.btype == BlockType::Code || block.btype == BlockType::Html {
        block.vlines.push(VerbatimLine {
            indent: analysis.indent as i32,
            beg: analysis.beg,
            end: analysis.end,
        });
    } else {
        block.lines.push(Line {
            beg: analysis.beg,
            end: analysis.end,
        });
    }
    block.n_lines += 1;
    Ok(())
}

fn md_flush_blank_lines(ctx: &mut Ctx) -> R {
    if ctx.n_blank_lines == 0 {
        return Ok(());
    }
    ctx.blocks.push(Block {
        btype: BlockType::Blank,
        flags: 0,
        data: ctx.n_blank_lines,
        n_lines: 0,
        lines: Vec::new(),
        vlines: Vec::new(),
    });
    ctx.n_blank_lines = 0;
    Ok(())
}

fn md_push_container_bytes(ctx: &mut Ctx, btype: BlockType, start: u32, data: u32, flags: u8) -> R {
    md_flush_blank_lines(ctx)?;
    md_end_current_block(ctx)?;
    ctx.blocks.push(Block {
        btype,
        flags,
        data,
        n_lines: start,
        lines: Vec::new(),
        vlines: Vec::new(),
    });
    Ok(())
}

fn md_consume_link_reference_definitions(ctx: &mut Ctx) -> R {
    let idx = ctx.current_block.unwrap();
    let mut n = 0usize;
    let mut inject_hr = false;
    let mut ignored1 = 0usize;
    let mut ignored2 = 0usize;
    let mut lines = std::mem::take(&mut ctx.blocks[idx].lines);
    let n_lines = lines.len();

    while n < n_lines {
        let mut n_consumed = 0i32;
        let line0 = lines[n];
        if ctx.flags & MD_FLAG_FOOTNOTES != 0
            && line0.beg + 1 < ctx.size
            && ctx.ch(line0.beg) == b'['
            && ctx.ch(line0.beg + 1) == b'^'
        {
            n_consumed = md_is_footnote_definition(ctx, &lines[n..])?;
        }
        if n_consumed == 0 {
            n_consumed = md_is_link_reference_definition(ctx, &lines[n..])?;
        }
        if n_consumed == 0 {
            break;
        }
        n += n_consumed as usize;
    }

    if n == 0 {
        ctx.blocks[idx].lines = lines;
        return Ok(());
    }

    if n < n_lines && md_is_hr_line(ctx, lines[n].beg, &mut ignored1, &mut ignored2) {
        inject_hr = true;
        n += 1;
    }

    let hr_block = Block {
        btype: BlockType::Hr,
        flags: 0,
        data: 0,
        n_lines: 0,
        lines: Vec::new(),
        vlines: Vec::new(),
    };

    if n == n_lines {
        ctx.blocks.pop();
        ctx.current_block = None;
        if inject_hr {
            ctx.blocks.push(hr_block);
        }
    } else {
        lines.drain(0..n);
        ctx.blocks[idx].lines = lines;
        ctx.blocks[idx].n_lines -= n as u32;
        if inject_hr {
            ctx.blocks.insert(idx, hr_block);
            ctx.current_block = Some(idx + 1);
        }
    }

    Ok(())
}

fn md_end_current_block(ctx: &mut Ctx) -> R {
    let Some(idx) = ctx.current_block else {
        return Ok(());
    };

    {
        let block = &ctx.blocks[idx];
        if block.btype == BlockType::P
            || (block.btype == BlockType::H && block.flags & MD_BLOCK_SETEXT_HEADER != 0)
        {
            if block.lines[0].beg < ctx.size && ctx.ch(block.lines[0].beg) == b'[' {
                md_consume_link_reference_definitions(ctx)?;
                if ctx.current_block.is_none() {
                    return Ok(());
                }
            }
        }
    }

    let idx = ctx.current_block.unwrap();
    let block = &mut ctx.blocks[idx];
    if block.btype == BlockType::H && block.flags & MD_BLOCK_SETEXT_HEADER != 0 {
        let n_lines = block.n_lines;
        if n_lines > 1 {
            block.n_lines -= 1;
            block.lines.pop();
        } else {
            block.btype = BlockType::P;
            return Ok(());
        }
    }

    ctx.current_block = None;
    Ok(())
}

/* ---------------- Line analysis ------------------------------------------ */

fn md_is_hr_line(ctx: &Ctx, beg: usize, p_end: &mut usize, p_killer: &mut usize) -> bool {
    let mut off = beg + 1;
    let mut n = 1i32;

    if !matches!(ctx.ch(beg), b'-' | b'_' | b'*') {
        return false;
    }

    while off < ctx.size
        && (ctx.ch(off) == ctx.ch(beg) || ctx.ch(off) == b' ' || ctx.ch(off) == b'\t')
    {
        if ctx.ch(off) == ctx.ch(beg) {
            n += 1;
        }
        off += 1;
    }

    if n < 3 {
        *p_killer = off;
        return false;
    }

    if off < ctx.size && !is_newline(ctx.ch(off)) {
        *p_killer = off;
        return false;
    }

    *p_end = off;
    true
}

fn md_is_atxheader_line(
    ctx: &Ctx,
    beg: usize,
    p_beg: &mut usize,
    p_end: &mut usize,
    p_level: &mut u32,
) -> bool {
    let mut off = beg + 1;
    while off < ctx.size && ctx.ch(off) == b'#' && off - beg < 7 {
        off += 1;
    }
    let n = off - beg;
    if n > 6 {
        return false;
    }
    *p_level = n as u32;

    if ctx.flags & MD_FLAG_PERMISSIVEATXHEADERS == 0
        && off < ctx.size
        && !is_blank(ctx.ch(off))
        && !is_newline(ctx.ch(off))
    {
        return false;
    }

    while off < ctx.size && is_blank(ctx.ch(off)) {
        off += 1;
    }
    *p_beg = off;
    *p_end = off;
    true
}

fn md_is_setext_underline(ctx: &Ctx, beg: usize, p_end: &mut usize, p_level: &mut u32) -> bool {
    let mut off = beg + 1;
    while off < ctx.size && ctx.ch(off) == ctx.ch(beg) {
        off += 1;
    }
    while off < ctx.size && is_blank(ctx.ch(off)) {
        off += 1;
    }
    if off < ctx.size && !is_newline(ctx.ch(off)) {
        return false;
    }
    *p_level = if ctx.ch(beg) == b'=' { 1 } else { 2 };
    *p_end = off;
    true
}

fn md_is_table_underline(ctx: &Ctx, beg: usize, p_end: &mut usize, p_col_count: &mut u32) -> bool {
    let mut off = beg;
    let mut found_pipe = false;
    let mut col_count = 0u32;

    if off < ctx.size && ctx.ch(off) == b'|' {
        found_pipe = true;
        off += 1;
        while off < ctx.size && is_whitespace(ctx.ch(off)) {
            off += 1;
        }
    }

    loop {
        let mut delimited = false;

        if off < ctx.size && ctx.ch(off) == b':' {
            off += 1;
        }
        if off >= ctx.size || ctx.ch(off) != b'-' {
            return false;
        }
        while off < ctx.size && ctx.ch(off) == b'-' {
            off += 1;
        }
        if off < ctx.size && ctx.ch(off) == b':' {
            off += 1;
        }

        col_count += 1;

        while off < ctx.size && is_whitespace(ctx.ch(off)) {
            off += 1;
        }
        if off < ctx.size && ctx.ch(off) == b'|' {
            delimited = true;
            found_pipe = true;
            off += 1;
            while off < ctx.size && is_whitespace(ctx.ch(off)) {
                off += 1;
            }
        }

        if off >= ctx.size || is_newline(ctx.ch(off)) {
            break;
        }
        if !delimited {
            return false;
        }
    }

    if !found_pipe {
        return false;
    }

    *p_end = off;
    *p_col_count = col_count;
    true
}

fn md_is_opening_code_fence(ctx: &mut Ctx, beg: usize, p_end: &mut usize) -> bool {
    let mut off = beg;
    while off < ctx.size && ctx.ch(off) == ctx.ch(beg) {
        off += 1;
    }
    if off - beg < 3 {
        return false;
    }
    ctx.code_fence_length = off - beg;

    while off < ctx.size && ctx.ch(off) == b' ' {
        off += 1;
    }
    while off < ctx.size && !is_newline(ctx.ch(off)) {
        if ctx.ch(beg) == b'`' && ctx.ch(off) == b'`' {
            return false;
        }
        off += 1;
    }
    *p_end = off;
    true
}

fn md_is_closing_code_fence(ctx: &Ctx, ch: u8, beg: usize, p_end: &mut usize) -> bool {
    let mut off = beg;
    let mut ret = false;

    while off < ctx.size && ctx.ch(off) == ch {
        off += 1;
    }
    if off - beg < ctx.code_fence_length {
        *p_end = off;
        return false;
    }

    while off < ctx.size && matches!(ctx.ch(off), b' ' | b'\t') {
        off += 1;
    }
    if off < ctx.size && !is_newline(ctx.ch(off)) {
        *p_end = off;
        return false;
    }
    ret = true;

    *p_end = off;
    ret
}

const T1: &[&[u8]] = &[b"pre", b"script", b"style", b"textarea"];
const A6: &[&[u8]] = &[b"address", b"article", b"aside"];
const B6: &[&[u8]] = &[b"base", b"basefont", b"blockquote", b"body"];
const C6: &[&[u8]] = &[b"caption", b"center", b"col", b"colgroup"];
const D6: &[&[u8]] = &[b"dd", b"details", b"dialog", b"dir", b"div", b"dl", b"dt"];
const F6: &[&[u8]] = &[
    b"fieldset",
    b"figcaption",
    b"figure",
    b"footer",
    b"form",
    b"frame",
    b"frameset",
];
const H6: &[&[u8]] = &[
    b"h1", b"h2", b"h3", b"h4", b"h5", b"h6", b"head", b"header", b"hr", b"html",
];
const I6: &[&[u8]] = &[b"iframe"];
const L6: &[&[u8]] = &[b"legend", b"li", b"link"];
const M6: &[&[u8]] = &[b"main", b"menu", b"menuitem"];
const N6: &[&[u8]] = &[b"nav", b"noframes"];
const O6: &[&[u8]] = &[b"ol", b"optgroup", b"option"];
const P6: &[&[u8]] = &[b"p", b"param"];
const S6: &[&[u8]] = &[b"search", b"section", b"summary"];
const T6: &[&[u8]] = &[
    b"table", b"tbody", b"td", b"tfoot", b"th", b"thead", b"title", b"tr", b"track",
];
const U6: &[&[u8]] = &[b"ul"];
const XX: &[&[u8]] = &[];
const MAP6: [&[&[u8]]; 26] = [
    A6, B6, C6, D6, XX, F6, XX, H6, I6, XX, XX, L6, M6, N6, O6, P6, XX, XX, S6, T6, U6, XX, XX, XX,
    XX, XX,
];

fn md_is_html_block_start_condition(ctx: &Ctx, beg: usize) -> i32 {
    let mut off = beg + 1;

    for tag in T1 {
        if off + tag.len() <= ctx.size {
            if ascii_case_eq(&ctx.str_(off), tag, tag.len()) {
                let tmp = off + tag.len();
                if tmp >= ctx.size
                    || is_blank(ctx.ch(tmp))
                    || is_newline(ctx.ch(tmp))
                    || ctx.ch(tmp) == b'>'
                {
                    return 1;
                }
                if tmp + 1 < ctx.size && ctx.ch(tmp) == b'/' && ctx.ch(tmp + 1) == b'>' {
                    return 0;
                }
            }
        }
    }

    if off + 3 < ctx.size
        && ctx.ch(off) == b'!'
        && ctx.ch(off + 1) == b'-'
        && ctx.ch(off + 2) == b'-'
    {
        return 2;
    }
    if off < ctx.size && ctx.ch(off) == b'?' {
        return 3;
    }
    if off < ctx.size && ctx.ch(off) == b'!' {
        if off + 1 < ctx.size && is_alpha(ctx.ch(off + 1)) {
            return 4;
        }
        if off + 8 < ctx.size && ascii_eq(&ctx.str_(off), b"![CDATA[", 8) {
            return 5;
        }
    }

    if off + 1 < ctx.size
        && (is_alpha(ctx.ch(off)) || (ctx.ch(off) == b'/' && is_alpha(ctx.ch(off + 1))))
    {
        let mut off2 = off;
        if ctx.ch(off2) == b'/' {
            off2 += 1;
        }
        let slot = if is_upper(ctx.ch(off2)) {
            (ctx.ch(off2) - b'A') as usize
        } else {
            (ctx.ch(off2) - b'a') as usize
        };
        let tags = MAP6[slot];
        for tag in tags {
            if off2 + tag.len() <= ctx.size {
                if ascii_case_eq(&ctx.str_(off2), tag, tag.len()) {
                    let tmp = off2 + tag.len();
                    if tmp >= ctx.size {
                        return 6;
                    }
                    if is_blank(ctx.ch(tmp)) || is_newline(ctx.ch(tmp)) || ctx.ch(tmp) == b'>' {
                        return 6;
                    }
                    if tmp + 1 < ctx.size && ctx.ch(tmp) == b'/' && ctx.ch(tmp + 1) == b'>' {
                        return 6;
                    }
                    continue;
                }
            }
        }
    }

    if off + 1 < ctx.size {
        let mut end = 0usize;
        if md_is_html_tag(ctx, None, beg, ctx.size, &mut end) {
            while end < ctx.size && is_whitespace(ctx.ch(end)) {
                end += 1;
            }
            if end >= ctx.size || is_newline(ctx.ch(end)) {
                return 7;
            }
        }
    }

    0
}

fn md_line_contains(ctx: &Ctx, beg: usize, what: &[u8], p_end: &mut usize) -> bool {
    let what_len = what.len();
    let mut i = beg;
    while i + what_len < ctx.size {
        if is_newline(ctx.ch(i)) {
            break;
        }
        if ascii_eq(&ctx.str_(i), what, what_len) {
            *p_end = i + what_len;
            return true;
        }
        i += 1;
    }
    *p_end = i;
    false
}

fn md_is_html_block_end_condition(ctx: &Ctx, beg: usize, p_end: &mut usize) -> i32 {
    match ctx.html_block_type {
        1 => {
            let mut off = beg;
            while off + 1 < ctx.size && !is_newline(ctx.ch(off)) {
                if ctx.ch(off) == b'<' && ctx.ch(off + 1) == b'/' {
                    for tag in T1 {
                        if off + 2 + tag.len() < ctx.size {
                            if ascii_case_eq(&ctx.str_(off + 2), tag, tag.len())
                                && ctx.ch(off + 2 + tag.len()) == b'>'
                            {
                                *p_end = off + 2 + tag.len() + 1;
                                return 1;
                            }
                        }
                    }
                }
                off += 1;
            }
            *p_end = off;
            0
        }
        2 => {
            if md_line_contains(ctx, beg, b"-->", p_end) {
                2
            } else {
                0
            }
        }
        3 => {
            if md_line_contains(ctx, beg, b"?>", p_end) {
                3
            } else {
                0
            }
        }
        4 => {
            if md_line_contains(ctx, beg, b">", p_end) {
                4
            } else {
                0
            }
        }
        5 => {
            if md_line_contains(ctx, beg, b"]]>", p_end) {
                5
            } else {
                0
            }
        }
        6 | 7 => {
            if beg >= ctx.size || is_newline(ctx.ch(beg)) {
                *p_end = beg;
                return ctx.html_block_type;
            }
            0
        }
        _ => 0,
    }
}

fn md_is_container_compatible(pivot: &Container, container: &Container) -> bool {
    if container.ch == b'>' {
        return false;
    }
    if container.ch != pivot.ch {
        return false;
    }
    if container.mark_indent > pivot.contents_indent {
        return false;
    }
    true
}

fn md_push_container(ctx: &mut Ctx, container: &Container) -> R {
    ctx.containers.push(*container);
    Ok(())
}

fn md_enter_child_containers(ctx: &mut Ctx, n_children: i32) -> R {
    let n = ctx.containers.len();
    for i in (n - n_children as usize)..n {
        let c = ctx.containers[i];
        let mut is_ordered_list = false;
        match c.ch {
            b')' | b'.' => {
                is_ordered_list = true;
                md_end_current_block(ctx)?;
                ctx.containers[i].block_byte_off = ctx.blocks.len();
                md_push_container_bytes(
                    ctx,
                    BlockType::Ol,
                    c.start,
                    c.ch as u32,
                    MD_BLOCK_CONTAINER_OPENER,
                )?;
                md_push_container_bytes(
                    ctx,
                    BlockType::Li,
                    c.task_mark_off as u32,
                    if c.is_task {
                        ctx.ch(c.task_mark_off) as u32
                    } else {
                        0
                    },
                    MD_BLOCK_CONTAINER_OPENER,
                )?;
                ctx.containers[i].li_block_byte_end = ctx.blocks.len();
            }
            b'-' | b'+' | b'*' => {
                md_end_current_block(ctx)?;
                ctx.containers[i].block_byte_off = ctx.blocks.len();
                md_push_container_bytes(
                    ctx,
                    BlockType::Ul,
                    c.start,
                    c.ch as u32,
                    MD_BLOCK_CONTAINER_OPENER,
                )?;
                md_push_container_bytes(
                    ctx,
                    BlockType::Li,
                    c.task_mark_off as u32,
                    if c.is_task {
                        ctx.ch(c.task_mark_off) as u32
                    } else {
                        0
                    },
                    MD_BLOCK_CONTAINER_OPENER,
                )?;
                ctx.containers[i].li_block_byte_end = ctx.blocks.len();
            }
            b'>' => {
                md_push_container_bytes(
                    ctx,
                    if c.is_admonition {
                        BlockType::Admonition
                    } else {
                        BlockType::Quote
                    },
                    0,
                    c.admonition_type as u32,
                    MD_BLOCK_CONTAINER_OPENER,
                )?;
            }
            _ => unreachable!(),
        }
        let _ = is_ordered_list;
    }
    Ok(())
}

fn md_leave_child_containers(ctx: &mut Ctx, n_keep: i32) -> R {
    while ctx.containers.len() as i32 > n_keep {
        let c = ctx.containers[ctx.containers.len() - 1];
        match c.ch {
            b')' | b'.' => {
                md_push_container_bytes(
                    ctx,
                    BlockType::Li,
                    c.task_mark_off as u32,
                    if c.is_task {
                        ctx.ch(c.task_mark_off) as u32
                    } else {
                        0
                    },
                    MD_BLOCK_CONTAINER_CLOSER,
                )?;
                md_push_container_bytes(
                    ctx,
                    BlockType::Ol,
                    0,
                    c.ch as u32,
                    MD_BLOCK_CONTAINER_CLOSER,
                )?;
            }
            b'-' | b'+' | b'*' => {
                md_push_container_bytes(
                    ctx,
                    BlockType::Li,
                    c.task_mark_off as u32,
                    if c.is_task {
                        ctx.ch(c.task_mark_off) as u32
                    } else {
                        0
                    },
                    MD_BLOCK_CONTAINER_CLOSER,
                )?;
                md_push_container_bytes(
                    ctx,
                    BlockType::Ul,
                    0,
                    c.ch as u32,
                    MD_BLOCK_CONTAINER_CLOSER,
                )?;
            }
            b'>' => {
                md_push_container_bytes(
                    ctx,
                    if c.is_admonition {
                        BlockType::Admonition
                    } else {
                        BlockType::Quote
                    },
                    0,
                    c.admonition_type as u32,
                    MD_BLOCK_CONTAINER_CLOSER,
                )?;
            }
            _ => unreachable!(),
        }
        ctx.containers.pop();
    }
    Ok(())
}

fn md_is_container_mark(
    ctx: &Ctx,
    indent: u32,
    beg: usize,
    p_end: &mut usize,
    p_container: &mut Container,
) -> bool {
    let mut off = beg;
    let max_end;

    if off >= ctx.size || indent >= ctx.code_indent_offset {
        return false;
    }

    if ctx.ch(off) == b'>' {
        off += 1;
        p_container.ch = b'>';
        p_container.is_loose = false;
        p_container.is_task = false;
        p_container.mark_indent = indent;
        p_container.contents_indent = indent + 1;
        *p_end = off;
        return true;
    }

    if matches!(ctx.ch(off), b'-' | b'+' | b'*')
        && (off + 1 >= ctx.size || is_blank(ctx.ch(off + 1)) || is_newline(ctx.ch(off + 1)))
    {
        p_container.ch = ctx.ch(off);
        p_container.is_loose = false;
        p_container.is_task = false;
        p_container.mark_indent = indent;
        p_container.contents_indent = indent + 1;
        *p_end = off + 1;
        return true;
    }

    max_end = (off + 9).min(ctx.size);
    p_container.start = 0;
    while off < max_end && is_digit(ctx.ch(off)) {
        p_container.start = p_container.start * 10 + (ctx.ch(off) - b'0') as u32;
        off += 1;
    }
    if off > beg
        && off < ctx.size
        && matches!(ctx.ch(off), b'.' | b')')
        && (off + 1 >= ctx.size || is_blank(ctx.ch(off + 1)) || is_newline(ctx.ch(off + 1)))
    {
        p_container.ch = ctx.ch(off);
        p_container.is_loose = false;
        p_container.is_task = false;
        p_container.mark_indent = indent;
        p_container.contents_indent = indent + (off - beg) as u32 + 1;
        *p_end = off + 1;
        return true;
    }

    false
}

fn md_line_indentation(ctx: &Ctx, total_indent: u32, beg: usize, p_end: &mut usize) -> u32 {
    let mut off = beg;
    let mut indent = total_indent;
    while off < ctx.size && is_blank(ctx.ch(off)) {
        if ctx.ch(off) == b'\t' {
            indent = (indent + 4) & !3;
        } else {
            indent += 1;
        }
        off += 1;
    }
    *p_end = off;
    indent - total_indent
}

fn md_analyze_line(
    ctx: &mut Ctx,
    beg: usize,
    p_end: &mut usize,
    pivot_line: &LineAnalysis,
    line: &mut LineAnalysis,
) -> R {
    let mut total_indent = 0u32;
    let mut n_parents = 0i32;
    let mut n_brothers = 0i32;
    let mut n_children = 0i32;
    let mut container = Container::default();
    let prev_line_has_list_loosening_effect = ctx.last_line_has_list_loosening_effect;
    let mut off = beg;
    let mut hr_killer = 0usize;
    let mut n_implicit_parents_beg = 0i32;
    let mut n_implicit_parents_end = 0i32;
    let mut pivot_line = pivot_line;

    line.indent = md_line_indentation(ctx, total_indent, off, &mut off);
    total_indent += line.indent;
    line.beg = off;
    line.enforce_new_block = false;

    while n_parents < ctx.containers.len() as i32 {
        let c = ctx.containers[n_parents as usize];
        if c.ch == b'>'
            && line.indent < ctx.code_indent_offset
            && off < ctx.size
            && ctx.ch(off) == b'>'
        {
            off += 1;
            total_indent += 1;
            line.indent = md_line_indentation(ctx, total_indent, off, &mut off);
            total_indent += line.indent;
            if line.indent > 0 {
                line.indent -= 1;
            }
            line.beg = off;
        } else if c.ch != b'>' && line.indent >= c.contents_indent {
            line.indent -= c.contents_indent;
        } else {
            break;
        }
        n_parents += 1;
    }

    if off >= ctx.size || is_newline(ctx.ch(off)) {
        if n_brothers + n_children == 0 {
            n_implicit_parents_beg = n_parents;
            while n_parents < ctx.containers.len() as i32
                && ctx.containers[n_parents as usize].ch != b'>'
            {
                if ctx.last_n_implicit_parents_beg <= n_parents
                    && n_parents <= ctx.last_n_implicit_parents_end
                    && ctx.last_n_implicit_parents_end - ctx.last_n_implicit_parents_beg > 0
                {
                    n_parents = ctx.last_n_implicit_parents_end;
                    break;
                }
                n_parents += 1;
            }
            n_implicit_parents_end = n_parents;
        }
    }

    loop {
        if pivot_line.ltype == LineType::Fencedcode {
            line.beg = off;
            if line.indent < ctx.code_indent_offset {
                if md_is_closing_code_fence(ctx, ctx.ch(pivot_line.beg), off, &mut off) {
                    line.ltype = LineType::Blank;
                    ctx.last_line_has_list_loosening_effect = false;
                    break;
                }
            }
            if n_parents == ctx.containers.len() as i32 {
                if line.indent > pivot_line.indent {
                    line.indent -= pivot_line.indent;
                } else {
                    line.indent = 0;
                }
                line.ltype = LineType::Fencedcode;
                break;
            }
        }

        if pivot_line.ltype == LineType::Html && ctx.html_block_type > 0 {
            if n_parents < ctx.containers.len() as i32 {
                ctx.html_block_type = 0;
            } else {
                let html_block_type = md_is_html_block_end_condition(ctx, off, &mut off);
                if html_block_type > 0 {
                    ctx.html_block_type = 0;
                    if html_block_type == 6 || html_block_type == 7 {
                        line.ltype = LineType::Blank;
                        line.indent = 0;
                        break;
                    }
                }
                line.ltype = LineType::Html;
                n_parents = ctx.containers.len() as i32;
                break;
            }
        }

        if off >= ctx.size || is_newline(ctx.ch(off)) {
            if pivot_line.ltype == LineType::Indentedcode
                && n_parents == ctx.containers.len() as i32
            {
                line.ltype = LineType::Indentedcode;
                if line.indent > ctx.code_indent_offset {
                    line.indent -= ctx.code_indent_offset;
                } else {
                    line.indent = 0;
                }
                ctx.last_line_has_list_loosening_effect = false;
            } else {
                line.ltype = LineType::Blank;
                ctx.consecutive_blank_lines += 1;
                ctx.last_line_has_list_loosening_effect = n_parents > 0
                    && n_brothers + n_children == 0
                    && ctx.containers[(n_parents - 1) as usize].ch != b'>';
            }
            break;
        } else {
            if ctx.consecutive_blank_lines >= 2 {
                if n_parents > 0
                    && n_parents == ctx.containers.len() as i32
                    && ctx.containers[(n_parents - 1) as usize].ch != b'>'
                    && n_brothers + n_children == 0
                    && ctx.current_block.is_none()
                    && ctx.blocks.len()
                        == ctx.containers[(n_parents - 1) as usize].li_block_byte_end
                    && !ctx.containers[(n_parents - 1) as usize].li_has_content
                {
                    line.indent += ctx.containers[(n_parents - 1) as usize].contents_indent;
                    n_parents -= 1;
                }
            }
            ctx.consecutive_blank_lines = 0;
            ctx.last_line_has_list_loosening_effect = false;
        }

        if line.indent < ctx.code_indent_offset
            && pivot_line.ltype == LineType::Text
            && off < ctx.size
            && matches!(ctx.ch(off), b'=' | b'-')
            && n_parents == ctx.containers.len() as i32
        {
            let mut level = 0u32;
            if md_is_setext_underline(ctx, off, &mut off, &mut level) {
                line.ltype = LineType::Setextunderline;
                line.data = level;
                break;
            }
        }

        if line.indent < ctx.code_indent_offset && off < ctx.size && off >= hr_killer {
            if md_is_hr_line(ctx, off, &mut off, &mut hr_killer) {
                line.ltype = LineType::Hr;
                break;
            }
        }

        if n_parents < ctx.containers.len() as i32 && n_brothers + n_children == 0 {
            let mut tmp = 0usize;
            let mut c = Container::default();
            if md_is_container_mark(ctx, line.indent, off, &mut tmp, &mut c)
                && md_is_container_compatible(&ctx.containers[n_parents as usize], &c)
            {
                pivot_line = &DUMMY_BLANK_LINE;
                off = tmp;
                total_indent += c.contents_indent - c.mark_indent;
                line.indent = md_line_indentation(ctx, total_indent, off, &mut off);
                total_indent += line.indent;
                line.beg = off;
                if off >= ctx.size || is_newline(ctx.ch(off)) {
                    c.contents_indent += 1;
                } else if line.indent <= ctx.code_indent_offset {
                    c.contents_indent += line.indent;
                    line.indent = 0;
                } else {
                    c.contents_indent += 1;
                    line.indent -= 1;
                }
                ctx.containers[n_parents as usize].mark_indent = c.mark_indent;
                ctx.containers[n_parents as usize].contents_indent = c.contents_indent;
                container = c;
                n_brothers += 1;
                continue;
            }
        }

        if line.indent >= ctx.code_indent_offset && pivot_line.ltype != LineType::Text {
            line.ltype = LineType::Indentedcode;
            line.indent -= ctx.code_indent_offset;
            line.data = 0;
            break;
        }

        if line.indent < ctx.code_indent_offset {
            let mut c = Container::default();
            if md_is_container_mark(ctx, line.indent, off, &mut off, &mut c) {
                let is_noop1 = pivot_line.ltype == LineType::Text
                    && n_parents == ctx.containers.len() as i32
                    && (off >= ctx.size || is_newline(ctx.ch(off)))
                    && c.ch != b'>';
                let is_noop2 = pivot_line.ltype == LineType::Text
                    && n_parents == ctx.containers.len() as i32
                    && matches!(c.ch, b'.' | b')')
                    && c.start != 1;
                if !is_noop1 && !is_noop2 {
                    total_indent += c.contents_indent - c.mark_indent;
                    line.indent = md_line_indentation(ctx, total_indent, off, &mut off);
                    total_indent += line.indent;
                    line.beg = off;
                    line.data = c.ch as u32;
                    if off >= ctx.size || is_newline(ctx.ch(off)) {
                        c.contents_indent += 1;
                    } else if line.indent <= ctx.code_indent_offset {
                        c.contents_indent += line.indent;
                        line.indent = 0;
                    } else {
                        c.contents_indent += 1;
                        line.indent -= 1;
                    }
                    if n_brothers + n_children == 0 {
                        pivot_line = &DUMMY_BLANK_LINE;
                    }
                    if n_children == 0 {
                        md_leave_child_containers(ctx, n_parents + n_brothers)?;
                    }
                    n_children += 1;
                    container = c;
                    md_push_container(ctx, &container)?;
                    continue;
                }
            }
        }

        if pivot_line.ltype == LineType::Table && n_parents == ctx.containers.len() as i32 {
            line.ltype = LineType::Table;
            break;
        }

        if line.indent < ctx.code_indent_offset && off < ctx.size && ctx.ch(off) == b'#' {
            let mut level = 0u32;
            if md_is_atxheader_line(ctx, off, &mut line.beg, &mut off, &mut level) {
                line.ltype = LineType::Atxheader;
                line.data = level;
                break;
            }
        }

        if line.indent < ctx.code_indent_offset
            && off < ctx.size
            && matches!(ctx.ch(off), b'`' | b'~')
        {
            if md_is_opening_code_fence(ctx, off, &mut off) {
                line.ltype = LineType::Fencedcode;
                line.data = 1;
                line.enforce_new_block = true;
                break;
            }
        }

        if off < ctx.size && ctx.ch(off) == b'<' && ctx.flags & MD_FLAG_NOHTMLBLOCKS == 0 {
            ctx.html_block_type = md_is_html_block_start_condition(ctx, off);
            if ctx.html_block_type == 7 && pivot_line.ltype == LineType::Text {
                ctx.html_block_type = 0;
            }
            if ctx.html_block_type > 0 {
                if md_is_html_block_end_condition(ctx, off, &mut off) == ctx.html_block_type {
                    ctx.html_block_type = 0;
                }
                line.enforce_new_block = true;
                line.ltype = LineType::Html;
                break;
            }
        }

        if ctx.flags & MD_FLAG_TABLES != 0
            && pivot_line.ltype == LineType::Text
            && off < ctx.size
            && matches!(ctx.ch(off), b'|' | b'-' | b':')
            && n_parents == ctx.containers.len() as i32
        {
            let mut col_count = 0u32;
            if let Some(idx) = ctx.current_block {
                if ctx.blocks[idx].n_lines == 1
                    && md_is_table_underline(ctx, off, &mut off, &mut col_count)
                {
                    line.data = col_count;
                    line.ltype = LineType::Tableunderline;
                    break;
                }
            }
        }

        line.ltype = LineType::Text;
        if pivot_line.ltype == LineType::Text && n_brothers + n_children == 0 {
            n_parents = ctx.containers.len() as i32;
        }

        if ctx.flags & MD_FLAG_TASKLISTS != 0
            && n_brothers + n_children > 0
            && matches!(
                ctx.containers[ctx.containers.len() - 1].ch,
                b'-' | b'+' | b'*' | b'.' | b')'
            )
        {
            let mut tmp = off;
            while tmp < ctx.size && tmp < off + 3 && is_blank(ctx.ch(tmp)) {
                tmp += 1;
            }
            if tmp + 2 < ctx.size
                && ctx.ch(tmp) == b'['
                && matches!(ctx.ch(tmp + 1), b'x' | b'X' | b' ')
                && ctx.ch(tmp + 2) == b']'
                && (tmp + 3 == ctx.size || is_blank(ctx.ch(tmp + 3)) || is_newline(ctx.ch(tmp + 3)))
            {
                if n_children > 0 {
                    let li = ctx.containers.len() - 1;
                    ctx.containers[li].is_task = true;
                    ctx.containers[li].task_mark_off = tmp + 1;
                } else {
                    container.is_task = true;
                    container.task_mark_off = tmp + 1;
                }
                off = tmp + 3;
                while off < ctx.size && is_whitespace(ctx.ch(off)) {
                    off += 1;
                }
                line.beg = off;
            }
        }

        break;
    }

    if line.indent > 0
        && (line.ltype == LineType::Indentedcode
            || line.ltype == LineType::Html
            || (line.ltype == LineType::Fencedcode && !line.enforce_new_block))
    {
        let consumed_indent = total_indent - line.indent;
        let mut indent = 0u32;
        let mut tmp = beg;
        while tmp < line.beg && indent < consumed_indent {
            if ctx.ch(tmp) == b'\t' {
                indent = (indent + 4) & !3;
            } else {
                indent += 1;
            }
            tmp += 1;
        }
        line.beg = tmp;
        line.indent = indent - consumed_indent;
    }

    while off < ctx.size && !is_newline(ctx.ch(off)) {
        off += 1;
    }
    line.end = off;

    if line.ltype == LineType::Atxheader {
        let mut tmp = line.end;
        while tmp > line.beg && is_blank(ctx.ch(tmp - 1)) {
            tmp -= 1;
        }
        while tmp > line.beg && ctx.ch(tmp - 1) == b'#' {
            tmp -= 1;
        }
        if tmp == line.beg
            || is_blank(ctx.ch(tmp - 1))
            || ctx.flags & MD_FLAG_PERMISSIVEATXHEADERS != 0
        {
            line.end = tmp;
        }
    }

    if line.ltype != LineType::Indentedcode
        && line.ltype != LineType::Fencedcode
        && line.ltype != LineType::Html
    {
        while line.end > line.beg && is_blank(ctx.ch(line.end - 1)) {
            line.end -= 1;
        }
    }

    if off < ctx.size && ctx.ch(off) == b'\r' {
        off += 1;
    }
    if off < ctx.size && ctx.ch(off) == b'\n' {
        off += 1;
    }
    *p_end = off;

    if prev_line_has_list_loosening_effect
        && line.ltype != LineType::Blank
        && n_parents + n_brothers > 0
    {
        let c = ctx.containers[(n_parents + n_brothers - 1) as usize];
        if c.ch != b'>' {
            ctx.blocks[c.block_byte_off].flags |= MD_BLOCK_LOOSE_LIST;
        }
    }

    if n_children == 0 && n_parents + n_brothers < ctx.containers.len() as i32 {
        md_leave_child_containers(ctx, n_parents + n_brothers)?;
    }

    if n_brothers > 0 {
        let c = ctx.containers[n_parents as usize];
        md_push_container_bytes(
            ctx,
            BlockType::Li,
            c.task_mark_off as u32,
            if c.is_task {
                ctx.ch(c.task_mark_off) as u32
            } else {
                0
            },
            MD_BLOCK_CONTAINER_CLOSER,
        )?;
        md_push_container_bytes(
            ctx,
            BlockType::Li,
            container.task_mark_off as u32,
            if container.is_task {
                ctx.ch(container.task_mark_off) as u32
            } else {
                0
            },
            MD_BLOCK_CONTAINER_OPENER,
        )?;
        ctx.containers[n_parents as usize].li_block_byte_end = ctx.blocks.len();
        ctx.containers[n_parents as usize].li_has_content = false;
        ctx.containers[n_parents as usize].is_task = container.is_task;
        ctx.containers[n_parents as usize].task_mark_off = container.task_mark_off;
    }

    if n_children > 0 {
        if ctx.flags & MD_FLAG_ADMONITIONS != 0
            && ctx.containers[ctx.containers.len() - 1].ch == b'>'
            && line.ltype == LineType::Text
            && 3 < line.end - line.beg
            && line.end - line.beg < 16
            && ctx.ch(line.beg) == b'['
            && ctx.ch(line.beg + 1) == b'!'
            && ctx.ch(line.end - 1) == b']'
        {
            for i in 0..MD_ADMONITION_TAGS.len() {
                let tag = MD_ADMONITION_TAGS[i];
                if line.end - line.beg == tag.len() + 3
                    && ascii_case_eq(
                        &ctx.str_(line.beg + 2),
                        tag.as_bytes(),
                        line.end - line.beg - 3,
                    )
                {
                    let li = ctx.containers.len() - 1;
                    ctx.containers[li].is_admonition = true;
                    ctx.containers[li].admonition_type = i as u8;
                    line.ltype = LineType::Blank;
                    break;
                }
            }
        }
        md_enter_child_containers(ctx, n_children)?;
    }

    if line.ltype != LineType::Blank
        && line.beg < line.end
        && !ctx.containers.is_empty()
        && ctx.containers[ctx.containers.len() - 1].ch != b'>'
    {
        let li = ctx.containers.len() - 1;
        ctx.containers[li].li_has_content = true;
    }

    ctx.last_n_implicit_parents_beg = n_implicit_parents_beg;
    ctx.last_n_implicit_parents_end = n_implicit_parents_end;

    Ok(())
}

/* ---------------- Document processing ------------------------------------ */

#[derive(Clone, Copy, PartialEq, Eq)]
enum Pivot {
    Dummy,
    A,
    B,
}

const DUMMY_BLANK_LINE: LineAnalysis = LineAnalysis {
    ltype: LineType::Blank,
    data: 0,
    enforce_new_block: false,
    beg: 0,
    end: 0,
    indent: 0,
};

fn md_process_line(
    ctx: &mut Ctx,
    pivot: Pivot,
    pivot_type: LineType,
    line: &mut LineAnalysis,
    line_is_a: bool,
) -> Result<(Pivot, bool), i32> {
    let line_pivot = if line_is_a { Pivot::A } else { Pivot::B };

    if line.ltype == LineType::Blank {
        md_end_current_block(ctx)?;
        if ctx.flags & MD_FLAG_PRESERVEBLANKLINES != 0 && line.beg >= line.end {
            ctx.n_blank_lines += 1;
        }
        return Ok((Pivot::Dummy, false));
    }

    md_flush_blank_lines(ctx)?;

    if line.enforce_new_block {
        md_end_current_block(ctx)?;
    }

    if line.ltype == LineType::Hr || line.ltype == LineType::Atxheader {
        md_end_current_block(ctx)?;
        md_start_new_block(ctx, line)?;
        md_add_line_into_current_block(ctx, line)?;
        md_end_current_block(ctx)?;
        return Ok((Pivot::Dummy, false));
    }

    if line.ltype == LineType::Setextunderline {
        let idx = ctx.current_block.unwrap();
        ctx.blocks[idx].btype = BlockType::H;
        ctx.blocks[idx].data = line.data;
        ctx.blocks[idx].flags |= MD_BLOCK_SETEXT_HEADER;
        md_add_line_into_current_block(ctx, line)?;
        md_end_current_block(ctx)?;
        if ctx.current_block.is_none() {
            return Ok((Pivot::Dummy, false));
        } else {
            line.ltype = LineType::Text;
            return Ok((line_pivot, false));
        }
    }

    if line.ltype == LineType::Tableunderline {
        let idx = ctx.current_block.unwrap();
        ctx.blocks[idx].btype = BlockType::Table;
        ctx.blocks[idx].data = line.data;
        md_add_line_into_current_block(ctx, line)?;
        return Ok((pivot, true));
    }

    if line.ltype != pivot_type {
        md_end_current_block(ctx)?;
    }

    let mut result_pivot = pivot;
    if ctx.current_block.is_none() {
        md_start_new_block(ctx, line)?;
        result_pivot = line_pivot;
    }

    md_add_line_into_current_block(ctx, line)?;
    Ok((result_pivot, false))
}

fn md_process_footnote_def(ctx: &mut Ctx, def_idx: usize) -> R {
    let id = ctx.footnotes[def_idx].index;
    let ref_count = ctx.footnotes[def_idx].ref_count;
    let label = label_slice(&ctx.footnotes[def_idx].label, ctx.text).to_vec();
    let content_lines = ctx.footnotes[def_idx].content_lines.clone();

    let mut det = FootnoteDefDetail {
        id,
        ref_count,
        label: Attribute::default(),
    };
    md_build_attribute(ctx, &label, 0, &mut det.label)?;

    md_enter_block(
        ctx,
        BlockType::FootnoteDef,
        &BlockDetail::FootnoteDef(det.clone()),
    )?;
    md_process_normal_block_contents(ctx, &content_lines)?;
    md_leave_block(ctx, BlockType::FootnoteDef, &BlockDetail::FootnoteDef(det))
}

fn md_process_footnote_defs(ctx: &mut Ctx) -> R {
    if ctx.footnotes.is_empty() || ctx.next_footnote_index == 0 {
        return Ok(());
    }

    let n_defs = ctx.footnotes.len();
    ctx.footnote_order = vec![usize::MAX; n_defs];
    for i in 0..n_defs {
        if ctx.footnotes[i].index != 0 {
            ctx.footnote_order[(ctx.footnotes[i].index - 1) as usize] = i;
        }
    }

    md_enter_block(ctx, BlockType::FootnoteDefSection, &BlockDetail::None)?;
    let mut i = 0usize;
    while i < ctx.next_footnote_index as usize {
        md_process_footnote_def(ctx, ctx.footnote_order[i])?;
        i += 1;
    }
    md_leave_block(ctx, BlockType::FootnoteDefSection, &BlockDetail::None)?;
    ctx.footnote_order.clear();
    Ok(())
}

fn md_process_doc(ctx: &mut Ctx) -> R {
    let mut line_a = LineAnalysis::default();
    let mut line_b = LineAnalysis::default();
    let mut pivot = Pivot::Dummy;
    let mut use_a = true;
    let mut off = 0usize;

    md_enter_block(ctx, BlockType::Doc, &BlockDetail::None)?;

    while off < ctx.size {
        if matches!((pivot, use_a), (Pivot::A, true) | (Pivot::B, false)) {
            use_a = !use_a;
        }

        let pivot_line: LineAnalysis = match pivot {
            Pivot::Dummy => DUMMY_BLANK_LINE,
            Pivot::A => line_a,
            Pivot::B => line_b,
        };
        let old_pivot = pivot;

        if use_a {
            md_analyze_line(ctx, off, &mut off, &pivot_line, &mut line_a)?;
            let (p, set_table) = md_process_line(ctx, pivot, pivot_line.ltype, &mut line_a, true)?;
            if set_table {
                match old_pivot {
                    Pivot::A => line_a.ltype = LineType::Table,
                    Pivot::B => line_b.ltype = LineType::Table,
                    Pivot::Dummy => {}
                }
            }
            pivot = p;
        } else {
            md_analyze_line(ctx, off, &mut off, &pivot_line, &mut line_b)?;
            let (p, set_table) = md_process_line(ctx, pivot, pivot_line.ltype, &mut line_b, false)?;
            if set_table {
                match old_pivot {
                    Pivot::A => line_a.ltype = LineType::Table,
                    Pivot::B => line_b.ltype = LineType::Table,
                    Pivot::Dummy => {}
                }
            }
            pivot = p;
        }
    }

    md_end_current_block(ctx)?;

    md_build_label_hashtable(&ctx.ref_defs, &mut ctx.ref_def_buckets, ctx.text)?;
    if ctx.flags & MD_FLAG_FOOTNOTES != 0 {
        md_build_label_hashtable(&ctx.footnotes, &mut ctx.footnote_buckets, ctx.text)?;
    }

    md_leave_child_containers(ctx, 0)?;
    md_flush_blank_lines(ctx)?;
    md_process_all_blocks(ctx)?;

    if ctx.flags & MD_FLAG_FOOTNOTES != 0 {
        md_process_footnote_defs(ctx)?;
    }

    md_leave_block(ctx, BlockType::Doc, &BlockDetail::None)
}

pub fn md_parse(text: &[u8], flags: u32, parser: &mut dyn MdParser) -> i32 {
    let size = text.len();
    let code_indent_offset = if flags & MD_FLAG_NOINDENTEDCODEBLOCKS != 0 {
        u32::MAX
    } else {
        4
    };

    let mut ctx = Ctx {
        text,
        size,
        parser,
        flags,
        cr_horizon: 0,
        lf_horizon: 0,
        buffer: Vec::new(),
        ref_defs: Vec::new(),
        ref_def_buckets: Vec::new(),
        max_ref_def_output: 16 * size.min(1024 * 1024 / 16),
        footnotes: Vec::new(),
        footnote_buckets: Vec::new(),
        next_footnote_index: 0,
        footnote_order: Vec::new(),
        marks: Vec::new(),
        mark_char_map: [0; 256],
        opener_stacks: [-1; 20],
        n_table_cell_boundaries: 0,
        table_cell_boundaries_head: -1,
        table_cell_boundaries_tail: -1,
        unresolved_link_head: -1,
        unresolved_link_tail: -1,
        html_comment_horizon: 0,
        html_proc_instr_horizon: 0,
        html_decl_horizon: 0,
        html_cdata_horizon: 0,
        permissive_autolink_tail_horizon: 0,
        blocks: Vec::new(),
        current_block: None,
        n_blank_lines: 0,
        containers: Vec::new(),
        code_indent_offset,
        code_fence_length: 0,
        html_block_type: 0,
        last_line_has_list_loosening_effect: false,
        consecutive_blank_lines: 0,
        last_n_implicit_parents_beg: 0,
        last_n_implicit_parents_end: 0,
    };

    md_build_mark_char_map(&mut ctx);
    ctx.opener_stacks = [-1; 20];

    match md_process_doc(&mut ctx) {
        Ok(()) => 0,
        Err(e) => e,
    }
}
