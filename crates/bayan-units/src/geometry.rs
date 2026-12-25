//! Points, sizes, rectangles and insets in BLU.
//!
//! Coordinates follow the page: x grows to the right and y grows downward, as in OOXML.
//!
//! Every method that adds or subtracts comes in two forms (the crate's documentation, under "Overflow", says when to use which). The plain one, such as [`Rect::inset`], computes with [`Blu`]'s operators, so like them it panics on overflow in builds with overflow checks and wraps around otherwise. Its `checked_` twin, such as [`Rect::checked_inset`], takes the same steps with [`Blu`]'s `checked_` methods: it returns the plain method's result wherever the plain method computes one, and `None` exactly where the plain method would overflow ([`Overflow`] for [`Rect::checked_intersection`], whose result is already an `Option`), in every build, without ever panicking or wrapping. The property tests in `tests/properties/geometry.rs` check both against exact 128-bit arithmetic, near the limits of a [`Blu`] too.

use core::fmt;

use crate::Blu;

/// A position on the page.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Point {
    /// The distance to the right of the origin.
    pub x: Blu,
    /// The distance below the origin.
    pub y: Blu,
}

impl Point {
    /// The origin, (0, 0).
    pub const ORIGIN: Point = Point::new(Blu::ZERO, Blu::ZERO);

    /// The point (`x`, `y`).
    #[must_use]
    pub const fn new(x: Blu, y: Blu) -> Point {
        Point { x, y }
    }

    /// This point moved `dx` to the right and `dy` down.
    ///
    /// It overflows like [`Blu`]'s operators; for values from a document, use [`Point::checked_translated`] (see [Overflow](crate#overflow)).
    #[must_use]
    pub fn translated(self, dx: Blu, dy: Blu) -> Point {
        Point::new(self.x + dx, self.y + dy)
    }

    /// [`Point::translated`], or `None` where it would overflow: where a coordinate of the moved point does not fit in a [`Blu`].
    #[must_use]
    pub const fn checked_translated(self, dx: Blu, dy: Blu) -> Option<Point> {
        match (self.x.checked_add(dx), self.y.checked_add(dy)) {
            (Some(x), Some(y)) => Some(Point::new(x, y)),
            _ => None,
        }
    }
}

/// A width and a height.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Size {
    /// The extent from left to right.
    pub width: Blu,
    /// The extent from top to bottom.
    pub height: Blu,
}

impl Size {
    /// No extent at all.
    pub const ZERO: Size = Size::new(Blu::ZERO, Blu::ZERO);

    /// The size `width` × `height`.
    #[must_use]
    pub const fn new(width: Blu, height: Blu) -> Size {
        Size { width, height }
    }

    /// Whether the size covers no area: its width or its height is zero or negative.
    #[must_use]
    pub const fn is_empty(self) -> bool {
        self.width.0 <= 0 || self.height.0 <= 0
    }
}

/// A rectangle with sides parallel to the page's edges: its top-left corner and its size.
///
/// It contains the points from its left edge up to, but not including, its right edge, and from its top edge up to, but not including, its bottom edge, so two rectangles that share an edge do not overlap. A rectangle whose width or height is zero or negative is empty: it contains no point.
///
/// ```
/// use bayan_units::{Blu, Insets, Point, Rect, Size};
///
/// // A US Letter page with 1-inch margins.
/// let page = Rect::new(Point::ORIGIN, Size::new(Blu::from_twips(12_240), Blu::from_twips(15_840)));
/// let body = page.inset(Insets::uniform(Blu::INCH));
/// assert_eq!(body.left(), Blu::INCH);
/// assert_eq!(body.size.width, Blu::from_twips(9_360)); // 6.5 inches
/// assert!(body.contains(Point::new(Blu::INCH, Blu::INCH)));
/// assert!(!body.contains(Point::new(body.right(), Blu::INCH)));
/// ```
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Rect {
    /// The top-left corner.
    pub origin: Point,
    /// The width and height.
    pub size: Size,
}

impl Rect {
    /// The rectangle with top-left corner `origin` and size `size`.
    #[must_use]
    pub const fn new(origin: Point, size: Size) -> Rect {
        Rect { origin, size }
    }

    /// The rectangle between the given edges.
    ///
    /// It overflows like [`Blu`]'s operators; for values from a document, use [`Rect::checked_from_edges`] (see [Overflow](crate#overflow)).
    #[must_use]
    pub fn from_edges(left: Blu, top: Blu, right: Blu, bottom: Blu) -> Rect {
        Rect::new(Point::new(left, top), Size::new(right - left, bottom - top))
    }

    /// [`Rect::from_edges`], or `None` where it would overflow: where the width or the height does not fit in a [`Blu`].
    #[must_use]
    pub const fn checked_from_edges(left: Blu, top: Blu, right: Blu, bottom: Blu) -> Option<Rect> {
        match (right.checked_sub(left), bottom.checked_sub(top)) {
            (Some(width), Some(height)) => {
                Some(Rect::new(Point::new(left, top), Size::new(width, height)))
            }
            _ => None,
        }
    }

    /// The x of the left edge.
    #[must_use]
    pub const fn left(self) -> Blu {
        self.origin.x
    }

    /// The y of the top edge.
    #[must_use]
    pub const fn top(self) -> Blu {
        self.origin.y
    }

    /// The x of the right edge: the left edge plus the width.
    ///
    /// It overflows like [`Blu`]'s operators; for values from a document, use [`Rect::checked_right`] (see [Overflow](crate#overflow)).
    #[must_use]
    pub fn right(self) -> Blu {
        self.origin.x + self.size.width
    }

    /// [`Rect::right`], or `None` where it would overflow: where the right edge does not fit in a [`Blu`].
    #[must_use]
    pub const fn checked_right(self) -> Option<Blu> {
        self.origin.x.checked_add(self.size.width)
    }

    /// The y of the bottom edge: the top edge plus the height.
    ///
    /// It overflows like [`Blu`]'s operators; for values from a document, use [`Rect::checked_bottom`] (see [Overflow](crate#overflow)).
    #[must_use]
    pub fn bottom(self) -> Blu {
        self.origin.y + self.size.height
    }

    /// [`Rect::bottom`], or `None` where it would overflow: where the bottom edge does not fit in a [`Blu`].
    #[must_use]
    pub const fn checked_bottom(self) -> Option<Blu> {
        self.origin.y.checked_add(self.size.height)
    }

    /// Whether the rectangle covers no area.
    #[must_use]
    pub const fn is_empty(self) -> bool {
        self.size.is_empty()
    }

    /// Whether `point` lies inside: on or right of the left edge and left of the right edge, on or below the top edge and above the bottom edge.
    ///
    /// It overflows like [`Blu`]'s operators; for values from a document, use [`Rect::checked_contains`] (see [Overflow](crate#overflow)).
    #[must_use]
    pub fn contains(self, point: Point) -> bool {
        self.left() <= point.x
            && point.x < self.right()
            && self.top() <= point.y
            && point.y < self.bottom()
    }

    /// [`Rect::contains`], or `None` where it would overflow: where it must compare the point with the right or the bottom edge, and that edge does not fit in a [`Blu`]. Like `contains`, it compares in the order left, right, top, bottom, and stops at the first comparison that fails.
    #[must_use]
    pub fn checked_contains(self, point: Point) -> Option<bool> {
        Some(
            self.left() <= point.x
                && point.x < self.checked_right()?
                && self.top() <= point.y
                && point.y < self.checked_bottom()?,
        )
    }

    /// The area both rectangles cover, or `None` if they do not overlap.
    ///
    /// It overflows like [`Blu`]'s operators; for values from a document, use [`Rect::checked_intersection`] (see [Overflow](crate#overflow)).
    #[must_use]
    pub fn intersection(self, other: Rect) -> Option<Rect> {
        let overlap = Rect::from_edges(
            self.left().max(other.left()),
            self.top().max(other.top()),
            self.right().min(other.right()),
            self.bottom().min(other.bottom()),
        );
        if overlap.is_empty() {
            None
        } else {
            Some(overlap)
        }
    }

    /// [`Rect::intersection`], as `Ok`, or [`Overflow`] where it would overflow: where the right or the bottom edge of either rectangle does not fit in a [`Blu`], or the rectangles lie so far apart that the distance between them does not.
    ///
    /// # Errors
    ///
    /// [`Overflow`] where [`Rect::intersection`] would overflow.
    pub fn checked_intersection(self, other: Rect) -> Result<Option<Rect>, Overflow> {
        let overlap = Rect::checked_from_edges(
            self.left().max(other.left()),
            self.top().max(other.top()),
            self.checked_right()
                .ok_or(Overflow)?
                .min(other.checked_right().ok_or(Overflow)?),
            self.checked_bottom()
                .ok_or(Overflow)?
                .min(other.checked_bottom().ok_or(Overflow)?),
        )
        .ok_or(Overflow)?;
        if overlap.is_empty() {
            Ok(None)
        } else {
            Ok(Some(overlap))
        }
    }

    /// The smallest rectangle that covers both. An empty rectangle covers nothing, so the union with an empty rectangle is the other rectangle.
    ///
    /// It overflows like [`Blu`]'s operators; for values from a document, use [`Rect::checked_union`] (see [Overflow](crate#overflow)).
    #[must_use]
    pub fn union(self, other: Rect) -> Rect {
        if self.is_empty() {
            other
        } else if other.is_empty() {
            self
        } else {
            Rect::from_edges(
                self.left().min(other.left()),
                self.top().min(other.top()),
                self.right().max(other.right()),
                self.bottom().max(other.bottom()),
            )
        }
    }

    /// [`Rect::union`], or `None` where it would overflow: where neither rectangle is empty, and the right or the bottom edge of either, or the width or the height of the union, does not fit in a [`Blu`].
    #[must_use]
    pub fn checked_union(self, other: Rect) -> Option<Rect> {
        if self.is_empty() {
            Some(other)
        } else if other.is_empty() {
            Some(self)
        } else {
            Rect::checked_from_edges(
                self.left().min(other.left()),
                self.top().min(other.top()),
                self.checked_right()?.max(other.checked_right()?),
                self.checked_bottom()?.max(other.checked_bottom()?),
            )
        }
    }

    /// The rectangle with each edge moved inward by the matching inset, as page margins shrink a page to its text area.
    ///
    /// It overflows like [`Blu`]'s operators; for values from a document, use [`Rect::checked_inset`] (see [Overflow](crate#overflow)).
    #[must_use]
    pub fn inset(self, insets: Insets) -> Rect {
        Rect::from_edges(
            self.left() + insets.left,
            self.top() + insets.top,
            self.right() - insets.right,
            self.bottom() - insets.bottom,
        )
    }

    /// [`Rect::inset`], or `None` where it would overflow: where an edge of either rectangle, or the new width or height, does not fit in a [`Blu`].
    #[must_use]
    pub fn checked_inset(self, insets: Insets) -> Option<Rect> {
        Rect::checked_from_edges(
            self.left().checked_add(insets.left)?,
            self.top().checked_add(insets.top)?,
            self.checked_right()?.checked_sub(insets.right)?,
            self.checked_bottom()?.checked_sub(insets.bottom)?,
        )
    }

    /// The rectangle with each edge moved outward by the matching inset.
    ///
    /// It overflows like [`Blu`]'s operators; for values from a document, use [`Rect::checked_outset`] (see [Overflow](crate#overflow)).
    #[must_use]
    pub fn outset(self, insets: Insets) -> Rect {
        Rect::from_edges(
            self.left() - insets.left,
            self.top() - insets.top,
            self.right() + insets.right,
            self.bottom() + insets.bottom,
        )
    }

    /// [`Rect::outset`], or `None` where it would overflow: where an edge of either rectangle, or the new width or height, does not fit in a [`Blu`].
    #[must_use]
    pub fn checked_outset(self, insets: Insets) -> Option<Rect> {
        Rect::checked_from_edges(
            self.left().checked_sub(insets.left)?,
            self.top().checked_sub(insets.top)?,
            self.checked_right()?.checked_add(insets.right)?,
            self.checked_bottom()?.checked_add(insets.bottom)?,
        )
    }

    /// The rectangle moved `dx` to the right and `dy` down.
    ///
    /// It overflows like [`Blu`]'s operators; for values from a document, use [`Rect::checked_translated`] (see [Overflow](crate#overflow)).
    #[must_use]
    pub fn translated(self, dx: Blu, dy: Blu) -> Rect {
        Rect::new(self.origin.translated(dx, dy), self.size)
    }

    /// [`Rect::translated`], or `None` where it would overflow: where a coordinate of the moved top-left corner does not fit in a [`Blu`]. Like `translated`, it keeps the size and does not compute the right or the bottom edge.
    #[must_use]
    pub const fn checked_translated(self, dx: Blu, dy: Blu) -> Option<Rect> {
        match self.origin.checked_translated(dx, dy) {
            Some(origin) => Some(Rect::new(origin, self.size)),
            None => None,
        }
    }
}

/// The error of [`Rect::checked_intersection`]: [`Rect::intersection`] would overflow, because a coordinate or a distance that it computes does not fit in a [`Blu`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Overflow;

impl fmt::Display for Overflow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a coordinate or a distance does not fit in a BLU")
    }
}

impl core::error::Error for Overflow {}

/// Distances from each of the four edges of a rectangle, such as page margins or cell padding.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Insets {
    /// From the top edge.
    pub top: Blu,
    /// From the right edge.
    pub right: Blu,
    /// From the bottom edge.
    pub bottom: Blu,
    /// From the left edge.
    pub left: Blu,
}

impl Insets {
    /// No inset on any side.
    pub const ZERO: Insets = Insets::uniform(Blu::ZERO);

    /// The same inset on all four sides.
    #[must_use]
    pub const fn uniform(inset: Blu) -> Insets {
        Insets {
            top: inset,
            right: inset,
            bottom: inset,
            left: inset,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(left: i64, top: i64, right: i64, bottom: i64) -> Rect {
        Rect::new(
            Point::new(Blu(left), Blu(top)),
            Size::new(Blu(right - left), Blu(bottom - top)),
        )
    }

    #[test]
    fn points_move() {
        assert_eq!(
            Point::new(Blu(1), Blu(2)).translated(Blu(10), Blu(-20)),
            Point::new(Blu(11), Blu(-18))
        );
        assert_eq!(Point::ORIGIN, Point::new(Blu(0), Blu(0)));
    }

    #[test]
    fn sizes_without_area_are_empty() {
        assert!(!Size::new(Blu(1), Blu(1)).is_empty());
        assert!(Size::ZERO.is_empty());
        assert!(Size::new(Blu(5), Blu(0)).is_empty());
        assert!(Size::new(Blu(-5), Blu(5)).is_empty());
    }

    #[test]
    fn rectangles_have_edges() {
        let r = rect(10, 20, 110, 70);
        assert_eq!(
            (r.left(), r.top(), r.right(), r.bottom()),
            (Blu(10), Blu(20), Blu(110), Blu(70))
        );
        assert_eq!(Rect::from_edges(Blu(10), Blu(20), Blu(110), Blu(70)), r);
        assert_eq!(r.size, Size::new(Blu(100), Blu(50)));
        assert!(!r.is_empty());
        assert!(rect(10, 20, 10, 70).is_empty());
        assert!(Rect::from_edges(Blu(5), Blu(5), Blu(4), Blu(6)).is_empty());
    }

    #[test]
    fn contains_its_top_left_but_not_its_bottom_right_edges() {
        let r = rect(0, 0, 10, 10);
        assert!(r.contains(Point::new(Blu(0), Blu(0))));
        assert!(r.contains(Point::new(Blu(9), Blu(9))));
        assert!(!r.contains(Point::new(Blu(10), Blu(5))));
        assert!(!r.contains(Point::new(Blu(5), Blu(10))));
        assert!(!r.contains(Point::new(Blu(-1), Blu(5))));
        assert!(!rect(0, 0, 0, 10).contains(Point::new(Blu(0), Blu(0))));
    }

    #[test]
    fn intersects_overlapping_rectangles_only() {
        let a = rect(0, 0, 10, 10);
        assert_eq!(a.intersection(rect(5, -5, 20, 5)), Some(rect(5, 0, 10, 5)));
        assert_eq!(a.intersection(a), Some(a));
        assert_eq!(a.intersection(rect(10, 0, 20, 10)), None); // sharing an edge is not overlapping
        assert_eq!(a.intersection(rect(20, 20, 30, 30)), None);
        assert_eq!(a.intersection(rect(2, 2, 2, 8)), None); // an empty rectangle
    }

    #[test]
    fn unites_into_the_bounding_box() {
        let a = rect(0, 0, 10, 10);
        assert_eq!(a.union(rect(20, -5, 30, 5)), rect(0, -5, 30, 10));
        assert_eq!(a.union(rect(100, 100, 100, 200)), a); // empty: covers nothing
        assert_eq!(Rect::default().union(a), a);
    }

    #[test]
    fn insets_and_outsets_move_each_edge() {
        let page = rect(0, 0, 12_240, 15_840);
        let margins = Insets {
            top: Blu(1_440),
            right: Blu(1_800),
            bottom: Blu(720),
            left: Blu(1_080),
        };
        let body = page.inset(margins);
        assert_eq!(body, rect(1_080, 1_440, 10_440, 15_120));
        assert_eq!(body.outset(margins), page);
        assert_eq!(
            page.inset(Insets::uniform(Blu(10))),
            rect(10, 10, 12_230, 15_830)
        );
        assert_eq!(
            Insets::uniform(Blu(3)),
            Insets {
                top: Blu(3),
                right: Blu(3),
                bottom: Blu(3),
                left: Blu(3)
            }
        );
        assert_eq!(page.inset(Insets::ZERO), page);
        // Margins wider than the page leave an empty rectangle, never a reflected one.
        assert!(
            rect(0, 0, 100, 100)
                .inset(Insets::uniform(Blu(60)))
                .is_empty()
        );
    }

    #[test]
    fn rectangles_move() {
        assert_eq!(
            rect(0, 0, 10, 10).translated(Blu(5), Blu(-5)),
            rect(5, -5, 15, 5)
        );
    }

    #[test]
    fn checked_methods_give_the_plain_results_in_range() {
        let page = rect(0, 0, 12_240, 15_840);
        let margins = Insets {
            top: Blu(1_440),
            right: Blu(1_800),
            bottom: Blu(720),
            left: Blu(1_080),
        };
        let body = page.inset(margins);
        let other = rect(5_000, -100, 20_000, 400);
        let point = Point::new(Blu(9), Blu(-9));
        assert_eq!(
            point.checked_translated(Blu(1), Blu(2)),
            Some(point.translated(Blu(1), Blu(2)))
        );
        assert_eq!(
            Rect::checked_from_edges(Blu(1), Blu(2), Blu(30), Blu(-40)),
            Some(Rect::from_edges(Blu(1), Blu(2), Blu(30), Blu(-40)))
        );
        assert_eq!(page.checked_right(), Some(page.right()));
        assert_eq!(page.checked_bottom(), Some(page.bottom()));
        assert_eq!(page.checked_contains(point), Some(false));
        assert_eq!(
            body.checked_contains(Point::new(Blu(1_080), Blu(1_440))),
            Some(true)
        );
        assert_eq!(
            page.checked_intersection(other),
            Ok(page.intersection(other))
        );
        assert_eq!(
            page.checked_intersection(rect(20_000, 0, 30_000, 10)),
            Ok(None)
        );
        assert_eq!(page.checked_union(other), Some(page.union(other)));
        assert_eq!(page.checked_inset(margins), Some(body));
        assert_eq!(body.checked_outset(margins), Some(page));
        assert_eq!(
            page.checked_translated(Blu(5), Blu(-5)),
            Some(page.translated(Blu(5), Blu(-5)))
        );
    }

    #[test]
    fn checked_methods_stop_exactly_at_the_limits() {
        // One BLU short of the limit fits; one BLU past it does not.
        let corner = Point::new(Blu(i64::MAX - 5), Blu(i64::MIN + 5));
        assert_eq!(
            corner.checked_translated(Blu(5), Blu(-5)),
            Some(Point::new(Blu::MAX, Blu::MIN))
        );
        assert_eq!(corner.checked_translated(Blu(6), Blu::ZERO), None);
        assert_eq!(corner.checked_translated(Blu::ZERO, Blu(-6)), None);
        let edge = rect(i64::MAX - 10, i64::MAX - 10, i64::MAX, i64::MAX);
        assert_eq!(edge.checked_right(), Some(Blu::MAX));
        assert_eq!(edge.checked_bottom(), Some(Blu::MAX));
        let wider = Rect::new(edge.origin, Size::new(Blu(11), Blu(10)));
        assert_eq!(wider.checked_right(), None);
        assert_eq!(wider.checked_bottom(), Some(Blu::MAX));
        // From the smallest coordinate to the largest is one BLU wider than the largest width.
        assert_eq!(
            Rect::checked_from_edges(Blu::MIN, Blu::ZERO, Blu::MAX, Blu::ZERO),
            None
        );
        assert_eq!(
            Rect::checked_from_edges(Blu(i64::MIN + 1), Blu::ZERO, Blu::ZERO, Blu::MAX),
            Some(Rect::new(
                Point::new(Blu(i64::MIN + 1), Blu::ZERO),
                Size::new(Blu::MAX, Blu::MAX)
            ))
        );
        // Margins as large as a document can write leave no rectangle rather than a wrapped one.
        let page = rect(0, 0, 12_240, 15_840);
        assert_eq!(page.checked_inset(Insets::uniform(Blu::MAX)), None);
        assert_eq!(
            page.checked_inset(Insets {
                left: Blu::MIN,
                ..Insets::ZERO
            }),
            None
        );
        assert_eq!(page.checked_outset(Insets::uniform(Blu::MAX)), None);
        assert_eq!(
            page.checked_outset(Insets::uniform(Blu(i64::MAX - 15_840))),
            None
        );
        assert_eq!(
            wider.checked_translated(Blu(-11), Blu::ZERO),
            Some(Rect::new(
                Point::new(Blu(i64::MAX - 21), edge.origin.y),
                wider.size
            ))
        );
        assert_eq!(edge.checked_translated(Blu(11), Blu::ZERO), None);
    }

    #[test]
    fn checked_methods_report_overflow_only_where_the_plain_ones_would_overflow() {
        // The right edge does not fit, but `contains` stops before it needs it for a point on its left.
        let far = Rect::new(
            Point::new(Blu(i64::MAX - 1), Blu::ZERO),
            Size::new(Blu(10), Blu(10)),
        );
        assert_eq!(far.checked_contains(Point::ORIGIN), Some(false));
        assert_eq!(far.checked_contains(Point::new(Blu::MAX, Blu(5))), None);
        // `union` with an empty rectangle returns the other one without computing an edge.
        let empty = Rect::new(Point::ORIGIN, Size::ZERO);
        assert_eq!(empty.checked_union(far), Some(far));
        assert_eq!(far.checked_union(empty), Some(far));
        assert_eq!(far.checked_union(rect(0, 0, 10, 10)), None);
        // `intersection` needs every edge of both, and the distance between them.
        assert_eq!(far.checked_intersection(rect(0, 0, 10, 10)), Err(Overflow));
        let west = rect(i64::MIN, 0, i64::MIN + 10, 10);
        let east = rect(i64::MAX - 10, 0, i64::MAX, 10);
        assert_eq!(west.checked_intersection(east), Err(Overflow));
        assert_eq!(west.checked_intersection(rect(-10, 0, 10, 10)), Ok(None));
        assert_eq!(
            Overflow.to_string(),
            "a coordinate or a distance does not fit in a BLU"
        );
    }
}
