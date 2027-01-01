//! Screen/window padding (`PaddingConfiguration`, docs/04 §2).

use crate::ResolvedProps;
use crate::action::WindowAction;
use crate::direction::WindowDirection;
use crate::geom::{Edges, Rect};
use serde::{Deserialize, Serialize};

/// Padding configuration (outer screen padding + inner window padding).
#[derive(Copy, Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PaddingConfiguration {
    pub window: f64,
    pub external_bar: f64,
    pub top: f64,
    pub bottom: f64,
    pub right: f64,
    pub left: f64,
    /// Kept for JSON compatibility; never used in calculations.
    pub configure_screen_padding: bool,
}

impl PaddingConfiguration {
    /// All-zero padding.
    pub const ZERO: Self = Self {
        window: 0.0,
        external_bar: 0.0,
        top: 0.0,
        bottom: 0.0,
        right: 0.0,
        left: 0.0,
        configure_screen_padding: false,
    };

    /// Whether every padding field (excluding `configure_screen_padding`) is zero.
    pub fn is_zero(&self) -> bool {
        self.window == 0.0
            && self.external_bar == 0.0
            && self.top == 0.0
            && self.bottom == 0.0
            && self.right == 0.0
            && self.left == 0.0
    }

    /// `top + external_bar` (source `totalTopPadding`).
    pub fn total_top_padding(&self) -> f64 {
        self.top + self.external_bar
    }

    /// Whether window/top/bottom/right/left are all equal (source `allEqual`).
    pub fn all_equal(&self) -> bool {
        self.window == self.top
            && self.window == self.bottom
            && self.window == self.right
            && self.window == self.left
    }

    /// Applies outer padding to the screen bounds (returns the usable padded bounds).
    ///
    /// Windows v1 has no notch handling: `effective_top = max(0, total_top_padding)`.
    pub fn apply_to_bounds(&self, bounds: Rect) -> Rect {
        let effective_top = self.total_top_padding().max(0.0);
        bounds
            .padding(Edges::LEADING, self.left)
            .padding(Edges::TRAILING, self.right)
            .padding(Edges::BOTTOM, self.bottom)
            .padding(Edges::TOP, effective_top)
    }

    /// Applies inner window padding and non-resizable centering to a raw frame.
    pub fn apply_to_window(
        &self,
        frame: Rect,
        padded_bounds: Rect,
        action: &WindowAction,
        props: Option<&ResolvedProps>,
    ) -> Rect {
        if padded_bounds.area() <= 0.0 || frame.area() <= 0.0 {
            return frame;
        }
        if let Some(props) = props {
            if !props.is_resizable {
                return props
                    .frame
                    .size
                    .center_inside(frame)
                    .push_inside(padded_bounds);
            }
        }
        if !action.is_inner_padding_applicable() {
            return frame;
        }
        self.apply_inner_padding(frame, padded_bounds, action)
    }

    fn apply_inner_padding(&self, frame: Rect, padded_bounds: Rect, action: &WindowAction) -> Rect {
        let mut result = frame.intersection(padded_bounds);
        let half = self.window / 2.0;

        if action.direction == WindowDirection::MacOSCenter
            && frame.size.height >= padded_bounds.size.height
        {
            result.origin.y = padded_bounds.min_y();
            result.size.height = padded_bounds.size.height;
        }

        if matches!(
            action.direction,
            WindowDirection::Center | WindowDirection::MacOSCenter
        ) {
            return result;
        }

        if (result.min_x() - padded_bounds.min_x()).abs() > 1.0 {
            result = result.padding(Edges::LEADING, half);
        }
        if (result.max_x() - padded_bounds.max_x()).abs() > 1.0 {
            result = result.padding(Edges::TRAILING, half);
        }
        if (result.min_y() - padded_bounds.min_y()).abs() > 1.0 {
            result = result.padding(Edges::TOP, half);
        }
        if (result.max_y() - padded_bounds.max_y()).abs() > 1.0 {
            result = result.padding(Edges::BOTTOM, half);
        }
        result
    }
}

/// Expected user-visible padding for a screen given the settings.
///
/// `screen_diagonal_inches == None` skips the minimum-size threshold check
/// (source: `screen == nil` always passes).
pub fn configured_padding(
    enable_padding: bool,
    padding: PaddingConfiguration,
    screen_diagonal_inches: Option<f64>,
    padding_minimum_screen_size: f64,
) -> PaddingConfiguration {
    let respects_threshold = match screen_diagonal_inches {
        Some(diagonal) => {
            padding_minimum_screen_size == 0.0 || diagonal > padding_minimum_screen_size
        }
        None => true,
    };
    if enable_padding && respects_threshold {
        padding
    } else {
        PaddingConfiguration::zero()
    }
}

impl PaddingConfiguration {
    /// Returns [`PaddingConfiguration::ZERO`].
    pub const fn zero() -> Self {
        Self::ZERO
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::direction::WindowDirection;

    fn r(x: f64, y: f64, w: f64, h: f64) -> Rect {
        Rect::new(x, y, w, h)
    }

    #[test]
    fn derived_values() {
        let p = PaddingConfiguration {
            window: 10.0,
            external_bar: 20.0,
            top: 5.0,
            bottom: 0.0,
            right: 0.0,
            left: 0.0,
            configure_screen_padding: false,
        };
        assert_eq!(p.total_top_padding(), 25.0);
        assert!(!p.all_equal());
        assert!(PaddingConfiguration::ZERO.is_zero());
        assert!(
            PaddingConfiguration {
                window: 5.0,
                top: 5.0,
                bottom: 5.0,
                right: 5.0,
                left: 5.0,
                ..PaddingConfiguration::ZERO
            }
            .all_equal()
        );
    }

    #[test]
    fn apply_to_bounds_v8() {
        // V8: cgSafe (0,25,1920,1055), l=r=t=b=8, window=10, externalBar=0
        let p = PaddingConfiguration {
            window: 10.0,
            external_bar: 0.0,
            top: 8.0,
            bottom: 8.0,
            right: 8.0,
            left: 8.0,
            configure_screen_padding: false,
        };
        let bounds = r(0.0, 25.0, 1920.0, 1055.0);
        let pb = p.apply_to_bounds(bounds);
        assert_eq!(pb, r(8.0, 33.0, 1904.0, 1039.0));
    }

    #[test]
    fn apply_to_window_left_half_inner_padding_v8() {
        let p = PaddingConfiguration {
            window: 10.0,
            external_bar: 0.0,
            top: 8.0,
            bottom: 8.0,
            right: 8.0,
            left: 8.0,
            configure_screen_padding: false,
        };
        let pb = p.apply_to_bounds(r(0.0, 25.0, 1920.0, 1055.0));
        let raw = r(pb.min_x(), pb.min_y(), pb.size.width / 2.0, pb.size.height);
        let action = WindowAction::new(WindowDirection::LeftHalf);
        let padded = p.apply_to_window(raw, pb, &action, None);
        // leading/top/bottom touch bounds; trailing (maxX=960) does not touch 1912 -> shrink 5
        assert_eq!(padded, r(8.0, 33.0, 947.0, 1039.0));
    }

    #[test]
    fn center_and_macos_center_get_no_inner_padding() {
        let p = PaddingConfiguration {
            window: 10.0,
            ..PaddingConfiguration::ZERO
        };
        let pb = r(0.0, 0.0, 1000.0, 1000.0);
        let frame = r(300.0, 300.0, 400.0, 400.0);
        let center = WindowAction::new(WindowDirection::Center);
        assert_eq!(p.apply_to_window(frame, pb, &center, None), frame);
        let mac = WindowAction::new(WindowDirection::MacOSCenter);
        assert_eq!(p.apply_to_window(frame, pb, &mac, None), frame);
    }

    #[test]
    fn touching_edge_threshold_is_one() {
        let p = PaddingConfiguration {
            window: 20.0,
            ..PaddingConfiguration::ZERO
        };
        let pb = r(0.0, 0.0, 100.0, 100.0);
        let action = WindowAction::new(WindowDirection::Custom);
        // Left gap exactly 1 => treated as touching (no inner padding on leading).
        let frame = r(1.0, 10.0, 80.0, 80.0);
        let out = p.apply_to_window(frame, pb, &action, None);
        // leading: |1 - 0| = 1 not > 1 -> no pad; trailing 81 vs 100 -> pad 10; top 10 -> pad; bottom 90 -> pad
        assert_eq!(out, r(1.0, 20.0, 70.0, 60.0));
    }

    #[test]
    fn macos_center_full_height_snaps_top() {
        let p = PaddingConfiguration {
            window: 0.0,
            ..PaddingConfiguration::ZERO
        };
        let pb = r(0.0, 0.0, 1000.0, 1000.0);
        let frame = r(100.0, 50.0, 400.0, 1200.0);
        let action = WindowAction::new(WindowDirection::MacOSCenter);
        let out = p.apply_to_window(frame, pb, &action, None);
        assert_eq!(out, r(100.0, 0.0, 400.0, 1000.0));
    }

    #[test]
    fn non_resizable_window_is_centered_and_pushed_inside() {
        let p = PaddingConfiguration {
            window: 10.0,
            ..PaddingConfiguration::ZERO
        };
        let pb = r(0.0, 0.0, 1000.0, 1000.0);
        let frame = r(300.0, 300.0, 400.0, 400.0);
        let props = ResolvedProps {
            frame: r(0.0, 0.0, 200.0, 100.0),
            is_resizable: false,
            is_fullscreen: false,
        };
        let action = WindowAction::new(WindowDirection::LeftHalf);
        let out = p.apply_to_window(frame, pb, &action, Some(&props));
        // centered inside frame: x=300+200-100=400, y=300+200-50=450
        assert_eq!(out, r(400.0, 450.0, 200.0, 100.0));
        // If pushed beyond bounds, right/bottom constraint wins.
        let props2 = ResolvedProps {
            frame: r(900.0, 950.0, 200.0, 100.0),
            ..props
        };
        let tiny = r(0.0, 0.0, 100.0, 100.0);
        let out2 = p.apply_to_window(frame, tiny, &action, Some(&props2));
        assert_eq!(out2, r(-100.0, 0.0, 200.0, 100.0));
    }

    #[test]
    fn zero_area_early_returns() {
        let p = PaddingConfiguration {
            window: 10.0,
            ..PaddingConfiguration::ZERO
        };
        let frame = r(10.0, 10.0, 100.0, 100.0);
        let action = WindowAction::new(WindowDirection::LeftHalf);
        assert_eq!(p.apply_to_window(frame, Rect::ZERO, &action, None), frame);
        assert_eq!(
            p.apply_to_window(Rect::ZERO, r(0.0, 0.0, 100.0, 100.0), &action, None),
            Rect::ZERO
        );
    }

    #[test]
    fn manually_defined_undo_has_no_inner_padding() {
        let p = PaddingConfiguration {
            window: 20.0,
            ..PaddingConfiguration::ZERO
        };
        let frame = r(100.0, 100.0, 300.0, 300.0);
        let pb = r(0.0, 0.0, 1920.0, 1080.0);
        let undo = WindowAction::new(WindowDirection::Undo);
        assert_eq!(p.apply_to_window(frame, pb, &undo, None), frame);
    }

    #[test]
    fn configured_padding_threshold() {
        let pad = PaddingConfiguration {
            window: 10.0,
            ..PaddingConfiguration::ZERO
        };
        assert_eq!(
            configured_padding(false, pad, None, 0.0),
            PaddingConfiguration::ZERO
        );
        assert_eq!(configured_padding(true, pad, Some(30.0), 20.0), pad);
        assert_eq!(
            configured_padding(true, pad, Some(20.0), 20.0),
            PaddingConfiguration::ZERO
        );
        assert_eq!(configured_padding(true, pad, Some(30.0), 0.0), pad);
        assert_eq!(configured_padding(true, pad, None, 100.0), pad);
    }

    #[test]
    fn json_camel_case() {
        let p: PaddingConfiguration = serde_json::from_str(
            r#"{"window":5,"externalBar":1,"top":2,"bottom":3,"right":4,"left":5,"configureScreenPadding":true}"#,
        )
        .unwrap();
        assert_eq!(p.window, 5.0);
        assert_eq!(p.external_bar, 1.0);
        assert!(p.configure_screen_padding);
        let json = serde_json::to_value(p).unwrap();
        assert_eq!(json["externalBar"], 1.0);
        assert_eq!(json["configureScreenPadding"], true);
        // Missing fields use defaults.
        let partial: PaddingConfiguration = serde_json::from_str(r#"{"window":2}"#).unwrap();
        assert_eq!(partial.window, 2.0);
        assert_eq!(partial.top, 0.0);
    }
}
