//! Prints an honest Rust-vs-C speed table on three document sizes. This is a
//! `cargo test -- --nocapture` report, not an assertion (there is no target).

#![allow(unsafe_code)]

mod common;

use common::*;
use md4c_rs::*;

fn document(n: usize) -> Vec<u8> {
    let mut s = String::new();
    while s.len() < n {
        s.push_str(
            "# Heading\n\nSome *emphasised* and **strong** text with a [link](http://x).\n\n",
        );
        s.push_str("- item one\n- item two\n  - nested\n\n");
        s.push_str("> a quote\n>\n> more\n\n");
        s.push_str("|a|b|\n|-|-|\n|1|2|\n\n");
        s.push_str("```\ncode block\nmore code\n```\n\n");
        s.push_str("Paragraph with `code`, &amp; entity, and ~~strike~~.\n\n");
    }
    s.truncate(n);
    s.into_bytes()
}

#[test]
fn print_speed() {
    for n in [10_000usize, 100_000, 1_000_000] {
        let doc = document(n);
        let flags = MD_DIALECT_GITHUB;

        assert_eq!(
            rust_html(&doc, flags, 0),
            c_html(&doc, flags, 0),
            "speed benchmark output mismatch at n={n}"
        );

        let start = std::time::Instant::now();
        for _ in 0..10 {
            let _ = rust_html(&doc, flags, 0);
        }
        let rust_time = start.elapsed().as_secs_f64() / 10.0;

        let start = std::time::Instant::now();
        for _ in 0..10 {
            let _ = c_html(&doc, flags, 0);
        }
        let c_time = start.elapsed().as_secs_f64() / 10.0;

        println!(
            "speed n={n:>7}  rust={rust_time:>9.4}s  c={c_time:>9.4}s  ratio={:.1}x",
            rust_time / c_time
        );
    }
}
