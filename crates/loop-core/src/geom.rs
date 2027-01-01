//! Geometry types and helpers.
//!
//! Coordinate convention: origin at top-left, `y` grows downward, units are
//! physical pixels (CG convention, see docs/04-core-engine.md §0.2).

use std::ops::{BitAnd, BitOr, BitOrAssign, Not};

/// A 2D point.
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

impl Point {
    /// Creates a point.
    pub const fn new(x: f64, y: f64) -> Self {
        Self { x, y }
    }

    /// Euclidean distance to another point.
    pub fn distance(self, other: Point) -> f64 {
        let dx = other.x - self.x;
        let dy = other.y - self.y;
        dx.hypot(dy)
    }

    /// Angle to another point in radians: `-atan2(dy, dx)` (source `CGPoint.angle(to:)`).
    pub fn angle_to(self, other: Point) -> f64 {
        -(other.y - self.y).atan2(other.x - self.x)
    }

    /// Mirrors the point about `max_y` (y-down flip).
    pub fn flip_y(self, max_y: f64) -> Self {
        Self {
            x: self.x,
            y: max_y - self.y,
        }
    }
}

/// A 2D size.
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct Size {
    pub width: f64,
    pub height: f64,
}

impl Size {
    /// Creates a size.
    pub const fn new(width: f64, height: f64) -> Self {
        Self { width, height }
    }

    /// Signed area (`width * height`).
    pub fn area(self) -> f64 {
        self.width * self.height
    }

    /// Centers this size inside a rectangle.
    pub fn center_inside(self, parent: Rect) -> Rect {
        Rect::new(
            parent.mid_x() - self.width / 2.0,
            parent.mid_y() - self.height / 2.0,
            self.width,
            self.height,
        )
    }

    /// Fits this size into an aspect ratio (`width / height`).
    pub fn fitting(self, aspect_ratio: f64) -> Self {
        if self.width <= 0.0 || self.height <= 0.0 || aspect_ratio <= 0.0 {
            return self;
        }
        if self.width / self.height > aspect_ratio {
            Self::new(self.height * aspect_ratio, self.height)
        } else {
            Self::new(self.width, self.width / aspect_ratio)
        }
    }
}

/// A set of rectangle edges.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Edges(u8);

impl Edges {
    pub const TOP: Edges = Edges(0b0001);
    pub const BOTTOM: Edges = Edges(0b0010);
    pub const LEFT: Edges = Edges(0b0100);
    pub const RIGHT: Edges = Edges(0b1000);
    /// Alias of [`Edges::LEFT`].
    pub const LEADING: Edges = Edges::LEFT;
    /// Alias of [`Edges::RIGHT`].
    pub const TRAILING: Edges = Edges::RIGHT;
    pub const ALL: Edges = Edges(0b1111);
    pub const EMPTY: Edges = Edges(0);

    /// Returns an empty edge set.
    pub const fn empty() -> Self {
        Self::EMPTY
    }

    /// Returns all four edges.
    pub const fn all() -> Self {
        Self::ALL
    }

    /// Whether `other` (one or more edges) is fully contained in this set.
    pub const fn contains(self, other: Edges) -> bool {
        (self.0 & other.0) == other.0
    }

    /// Whether the set has no edges.
    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// Adds edges.
    pub fn insert(&mut self, other: Edges) {
        self.0 |= other.0;
    }

    /// Removes edges.
    pub fn remove(&mut self, other: Edges) {
        self.0 &= !other.0;
    }

    /// Returns `self` without the edges in `other`.
    pub const fn subtract(self, other: Edges) -> Edges {
        Edges(self.0 & !other.0)
    }

    /// Raw bits.
    pub const fn bits(self) -> u8 {
        self.0
    }
}

impl BitOr for Edges {
    type Output = Edges;
    fn bitor(self, rhs: Edges) -> Edges {
        Edges(self.0 | rhs.0)
    }
}

impl BitOrAssign for Edges {
    fn bitor_assign(&mut self, rhs: Edges) {
        self.0 |= rhs.0;
    }
}

impl BitAnd for Edges {
    type Output = Edges;
    fn bitand(self, rhs: Edges) -> Edges {
        Edges(self.0 & rhs.0)
    }
}

impl Not for Edges {
    type Output = Edges;
    fn not(self) -> Edges {
        Edges((!self.0) & 0b1111)
    }
}

/// A rectangle (origin top-left, y-down).
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct Rect {
    pub origin: Point,
    pub size: Size,
}

impl Rect {
    /// The zero rectangle.
    pub const ZERO: Rect = Rect {
        origin: Point { x: 0.0, y: 0.0 },
        size: Size {
            width: 0.0,
            height: 0.0,
        },
    };

    /// Creates a rectangle.
    pub const fn new(x: f64, y: f64, width: f64, height: f64) -> Self {
        Self {
            origin: Point { x, y },
            size: Size { width, height },
        }
    }

    /// CoreGraphics-style null rectangle (origin at +inf, zero size).
    pub const fn null() -> Self {
        Self {
            origin: Point {
                x: f64::INFINITY,
                y: f64::INFINITY,
            },
            size: Size {
                width: 0.0,
                height: 0.0,
            },
        }
    }

    pub fn min_x(&self) -> f64 {
        self.origin.x
    }
    pub fn max_x(&self) -> f64 {
        self.origin.x + self.size.width
    }
    pub fn min_y(&self) -> f64 {
        self.origin.y
    }
    pub fn max_y(&self) -> f64 {
        self.origin.y + self.size.height
    }
    pub fn mid_x(&self) -> f64 {
        self.origin.x + self.size.width / 2.0
    }
    pub fn mid_y(&self) -> f64 {
        self.origin.y + self.size.height / 2.0
    }
    pub fn center(&self) -> Point {
        Point::new(self.mid_x(), self.mid_y())
    }
    pub fn area(&self) -> f64 {
        self.size.area()
    }

    /// Whether this is the CoreGraphics null rectangle.
    pub fn is_null(&self) -> bool {
        self.origin.x.is_infinite()
            && self.origin.y.is_infinite()
            && self.size.width == 0.0
            && self.size.height == 0.0
    }

    /// Whether any component is infinite.
    pub fn is_infinite(&self) -> bool {
        !self.is_null()
            && (self.origin.x.is_infinite()
                || self.origin.y.is_infinite()
                || self.size.width.is_infinite()
                || self.size.height.is_infinite())
    }

    /// Whether all components are finite and the rect is not null.
    pub fn is_finite(&self) -> bool {
        !self.is_null()
            && !self.is_infinite()
            && self.origin.x.is_finite()
            && self.origin.y.is_finite()
            && self.size.width.is_finite()
            && self.size.height.is_finite()
    }

    /// Half-open point containment: `min_x <= x < max_x && min_y <= y < max_y`.
    pub fn contains(&self, p: Point) -> bool {
        self.min_x() <= p.x && p.x < self.max_x() && self.min_y() <= p.y && p.y < self.max_y()
    }

    /// Whether `r` lies completely inside this rectangle (inclusive boundary).
    pub fn contains_rect(&self, r: Rect) -> bool {
        r.min_x() >= self.min_x()
            && r.max_x() <= self.max_x()
            && r.min_y() >= self.min_y()
            && r.max_y() <= self.max_y()
    }

    /// Whether the two rectangles overlap with positive area.
    pub fn intersects(&self, other: Rect) -> bool {
        self.min_x() < other.max_x()
            && other.min_x() < self.max_x()
            && self.min_y() < other.max_y()
            && other.min_y() < self.max_y()
    }

    /// Intersection; returns [`Rect::null`] when the rectangles do not overlap.
    pub fn intersection(&self, other: Rect) -> Rect {
        if !self.intersects(other) {
            return Rect::null();
        }
        let x = self.min_x().max(other.min_x());
        let y = self.min_y().max(other.min_y());
        let max_x = self.max_x().min(other.max_x());
        let max_y = self.max_y().min(other.max_y());
        Rect::new(x, y, max_x - x, max_y - y)
    }

    /// Moves edges inward by `amount` (positive shrinks, negative expands).
    /// Matches `CGRect.padding(_:amount)` from the source.
    pub fn padding(&self, edges: Edges, amount: f64) -> Rect {
        let mut r = *self;
        if edges.contains(Edges::TOP) {
            r.origin.y += amount;
            r.size.height -= amount;
        }
        if edges.contains(Edges::BOTTOM) {
            r.size.height -= amount;
        }
        if edges.contains(Edges::LEFT) {
            r.origin.x += amount;
            r.size.width -= amount;
        }
        if edges.contains(Edges::RIGHT) {
            r.size.width -= amount;
        }
        r
    }

    /// Alias of [`Rect::padding`] (edge-based inset: positive shrinks inward).
    pub fn inset(&self, edges: Edges, amount: f64) -> Rect {
        self.padding(edges, amount)
    }

    /// Shrinks both axes symmetrically by `amount` on every side.
    pub fn inset_xy(&self, dx: f64, dy: f64) -> Rect {
        Rect::new(
            self.origin.x + dx,
            self.origin.y + dy,
            self.size.width - 2.0 * dx,
            self.size.height - 2.0 * dy,
        )
    }

    /// Center-anchored symmetric inset with a minimum size (`CGRect.inset(by:minSize:)`).
    pub fn inset_centered(&self, amount: f64, min_size: Size) -> Rect {
        let w = (self.size.width - 2.0 * amount).max(min_size.width);
        let h = (self.size.height - 2.0 * amount).max(min_size.height);
        Rect::new(self.mid_x() - w / 2.0, self.mid_y() - h / 2.0, w, h)
    }

    /// Clamps the rectangle inside `bounds`; the right/bottom constraint wins when
    /// the rectangle is larger than the container.
    pub fn push_inside(&self, bounds: Rect) -> Rect {
        let mut r = *self;
        if r.min_x() < bounds.min_x() {
            r.origin.x = bounds.min_x();
        }
        if r.min_y() < bounds.min_y() {
            r.origin.y = bounds.min_y();
        }
        if r.max_x() > bounds.max_x() {
            r.origin.x = bounds.max_x() - r.size.width;
        }
        if r.max_y() > bounds.max_y() {
            r.origin.y = bounds.max_y() - r.size.height;
        }
        r
    }

    /// Scalar approximate comparison with strict `<` (source default tolerance is 10).
    pub fn approx_eq_scalar(a: f64, b: f64, tol: f64) -> bool {
        (a - b).abs() < tol
    }

    /// Component-wise rectangle comparison with strict `<`.
    pub fn approx_eq(&self, other: &Rect, tol: f64) -> bool {
        Self::approx_eq_scalar(self.origin.x, other.origin.x, tol)
            && Self::approx_eq_scalar(self.origin.y, other.origin.y, tol)
            && Self::approx_eq_scalar(self.size.width, other.size.width, tol)
            && Self::approx_eq_scalar(self.size.height, other.size.height, tol)
    }

    /// Size comparison with strict `<`.
    pub fn approx_eq_size(&self, size: Size, tol: f64) -> bool {
        Self::approx_eq_scalar(self.size.width, size.width, tol)
            && Self::approx_eq_scalar(self.size.height, size.height, tol)
    }

    /// Which edges touch the corresponding edges of `bounds` (default tolerance 10).
    pub fn edges_touching(&self, bounds: Rect) -> Edges {
        self.edges_touching_tol(bounds, 10.0)
    }

    /// Edge-touching test with an explicit tolerance (strict `<`).
    pub fn edges_touching_tol(&self, bounds: Rect, tol: f64) -> Edges {
        let mut e = Edges::EMPTY;
        if Self::approx_eq_scalar(self.min_x(), bounds.min_x(), tol) {
            e |= Edges::LEFT;
        }
        if Self::approx_eq_scalar(self.min_y(), bounds.min_y(), tol) {
            e |= Edges::TOP;
        }
        if Self::approx_eq_scalar(self.max_x(), bounds.max_x(), tol) {
            e |= Edges::RIGHT;
        }
        if Self::approx_eq_scalar(self.max_y(), bounds.max_y(), tol) {
            e |= Edges::BOTTOM;
        }
        e
    }

    /// Normalizes this rectangle inside `bounds` to a 1x1 space.
    /// Returns the zero rectangle when `bounds` has a non-positive size.
    pub fn normalized(&self, bounds: Rect) -> Rect {
        if bounds.size.width <= 0.0 || bounds.size.height <= 0.0 {
            return Rect::default();
        }
        let x = (self.min_x() - bounds.min_x()) / bounds.size.width;
        let y = (self.min_y() - bounds.min_y()) / bounds.size.height;
        let w = self.size.width / bounds.size.width;
        let h = self.size.height / bounds.size.height;
        if !(x.is_finite() && y.is_finite() && w.is_finite() && h.is_finite()) {
            return Rect::default();
        }
        Rect::new(x, y, w, h)
    }

    /// Total number of pixels of this rectangle that lie outside `bounds`.
    pub fn overflow(&self, bounds: Rect) -> f64 {
        (bounds.min_x() - self.min_x()).max(0.0)
            + (self.max_x() - bounds.max_x()).max(0.0)
            + (bounds.min_y() - self.min_y()).max(0.0)
            + (self.max_y() - bounds.max_y()).max(0.0)
    }

    /// Mirrors the rectangle about `max_y`.
    pub fn flip_y(&self, max_y: f64) -> Rect {
        Rect::new(
            self.min_x(),
            max_y - self.max_y(),
            self.size.width,
            self.size.height,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(x: f64, y: f64, w: f64, h: f64) -> Rect {
        Rect::new(x, y, w, h)
    }

    #[test]
    fn basic_accessors() {
        let a = r(10.0, 20.0, 100.0, 50.0);
        assert_eq!(a.min_x(), 10.0);
        assert_eq!(a.max_x(), 110.0);
        assert_eq!(a.min_y(), 20.0);
        assert_eq!(a.max_y(), 70.0);
        assert_eq!(a.mid_x(), 60.0);
        assert_eq!(a.mid_y(), 45.0);
        assert_eq!(a.area(), 5000.0);
        assert_eq!(a.center(), Point::new(60.0, 45.0));
    }

    #[test]
    fn padding_is_inward_for_positive_amount() {
        let a = r(0.0, 0.0, 100.0, 100.0);
        let b = a.padding(Edges::LEFT | Edges::TOP, 10.0);
        assert_eq!(b, r(10.0, 10.0, 90.0, 90.0));
        let c = a.padding(Edges::LEFT | Edges::RIGHT, 10.0);
        assert_eq!(c, r(10.0, 0.0, 80.0, 100.0));
        // Negative amounts expand.
        let d = a.padding(Edges::ALL, -5.0);
        assert_eq!(d, r(-5.0, -5.0, 110.0, 110.0));
        // No clamp for negative sizes.
        let e = r(0.0, 0.0, 10.0, 10.0).padding(Edges::LEFT | Edges::RIGHT, 8.0);
        assert_eq!(e.size.width, -6.0);
    }

    #[test]
    fn inset_centered_keeps_center_and_min_size() {
        let a = r(0.0, 0.0, 100.0, 50.0);
        let b = a.inset_centered(10.0, Size::new(10.0, 10.0));
        assert_eq!(b, r(10.0, 10.0, 80.0, 30.0));
        let c = a.inset_centered(30.0, Size::new(60.0, 10.0));
        assert_eq!(c, r(20.0, 20.0, 60.0, 10.0));
    }

    #[test]
    fn intersection_and_intersects() {
        let a = r(0.0, 0.0, 100.0, 100.0);
        let b = r(50.0, 50.0, 100.0, 100.0);
        assert!(a.intersects(b));
        assert_eq!(a.intersection(b), r(50.0, 50.0, 50.0, 50.0));
        let c = r(200.0, 0.0, 10.0, 10.0);
        assert!(!a.intersects(c));
        let i = a.intersection(c);
        assert!(i.is_null());
        assert!(!i.is_finite());
        assert_eq!(i.size, Size::new(0.0, 0.0));
        // Touching edges are not an intersection.
        let t = r(100.0, 0.0, 10.0, 10.0);
        assert!(!a.intersects(t));
        assert!(a.intersection(t).is_null());
    }

    #[test]
    fn push_inside_right_bottom_wins() {
        let b = r(0.0, 0.0, 100.0, 100.0);
        assert_eq!(
            r(-10.0, -10.0, 20.0, 20.0).push_inside(b),
            r(0.0, 0.0, 20.0, 20.0)
        );
        // Larger than container: right/bottom constraint overrides min.
        assert_eq!(
            r(0.0, 0.0, 200.0, 200.0).push_inside(b),
            r(-100.0, -100.0, 200.0, 200.0)
        );
    }

    #[test]
    fn edges_touching_uses_default_tolerance_10() {
        let b = r(0.0, 0.0, 100.0, 100.0);
        // 9.9 < 10 => touching; 10.0 is not (< strict).
        assert!(
            r(9.9, 9.9, 90.1, 90.1)
                .edges_touching(b)
                .contains(Edges::LEFT)
        );
        let e = r(10.0, 10.0, 80.0, 80.0).edges_touching(b);
        assert!(e.is_empty());
        let full = r(-9.0, -9.0, 118.0, 118.0).edges_touching(b);
        assert_eq!(full, Edges::ALL);
    }

    #[test]
    fn approx_eq_is_strict() {
        let a = r(0.0, 0.0, 100.0, 100.0);
        assert!(a.approx_eq(&r(9.9, 0.0, 100.0, 100.0), 10.0));
        assert!(!a.approx_eq(&r(10.0, 0.0, 100.0, 100.0), 10.0));
        assert!(a.approx_eq_size(Size::new(109.0, 91.0), 10.0));
        assert!(!a.approx_eq_size(Size::new(110.0, 100.0), 10.0));
    }

    #[test]
    fn normalized_and_guard() {
        let b = r(0.0, 0.0, 200.0, 100.0);
        let n = r(100.0, 50.0, 100.0, 50.0).normalized(b);
        assert_eq!(n, r(0.5, 0.5, 0.5, 0.5));
        let zero = r(0.0, 0.0, 0.0, 0.0).normalized(r(0.0, 0.0, 0.0, 0.0));
        assert_eq!(zero, Rect::default());
    }

    #[test]
    fn contains_is_half_open() {
        let a = r(0.0, 0.0, 100.0, 100.0);
        assert!(a.contains(Point::new(0.0, 0.0)));
        assert!(a.contains(Point::new(99.9, 99.9)));
        assert!(!a.contains(Point::new(100.0, 50.0)));
        assert!(!a.contains(Point::new(50.0, 100.0)));
        assert!(a.contains_rect(r(0.0, 0.0, 100.0, 100.0)));
        assert!(!a.contains_rect(r(0.0, 0.0, 100.1, 100.0)));
    }

    #[test]
    fn overflow_and_flip() {
        let b = r(0.0, 0.0, 100.0, 100.0);
        assert_eq!(r(-10.0, 0.0, 100.0, 100.0).overflow(b), 10.0);
        assert_eq!(r(0.0, 0.0, 100.0, 100.0).overflow(b), 0.0);
        assert_eq!(
            r(0.0, 0.0, 10.0, 20.0).flip_y(100.0),
            r(0.0, 80.0, 10.0, 20.0)
        );
    }

    #[test]
    fn edges_set_ops() {
        let mut e = Edges::LEFT | Edges::TOP;
        assert!(e.contains(Edges::LEFT));
        assert!(!e.contains(Edges::RIGHT));
        assert_eq!(Edges::ALL.subtract(e), Edges::RIGHT | Edges::BOTTOM);
        e.insert(Edges::RIGHT);
        e.remove(Edges::TOP);
        assert_eq!(e, Edges::LEFT | Edges::RIGHT);
        assert_eq!(!Edges::EMPTY, Edges::ALL);
    }

    #[test]
    fn point_angle_and_distance() {
        let o = Point::new(0.0, 0.0);
        assert!((o.distance(Point::new(3.0, 4.0)) - 5.0).abs() < 1e-12);
        // angle(to:) = -atan2(dy, dx)
        assert!((o.angle_to(Point::new(1.0, 0.0)) + 0.0).abs() < 1e-12);
        assert!((o.angle_to(Point::new(0.0, 1.0)) + std::f64::consts::FRAC_PI_2).abs() < 1e-12);
    }
}
