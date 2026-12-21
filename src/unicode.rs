//! Unicode support: UTF-8 decoding, whitespace/punctuation classification and
//! case folding. Faithful port of the `md4c.c` Unicode helpers.
//!
//! The tables are generated from `upstream/src/md4c.c` by a script and stored
//! in `unicode_data.rs`.

#![forbid(unsafe_code)]
#![allow(dead_code)]

include!("unicode_data.rs");

/// Binary search over a sorted codepoint map. Ranges are encoded as
/// `(min | 0x40000000)` followed by `(max | 0x80000000)`.
pub fn unicode_bsearch(codepoint: u32, map: &[u32]) -> i32 {
    let mut beg: i32 = 0;
    let mut end: i32 = map.len() as i32 - 1;
    while beg <= end {
        let mut pivot_beg = (beg + end) / 2;
        let mut pivot_end = pivot_beg;
        if map[pivot_end as usize] & 0x40000000 != 0 {
            pivot_end += 1;
        }
        if map[pivot_beg as usize] & 0x80000000 != 0 {
            pivot_beg -= 1;
        }

        if codepoint < (map[pivot_beg as usize] & 0x00ff_ffff) {
            end = pivot_beg - 1;
        } else if codepoint > (map[pivot_end as usize] & 0x00ff_ffff) {
            beg = pivot_end + 1;
        } else {
            return pivot_beg;
        }
    }
    -1
}

#[inline]
pub fn is_unicode_whitespace(codepoint: u32) -> bool {
    if codepoint <= 0x7f {
        return is_whitespace_ascii(codepoint);
    }
    unicode_bsearch(codepoint, &WHITESPACE_MAP) >= 0
}

#[inline]
pub fn is_unicode_punct(codepoint: u32) -> bool {
    if codepoint <= 0x7f {
        return is_punct_ascii(codepoint);
    }
    unicode_bsearch(codepoint, &PUNCT_MAP) >= 0
}

/// Decode one UTF-8 character at `text[off..]`. Returns (codepoint, char_size).
///
/// The fallback for an invalid byte mirrors the C `md_decode_utf8__`: it
/// returns the value of the (signed) `char` widened to `unsigned`, i.e. a
/// byte >= 0x80 is sign-extended. This quirk is observable through the
/// Unicode whitespace/punctuation classification of malformed input, so it
/// is reproduced exactly.
pub fn decode_utf8(text: &[u8], off: usize) -> (u32, usize) {
    let b0 = text[off];
    if b0 <= 0x7f {
        return (b0 as u32, 1);
    }
    if b0 & 0xe0 == 0xc0 {
        if off + 1 < text.len() && is_utf8_tail(text[off + 1]) {
            return (
                (((b0 as u32) & 0x1f) << 6) | ((text[off + 1] as u32) & 0x3f),
                2,
            );
        }
    } else if b0 & 0xf0 == 0xe0 {
        if off + 2 < text.len() && is_utf8_tail(text[off + 1]) && is_utf8_tail(text[off + 2]) {
            return (
                (((b0 as u32) & 0x0f) << 12)
                    | (((text[off + 1] as u32) & 0x3f) << 6)
                    | ((text[off + 2] as u32) & 0x3f),
                3,
            );
        }
    } else if b0 & 0xf8 == 0xf0 {
        if off + 3 < text.len()
            && is_utf8_tail(text[off + 1])
            && is_utf8_tail(text[off + 2])
            && is_utf8_tail(text[off + 3])
        {
            return (
                (((b0 as u32) & 0x07) << 18)
                    | (((text[off + 1] as u32) & 0x3f) << 12)
                    | (((text[off + 2] as u32) & 0x3f) << 6)
                    | ((text[off + 3] as u32) & 0x3f),
                4,
            );
        }
    }
    (b0 as i8 as i32 as u32, 1)
}

/// Decode the UTF-8 character ending just before `off` (i.e. the character
/// whose last byte is `text[off - 1]`). The invalid-byte fallback mirrors
/// `md_decode_utf8_before__` and sign-extends bytes >= 0x80.
pub fn decode_utf8_before(text: &[u8], off: usize) -> u32 {
    if text[off - 1] > 0x7f {
        if off > 1 && text[off - 2] & 0xe0 == 0xc0 && is_utf8_tail(text[off - 1]) {
            return (((text[off - 2] as u32) & 0x1f) << 6) | ((text[off - 1] as u32) & 0x3f);
        }
        if off > 2
            && text[off - 3] & 0xf0 == 0xe0
            && is_utf8_tail(text[off - 2])
            && is_utf8_tail(text[off - 1])
        {
            return (((text[off - 3] as u32) & 0x0f) << 12)
                | (((text[off - 2] as u32) & 0x3f) << 6)
                | ((text[off - 1] as u32) & 0x3f);
        }
        if off > 3
            && text[off - 4] & 0xf8 == 0xf0
            && is_utf8_tail(text[off - 3])
            && is_utf8_tail(text[off - 2])
            && is_utf8_tail(text[off - 1])
        {
            return (((text[off - 4] as u32) & 0x07) << 18)
                | (((text[off - 3] as u32) & 0x3f) << 12)
                | (((text[off - 2] as u32) & 0x3f) << 6)
                | ((text[off - 1] as u32) & 0x3f);
        }
    }
    text[off - 1] as i8 as i32 as u32
}

#[inline]
fn is_utf8_tail(b: u8) -> bool {
    b & 0xc0 == 0x80
}

/// `FoldInfo` mirrors `MD_UNICODE_FOLD_INFO` (up to 3 codepoints).
#[derive(Clone, Copy)]
pub struct FoldInfo {
    pub codepoints: [u32; 3],
    pub n_codepoints: usize,
}

/// Case folding lookup (mirrors `md_get_unicode_fold_info`).
pub fn get_unicode_fold_info(codepoint: u32) -> FoldInfo {
    if codepoint <= 0x7f {
        let mut c = codepoint;
        if is_upper_ascii(c) {
            c += (b'a' - b'A') as u32;
        }
        return FoldInfo {
            codepoints: [c, 0, 0],
            n_codepoints: 1,
        };
    }

    const LIST: [(&[u32], &[u32], usize); 3] = [
        (&FOLD_MAP_1, &FOLD_MAP_1_DATA, 1),
        (&FOLD_MAP_2, &FOLD_MAP_2_DATA, 2),
        (&FOLD_MAP_3, &FOLD_MAP_3_DATA, 3),
    ];

    for (map, data, n_cp) in LIST {
        let index = unicode_bsearch(codepoint, map);
        if index >= 0 {
            let index = index as usize;
            let mut info = FoldInfo {
                codepoints: [0, 0, 0],
                n_codepoints: n_cp,
            };
            for i in 0..n_cp {
                info.codepoints[i] = data[index * n_cp + i];
            }
            if map[index] != codepoint {
                if (map[index] & 0x00ff_ffff) + 1 == info.codepoints[0] {
                    info.codepoints[0] = codepoint
                        + if (codepoint & 0x1) == (map[index] & 0x1) {
                            1
                        } else {
                            0
                        };
                } else {
                    info.codepoints[0] += codepoint - (map[index] & 0x00ff_ffff);
                }
            }
            return info;
        }
    }

    FoldInfo {
        codepoints: [codepoint, 0, 0],
        n_codepoints: 1,
    }
}

/* ASCII predicates. */
#[inline]
pub fn is_whitespace_ascii(c: u32) -> bool {
    c == b' ' as u32 || c == b'\t' as u32 || c == 0x0b || c == 0x0c
}
#[inline]
pub fn is_punct_ascii(c: u32) -> bool {
    (33..=47).contains(&c)
        || (58..=64).contains(&c)
        || (91..=96).contains(&c)
        || (123..=126).contains(&c)
}
#[inline]
pub fn is_upper_ascii(c: u32) -> bool {
    (b'A' as u32..=b'Z' as u32).contains(&c)
}
#[inline]
pub fn is_lower_ascii(c: u32) -> bool {
    (b'a' as u32..=b'z' as u32).contains(&c)
}
