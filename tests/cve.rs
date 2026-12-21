//! Shape-targeted CVE regression tests.
//!
//! The CVEs are taken from their NVD records. The tests below do **not**
//! reproduce the original crashing inputs — those were not published in the
//! records we received. They are *shape-targeted*: each input drives the named
//! md4c function through the shape the CVE describes, and asserts the safe
//! Rust port stays byte-identical to the unmodified C oracle for both HTML and
//! the full callback event stream, under parser flags 0 and under every parser
//! flag set at once.
//!
//! Inputs taken verbatim from `upstream/test/*.txt` are marked as such.

#![allow(unsafe_code)]

mod common;

use common::*;
use md4c_rs::*;

/// Every distinct parser flag bit, OR'd together.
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

fn check(name: &str, input: &[u8], flags: u32) {
    let (rh, rr) = rust_html(input, flags, 0);
    let (ch, cr) = c_html(input, flags, 0);
    assert_eq!(rr, cr, "{name}: html ret with flags {flags:#x}");
    assert_eq!(
        rh,
        ch,
        "{name}: html differs with flags {flags:#x}\nrust: {:?}\nc:    {:?}",
        String::from_utf8_lossy(&rh),
        String::from_utf8_lossy(&ch),
    );

    let (re, rer) = rust_events(input, flags);
    let (ce, cer) = c_events(input, flags);
    assert_eq!(rer, cer, "{name}: events ret with flags {flags:#x}");
    assert_eq!(
        re,
        ce,
        "{name}: events differ with flags {flags:#x}\nrust: {}\nc:    {}",
        String::from_utf8_lossy(&re),
        String::from_utf8_lossy(&ce),
    );
}

fn check_both_flag_sets(name: &str, input: &[u8]) {
    check(name, input, 0);
    check(name, input, ALL_PARSER_FLAGS);
}

#[test]
fn cve_2018_11536_emphasis_split_runs() {
    // md_split_simple_pairing_mark (now md_split_emph_mark): opener/closer runs
    // of differing length force a mark to be split. The first three inputs are
    // verbatim from upstream/test/regressions.txt (Issue 14, 97, 107); the
    // last is an additional shape-targeted split run.
    let cases: &[(&str, &[u8])] = &[
        ("issue14", b"a***b* c*"),
        ("issue97", b"*a **b c* d**"),
        ("issue107", b"***foo *bar baz***"),
        ("shape_targeted", b"*a**b*"),
    ];
    for (name, input) in cases {
        check_both_flag_sets(&format!("cve_2018_11536_{name}"), input);
    }
}

#[test]
fn cve_2018_11545_label_of_only_backslash_escapes() {
    // md_merge_lines via md_is_link_label: a reference-definition label made
    // only of backslash escapes. The first input is verbatim from
    // upstream/test/regressions.txt (Issue 39). The second is a shape-targeted
    // multi-line label (escaped newline + escaped backslash) so the merge path
    // actually copies across a line boundary.
    check_both_flag_sets("cve_2018_11545_issue39", b"[\\\\]: x");
    check_both_flag_sets("cve_2018_11545_multiline", b"[\\\n\\\\]: /url");
}

#[test]
fn cve_2018_11546_unterminated_named_entity() {
    // md_is_named_entity_contents off-by-one: an unterminated named entity at
    // end of input. The 48/49-character names sit exactly on the loop's
    // `off - beg <= 48` boundary.
    let mut len48 = b"&".to_vec();
    len48.extend_from_slice(&[b'a'; 48]);
    let mut len49 = b"&".to_vec();
    len49.extend_from_slice(&[b'a'; 49]);

    let cases: &[(&str, &[u8])] = &[
        ("bare_amp", b"&"),
        ("short", b"&amp"),
        ("boundary_48", &len48),
        ("boundary_49", &len49),
    ];
    for (name, input) in cases {
        check_both_flag_sets(&format!("cve_2018_11546_{name}"), input);
    }
}

#[test]
fn cve_2018_11547_link_label_runs_to_eof() {
    // md_is_link_label loop termination: a reference-definition label that
    // never closes and runs to EOF (single line and across lines).
    let cases: &[(&str, &[u8])] = &[
        ("single_line", b"[abc"),
        ("with_newline", b"[abc\n"),
        ("multi_line", b"[abc\nbar"),
    ];
    for (name, input) in cases {
        check_both_flag_sets(&format!("cve_2018_11547_{name}"), input);
    }
}

#[test]
fn cve_2018_12102_process_line_current_block() {
    // md_process_line NULL `ctx->current_block`: the preceding paragraph is
    // entirely a link reference definition, so processing the setext underline
    // leaves `current_block` NULL after `md_end_current_block`; the Rust port
    // checks `Option::None` there and retypes the line instead of
    // dereferencing. Shape-targeted.
    check_both_flag_sets("cve_2018_12102_setext", b"[foo]: /url\n---");
}

#[test]
fn cve_2018_12112_build_attribute_entities_at_boundary() {
    // md_build_attribute: entities (and a bare '&') at the boundary of an
    // attribute string. The image title puts a complete entity at the end of
    // the title attribute. Shape-targeted.
    let cases: &[(&str, &[u8])] = &[
        ("bare_amp_dest", b"[x](&)"),
        ("unterminated_entity_dest", b"[x](&amp)"),
        ("entity_dest", b"[x](&amp;)"),
        ("entity_title_boundary", b"![a](b \"&amp;\")"),
    ];
    for (name, input) in cases {
        check_both_flag_sets(&format!("cve_2018_12112_{name}"), input);
    }
}

#[test]
fn cve_2020_26148_block_arena_growth() {
    // md_push_block_bytes: the C block arena grows via realloc. The Rust
    // counterpart is `Vec<Block>` growth, which initialises every block.
    // Shape-targeted: enough short blocks to force several arena reallocations,
    // including nested list containers so growth happens while a leaf block is
    // open.
    let headings = b"# h\n\n".repeat(200);
    let mut items = Vec::new();
    for i in 0..200usize {
        items.extend_from_slice(format!("- item {i}\n").as_bytes());
    }
    check_both_flag_sets("cve_2020_26148_headings", &headings);
    check_both_flag_sets("cve_2020_26148_list_items", &items);
}

#[test]
fn cve_2021_30027_analyze_line() {
    // md_analyze_line: C rotates two stack `MD_LINE_ANALYSIS` buffers and once
    // read uninitialised fields. The Rust `LineAnalysis` derives `Default`
    // (all fields zeroed) and is fully initialised before use. Shape-targeted:
    // mixed line types rotate both buffers, plus container markers that end at
    // EOF.
    let cases: &[(&str, &[u8])] = &[
        (
            "mixed",
            b"para\n\n> quote\n> more\n\n- a\n- b\n\n---\n\n# h\n",
        ),
        ("quote_at_eof", b">"),
        ("list_mark_at_eof", b"-"),
        ("setext", b"foo\n---"),
    ];
    for (name, input) in cases {
        check_both_flag_sets(&format!("cve_2021_30027_{name}"), input);
    }
}

/// e6141fd: C decodes a malformed lead byte by falling back to the value of
/// the (signed) `char` widened to `unsigned`, so bytes >= 0x80 are
/// sign-extended. This is observable in emphasis-flanking and label folding,
/// so pin the invalid byte at the start, middle and end of emphasis runs, and
/// next to Unicode punctuation (U+00A1).
#[test]
fn signed_char_invalid_utf8_matches_c() {
    let cases: &[&[u8]] = &[
        b"*\xff*",
        b"\xff*a*",
        b"*a*\xff",
        b"a\xff\xc2\xa1",
        b"\xc2\xa1\xffb",
    ];
    for input in cases {
        check_both_flag_sets("signed_char_invalid_utf8", input);
        assert!(
            md4c_rs::to_html(input, 0, 0).is_ok(),
            "to_html flags 0 for {input:?}"
        );
        assert!(
            md4c_rs::to_html(input, ALL_PARSER_FLAGS, 0).is_ok(),
            "to_html all flags for {input:?}"
        );
    }
}
