//! Named HTML entity table and lookup (port of `entity.c`).

#![forbid(unsafe_code)]

include!("entity_data.rs");

/// Look up `name` (which includes the leading `&` and trailing `;`) in the
/// sorted entity table. Returns `Some((cp1, cp2))` where `cp2 == 0` for
/// single-codepoint entities.
pub fn entity_lookup(name: &[u8]) -> Option<(u32, u32)> {
    // bsearch with the same comparison as C's strncmp(key->name, ent->name,
    // key->name_size): names are NUL-terminated ASCII, so compare name_size
    // bytes (all of them, since the slice length == name_size).
    ENTITY_MAP
        .binary_search_by(|(n, _, _)| {
            // Rust's binary_search_by wants element-vs-probe ordering; C's
            // bsearch comparator is strncmp(probe, element). Entity names are
            // unique, NUL-terminated ASCII and end with ';', so no name is a
            // proper prefix of another and the full lexicographic comparison
            // is equivalent to the truncated strncmp.
            n.as_bytes().cmp(name)
        })
        .map(|i| {
            let (_, a, b) = ENTITY_MAP[i];
            (a, b)
        })
        .ok()
}
