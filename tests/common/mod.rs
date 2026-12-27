//! Shared helpers for the integration tests: the C oracle FFI and a Rust
//! visitor that serialises callbacks in the exact same event format as
//! `tests/support/oracle.c`.

#![allow(unsafe_code)]
#![allow(dead_code)]

use md4c_rs::*;

extern "C" {
    fn oracle_html(
        input: *const u8,
        size: usize,
        parser_flags: u32,
        renderer_flags: u32,
        out: *mut *mut u8,
        out_size: *mut usize,
    ) -> i32;
    fn oracle_events(
        input: *const u8,
        size: usize,
        parser_flags: u32,
        out: *mut *mut u8,
        out_size: *mut usize,
    ) -> i32;
    fn oracle_events_abort(
        input: *const u8,
        size: usize,
        parser_flags: u32,
        abort_at: usize,
        abort_code: i32,
        out: *mut *mut u8,
        out_size: *mut usize,
    ) -> i32;
    fn oracle_free(ptr: *mut u8);
    fn oracle_entity_lookup(name: *const u8, size: usize, cp0: *mut u32, cp1: *mut u32) -> i32;
}

pub fn c_html(input: &[u8], parser_flags: u32, renderer_flags: u32) -> (Vec<u8>, i32) {
    let mut out: *mut u8 = std::ptr::null_mut();
    let mut out_size: usize = 0;
    // SAFETY: input/out pointers are valid for the duration of the call; the
    // oracle copies nothing out-of-bounds and allocates `out` with realloc.
    let ret = unsafe {
        oracle_html(
            input.as_ptr(),
            input.len(),
            parser_flags,
            renderer_flags,
            &mut out,
            &mut out_size,
        )
    };
    // SAFETY: `out` was allocated by the oracle and is `out_size` bytes.
    let buf = unsafe {
        let v = if out.is_null() {
            Vec::new()
        } else {
            std::slice::from_raw_parts(out, out_size).to_vec()
        };
        oracle_free(out);
        v
    };
    (buf, ret)
}

pub fn c_events(input: &[u8], parser_flags: u32) -> (Vec<u8>, i32) {
    let mut out: *mut u8 = std::ptr::null_mut();
    let mut out_size: usize = 0;
    // SAFETY: see c_html.
    let ret = unsafe {
        oracle_events(
            input.as_ptr(),
            input.len(),
            parser_flags,
            &mut out,
            &mut out_size,
        )
    };
    // SAFETY: see c_html.
    let buf = unsafe {
        let v = if out.is_null() {
            Vec::new()
        } else {
            std::slice::from_raw_parts(out, out_size).to_vec()
        };
        oracle_free(out);
        v
    };
    (buf, ret)
}

pub fn c_entity_lookup(name: &[u8]) -> Option<(u32, u32)> {
    let mut cp0: u32 = 0;
    let mut cp1: u32 = 0;
    // SAFETY: `name` is valid for `name.len()` bytes and `cp0`/`cp1` are valid out-params.
    let found = unsafe { oracle_entity_lookup(name.as_ptr(), name.len(), &mut cp0, &mut cp1) };
    if found != 0 {
        Some((cp0, cp1))
    } else {
        None
    }
}

/// A visitor that records the event stream in the same format as the C oracle.
#[derive(Default)]
pub struct RecordingVisitor {
    pub out: Vec<u8>,
}

impl RecordingVisitor {
    pub fn new() -> Self {
        Self::default()
    }

    fn w(&mut self, s: &str) {
        self.out.extend_from_slice(s.as_bytes());
    }
    fn wu(&mut self, v: u32) {
        self.w(&v.to_string());
    }
    fn wi(&mut self, v: i32) {
        self.w(&v.to_string());
    }
    fn hex(&mut self, data: &[u8]) {
        for &b in data {
            self.w(&format!("{b:02x}"));
        }
    }
    fn attr(&mut self, a: &Attribute) {
        self.w("A");
        self.wu(a.text.len() as u32);
        self.w(":");
        self.hex(&a.text);
        if a.text.is_empty() {
            self.w("|0 0");
            return;
        }
        let mut n_substr = 0;
        while n_substr < a.substr_offsets.len() && a.substr_offsets[n_substr] < a.text.len() {
            n_substr += 1;
        }
        self.w("|");
        self.wu(n_substr as u32);
        for i in 0..n_substr {
            self.w(" ");
            self.wu(a.substr_types[i] as u32);
            self.w(",");
            self.wu(a.substr_offsets[i] as u32);
        }
        self.w(" ");
        self.wu(a.substr_offsets[n_substr] as u32);
    }
}

impl MdParser for RecordingVisitor {
    fn enter_block(&mut self, ty: BlockType, detail: &BlockDetail) -> i32 {
        self.w("B+");
        self.wu(ty as u32);
        match detail {
            BlockDetail::Ul(d) => {
                self.w(" ");
                self.wi(d.is_tight as i32);
                self.w(" ");
                self.wu(d.mark as u32);
            }
            BlockDetail::Ol(d) => {
                self.w(" ");
                self.wu(d.start);
                self.w(" ");
                self.wi(d.is_tight as i32);
                self.w(" ");
                self.wu(d.mark_delimiter as u32);
            }
            BlockDetail::Li(d) => {
                self.w(" ");
                self.wi(d.is_task as i32);
                self.w(" ");
                self.wu(d.task_mark as u32);
                self.w(" ");
                self.wu(d.task_mark_offset as u32);
            }
            BlockDetail::H(d) => {
                self.w(" ");
                self.wu(d.level);
            }
            BlockDetail::Code(d) => {
                self.w(" ");
                self.wu(d.fence_char as u32);
                self.w(" ");
                self.attr(&d.info);
                self.w(" ");
                self.attr(&d.lang);
            }
            BlockDetail::Table(d) => {
                self.w(" ");
                self.wu(d.col_count);
                self.w(" ");
                self.wu(d.head_row_count);
                self.w(" ");
                self.wu(d.body_row_count);
            }
            BlockDetail::Td(d) => {
                self.w(" ");
                self.wu(d.align as u32);
            }
            BlockDetail::Admonition(d) => {
                self.w(" ");
                self.attr(&d.type_);
            }
            BlockDetail::FootnoteDef(d) => {
                self.w(" ");
                self.wu(d.id);
                self.w(" ");
                self.wu(d.ref_count);
                self.w(" ");
                self.attr(&d.label);
            }
            BlockDetail::Blank(d) => {
                self.w(" ");
                self.wu(d.line_count);
            }
            BlockDetail::None => {}
        }
        self.w("\n");
        0
    }

    fn leave_block(&mut self, ty: BlockType, detail: &BlockDetail) -> i32 {
        self.w("B-");
        self.wu(ty as u32);
        match detail {
            BlockDetail::Ul(d) => {
                self.w(" ");
                self.wi(d.is_tight as i32);
                self.w(" ");
                self.wu(d.mark as u32);
            }
            BlockDetail::Ol(d) => {
                self.w(" ");
                self.wu(d.start);
                self.w(" ");
                self.wi(d.is_tight as i32);
                self.w(" ");
                self.wu(d.mark_delimiter as u32);
            }
            BlockDetail::Li(d) => {
                self.w(" ");
                self.wi(d.is_task as i32);
                self.w(" ");
                self.wu(d.task_mark as u32);
                self.w(" ");
                self.wu(d.task_mark_offset as u32);
            }
            BlockDetail::H(d) => {
                self.w(" ");
                self.wu(d.level);
            }
            BlockDetail::Code(d) => {
                self.w(" ");
                self.wu(d.fence_char as u32);
                self.w(" ");
                self.attr(&d.info);
                self.w(" ");
                self.attr(&d.lang);
            }
            BlockDetail::Table(d) => {
                self.w(" ");
                self.wu(d.col_count);
                self.w(" ");
                self.wu(d.head_row_count);
                self.w(" ");
                self.wu(d.body_row_count);
            }
            BlockDetail::Td(d) => {
                self.w(" ");
                self.wu(d.align as u32);
            }
            BlockDetail::Admonition(d) => {
                self.w(" ");
                self.attr(&d.type_);
            }
            BlockDetail::FootnoteDef(d) => {
                self.w(" ");
                self.wu(d.id);
                self.w(" ");
                self.wu(d.ref_count);
                self.w(" ");
                self.attr(&d.label);
            }
            BlockDetail::Blank(d) => {
                self.w(" ");
                self.wu(d.line_count);
            }
            BlockDetail::None => {}
        }
        self.w("\n");
        0
    }

    fn enter_span(&mut self, ty: SpanType, detail: &SpanDetail) -> i32 {
        self.w("S+");
        self.wu(ty as u32);
        match detail {
            SpanDetail::A(d) => {
                self.w(" ");
                self.wi(d.is_autolink as i32);
                self.w(" ");
                self.attr(&d.href);
                self.w(" ");
                self.attr(&d.title);
            }
            SpanDetail::Img(d) => {
                self.w(" ");
                self.attr(&d.src);
                self.w(" ");
                self.attr(&d.title);
            }
            SpanDetail::Wikilink(d) => {
                self.w(" ");
                self.attr(&d.target);
            }
            SpanDetail::FootnoteRef(d) => {
                self.w(" ");
                self.wu(d.id);
                self.w(" ");
                self.wu(d.ref_id);
                self.w(" ");
                self.attr(&d.label);
            }
            SpanDetail::None => {}
        }
        self.w("\n");
        0
    }

    fn leave_span(&mut self, ty: SpanType, detail: &SpanDetail) -> i32 {
        self.w("S-");
        self.wu(ty as u32);
        match detail {
            SpanDetail::A(d) => {
                self.w(" ");
                self.wi(d.is_autolink as i32);
                self.w(" ");
                self.attr(&d.href);
                self.w(" ");
                self.attr(&d.title);
            }
            SpanDetail::Img(d) => {
                self.w(" ");
                self.attr(&d.src);
                self.w(" ");
                self.attr(&d.title);
            }
            SpanDetail::Wikilink(d) => {
                self.w(" ");
                self.attr(&d.target);
            }
            SpanDetail::FootnoteRef(d) => {
                self.w(" ");
                self.wu(d.id);
                self.w(" ");
                self.wu(d.ref_id);
                self.w(" ");
                self.attr(&d.label);
            }
            SpanDetail::None => {}
        }
        self.w("\n");
        0
    }

    fn text<'a>(&mut self, ty: TextType, text: &'a [u8]) -> i32 {
        self.w("T");
        self.wu(ty as u32);
        self.w(" ");
        self.hex(text);
        self.w("\n");
        0
    }
}

pub fn rust_html(input: &[u8], parser_flags: u32, renderer_flags: u32) -> (Vec<u8>, i32) {
    match md4c_rs::to_html(input, parser_flags, renderer_flags) {
        Ok(html) => (html, 0),
        Err(MdError::Aborted(v)) => (Vec::new(), v),
        Err(MdError::OutOfMemory) => (Vec::new(), -1),
    }
}

pub fn rust_events(input: &[u8], parser_flags: u32) -> (Vec<u8>, i32) {
    let mut rec = RecordingVisitor::new();
    match md4c_rs::parse(input, parser_flags, &mut rec) {
        Ok(()) => (rec.out, 0),
        Err(MdError::Aborted(v)) => (rec.out, v),
        Err(MdError::OutOfMemory) => (rec.out, -1),
    }
}

pub fn c_events_abort(
    input: &[u8],
    parser_flags: u32,
    abort_at: usize,
    abort_code: i32,
) -> (Vec<u8>, i32) {
    let mut out: *mut u8 = std::ptr::null_mut();
    let mut out_size: usize = 0;
    // SAFETY: see c_html.
    let ret = unsafe {
        oracle_events_abort(
            input.as_ptr(),
            input.len(),
            parser_flags,
            abort_at,
            abort_code,
            &mut out,
            &mut out_size,
        )
    };
    // SAFETY: see c_html.
    let buf = unsafe {
        let v = if out.is_null() {
            Vec::new()
        } else {
            std::slice::from_raw_parts(out, out_size).to_vec()
        };
        oracle_free(out);
        v
    };
    (buf, ret)
}

pub struct AbortingVisitor {
    rec: RecordingVisitor,
    count: usize,
    abort_at: usize,
    abort_code: i32,
}

impl AbortingVisitor {
    fn tick(&mut self) -> i32 {
        self.count += 1;
        if self.count == self.abort_at {
            self.abort_code
        } else {
            0
        }
    }
}

impl MdParser for AbortingVisitor {
    fn enter_block(&mut self, ty: BlockType, detail: &BlockDetail) -> i32 {
        let _ = self.rec.enter_block(ty, detail);
        self.tick()
    }
    fn leave_block(&mut self, ty: BlockType, detail: &BlockDetail) -> i32 {
        let _ = self.rec.leave_block(ty, detail);
        self.tick()
    }
    fn enter_span(&mut self, ty: SpanType, detail: &SpanDetail) -> i32 {
        let _ = self.rec.enter_span(ty, detail);
        self.tick()
    }
    fn leave_span(&mut self, ty: SpanType, detail: &SpanDetail) -> i32 {
        let _ = self.rec.leave_span(ty, detail);
        self.tick()
    }
    fn text<'a>(&mut self, ty: TextType, text: &'a [u8]) -> i32 {
        let _ = self.rec.text(ty, text);
        self.tick()
    }
}

pub fn rust_events_abort(
    input: &[u8],
    parser_flags: u32,
    abort_at: usize,
    abort_code: i32,
) -> (Vec<u8>, i32) {
    let mut vis = AbortingVisitor {
        rec: RecordingVisitor::new(),
        count: 0,
        abort_at,
        abort_code,
    };
    match md4c_rs::parse(input, parser_flags, &mut vis) {
        Ok(()) => (vis.rec.out, 0),
        Err(MdError::Aborted(v)) => (vis.rec.out, v),
        Err(MdError::OutOfMemory) => (vis.rec.out, -1),
    }
}
