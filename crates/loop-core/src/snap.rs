//! Drag-snap direction detection (docs/05 §6.2).

use crate::direction::WindowDirection;
use crate::geom::{Point, Rect};

#[derive(Copy, Clone, Debug)]
struct EdgeZones {
    near_corner: WindowDirection,
    half: WindowDirection,
    third: WindowDirection,
    edge_half: WindowDirection,
    center_third: WindowDirection,
    far_third: WindowDirection,
    far_half: WindowDirection,
    far_corner: WindowDirection,
    cycle_near: (WindowDirection, WindowDirection),
    cycle_far: (WindowDirection, WindowDirection),
}

const LEFT_EDGE: EdgeZones = EdgeZones {
    near_corner: WindowDirection::TopLeftQuarter,
    half: WindowDirection::TopHalf,
    third: WindowDirection::TopThird,
    edge_half: WindowDirection::LeftHalf,
    center_third: WindowDirection::VerticalCenterThird,
    far_third: WindowDirection::BottomThird,
    far_half: WindowDirection::BottomHalf,
    far_corner: WindowDirection::BottomLeftQuarter,
    cycle_near: (WindowDirection::TopThird, WindowDirection::TopTwoThirds),
    cycle_far: (
        WindowDirection::BottomThird,
        WindowDirection::BottomTwoThirds,
    ),
};

const RIGHT_EDGE: EdgeZones = EdgeZones {
    near_corner: WindowDirection::TopRightQuarter,
    half: WindowDirection::TopHalf,
    third: WindowDirection::TopThird,
    edge_half: WindowDirection::RightHalf,
    center_third: WindowDirection::VerticalCenterThird,
    far_third: WindowDirection::BottomThird,
    far_half: WindowDirection::BottomHalf,
    far_corner: WindowDirection::BottomRightQuarter,
    cycle_near: (WindowDirection::TopThird, WindowDirection::TopTwoThirds),
    cycle_far: (
        WindowDirection::BottomThird,
        WindowDirection::BottomTwoThirds,
    ),
};

const BOTTOM_EDGE: EdgeZones = EdgeZones {
    near_corner: WindowDirection::BottomLeftQuarter,
    half: WindowDirection::LeftHalf,
    third: WindowDirection::LeftThird,
    edge_half: WindowDirection::BottomHalf,
    center_third: WindowDirection::HorizontalCenterThird,
    far_third: WindowDirection::RightThird,
    far_half: WindowDirection::RightHalf,
    far_corner: WindowDirection::BottomRightQuarter,
    cycle_near: (WindowDirection::LeftThird, WindowDirection::LeftTwoThirds),
    cycle_far: (WindowDirection::RightThird, WindowDirection::RightTwoThirds),
};

fn process_edge_snap(
    mouse_pos: f64,
    axis_max: f64,
    axis_length: f64,
    current_direction: WindowDirection,
    zones: &EdgeZones,
    simple_mode: bool,
) -> WindowDirection {
    if mouse_pos < axis_max - (axis_length * 94.0 / 95.0) {
        return zones.near_corner;
    }
    if mouse_pos > axis_max - (axis_length * 1.0 / 95.0) {
        return zones.far_corner;
    }
    if simple_mode {
        return zones.edge_half;
    }
    if mouse_pos < axis_max - (axis_length * 89.0 / 95.0) {
        return zones.half;
    }
    if mouse_pos < axis_max - (axis_length * 2.0 / 3.0) {
        return zones.third;
    }
    if mouse_pos > axis_max - (axis_length * 6.0 / 95.0) {
        return zones.far_half;
    }
    if mouse_pos > axis_max - (axis_length * 1.0 / 3.0) {
        return zones.far_third;
    }

    let center_mid = axis_max - axis_length * 0.5;
    let threshold = axis_length * 0.05;
    let center_near = center_mid - threshold;
    let center_far = center_mid + threshold;

    if current_direction == zones.edge_half {
        return zones.edge_half;
    }
    if current_direction == zones.center_third {
        if mouse_pos < center_near {
            return zones.cycle_near.1;
        }
        if mouse_pos > center_far {
            return zones.cycle_far.1;
        }
        return current_direction;
    }
    if current_direction == zones.cycle_near.1 {
        return if mouse_pos > center_mid {
            zones.center_third
        } else {
            current_direction
        };
    }
    if current_direction == zones.cycle_far.1 {
        return if mouse_pos < center_mid {
            zones.center_third
        } else {
            current_direction
        };
    }
    if current_direction == zones.near_corner {
        return zones.cycle_near.1;
    }
    if current_direction == zones.far_corner {
        return zones.cycle_far.1;
    }
    if current_direction == zones.half
        || current_direction == zones.far_half
        || current_direction == zones.third
        || current_direction == zones.far_third
    {
        if mouse_pos < center_near {
            return zones.cycle_near.1;
        }
        if mouse_pos > center_far {
            return zones.cycle_far.1;
        }
        return zones.center_third;
    }
    zones.edge_half
}

fn process_top_snap(mouse_x: f64, screen_frame: Rect) -> WindowDirection {
    let max_x = screen_frame.max_x();
    let width = screen_frame.size.width;
    if mouse_x < max_x - width * 94.0 / 95.0 {
        return WindowDirection::TopLeftQuarter;
    }
    if mouse_x < max_x - width * 4.0 / 5.0 {
        return WindowDirection::TopHalf;
    }
    if mouse_x > max_x - width * 1.0 / 95.0 {
        return WindowDirection::TopRightQuarter;
    }
    if mouse_x > max_x - width * 1.0 / 5.0 {
        return WindowDirection::TopHalf;
    }
    WindowDirection::Maximize
}

/// Returns the snap direction for the cursor position, or `NoAction`.
///
/// All rectangles are in the y-down screen coordinate space; `ignored_frame` is
/// the screen frame inset by the snap threshold (top inset = snap threshold).
pub fn get_snap_direction(
    mouse_location: Point,
    current_direction: WindowDirection,
    screen_frame: Rect,
    ignored_frame: Rect,
) -> WindowDirection {
    let aspect_ratio = screen_frame.size.width / screen_frame.size.height;
    let is_near_square = (0.75..=4.0 / 3.0).contains(&aspect_ratio);
    let vertical_simple = !is_near_square && screen_frame.size.width > screen_frame.size.height;
    let horizontal_simple = !is_near_square && screen_frame.size.height > screen_frame.size.width;

    if mouse_location.x < ignored_frame.min_x() {
        return process_edge_snap(
            mouse_location.y,
            screen_frame.max_y(),
            screen_frame.size.height,
            current_direction,
            &LEFT_EDGE,
            vertical_simple,
        );
    }
    if mouse_location.x > ignored_frame.max_x() {
        return process_edge_snap(
            mouse_location.y,
            screen_frame.max_y(),
            screen_frame.size.height,
            current_direction,
            &RIGHT_EDGE,
            vertical_simple,
        );
    }
    if mouse_location.y < ignored_frame.min_y() {
        return process_top_snap(mouse_location.x, screen_frame);
    }
    if mouse_location.y > ignored_frame.max_y() {
        return process_edge_snap(
            mouse_location.x,
            screen_frame.max_x(),
            screen_frame.size.width,
            current_direction,
            &BOTTOM_EDGE,
            horizontal_simple,
        );
    }
    WindowDirection::NoAction
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screen() -> Rect {
        Rect::new(0.0, 0.0, 1920.0, 1080.0)
    }

    fn ignored(threshold: f64) -> Rect {
        screen().inset_xy(threshold, threshold)
    }

    fn square_screen() -> Rect {
        Rect::new(0.0, 0.0, 1200.0, 1000.0)
    }

    #[test]
    fn inside_ignored_frame_is_no_action() {
        assert_eq!(
            get_snap_direction(
                Point::new(960.0, 540.0),
                WindowDirection::NoAction,
                screen(),
                ignored(2.0)
            ),
            WindowDirection::NoAction
        );
    }

    #[test]
    fn left_edge_zones() {
        let s = square_screen();
        let ig = s.inset_xy(2.0, 2.0);
        let at = |y: f64, cur: WindowDirection| get_snap_direction(Point::new(1.0, y), cur, s, ig);
        assert_eq!(
            at(5.0, WindowDirection::NoAction),
            WindowDirection::TopLeftQuarter
        );
        assert_eq!(
            at(35.0, WindowDirection::NoAction),
            WindowDirection::TopHalf
        );
        assert_eq!(
            at(150.0, WindowDirection::NoAction),
            WindowDirection::TopThird
        );
        assert_eq!(
            at(500.0, WindowDirection::NoAction),
            WindowDirection::LeftHalf
        );
        assert_eq!(
            at(800.0, WindowDirection::NoAction),
            WindowDirection::BottomThird
        );
        assert_eq!(
            at(970.0, WindowDirection::NoAction),
            WindowDirection::BottomHalf
        );
        assert_eq!(
            at(995.0, WindowDirection::NoAction),
            WindowDirection::BottomLeftQuarter
        );
    }

    #[test]
    fn right_edge_zones() {
        let s = square_screen();
        let ig = s.inset_xy(2.0, 2.0);
        let at =
            |y: f64| get_snap_direction(Point::new(1199.0, y), WindowDirection::NoAction, s, ig);
        assert_eq!(at(5.0), WindowDirection::TopRightQuarter);
        assert_eq!(at(500.0), WindowDirection::RightHalf);
        assert_eq!(at(995.0), WindowDirection::BottomRightQuarter);
    }

    #[test]
    fn bottom_edge_zones() {
        let s = screen();
        let ig = ignored(2.0);
        let at =
            |x: f64, cur: WindowDirection| get_snap_direction(Point::new(x, 1079.0), cur, s, ig);
        assert_eq!(
            at(1.0, WindowDirection::NoAction),
            WindowDirection::BottomLeftQuarter
        );
        assert_eq!(
            at(100.0, WindowDirection::NoAction),
            WindowDirection::LeftHalf
        );
        assert_eq!(
            at(300.0, WindowDirection::NoAction),
            WindowDirection::LeftThird
        );
        assert_eq!(
            at(960.0, WindowDirection::NoAction),
            WindowDirection::BottomHalf
        );
        assert_eq!(
            at(1700.0, WindowDirection::NoAction),
            WindowDirection::RightThird
        );
        assert_eq!(
            at(1850.0, WindowDirection::NoAction),
            WindowDirection::RightHalf
        );
        assert_eq!(
            at(1919.0, WindowDirection::NoAction),
            WindowDirection::BottomRightQuarter
        );
    }

    #[test]
    fn top_edge_zones_use_x_only() {
        let s = screen();
        let ig = ignored(2.0);
        let at = |x: f64| get_snap_direction(Point::new(x, 1.0), WindowDirection::NoAction, s, ig);
        assert_eq!(at(5.0), WindowDirection::TopLeftQuarter);
        assert_eq!(at(100.0), WindowDirection::TopHalf);
        assert_eq!(at(300.0), WindowDirection::TopHalf);
        assert_eq!(at(960.0), WindowDirection::Maximize);
        assert_eq!(at(1700.0), WindowDirection::TopHalf);
        assert_eq!(at(1919.0), WindowDirection::TopRightQuarter);
    }

    #[test]
    fn center_zone_cycling() {
        let s = square_screen();
        let ig = s.inset_xy(2.0, 2.0);
        let at = |cur: WindowDirection| get_snap_direction(Point::new(1.0, 500.0), cur, s, ig);
        // Dead zone center: third zone -> center third.
        assert_eq!(
            at(WindowDirection::TopThird),
            WindowDirection::VerticalCenterThird
        );
        // Center third at near side -> near two thirds; at far side -> far two thirds.
        assert_eq!(
            get_snap_direction(
                Point::new(1.0, 420.0),
                WindowDirection::VerticalCenterThird,
                s,
                ig
            ),
            WindowDirection::TopTwoThirds
        );
        assert_eq!(
            get_snap_direction(
                Point::new(1.0, 580.0),
                WindowDirection::VerticalCenterThird,
                s,
                ig
            ),
            WindowDirection::BottomTwoThirds
        );
        // Near corner -> near two thirds.
        assert_eq!(
            at(WindowDirection::TopLeftQuarter),
            WindowDirection::TopTwoThirds
        );
        // Far corner -> far two thirds.
        assert_eq!(
            at(WindowDirection::BottomLeftQuarter),
            WindowDirection::BottomTwoThirds
        );
        // Edge half is stable.
        assert_eq!(at(WindowDirection::LeftHalf), WindowDirection::LeftHalf);
        // Near two thirds at far side -> center third.
        assert_eq!(
            get_snap_direction(Point::new(1.0, 560.0), WindowDirection::TopTwoThirds, s, ig),
            WindowDirection::VerticalCenterThird
        );
        // Far two thirds at near side -> center third.
        assert_eq!(
            get_snap_direction(
                Point::new(1.0, 430.0),
                WindowDirection::BottomTwoThirds,
                s,
                ig
            ),
            WindowDirection::VerticalCenterThird
        );
    }

    #[test]
    fn short_axis_simple_mode_only_corners_and_half() {
        // Wide 16:9 screen: vertical axis is simple, so mid-left y gives LeftHalf (not thirds).
        let s = screen();
        let ig = ignored(2.0);
        assert_eq!(
            get_snap_direction(Point::new(1.0, 200.0), WindowDirection::NoAction, s, ig),
            WindowDirection::LeftHalf
        );
        // Square-ish screen (4:3): both axes get thirds.
        let square = Rect::new(0.0, 0.0, 1024.0, 768.0);
        let ig = square.inset_xy(2.0, 2.0);
        assert_eq!(
            get_snap_direction(
                Point::new(1.0, 150.0),
                WindowDirection::NoAction,
                square,
                ig
            ),
            WindowDirection::TopThird
        );
        // Tall screen (portrait): horizontal axis is simple, bottom mid-x gives BottomHalf.
        let tall = Rect::new(0.0, 0.0, 900.0, 1600.0);
        let ig = tall.inset_xy(2.0, 2.0);
        assert_eq!(
            get_snap_direction(
                Point::new(300.0, 1599.0),
                WindowDirection::NoAction,
                tall,
                ig
            ),
            WindowDirection::BottomHalf
        );
    }

    #[test]
    fn top_snap_boundaries() {
        let s = screen();
        let ig = ignored(2.0);
        // 1.05% boundary of 1920 = 20.2 from the edge.
        assert_eq!(
            get_snap_direction(Point::new(21.0, 1.0), WindowDirection::NoAction, s, ig),
            WindowDirection::TopHalf
        );
        assert_eq!(
            get_snap_direction(Point::new(1899.0, 1.0), WindowDirection::NoAction, s, ig),
            WindowDirection::TopHalf
        );
        assert_eq!(
            get_snap_direction(Point::new(1900.0, 1.0), WindowDirection::NoAction, s, ig),
            WindowDirection::TopRightQuarter
        );
        // 20% boundary = 384 from the edge.
        assert_eq!(
            get_snap_direction(Point::new(383.0, 1.0), WindowDirection::NoAction, s, ig),
            WindowDirection::TopHalf
        );
        assert_eq!(
            get_snap_direction(Point::new(385.0, 1.0), WindowDirection::NoAction, s, ig),
            WindowDirection::Maximize
        );
    }
}
