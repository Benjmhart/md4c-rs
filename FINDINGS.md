# Findings

No unfixable divergences between the safe Rust port and the unmodified C
oracle were found. The differential suite (all `upstream/test/*.txt` spec,
regression and coverage examples, the `pathological-tests.py` inputs, and
50 000 fixed-seed random documents) is byte-identical for both HTML output and
the callback event stream; `skipped = 0`.

Every divergence found during development was a port bug and was fixed, not
paper-overed: the full corpus passes with no `#[ignore]`d tests.
