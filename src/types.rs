//! Public API types mirroring `md4c.h`.

#![forbid(unsafe_code)]

/* Parser flags (MD_FLAG_*). */
pub const MD_FLAG_COLLAPSEWHITESPACE: u32 = 0x1;
pub const MD_FLAG_PERMISSIVEATXHEADERS: u32 = 0x2;
pub const MD_FLAG_PERMISSIVEURLAUTOLINKS: u32 = 0x4;
pub const MD_FLAG_PERMISSIVEEMAILAUTOLINKS: u32 = 0x8;
pub const MD_FLAG_NOINDENTEDCODEBLOCKS: u32 = 0x10;
pub const MD_FLAG_NOHTMLBLOCKS: u32 = 0x20;
pub const MD_FLAG_NOHTMLSPANS: u32 = 0x40;
pub const MD_FLAG_TABLES: u32 = 0x100;
pub const MD_FLAG_STRIKETHROUGH: u32 = 0x200;
pub const MD_FLAG_PERMISSIVEWWWAUTOLINKS: u32 = 0x400;
pub const MD_FLAG_TASKLISTS: u32 = 0x800;
pub const MD_FLAG_LATEXMATHSPANS: u32 = 0x1000;
pub const MD_FLAG_WIKILINKS: u32 = 0x2000;
pub const MD_FLAG_UNDERLINE: u32 = 0x4000;
pub const MD_FLAG_HARD_SOFT_BREAKS: u32 = 0x8000;
pub const MD_FLAG_SPOILERS: u32 = 0x10000;
pub const MD_FLAG_SUPERSCRIPTS: u32 = 0x20000;
pub const MD_FLAG_SUBSCRIPTS: u32 = 0x40000;
pub const MD_FLAG_ADMONITIONS: u32 = 0x80000;
pub const MD_FLAG_FOOTNOTES: u32 = 0x100000;
pub const MD_FLAG_HIGHLIGHT: u32 = 0x200000;
pub const MD_FLAG_PRESERVEBLANKLINES: u32 = 0x400000;
pub const MD_FLAG_INSERT: u32 = 0x800000;

pub const MD_FLAG_PERMISSIVEAUTOLINKS: u32 = MD_FLAG_PERMISSIVEEMAILAUTOLINKS
    | MD_FLAG_PERMISSIVEURLAUTOLINKS
    | MD_FLAG_PERMISSIVEWWWAUTOLINKS;
pub const MD_FLAG_NOHTML: u32 = MD_FLAG_NOHTMLBLOCKS | MD_FLAG_NOHTMLSPANS;

pub const MD_DIALECT_COMMONMARK: u32 = 0;
pub const MD_DIALECT_GITHUB: u32 = MD_FLAG_PERMISSIVEAUTOLINKS
    | MD_FLAG_TABLES
    | MD_FLAG_STRIKETHROUGH
    | MD_FLAG_TASKLISTS
    | MD_FLAG_ADMONITIONS
    | MD_FLAG_FOOTNOTES;

/* HTML renderer flags (MD_HTML_FLAG_*). */
pub const MD_HTML_FLAG_DEBUG: u32 = 0x0001;
pub const MD_HTML_FLAG_VERBATIM_ENTITIES: u32 = 0x0002;
pub const MD_HTML_FLAG_SKIP_UTF8_BOM: u32 = 0x0004;
pub const MD_HTML_FLAG_XHTML: u32 = 0x0008;

/// Block type (`MD_BLOCKTYPE`).
#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum BlockType {
    Doc = 0,
    Quote,
    Ul,
    Ol,
    Li,
    Hr,
    H,
    Code,
    Html,
    P,
    Table,
    Thead,
    Tbody,
    Tr,
    Th,
    Td,
    FootnoteDefSection,
    FootnoteDef,
    Admonition,
    Blank,
}

/// Span type (`MD_SPANTYPE`).
#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum SpanType {
    Em = 0,
    Strong,
    A,
    Img,
    Code,
    Ins,
    Del,
    Latexmath,
    LatexmathDisplay,
    Wikilink,
    U,
    Spoiler,
    Superscript,
    Subscript,
    FootnoteRef,
    Mark,
}

/// Text type (`MD_TEXTTYPE`).
#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum TextType {
    Normal = 0,
    Nullchar,
    Br,
    Softbr,
    Entity,
    Code,
    Html,
    Latexmath,
}

/// Column alignment (`MD_ALIGN`).
#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash, Default)]
pub enum Align {
    #[default]
    Default = 0,
    Left,
    Center,
    Right,
}

/// A string attribute (`MD_ATTRIBUTE`). The `text` field is empty exactly
/// when the C `MD_ATTRIBUTE::text` would be `NULL` (which happens if and only
/// if `size == 0`); `substr_types`/`substr_offsets` carry the per-substring
/// classification. `substr_offsets` has `substr_types.len() + 1` entries, the
/// last one always equal to `text.len()`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Attribute {
    pub text: Vec<u8>,
    pub substr_types: Vec<TextType>,
    pub substr_offsets: Vec<usize>,
}

/// Detail for `BlockType::Ul`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct UlDetail {
    pub is_tight: bool,
    pub mark: u8,
}

/// Detail for `BlockType::Ol`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OlDetail {
    pub start: u32,
    pub is_tight: bool,
    pub mark_delimiter: u8,
}

/// Detail for `BlockType::Li`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LiDetail {
    pub is_task: bool,
    pub task_mark: u8,
    pub task_mark_offset: usize,
}

/// Detail for `BlockType::H`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HDetail {
    pub level: u32,
}

/// Detail for `BlockType::Code`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CodeDetail {
    pub info: Attribute,
    pub lang: Attribute,
    pub fence_char: u8,
}

/// Detail for `BlockType::Table`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TableDetail {
    pub col_count: u32,
    pub head_row_count: u32,
    pub body_row_count: u32,
}

/// Detail for `BlockType::Th` / `BlockType::Td`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TdDetail {
    pub align: Align,
}

/// Detail for `BlockType::Admonition`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AdmonitionDetail {
    pub type_: Attribute,
}

/// Detail for `SpanType::A`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ADetail {
    pub href: Attribute,
    pub title: Attribute,
    pub is_autolink: bool,
}

/// Detail for `SpanType::Img`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ImgDetail {
    pub src: Attribute,
    pub title: Attribute,
}

/// Detail for `SpanType::Wikilink`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WikilinkDetail {
    pub target: Attribute,
}

/// Detail for `SpanType::FootnoteRef`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FootnoteRefDetail {
    pub id: u32,
    pub ref_id: u32,
    pub label: Attribute,
}

/// Detail for `BlockType::FootnoteDef`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FootnoteDefDetail {
    pub id: u32,
    pub ref_count: u32,
    pub label: Attribute,
}

/// Detail for `BlockType::Blank`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BlankDetail {
    pub line_count: u32,
}

/// Per-type detail passed to `MdParser::enter_block` / `leave_block`.
#[derive(Clone, Debug, Default)]
pub enum BlockDetail {
    #[default]
    None,
    Ul(UlDetail),
    Ol(OlDetail),
    Li(LiDetail),
    H(HDetail),
    Code(CodeDetail),
    Table(TableDetail),
    Td(TdDetail),
    Admonition(AdmonitionDetail),
    FootnoteDef(FootnoteDefDetail),
    Blank(BlankDetail),
}

/// Per-type detail passed to `MdParser::enter_span` / `leave_span`.
#[derive(Clone, Debug, Default)]
pub enum SpanDetail {
    #[default]
    None,
    A(ADetail),
    Img(ImgDetail),
    Wikilink(WikilinkDetail),
    FootnoteRef(FootnoteRefDetail),
}

/// Error returned by [`crate::parse`] and [`crate::to_html`], mirroring the
/// failure modes of the C `md_parse`/`md_html` return value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MdError {
    /// A visitor callback returned this non-zero value, aborting the parse.
    /// In C this is the value `md_parse` returns directly.
    Aborted(i32),

    /// Allocation failure (the C code returns `-1`). The safe Rust port never
    /// reports this variant: `Vec` growth aborts the process rather than
    /// failing, so it exists only to keep the error domain aligned with the C
    /// API.
    OutOfMemory,
}

/// Visitor callbacks mirroring `MD_PARSER`. Returning a non-zero value from
/// any callback aborts parsing; that value is returned as
/// [`Err(MdError::Aborted)`] by [`crate::parse`].
///
/// All byte slices passed to callbacks borrow the input document (or the
/// buffers built for attribute strings) and are only valid for the duration of
/// the callback, exactly as in the C API.
pub trait MdParser {
    fn enter_block(&mut self, _ty: BlockType, _detail: &BlockDetail) -> i32 {
        0
    }
    fn leave_block(&mut self, _ty: BlockType, _detail: &BlockDetail) -> i32 {
        0
    }
    fn enter_span(&mut self, _ty: SpanType, _detail: &SpanDetail) -> i32 {
        0
    }
    fn leave_span(&mut self, _ty: SpanType, _detail: &SpanDetail) -> i32 {
        0
    }
    fn text<'a>(&mut self, _ty: TextType, _text: &'a [u8]) -> i32 {
        0
    }
}

impl BlockType {
    pub fn from_u8(v: u8) -> BlockType {
        match v {
            0 => BlockType::Doc,
            1 => BlockType::Quote,
            2 => BlockType::Ul,
            3 => BlockType::Ol,
            4 => BlockType::Li,
            5 => BlockType::Hr,
            6 => BlockType::H,
            7 => BlockType::Code,
            8 => BlockType::Html,
            9 => BlockType::P,
            10 => BlockType::Table,
            11 => BlockType::Thead,
            12 => BlockType::Tbody,
            13 => BlockType::Tr,
            14 => BlockType::Th,
            15 => BlockType::Td,
            16 => BlockType::FootnoteDefSection,
            17 => BlockType::FootnoteDef,
            18 => BlockType::Admonition,
            19 => BlockType::Blank,
            _ => BlockType::Doc,
        }
    }
}

impl SpanType {
    pub fn from_u8(v: u8) -> SpanType {
        match v {
            0 => SpanType::Em,
            1 => SpanType::Strong,
            2 => SpanType::A,
            3 => SpanType::Img,
            4 => SpanType::Code,
            5 => SpanType::Ins,
            6 => SpanType::Del,
            7 => SpanType::Latexmath,
            8 => SpanType::LatexmathDisplay,
            9 => SpanType::Wikilink,
            10 => SpanType::U,
            11 => SpanType::Spoiler,
            12 => SpanType::Superscript,
            13 => SpanType::Subscript,
            14 => SpanType::FootnoteRef,
            15 => SpanType::Mark,
            _ => SpanType::Em,
        }
    }
}

impl Align {
    pub fn from_u8(v: u8) -> Align {
        match v {
            0 => Align::Default,
            1 => Align::Left,
            2 => Align::Center,
            3 => Align::Right,
            _ => Align::Default,
        }
    }
}
