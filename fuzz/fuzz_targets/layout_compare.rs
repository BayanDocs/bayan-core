//! bayan-lab-compare's comparison of two layouts (LAB-004), `metrics::compare`: both layouts' text as streams with their joined lines, the alignment of the two streams, the matching of page and line breaks through it (M1 to M3), and the pairing and measuring of glyphs (M4). The two layouts come from the input and must be accepted by `Layout::from_json`, as a comparison reads them: the text before the input's first NUL byte is the reference and the text after it the candidate (a JSON text cannot hold a NUL unescaped); an input without one is compared with itself. The limits are lowered as `docx_hints` lowers its own, so that an input cannot keep the alignment busy for seconds: libFuzzer's timeout then catches work that grows faster than its input rather than work the limits allow. For every pair: comparing it again gives the same result; every count of agreed breaks is at most its total and at most the candidate's pages (M2) or lines (M3), since a break of the candidate agrees with at most one of the reference's, and its agreed breaks are ranges in ascending order that add up to it; the matched text is at most either side's; and each of the two layouts compared with itself, when the alignment completes, agrees fully: M1's difference is zero, every break of M2 and M3 agrees, and every distance of M4 is zero.

#![no_main]

use bayan_lab_compare::align;
use bayan_lab_compare::metrics::{self, Breaks, compare};
use bayan_lab_layout::layout::{Layout, Points};
use libfuzzer_sys::fuzz_target;

/// The limits of `docx_hints`' comparisons: 50 million steps of alignment instead of the default four billion, which crafted streams take about a minute to use up (`align::Limits::DEFAULT`), and a million characters a stream, more than an input of 64 KiB can make.
const LIMITS: metrics::Limits = metrics::Limits {
    align: align::Limits {
        max_work: 50_000_000,
    },
    max_chars: 1 << 20,
};

/// A layout from the bytes, if they are UTF-8 and `Layout::from_json` accepts them.
fn layout(bytes: &[u8]) -> Option<Layout> {
    Layout::from_json(std::str::from_utf8(bytes).ok()?).ok()
}

/// The agreed breaks are at most all breaks, and are the ranges that add up to them: ascending, none empty, no two touching, within the total.
fn check_breaks(breaks: &Breaks) {
    assert!(breaks.agreed <= breaks.total);
    let counted: u64 = breaks
        .agreed_breaks
        .iter()
        .map(|range| range[1] - range[0])
        .sum();
    assert_eq!(counted, breaks.agreed);
    assert!(
        breaks
            .agreed_breaks
            .iter()
            .all(|range| range[0] < range[1] && range[1] <= breaks.total)
    );
    assert!(
        breaks
            .agreed_breaks
            .windows(2)
            .all(|pair| pair[0][1] < pair[1][0])
    );
    assert_eq!(
        breaks.first_difference.is_some(),
        breaks.agreed < breaks.total
    );
}

fuzz_target!(|data: &[u8]| {
    let (reference, candidate) = match data.iter().position(|&byte| byte == 0) {
        Some(nul) => (&data[..nul], &data[nul + 1..]),
        None => (data, data),
    };
    let (Some(reference), Some(candidate)) = (layout(reference), layout(candidate)) else {
        return;
    };
    let measured = compare(&reference, &candidate, &LIMITS);
    assert_eq!(compare(&reference, &candidate, &LIMITS), measured);
    if let Ok(measured) = measured {
        let comparison = &measured.comparison;
        check_breaks(&comparison.m2);
        check_breaks(&comparison.m3);
        // A break of the candidate agrees with at most one of the reference's, so no more of them agree than the candidate has pages (M2) and lines (M3; a line of the stream joins one or more of the layout's lines), as docx_hints checks for M7.
        let candidate_lines: usize = candidate.pages.iter().map(|page| page.lines.len()).sum();
        assert!(comparison.m2.agreed <= u64::from(candidate.page_count));
        assert!(comparison.m3.agreed <= u64::try_from(candidate_lines).unwrap());
        let text = comparison.text;
        assert!(text.matched <= text.reference.min(text.candidate));
    }
    for layout in [&reference, &candidate] {
        let Ok(itself) = compare(layout, layout, &LIMITS) else {
            continue;
        };
        let comparison = &itself.comparison;
        if !comparison.text.complete {
            continue;
        }
        assert_eq!(comparison.m1.difference(), 0);
        assert_eq!(comparison.m2.agreed, comparison.m2.total);
        assert_eq!(comparison.m3.agreed, comparison.m3.total);
        for spread in [comparison.m4.x, comparison.m4.y].into_iter().flatten() {
            assert_eq!(spread.max, Points::ZERO);
        }
    }
});
