//! Differential tests: the safe Rust parser/renderer must be byte-identical to
//! the C oracle (compiled from `upstream/` by `build.rs`) for both HTML output
//! and the full callback event stream.

#![allow(unsafe_code)]

mod common;

use common::*;
use md4c_rs::*;

/// Parse a markdown spec/regression/coverage file into (markdown, flags) cases.
struct SpecCase {
    markdown: Vec<u8>,
    parser_flags: u32,
    renderer_flags: u32,
    example: usize,
}

fn map_option(opt: &str, parser_flags: &mut u32, renderer_flags: &mut u32) {
    match opt.trim() {
        "--fadmonitions" => *parser_flags |= MD_FLAG_ADMONITIONS,
        "--fcollapse-whitespace" => *parser_flags |= MD_FLAG_COLLAPSEWHITESPACE,
        "--ffootnotes" => *parser_flags |= MD_FLAG_FOOTNOTES,
        "--fhard-soft-breaks" => *parser_flags |= MD_FLAG_HARD_SOFT_BREAKS,
        "--fhighlight" => *parser_flags |= MD_FLAG_HIGHLIGHT,
        "--finsert" => *parser_flags |= MD_FLAG_INSERT,
        "--flatex-math" => *parser_flags |= MD_FLAG_LATEXMATHSPANS,
        "--fpermissive-atx-headers" => *parser_flags |= MD_FLAG_PERMISSIVEATXHEADERS,
        "--fpermissive-autolinks" => *parser_flags |= MD_FLAG_PERMISSIVEAUTOLINKS,
        "--fpermissive-email-autolinks" => *parser_flags |= MD_FLAG_PERMISSIVEEMAILAUTOLINKS,
        "--fpermissive-url-autolinks" => *parser_flags |= MD_FLAG_PERMISSIVEURLAUTOLINKS,
        "--fpermissive-www-autolinks" => *parser_flags |= MD_FLAG_PERMISSIVEWWWAUTOLINKS,
        "--fpreserve-blank-lines" => *parser_flags |= MD_FLAG_PRESERVEBLANKLINES,
        "--fspoilers" => *parser_flags |= MD_FLAG_SPOILERS,
        "--fstrikethrough" => *parser_flags |= MD_FLAG_STRIKETHROUGH,
        "--fsubscripts" => *parser_flags |= MD_FLAG_SUBSCRIPTS,
        "--fsuperscripts" => *parser_flags |= MD_FLAG_SUPERSCRIPTS,
        "--ftables" => *parser_flags |= MD_FLAG_TABLES,
        "--ftasklists" => *parser_flags |= MD_FLAG_TASKLISTS,
        "--funderline" => *parser_flags |= MD_FLAG_UNDERLINE,
        "--fverbatim-entities" => *renderer_flags |= MD_HTML_FLAG_VERBATIM_ENTITIES,
        "--fwiki-links" => *parser_flags |= MD_FLAG_WIKILINKS,
        "--fno-html-blocks" => *parser_flags |= MD_FLAG_NOHTMLBLOCKS,
        "--fno-html-spans" => *parser_flags |= MD_FLAG_NOHTMLSPANS,
        "--fno-html" => *parser_flags |= MD_FLAG_NOHTML,
        "--fno-indented-code" => *parser_flags |= MD_FLAG_NOINDENTEDCODEBLOCKS,
        "" => {}
        other => panic!("unknown spec option {other:?}"),
    }
}

fn parse_spec_file(path: &str) -> Vec<SpecCase> {
    let content = std::fs::read_to_string(path).expect("read spec file");
    let mut cases = Vec::new();
    let mut markdown_lines: Vec<&str> = Vec::new();
    let mut cmdline_lines: Vec<&str> = Vec::new();
    let mut state = 0usize; // 0 text, 1 markdown, 2 html, 3 cmdline
    let mut example = 0usize;

    for line in content.split('\n') {
        let stripped = line.trim_start();
        if stripped.starts_with('`') {
            let ticks = stripped.bytes().take_while(|&b| b == b'`').count();
            if ticks >= 32 {
                let all_ticks = stripped.bytes().all(|b| b == b'`');
                if all_ticks {
                    // Closing fence.
                    if state >= 2 {
                        example += 1;
                        let mut md = markdown_lines.join("\n").replace('\u{2192}', "\t");
                        if !markdown_lines.is_empty() {
                            md.push('\n');
                        }
                        let markdown = md.into_bytes();
                        let mut parser_flags = 0u32;
                        let mut renderer_flags = 0u32;
                        for c in &cmdline_lines {
                            for opt in c.split_whitespace() {
                                map_option(opt, &mut parser_flags, &mut renderer_flags);
                            }
                        }
                        cases.push(SpecCase {
                            markdown,
                            parser_flags,
                            renderer_flags,
                            example,
                        });
                        markdown_lines.clear();
                        cmdline_lines.clear();
                        state = 0;
                    }
                } else {
                    // Opening fence: `````... example
                    state = 1;
                }
                continue;
            }
        }
        if state == 0 {
            continue;
        }
        if stripped == "." {
            state += 1;
            continue;
        }
        match state {
            1 => markdown_lines.push(line),
            2 => {} // expected HTML, ignored
            3 => cmdline_lines.push(stripped),
            _ => {}
        }
    }
    cases
}

fn check_case(case: &SpecCase) -> Result<(), String> {
    let (rust_h, rust_ret) = rust_html(&case.markdown, case.parser_flags, case.renderer_flags);
    let (c_h, c_ret) = c_html(&case.markdown, case.parser_flags, case.renderer_flags);
    if rust_ret != c_ret {
        return Err(format!("ret: rust={rust_ret} c={c_ret}"));
    }
    if rust_h != c_h {
        return Err(format!(
            "html differs:\nrust: {:?}\nc:    {:?}",
            String::from_utf8_lossy(&rust_h),
            String::from_utf8_lossy(&c_h)
        ));
    }

    let (rust_e, rust_eret) = rust_events(&case.markdown, case.parser_flags);
    let (c_e, c_eret) = c_events(&case.markdown, case.parser_flags);
    if rust_eret != c_eret {
        return Err(format!("events ret: rust={rust_eret} c={c_eret}"));
    }
    if rust_e != c_e {
        return Err(format!(
            "events differ:\nrust: {}\nc:    {}",
            String::from_utf8_lossy(&rust_e),
            String::from_utf8_lossy(&c_e)
        ));
    }
    Ok(())
}

#[test]
fn differential_spec() {
    let files = [
        "spec.txt",
        "spec-admonitions.txt",
        "spec-footnotes.txt",
        "spec-hard-soft-breaks.txt",
        "spec-highlight.txt",
        "spec-insert.txt",
        "spec-latex-math.txt",
        "spec-permissive-autolinks.txt",
        "spec-preserve-blank-lines.txt",
        "spec-spoilers.txt",
        "spec-strikethrough.txt",
        "spec-subscripts.txt",
        "spec-superscripts.txt",
        "spec-tables.txt",
        "spec-tasklists.txt",
        "spec-underline.txt",
        "spec-wiki-links.txt",
        "regressions.txt",
        "coverage.txt",
    ];

    let mut total = 0usize;
    let mut failures: Vec<String> = Vec::new();

    for f in files {
        let path = format!("upstream/test/{f}");
        let cases = parse_spec_file(&path);
        for case in &cases {
            total += 1;
            if let Err(e) = check_case(case) {
                failures.push(format!("{} example {}: {}", f, case.example, e));
            }
        }
    }

    assert!(
        failures.is_empty(),
        "{}/{} spec cases failed:\n{}",
        failures.len(),
        total,
        failures.join("\n\n")
    );
    eprintln!("differential_spec: {total} cases passed");
}

/// Invalid UTF-8 is not rejected and is handled byte-for-byte like the C
/// oracle: raw invalid bytes pass through verbatim in both the HTML text
/// output and the event stream (numeric entity references to invalid
/// codepoints render as U+FFFD).
#[test]
fn invalid_utf8_matches_c() {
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

    let cases: &[&[u8]] = &[
        b"\xff\xfe\x80",
        b"a\xc3\x28b",       // truncated 2-byte sequence
        b"\xed\xa0\x80",     // UTF-16 surrogate half
        b"\xf4\x90\x80\x80", // above U+10FFFF
        b"\xc0\xaf",         // overlong encoding
        b"&#0;",
        b"&#x0;",
        b"&#xd800;",
        b"&#xdfff;",
        b"&#x110000;",
        b"&#9999999;",
        b"[a](&#0; \"&#xd800;\")",
        b"```&#x110000;\nx\n```",
    ];
    for &input in cases {
        for pflags in [0, ALL_PARSER_FLAGS] {
            for rflags in [0, MD_HTML_FLAG_VERBATIM_ENTITIES, MD_HTML_FLAG_XHTML] {
                let (rust_h, rust_ret) = rust_html(input, pflags, rflags);
                let (c_h, c_ret) = c_html(input, pflags, rflags);
                assert_eq!(
                    rust_ret, c_ret,
                    "html ret for {input:?} pf={pflags:#x} rf={rflags:#x}"
                );
                assert_eq!(
                    rust_h, c_h,
                    "html for {input:?} pf={pflags:#x} rf={rflags:#x}"
                );
                assert!(
                    md4c_rs::to_html(input, pflags, rflags).is_ok(),
                    "to_html for {input:?} pf={pflags:#x} rf={rflags:#x}"
                );
            }

            let (rust_e, rust_eret) = rust_events(input, pflags);
            let (c_e, c_eret) = c_events(input, pflags);
            assert_eq!(rust_eret, c_eret, "events ret for {input:?} pf={pflags:#x}");
            assert_eq!(rust_e, c_e, "events for {input:?} pf={pflags:#x}");
        }
    }
}

/// A callback abort is surfaced as `Err(MdError::Aborted(value))`, not a raw
/// `i32` (the value is preserved, including negative values).
#[test]
fn callback_abort_is_typed() {
    struct AbortVisitor {
        value: i32,
    }
    impl MdParser for AbortVisitor {
        fn text<'a>(&mut self, _ty: TextType, _text: &'a [u8]) -> i32 {
            self.value
        }
    }

    assert_eq!(
        md4c_rs::parse(b"*x*", 0, &mut AbortVisitor { value: 42 }),
        Err(MdError::Aborted(42))
    );
    assert_eq!(
        md4c_rs::parse(b"x", 0, &mut AbortVisitor { value: -7 }),
        Err(MdError::Aborted(-7))
    );
}

#[test]
fn nullchar_text_payload_matches_c() {
    let cases: &[&[u8]] = &[b"\0", b"a\0b", b"`a\0b`"];
    for &input in cases {
        let (rust_e, rust_eret) = rust_events(input, 0);
        let (c_e, c_eret) = c_events(input, 0);
        assert_eq!(rust_eret, c_eret, "events ret for {input:?}");
        assert_eq!(
            rust_e,
            c_e,
            "events differ for {input:?}:\nrust: {}\nc:    {}",
            String::from_utf8_lossy(&rust_e),
            String::from_utf8_lossy(&c_e)
        );

        let (rust_h, rust_ret) = rust_html(input, 0, 0);
        let (c_h, c_ret) = c_html(input, 0, 0);
        assert_eq!(rust_ret, c_ret, "html ret for {input:?}");
        assert_eq!(rust_h, c_h, "html differ for {input:?}");
    }
}

#[test]
fn permissive_autolink_invalid_utf8_tail_matches_c() {
    let cases: &[(&[u8], u32)] = &[
        (b"www.a.b/\xa1", MD_FLAG_PERMISSIVEWWWAUTOLINKS),
        (b"http://a.b/\xff", MD_FLAG_PERMISSIVEURLAUTOLINKS),
    ];
    for &(input, flags) in cases {
        let (rust_h, rust_ret) = rust_html(input, flags, 0);
        let (c_h, c_ret) = c_html(input, flags, 0);
        assert_eq!(rust_ret, c_ret, "html ret for {input:?}");
        assert_eq!(
            rust_h,
            c_h,
            "html differ for {input:?}:\nrust: {:?}\nc:    {:?}",
            String::from_utf8_lossy(&rust_h),
            String::from_utf8_lossy(&c_h)
        );
        let (rust_e, rust_eret) = rust_events(input, flags);
        let (c_e, c_eret) = c_events(input, flags);
        assert_eq!(rust_eret, c_eret, "events ret for {input:?}");
        assert_eq!(rust_e, c_e, "events differ for {input:?}");
    }
}

#[test]
fn entity_lookup_matches_c() {
    let src = std::fs::read_to_string("upstream/src/entity.c").expect("read entity.c");
    let mut names: Vec<Vec<u8>> = Vec::new();
    for line in src.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("{ \"") {
            if let Some(end) = rest.find('"') {
                let name = &rest[..end];
                if name.starts_with('&') && name.ends_with(';') {
                    names.push(name.as_bytes().to_vec());
                }
            }
        }
    }
    assert_eq!(names.len(), 2125, "unexpected entity count in entity.c");

    for name in &names {
        let rust = md4c_rs::entity_lookup(name);
        let c = c_entity_lookup(name);
        assert!(rust.is_some(), "missing entity {name:?}");
        assert_eq!(rust, c, "entity_lookup mismatch for {name:?}");
    }

    let len48 = format!("&{};", "a".repeat(48));
    let len50 = format!("&{};", "a".repeat(50));
    let miss_cases: &[&[u8]] = &[
        b"&notanentity;",
        b"&;",
        b"&a;",
        b"&AMPx;",
        b"&amp;x",
        b"&AElig;extra",
        b"amp;",
        b"&\xff;",
        b"&aelig;",
        len48.as_bytes(),
        len50.as_bytes(),
    ];
    for &q in miss_cases {
        assert_eq!(
            md4c_rs::entity_lookup(q),
            c_entity_lookup(q),
            "entity_lookup mismatch for {q:?}"
        );
    }

    for &empty_or_unterminated in &[b"" as &[u8], b"&", b"&a", b"&amp", b"&amp;\0x"] {
        assert_eq!(md4c_rs::entity_lookup(empty_or_unterminated), None);
    }
}

#[test]
fn callback_abort_matches_c() {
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

    let doc: &[u8] = concat!(
        "# Heading\n\n\n",
        "> [!NOTE]\n> Quoted text with *em*, **strong**, _u_, ++ins++, ~~del~~, ",
        "||spoiler||, ^sup^, ~sub~, ==mark==, `code`, $math$, $$disp$$, ",
        "[[wiki|target]], [link](https://example.com \"t\"), ",
        "![alt](img.png \"it\"), &amp;, \0, <b>raw</b>, a  \nb\nc, and [^fn].\n\n",
        "- [x] task\n- [ ] open\n\n",
        "1. ordered\n\n",
        "---\n\n",
        "```rust\nfn main() {}\n```\n\n",
        "<div>html</div>\n\n",
        "| a | b |\n| :--- | ---: |\n| 1 | 2 |\n\n",
        "[^fn]: footnote body\n"
    )
    .as_bytes();

    let (full_r, rr) = rust_events(doc, ALL_PARSER_FLAGS);
    let (full_c, cr) = c_events(doc, ALL_PARSER_FLAGS);
    assert_eq!(rr, 0);
    assert_eq!(cr, 0);
    assert_eq!(
        full_r, full_c,
        "full event stream must match C before abort tests"
    );

    let n_events = full_r.iter().filter(|&&b| b == b'\n').count();
    assert!(n_events > 50, "expected rich event stream, got {n_events}");

    for abort_at in 1..=n_events {
        for abort_code in [1, 42, -1, -7] {
            let (re, rret) = rust_events_abort(doc, ALL_PARSER_FLAGS, abort_at, abort_code);
            let (ce, cret) = c_events_abort(doc, ALL_PARSER_FLAGS, abort_at, abort_code);
            assert_eq!(
                rret, cret,
                "abort return mismatch at event {abort_at} code {abort_code}: rust={rret} c={cret}"
            );
            assert_eq!(
                re,
                ce,
                "abort event prefix mismatch at event {abort_at} code {abort_code}:\nrust: {}\nc:    {}",
                String::from_utf8_lossy(&re),
                String::from_utf8_lossy(&ce)
            );
        }
    }
}
