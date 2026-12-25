//! The checked geometry methods against exact 128-bit arithmetic, on values anywhere in the range of a [`Blu`] and many near its limits: each returns `None` (or `Overflow`) exactly where its plain counterpart would overflow, and otherwise the plain counterpart's result.
//!
//! The reference functions below take the plain methods' steps in `i128`, where nothing can overflow, and check after each step that the value fits in an `i64`. The plain methods are called only where the reference says that they do not overflow, so these tests pass alike in the dev profile, where an overflow panics, and in the release profile, where it wraps around.

use bayan_units::{Blu, Insets, Overflow, Point, Rect, Size};
use proptest::prelude::*;

/// A length anywhere in the range, mostly near its limits, around zero, and around a quarter of the range on either side, where two or three of them add up to the limits.
fn length() -> impl Strategy<Value = Blu> {
    const QUARTER: i64 = 1 << 62;
    prop_oneof![
        any::<i64>(),
        i64::MIN..=i64::MIN + 1_000,
        i64::MAX - 1_000..=i64::MAX,
        -1_000_i64..=1_000,
        QUARTER - 1_000..=QUARTER + 1_000,
        -QUARTER - 1_000..=-QUARTER + 1_000,
    ]
    .prop_map(Blu)
}

fn point() -> impl Strategy<Value = Point> {
    (length(), length()).prop_map(|(x, y)| Point::new(x, y))
}

fn rect() -> impl Strategy<Value = Rect> {
    (point(), length(), length())
        .prop_map(|(origin, width, height)| Rect::new(origin, Size::new(width, height)))
}

fn insets() -> impl Strategy<Value = Insets> {
    (length(), length(), length(), length()).prop_map(|(top, right, bottom, left)| Insets {
        top,
        right,
        bottom,
        left,
    })
}

/// The largest page Word allows, 22 inches, and drawings that extend a little beyond it: values from documents once they are brought into that range.
const PAGE: i64 = 2 * 22 * 1_828_800;

fn realistic_length() -> impl Strategy<Value = Blu> {
    (-PAGE..=PAGE).prop_map(Blu)
}

fn realistic_rect() -> impl Strategy<Value = Rect> {
    (
        realistic_length(),
        realistic_length(),
        realistic_length(),
        realistic_length(),
    )
        .prop_map(|(x, y, width, height)| Rect::new(Point::new(x, y), Size::new(width, height)))
}

/// The plain geometry methods computed in `i128`, step by step as they compute, with `None` where a step's result does not fit in an `i64`, which is where the plain method overflows.
mod exact {
    use super::{Blu, Insets, Overflow, Point, Rect, Size};

    fn fit(value: i128) -> Option<Blu> {
        i64::try_from(value).ok().map(Blu)
    }

    fn add(a: Blu, b: Blu) -> Option<Blu> {
        fit(i128::from(a.0) + i128::from(b.0))
    }

    fn sub(a: Blu, b: Blu) -> Option<Blu> {
        fit(i128::from(a.0) - i128::from(b.0))
    }

    pub fn translated(point: Point, dx: Blu, dy: Blu) -> Option<Point> {
        Some(Point::new(add(point.x, dx)?, add(point.y, dy)?))
    }

    pub fn from_edges(left: Blu, top: Blu, right: Blu, bottom: Blu) -> Option<Rect> {
        Some(Rect::new(
            Point::new(left, top),
            Size::new(sub(right, left)?, sub(bottom, top)?),
        ))
    }

    pub fn right(rect: Rect) -> Option<Blu> {
        add(rect.origin.x, rect.size.width)
    }

    pub fn bottom(rect: Rect) -> Option<Blu> {
        add(rect.origin.y, rect.size.height)
    }

    /// `contains` compares left, right, top and bottom in that order and stops at the first comparison that fails, so it computes the right edge only for a point on or right of the left edge, and the bottom edge only for a point inside both vertical edges and on or below the top edge.
    pub fn contains(rect: Rect, point: Point) -> Option<bool> {
        if point.x < rect.origin.x {
            return Some(false);
        }
        if point.x >= right(rect)? {
            return Some(false);
        }
        if point.y < rect.origin.y {
            return Some(false);
        }
        Some(point.y < bottom(rect)?)
    }

    pub fn intersection(a: Rect, b: Rect) -> Result<Option<Rect>, Overflow> {
        let edges = || -> Option<Rect> {
            from_edges(
                a.origin.x.max(b.origin.x),
                a.origin.y.max(b.origin.y),
                right(a)?.min(right(b)?),
                bottom(a)?.min(bottom(b)?),
            )
        };
        let overlap = edges().ok_or(Overflow)?;
        Ok((!overlap.is_empty()).then_some(overlap))
    }

    pub fn union(a: Rect, b: Rect) -> Option<Rect> {
        if a.is_empty() {
            return Some(b);
        }
        if b.is_empty() {
            return Some(a);
        }
        from_edges(
            a.origin.x.min(b.origin.x),
            a.origin.y.min(b.origin.y),
            right(a)?.max(right(b)?),
            bottom(a)?.max(bottom(b)?),
        )
    }

    pub fn inset(rect: Rect, insets: Insets) -> Option<Rect> {
        from_edges(
            add(rect.origin.x, insets.left)?,
            add(rect.origin.y, insets.top)?,
            sub(right(rect)?, insets.right)?,
            sub(bottom(rect)?, insets.bottom)?,
        )
    }

    pub fn outset(rect: Rect, insets: Insets) -> Option<Rect> {
        from_edges(
            sub(rect.origin.x, insets.left)?,
            sub(rect.origin.y, insets.top)?,
            add(right(rect)?, insets.right)?,
            add(bottom(rect)?, insets.bottom)?,
        )
    }

    pub fn translated_rect(rect: Rect, dx: Blu, dy: Blu) -> Option<Rect> {
        Some(Rect::new(translated(rect.origin, dx, dy)?, rect.size))
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(4_096))]

    #[test]
    fn points_move_exactly_or_report_overflow(point in point(), dx in length(), dy in length()) {
        let expected = exact::translated(point, dx, dy);
        prop_assert_eq!(point.checked_translated(dx, dy), expected);
        if let Some(moved) = expected {
            prop_assert_eq!(point.translated(dx, dy), moved);
        }
    }

    #[test]
    fn edges_and_rectangles_from_edges_are_exact_or_report_overflow(rect in rect(), left in length(), top in length(), right in length(), bottom in length()) {
        let expected = exact::from_edges(left, top, right, bottom);
        prop_assert_eq!(Rect::checked_from_edges(left, top, right, bottom), expected);
        if let Some(made) = expected {
            prop_assert_eq!(Rect::from_edges(left, top, right, bottom), made);
        }
        prop_assert_eq!(rect.checked_right(), exact::right(rect));
        if let Some(edge) = exact::right(rect) {
            prop_assert_eq!(rect.right(), edge);
        }
        prop_assert_eq!(rect.checked_bottom(), exact::bottom(rect));
        if let Some(edge) = exact::bottom(rect) {
            prop_assert_eq!(rect.bottom(), edge);
        }
    }

    #[test]
    fn containment_is_exact_or_reports_overflow(rect in rect(), point in point()) {
        let expected = exact::contains(rect, point);
        prop_assert_eq!(rect.checked_contains(point), expected);
        if let Some(inside) = expected {
            prop_assert_eq!(rect.contains(point), inside);
        }
    }

    // A point inside the rectangle, or just outside one of its edges, so that the comparisons with the right and the bottom edge are reached often.
    #[test]
    fn containment_near_the_edges_is_exact_or_reports_overflow(rect in rect(), dx in -2_i64..=2, dy in -2_i64..=2, at_far_edge in any::<(bool, bool)>()) {
        let x = if at_far_edge.0 { exact::right(rect).map(|edge| edge.0) } else { Some(rect.origin.x.0) };
        let y = if at_far_edge.1 { exact::bottom(rect).map(|edge| edge.0) } else { Some(rect.origin.y.0) };
        if let (Some(x), Some(y)) = (x.and_then(|x| x.checked_add(dx)), y.and_then(|y| y.checked_add(dy))) {
            let point = Point::new(Blu(x), Blu(y));
            let expected = exact::contains(rect, point);
            prop_assert_eq!(rect.checked_contains(point), expected);
            if let Some(inside) = expected {
                prop_assert_eq!(rect.contains(point), inside);
            }
        }
    }

    #[test]
    fn intersections_and_unions_are_exact_or_report_overflow(a in rect(), b in rect()) {
        let expected = exact::intersection(a, b);
        prop_assert_eq!(a.checked_intersection(b), expected);
        if let Ok(overlap) = expected {
            prop_assert_eq!(a.intersection(b), overlap);
        }
        let expected = exact::union(a, b);
        prop_assert_eq!(a.checked_union(b), expected);
        if let Some(cover) = expected {
            prop_assert_eq!(a.union(b), cover);
        }
    }

    // The second rectangle is the first one moved and resized a little, so that the two overlap often, also near the limits.
    #[test]
    fn overlapping_rectangles_intersect_exactly_or_report_overflow(a in rect(), dx in -1_000_i64..=1_000, dy in -1_000_i64..=1_000, dw in -1_000_i64..=1_000, dh in -1_000_i64..=1_000) {
        let moved = (a.origin.x.0.checked_add(dx), a.origin.y.0.checked_add(dy), a.size.width.0.checked_add(dw), a.size.height.0.checked_add(dh));
        if let (Some(x), Some(y), Some(width), Some(height)) = moved {
            let b = Rect::new(Point::new(Blu(x), Blu(y)), Size::new(Blu(width), Blu(height)));
            let expected = exact::intersection(a, b);
            prop_assert_eq!(a.checked_intersection(b), expected);
            if let Ok(overlap) = expected {
                prop_assert_eq!(a.intersection(b), overlap);
            }
            let expected = exact::union(a, b);
            prop_assert_eq!(a.checked_union(b), expected);
            if let Some(cover) = expected {
                prop_assert_eq!(a.union(b), cover);
            }
        }
    }

    #[test]
    fn insets_outsets_and_moves_are_exact_or_report_overflow(rect in rect(), insets in insets(), dx in length(), dy in length()) {
        let expected = exact::inset(rect, insets);
        prop_assert_eq!(rect.checked_inset(insets), expected);
        if let Some(inner) = expected {
            prop_assert_eq!(rect.inset(insets), inner);
        }
        let expected = exact::outset(rect, insets);
        prop_assert_eq!(rect.checked_outset(insets), expected);
        if let Some(outer) = expected {
            prop_assert_eq!(rect.outset(insets), outer);
        }
        let expected = exact::translated_rect(rect, dx, dy);
        prop_assert_eq!(rect.checked_translated(dx, dy), expected);
        if let Some(moved) = expected {
            prop_assert_eq!(rect.translated(dx, dy), moved);
        }
    }

    // Values brought into the range Word accepts never overflow, so the checked methods always give the plain results there.
    #[test]
    fn realistic_geometry_never_overflows(a in realistic_rect(), b in realistic_rect(), point in (realistic_length(), realistic_length()), margins in (realistic_length(), realistic_length(), realistic_length(), realistic_length())) {
        let point = Point::new(point.0, point.1);
        let insets = Insets { top: margins.0, right: margins.1, bottom: margins.2, left: margins.3 };
        prop_assert_eq!(point.checked_translated(a.size.width, a.size.height), Some(point.translated(a.size.width, a.size.height)));
        prop_assert_eq!(Rect::checked_from_edges(a.origin.x, a.origin.y, b.origin.x, b.origin.y), Some(Rect::from_edges(a.origin.x, a.origin.y, b.origin.x, b.origin.y)));
        prop_assert_eq!(a.checked_right(), Some(a.right()));
        prop_assert_eq!(a.checked_bottom(), Some(a.bottom()));
        prop_assert_eq!(a.checked_contains(point), Some(a.contains(point)));
        prop_assert_eq!(a.checked_intersection(b), Ok(a.intersection(b)));
        prop_assert_eq!(a.checked_union(b), Some(a.union(b)));
        prop_assert_eq!(a.checked_inset(insets), Some(a.inset(insets)));
        prop_assert_eq!(a.checked_outset(insets), Some(a.outset(insets)));
        prop_assert_eq!(a.checked_translated(point.x, point.y), Some(a.translated(point.x, point.y)));
    }
}
