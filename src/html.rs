//! HTML renderer (port of `md4c-html.c`).

#![forbid(unsafe_code)]

use crate::entity::entity_lookup;
use crate::types::*;

const NEED_HTML_ESC_FLAG: u8 = 0x1;
const NEED_URL_ESC_FLAG: u8 = 0x2;

#[derive(Clone, Copy)]
enum EscapeKind {
    Html,
    Url,
}

pub struct HtmlRenderer {
    out: Vec<u8>,
    flags: u32,
    image_nesting_level: i32,
    escape_map: [u8; 256],
}

impl HtmlRenderer {
    pub fn new(flags: u32) -> HtmlRenderer {
        let mut escape_map = [0u8; 256];
        for i in 0..256u32 {
            let ch = i as u8;
            // `strchr("\"&'<>", ch)` in C also matches the NUL terminator,
            // so byte 0x00 is in the HTML escape set (and is then dropped by
            // the switch, which has no case for it).
            if matches!(ch, b'"' | b'&' | b'\'' | b'<' | b'>' | 0) {
                escape_map[i as usize] |= NEED_HTML_ESC_FLAG;
            }
            let is_alnum = ch.is_ascii_alphanumeric();
            let allowed = b"~-_.+!*(),%#@?=;:/$".contains(&ch);
            if !is_alnum && !allowed {
                escape_map[i as usize] |= NEED_URL_ESC_FLAG;
            }
        }
        HtmlRenderer {
            out: Vec::new(),
            flags,
            image_nesting_level: 0,
            escape_map,
        }
    }

    pub fn into_output(self) -> Vec<u8> {
        self.out
    }

    #[inline]
    fn emit(&mut self, s: &[u8]) {
        self.out.extend_from_slice(s);
    }

    #[inline]
    fn emit_str(&mut self, s: &str) {
        self.out.extend_from_slice(s.as_bytes());
    }

    fn render_html_escaped(&mut self, data: &[u8]) {
        let mut beg = 0usize;
        let mut off = 0usize;
        loop {
            while off + 3 < data.len()
                && self.escape_map[data[off] as usize] & NEED_HTML_ESC_FLAG == 0
                && self.escape_map[data[off + 1] as usize] & NEED_HTML_ESC_FLAG == 0
                && self.escape_map[data[off + 2] as usize] & NEED_HTML_ESC_FLAG == 0
                && self.escape_map[data[off + 3] as usize] & NEED_HTML_ESC_FLAG == 0
            {
                off += 4;
            }
            while off < data.len() && self.escape_map[data[off] as usize] & NEED_HTML_ESC_FLAG == 0
            {
                off += 1;
            }

            if off > beg {
                self.emit(&data[beg..off]);
            }

            if off < data.len() {
                match data[off] {
                    b'"' => self.emit_str("&quot;"),
                    b'&' => self.emit_str("&amp;"),
                    b'\'' => self.emit_str("&#x27;"),
                    b'<' => self.emit_str("&lt;"),
                    b'>' => self.emit_str("&gt;"),
                    _ => {}
                }
                off += 1;
            } else {
                break;
            }
            beg = off;
        }
    }

    fn render_url_escaped(&mut self, data: &[u8]) {
        const HEX: &[u8] = b"0123456789ABCDEF";
        let mut beg = 0usize;
        let mut off = 0usize;
        loop {
            while off < data.len() && self.escape_map[data[off] as usize] & NEED_URL_ESC_FLAG == 0 {
                off += 1;
            }
            if off > beg {
                self.emit(&data[beg..off]);
            }
            if off < data.len() {
                match data[off] {
                    b'&' => self.emit_str("&amp;"),
                    _ => {
                        let d = data[off];
                        self.out.push(b'%');
                        self.out.push(HEX[(d >> 4) as usize & 0xf]);
                        self.out.push(HEX[d as usize & 0xf]);
                    }
                }
                off += 1;
            } else {
                break;
            }
            beg = off;
        }
    }

    fn render_utf8_codepoint(&mut self, codepoint: u32, escape: EscapeKind) {
        let mut utf8 = [0u8; 4];
        let n: usize;
        if codepoint <= 0x7f {
            n = 1;
            utf8[0] = codepoint as u8;
        } else if codepoint <= 0x7ff {
            n = 2;
            utf8[0] = 0xc0 | ((codepoint >> 6) & 0x1f) as u8;
            utf8[1] = 0x80 | (codepoint & 0x3f) as u8;
        } else if codepoint <= 0xffff {
            n = 3;
            utf8[0] = 0xe0 | ((codepoint >> 12) & 0xf) as u8;
            utf8[1] = 0x80 | ((codepoint >> 6) & 0x3f) as u8;
            utf8[2] = 0x80 | (codepoint & 0x3f) as u8;
        } else {
            n = 4;
            utf8[0] = 0xf0 | ((codepoint >> 18) & 0x7) as u8;
            utf8[1] = 0x80 | ((codepoint >> 12) & 0x3f) as u8;
            utf8[2] = 0x80 | ((codepoint >> 6) & 0x3f) as u8;
            utf8[3] = 0x80 | (codepoint & 0x3f) as u8;
        }

        if 0 < codepoint && codepoint <= 0x10ffff && (codepoint < 0xd800 || codepoint > 0xdfff) {
            self.append_escaped(&utf8[..n], escape);
        } else {
            self.append_escaped(b"\xef\xbf\xbd", escape);
        }
    }

    #[inline]
    fn append_escaped(&mut self, s: &[u8], escape: EscapeKind) {
        match escape {
            EscapeKind::Html => self.render_html_escaped(s),
            EscapeKind::Url => self.render_url_escaped(s),
        }
    }

    fn render_entity(&mut self, text: &[u8], escape: EscapeKind) {
        if self.flags & MD_HTML_FLAG_VERBATIM_ENTITIES != 0 {
            self.emit(text);
            return;
        }

        if text.len() > 3 && text[1] == b'#' {
            let mut codepoint = 0u32;
            if text[2] == b'x' || text[2] == b'X' {
                for i in 3..text.len() - 1 {
                    codepoint = 16 * codepoint + hex_val(text[i]) as u32;
                }
            } else {
                for i in 2..text.len() - 1 {
                    codepoint = 10 * codepoint + (text[i] - b'0') as u32;
                }
            }
            self.render_utf8_codepoint(codepoint, escape);
            return;
        }

        if let Some((cp1, cp2)) = entity_lookup(text) {
            self.render_utf8_codepoint(cp1, escape);
            if cp2 != 0 {
                self.render_utf8_codepoint(cp2, escape);
            }
            return;
        }

        self.append_escaped(text, escape);
    }

    fn render_attribute(&mut self, attr: &Attribute, escape: EscapeKind) {
        let mut i = 0usize;
        while attr.substr_offsets[i] < attr.text.len() {
            let ty = attr.substr_types[i];
            let off = attr.substr_offsets[i];
            let size = attr.substr_offsets[i + 1] - off;
            let text = &attr.text[off..off + size];
            match ty {
                TextType::Nullchar => self.render_utf8_codepoint(0x0000, EscapeKind::Html),
                TextType::Entity => self.render_entity(text, escape),
                _ => self.append_escaped(text, escape),
            }
            i += 1;
        }
    }

    fn render_open_ol_block(&mut self, det: &OlDetail) {
        if det.start == 1 {
            self.emit_str("<ol>\n");
        } else {
            self.emit_str(&format!("<ol start=\"{}\">\n", det.start));
        }
    }

    fn render_open_li_block(&mut self, det: &LiDetail) {
        if det.is_task {
            self.emit_str("<li class=\"task-list-item\">");
            self.emit_str("<input type=\"checkbox\" class=\"task-list-item-checkbox\" disabled");
            if self.flags & MD_HTML_FLAG_XHTML != 0 {
                self.emit_str("=\"true\"");
            }
            if det.task_mark == b'x' || det.task_mark == b'X' {
                self.emit_str(" checked");
                if self.flags & MD_HTML_FLAG_XHTML != 0 {
                    self.emit_str("=\"true\"");
                }
            }
            self.emit_str(if self.flags & MD_HTML_FLAG_XHTML != 0 {
                " />"
            } else {
                ">"
            });
        } else {
            self.emit_str("<li>");
        }
    }

    fn render_open_code_block(&mut self, det: &CodeDetail) {
        self.emit_str("<pre><code");
        if !det.lang.text.is_empty() {
            self.emit_str(" class=\"");
            if det.lang.text.len() < 9 || &det.lang.text[..9] != b"language-" {
                self.emit_str("language-");
            }
            self.render_attribute(&det.lang, EscapeKind::Html);
            self.emit_str("\"");
        }
        self.emit_str(">");
    }

    fn render_open_td_block(&mut self, cell_type: &str, det: &TdDetail) {
        self.emit_str("<");
        self.emit_str(cell_type);
        match det.align {
            Align::Left => self.emit_str(" align=\"left\">"),
            Align::Center => self.emit_str(" align=\"center\">"),
            Align::Right => self.emit_str(" align=\"right\">"),
            _ => self.emit_str(">"),
        }
    }

    fn render_open_admonition_block(&mut self, det: &AdmonitionDetail) {
        self.emit_str("<div class=\"admonition-");
        self.render_attribute(&det.type_, EscapeKind::Html);
        self.emit_str("\">");
        self.emit_str("<p class=\"admonition-title\">");
        self.render_attribute(&det.type_, EscapeKind::Html);
        self.emit_str("</p>");
    }

    fn render_open_a_span(&mut self, det: &ADetail) {
        self.emit_str("<a href=\"");
        self.render_attribute(&det.href, EscapeKind::Url);
        if !det.title.text.is_empty() {
            self.emit_str("\" title=\"");
            self.render_attribute(&det.title, EscapeKind::Html);
        }
        self.emit_str("\">");
    }

    fn render_open_img_span(&mut self, det: &ImgDetail) {
        self.emit_str("<img src=\"");
        self.render_attribute(&det.src, EscapeKind::Url);
        self.emit_str("\" alt=\"");
    }

    fn render_close_img_span(&mut self, det: &ImgDetail) {
        if !det.title.text.is_empty() {
            self.emit_str("\" title=\"");
            self.render_attribute(&det.title, EscapeKind::Html);
        }
        self.emit_str(if self.flags & MD_HTML_FLAG_XHTML != 0 {
            "\" />"
        } else {
            "\">"
        });
    }

    fn render_open_wikilink_span(&mut self, det: &WikilinkDetail) {
        self.emit_str("<x-wikilink data-target=\"");
        self.render_attribute(&det.target, EscapeKind::Html);
        self.emit_str("\">");
    }
}

fn hex_val(ch: u8) -> u8 {
    if (b'0'..=b'9').contains(&ch) {
        ch - b'0'
    } else if (b'A'..=b'Z').contains(&ch) {
        ch - b'A' + 10
    } else {
        ch - b'a' + 10
    }
}

impl MdParser for HtmlRenderer {
    fn enter_block(&mut self, ty: BlockType, detail: &BlockDetail) -> i32 {
        let head_open = ["<h1>", "<h2>", "<h3>", "<h4>", "<h5>", "<h6>"];
        match ty {
            BlockType::Doc => {}
            BlockType::Quote => self.emit_str("<blockquote>\n"),
            BlockType::Ul => self.emit_str("<ul>\n"),
            BlockType::Ol => {
                if let BlockDetail::Ol(d) = detail {
                    self.render_open_ol_block(d);
                }
            }
            BlockType::Li => {
                if let BlockDetail::Li(d) = detail {
                    self.render_open_li_block(d);
                }
            }
            BlockType::Hr => {
                if self.flags & MD_HTML_FLAG_XHTML != 0 {
                    self.emit_str("<hr />\n");
                } else {
                    self.emit_str("<hr>\n");
                }
            }
            BlockType::H => {
                if let BlockDetail::H(d) = detail {
                    self.emit_str(head_open[(d.level - 1) as usize]);
                }
            }
            BlockType::Code => {
                if let BlockDetail::Code(d) = detail {
                    self.render_open_code_block(d);
                }
            }
            BlockType::Html => {}
            BlockType::P => self.emit_str("<p>"),
            BlockType::Table => self.emit_str("<table>\n"),
            BlockType::Thead => self.emit_str("<thead>\n"),
            BlockType::Tbody => self.emit_str("<tbody>\n"),
            BlockType::Tr => self.emit_str("<tr>\n"),
            BlockType::Th => {
                if let BlockDetail::Td(d) = detail {
                    self.render_open_td_block("th", d);
                }
            }
            BlockType::Td => {
                if let BlockDetail::Td(d) = detail {
                    self.render_open_td_block("td", d);
                }
            }
            BlockType::FootnoteDefSection => self.emit_str("<section class=\"footnotes\">\n<ol>\n"),
            BlockType::FootnoteDef => {
                if let BlockDetail::FootnoteDef(d) = detail {
                    self.emit_str(&format!("<li id=\"fn-{}\">\n", d.id));
                }
            }
            BlockType::Admonition => {
                if let BlockDetail::Admonition(d) = detail {
                    self.render_open_admonition_block(d);
                }
            }
            BlockType::Blank => {
                if let BlockDetail::Blank(d) = detail {
                    for _ in 1..d.line_count {
                        if self.flags & MD_HTML_FLAG_XHTML != 0 {
                            self.emit_str("<br/>\n");
                        } else {
                            self.emit_str("<br>\n");
                        }
                    }
                }
            }
        }
        0
    }

    fn leave_block(&mut self, ty: BlockType, detail: &BlockDetail) -> i32 {
        let head_close = [
            "</h1>\n", "</h2>\n", "</h3>\n", "</h4>\n", "</h5>\n", "</h6>\n",
        ];
        match ty {
            BlockType::Doc => {}
            BlockType::Quote => self.emit_str("</blockquote>\n"),
            BlockType::Ul => self.emit_str("</ul>\n"),
            BlockType::Ol => self.emit_str("</ol>\n"),
            BlockType::Li => self.emit_str("</li>\n"),
            BlockType::Hr => {}
            BlockType::H => {
                if let BlockDetail::H(d) = detail {
                    self.emit_str(head_close[(d.level - 1) as usize]);
                }
            }
            BlockType::Code => self.emit_str("</code></pre>\n"),
            BlockType::Html => {}
            BlockType::P => self.emit_str("</p>\n"),
            BlockType::Table => self.emit_str("</table>\n"),
            BlockType::Thead => self.emit_str("</thead>\n"),
            BlockType::Tbody => self.emit_str("</tbody>\n"),
            BlockType::Tr => self.emit_str("</tr>\n"),
            BlockType::Th => self.emit_str("</th>\n"),
            BlockType::Td => self.emit_str("</td>\n"),
            BlockType::FootnoteDefSection => self.emit_str("</ol>\n</section>\n"),
            BlockType::FootnoteDef => {
                if let BlockDetail::FootnoteDef(d) = detail {
                    for ref_index in 1..=d.ref_count {
                        if ref_index > 1 {
                            self.emit_str(" ");
                        }
                        self.emit_str(&format!(
                            "<a href=\"#fnref-{}-{}\" class=\"footnote-backref\">&#8617;</a>",
                            d.id, ref_index
                        ));
                    }
                    self.emit_str("\n</li>\n");
                }
            }
            BlockType::Admonition => self.emit_str("</div>\n"),
            BlockType::Blank => {}
        }
        0
    }

    fn enter_span(&mut self, ty: SpanType, detail: &SpanDetail) -> i32 {
        let inside_img = self.image_nesting_level > 0;
        if ty == SpanType::Img {
            self.image_nesting_level += 1;
        }
        if inside_img {
            return 0;
        }
        match ty {
            SpanType::Em => self.emit_str("<em>"),
            SpanType::Strong => self.emit_str("<strong>"),
            SpanType::U => self.emit_str("<u>"),
            SpanType::A => {
                if let SpanDetail::A(d) = detail {
                    self.render_open_a_span(d);
                }
            }
            SpanType::Img => {
                if let SpanDetail::Img(d) = detail {
                    self.render_open_img_span(d);
                }
            }
            SpanType::Code => self.emit_str("<code>"),
            SpanType::Ins => self.emit_str("<ins>"),
            SpanType::Del => self.emit_str("<del>"),
            SpanType::Spoiler => self.emit_str("<x-spoiler>"),
            SpanType::Superscript => self.emit_str("<sup>"),
            SpanType::Subscript => self.emit_str("<sub>"),
            SpanType::Mark => self.emit_str("<mark>"),
            SpanType::Latexmath => self.emit_str("<x-equation>"),
            SpanType::LatexmathDisplay => self.emit_str("<x-equation type=\"display\">"),
            SpanType::Wikilink => {
                if let SpanDetail::Wikilink(d) = detail {
                    self.render_open_wikilink_span(d);
                }
            }
            SpanType::FootnoteRef => {
                if let SpanDetail::FootnoteRef(d) = detail {
                    self.emit_str(&format!(
                        "<sup><a href=\"#fn-{}\" id=\"fnref-{}-{}\">{}</a></sup>",
                        d.id, d.id, d.ref_id, d.id
                    ));
                }
            }
        }
        0
    }

    fn leave_span(&mut self, ty: SpanType, detail: &SpanDetail) -> i32 {
        if ty == SpanType::Img {
            self.image_nesting_level -= 1;
        }
        if self.image_nesting_level > 0 {
            return 0;
        }
        match ty {
            SpanType::Em => self.emit_str("</em>"),
            SpanType::Strong => self.emit_str("</strong>"),
            SpanType::U => self.emit_str("</u>"),
            SpanType::A => self.emit_str("</a>"),
            SpanType::Img => {
                if let SpanDetail::Img(d) = detail {
                    self.render_close_img_span(d);
                }
            }
            SpanType::Code => self.emit_str("</code>"),
            SpanType::Ins => self.emit_str("</ins>"),
            SpanType::Del => self.emit_str("</del>"),
            SpanType::Spoiler => self.emit_str("</x-spoiler>"),
            SpanType::Superscript => self.emit_str("</sup>"),
            SpanType::Subscript => self.emit_str("</sub>"),
            SpanType::Mark => self.emit_str("</mark>"),
            SpanType::Latexmath | SpanType::LatexmathDisplay => self.emit_str("</x-equation>"),
            SpanType::Wikilink => self.emit_str("</x-wikilink>"),
            SpanType::FootnoteRef => {}
        }
        0
    }

    fn text<'a>(&mut self, ty: TextType, text: &'a [u8]) -> i32 {
        match ty {
            TextType::Nullchar => self.render_utf8_codepoint(0x0000, EscapeKind::Html),
            TextType::Br => {
                if self.image_nesting_level == 0 {
                    if self.flags & MD_HTML_FLAG_XHTML != 0 {
                        self.emit_str("<br />\n");
                    } else {
                        self.emit_str("<br>\n");
                    }
                } else {
                    self.emit_str(" ");
                }
            }
            TextType::Softbr => {
                if self.image_nesting_level == 0 {
                    self.emit_str("\n");
                } else {
                    self.emit_str(" ");
                }
            }
            TextType::Html => {
                if self.image_nesting_level == 0 {
                    self.emit(text);
                } else {
                    self.render_html_escaped(text);
                }
            }
            TextType::Entity => self.render_entity(text, EscapeKind::Html),
            _ => self.render_html_escaped(text),
        }
        0
    }
}
