//! Frame resolution: `ResizeContext`, `compute_frame` and window-engine geometry
//! helpers. Mirrors docs/04 §3–§6.

use crate::action::{
    CustomWindowActionAnchor, CustomWindowActionPositionMode, CustomWindowActionSizeMode,
    CustomWindowActionUnit, WindowAction,
};
use crate::cycle::{CycleActionCoordinator, CycleMode, CycleProposal};
use crate::direction::WindowDirection;
use crate::geom::{Edges, Point, Rect, Size};
use crate::keycode::KeyCode;
use crate::padding::PaddingConfiguration;
use crate::records::ResolvedRecord;
use crate::{ResolvedProps, ScreenId, WindowId};
use std::collections::HashSet;

/// Default `sizeIncrement` (docs/04 §0.6).
pub const DEFAULT_SIZE_INCREMENT: f64 = 20.0;
/// Default `previewPadding` (docs/04 §0.6).
pub const DEFAULT_PREVIEW_PADDING: f64 = 10.0;

/// A computed target frame in three forms.
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct ComputedFrame {
    /// Raw frame (outer screen padding already included).
    pub raw: Rect,
    /// `raw` normalized into the 1x1 bounds space (for radial menu angle).
    pub normalized: Rect,
    /// Frame with inner window padding applied (what gets written to the window).
    pub padded: Rect,
}

impl ComputedFrame {
    /// All-zero computed frame.
    pub const ZERO: Self = Self {
        raw: Rect::ZERO,
        normalized: Rect::ZERO,
        padded: Rect::ZERO,
    };
}

/// Transient state for one resize operation.
pub struct ResizeContext {
    pub window: Option<WindowId>,
    pub screen_id: Option<ScreenId>,
    pub bounds: Rect,
    pub padding: PaddingConfiguration,
    pub padded_bounds: Rect,
    pub action: WindowAction,
    pub parent_action: Option<WindowAction>,
    pub sides_to_adjust: Option<Edges>,
    pub initial_mouse: Point,
    pub resolved_props: Option<ResolvedProps>,
    pub resolved_record: Option<ResolvedRecord>,
    pub cached_target_frame: ComputedFrame,
    needs_recompute: bool,
    pub cycle_coordinator: CycleActionCoordinator,
    pub last_applied_frame: Option<Rect>,
    /// `sizeIncrement` setting (default 20).
    pub size_increment: f64,
    /// `previewPadding` setting (default 10), used for the minimum window size.
    pub preview_padding: f64,
    /// Main screen frame, used by the pixels preview path.
    pub main_screen_frame: Rect,
    /// Frames of other top-level windows, used by `fillAvailableSpace`.
    pub other_window_frames: Vec<Rect>,
    /// Last desktop-switch action (cycles of desktop switches continue from it).
    pub last_desktop_switch: Option<WindowAction>,
}

fn empty_key_lookup() -> impl Fn(&WindowAction) -> HashSet<KeyCode> {
    |_: &WindowAction| HashSet::new()
}

fn normalize_stash_anchor(anchor: Option<CustomWindowActionAnchor>) -> CustomWindowActionAnchor {
    match anchor {
        Some(CustomWindowActionAnchor::None)
        | Some(CustomWindowActionAnchor::Top)
        | Some(CustomWindowActionAnchor::Center)
        | Some(CustomWindowActionAnchor::MacOSCenter)
        | None => CustomWindowActionAnchor::TopLeft,
        Some(other) => other,
    }
}

fn macos_center_y_offset(window_height: f64, screen_height: f64) -> f64 {
    let half_screen = screen_height / 2.0;
    let pct = window_height / screen_height;
    (0.5 * pct - 0.5) * half_screen
}

impl ResizeContext {
    /// Creates a context with the given initial state (mirrors `ResizeContext.init`).
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        window: Option<WindowId>,
        initial_frame: Option<Rect>,
        bounds: Rect,
        padding: PaddingConfiguration,
        action: WindowAction,
        parent: Option<WindowAction>,
        initial_mouse: Point,
    ) -> Self {
        let frame = initial_frame.unwrap_or(Rect::ZERO);
        let padded_bounds = padding.apply_to_bounds(bounds);
        let needs_recompute = !action.direction.is_no_op();
        Self {
            window,
            screen_id: None,
            bounds,
            padding,
            padded_bounds,
            action,
            parent_action: parent,
            sides_to_adjust: None,
            initial_mouse,
            resolved_props: None,
            resolved_record: None,
            cached_target_frame: ComputedFrame {
                raw: frame,
                normalized: Rect::ZERO,
                padded: frame,
            },
            needs_recompute,
            cycle_coordinator: CycleActionCoordinator::new(Box::new(empty_key_lookup())),
            last_applied_frame: None,
            size_increment: DEFAULT_SIZE_INCREMENT,
            preview_padding: DEFAULT_PREVIEW_PADDING,
            main_screen_frame: bounds,
            other_window_frames: Vec::new(),
            last_desktop_switch: None,
        }
    }

    /// Replaces the cycle key lookup (use right after `new`).
    pub fn set_cycle_keys(&mut self, keys: impl Fn(&WindowAction) -> HashSet<KeyCode> + 'static) {
        self.cycle_coordinator = CycleActionCoordinator::new(Box::new(keys));
    }

    /// Sets the main screen frame (pixels preview path).
    pub fn set_main_screen_frame(&mut self, frame: Rect) {
        self.main_screen_frame = frame;
    }

    /// Sets the frames of other windows (obstacles for `fillAvailableSpace`).
    pub fn set_other_window_frames(&mut self, frames: Vec<Rect>) {
        self.other_window_frames = frames;
    }

    /// Changes the target screen (clears last applied frame, marks dirty).
    pub fn set_screen(
        &mut self,
        screen_id: Option<ScreenId>,
        bounds: Rect,
        padding: PaddingConfiguration,
    ) {
        self.screen_id = screen_id;
        self.bounds = bounds;
        self.padding = padding;
        self.padded_bounds = self.padding.apply_to_bounds(bounds);
        self.last_applied_frame = None;
        self.needs_recompute = true;
    }

    /// Changes the current action and its parent cycle.
    pub fn set_action(&mut self, action: WindowAction, parent: Option<WindowAction>) {
        self.cycle_coordinator.record_action_transition(
            &self.action,
            self.parent_action.as_ref(),
            &action,
            parent.as_ref(),
        );
        self.action = action;
        self.parent_action = parent;
        self.needs_recompute = true;
    }

    /// Refreshes the resolved window properties and record snapshot.
    pub fn refresh(&mut self, props: Option<ResolvedProps>, record: Option<ResolvedRecord>) {
        self.resolved_props = props;
        self.resolved_record = record;
    }

    /// Switches to another window target (resets base frame cache).
    pub fn commit_window_target(
        &mut self,
        window: Option<WindowId>,
        props: Option<ResolvedProps>,
        record: Option<ResolvedRecord>,
        base_frame: Option<Rect>,
    ) {
        self.window = window;
        self.resolved_props = props;
        self.resolved_record = record;
        self.last_applied_frame = None;
        if let Some(frame) = base_frame {
            self.cached_target_frame = ComputedFrame {
                raw: frame,
                normalized: Rect::ZERO,
                padded: frame,
            };
        }
        self.needs_recompute = true;
    }

    /// Returns the target frame, recomputing if needed (re-entrancy safe: the
    /// dirty flag is cleared before resolution).
    pub fn get_target_frame(&mut self) -> ComputedFrame {
        if self.needs_recompute {
            self.recompute_target_frame();
        }
        self.cached_target_frame
    }

    fn recompute_target_frame(&mut self) {
        self.needs_recompute = false;
        if !self.action.direction.has_target_frame() {
            return;
        }
        let (frame, _sides) = compute_frame(self);
        let normalized = frame.normalized(self.bounds);
        let padded = self.padding.apply_to_window(
            frame,
            self.padded_bounds,
            &self.action,
            self.resolved_props.as_ref(),
        );
        self.cached_target_frame = ComputedFrame {
            raw: frame,
            normalized,
            padded,
        };
    }

    /// Creates a lightweight child context (undo recursion): padding is zeroed
    /// and `bounds` is the parent's padded bounds.
    pub fn derived(&self, action: WindowAction, bounds: Rect) -> Self {
        let initial_frame = self.resolved_props.map(|p| p.frame);
        let mut ctx = Self::new(
            self.window,
            initial_frame,
            bounds,
            PaddingConfiguration::ZERO,
            action,
            None,
            self.initial_mouse,
        );
        ctx.screen_id = self.screen_id;
        ctx.resolved_props = self.resolved_props;
        ctx.resolved_record = self.resolved_record.clone();
        ctx.sides_to_adjust = self.sides_to_adjust;
        ctx.size_increment = self.size_increment;
        ctx.preview_padding = self.preview_padding;
        ctx.main_screen_frame = self.main_screen_frame;
        ctx.other_window_frames = self.other_window_frames.clone();
        ctx
    }

    fn recorded_action(&self, cycle_action: &WindowAction) -> Option<WindowAction> {
        let children = cycle_action.cycle_direct_actions();
        if let Some(current) = self
            .resolved_record
            .as_ref()
            .and_then(|r| r.current_action.as_ref())
        {
            if children.iter().any(|child| child.id == current.id) {
                return Some(current.clone());
            }
        }
        self.last_desktop_switch.clone()
    }

    /// Proposes the next cycle action for the current window/action.
    pub fn propose_cycle_action(
        &mut self,
        in_cycle: &WindowAction,
        restart: bool,
        mode: CycleMode,
    ) -> Option<CycleProposal> {
        let window = self.window.unwrap_or(0);
        let recorded = self.recorded_action(in_cycle);
        self.cycle_coordinator.propose_action(
            window,
            in_cycle,
            &self.action,
            self.parent_action.as_ref(),
            recorded.as_ref(),
            restart,
            mode,
        )
    }

    /// Commits a cycle proposal.
    pub fn commit_cycle_action(
        &mut self,
        proposal: CycleProposal,
        in_cycle: &WindowAction,
    ) -> Option<WindowAction> {
        let window = self.window.unwrap_or(0);
        self.cycle_coordinator.commit(proposal, window, in_cycle)
    }
}

/// Public entry: computes the raw target frame and sides-to-adjust.
pub fn compute_frame(ctx: &mut ResizeContext) -> (Rect, Option<Edges>) {
    let action = &ctx.action;
    let bounds = ctx.padded_bounds;
    let direction = action.direction;

    if !direction.has_target_frame() {
        return (Rect::new(bounds.mid_x(), bounds.mid_y(), 0.0, 0.0), None);
    }

    let mut sides = if action.will_manipulate_existing_frame() {
        ctx.sides_to_adjust
    } else {
        None
    };

    let mut result = calculate_target_frame(ctx, &mut sides);
    if result.size.width < 0.0 || result.size.height < 0.0 || !result.is_finite() {
        result = Rect::new(bounds.mid_x(), bounds.mid_y(), 0.0, 0.0);
    }
    (result, sides)
}

/// Public convenience: frame for an action without a window (UI preview path),
/// matching the synchronous `getFrame(for:bounds:padding:)`.
pub fn compute_frame_for_action(
    action: WindowAction,
    bounds: Rect,
    padding: Option<PaddingConfiguration>,
) -> Rect {
    let mut ctx = ResizeContext::new(
        None,
        None,
        bounds,
        padding.unwrap_or(PaddingConfiguration::ZERO),
        action,
        None,
        Point::default(),
    );
    ctx.set_main_screen_frame(bounds);
    let (frame, _) = compute_frame(&mut ctx);
    frame
}

fn calculate_target_frame(ctx: &ResizeContext, sides: &mut Option<Edges>) -> Rect {
    let bounds = ctx.padded_bounds;
    let action = &ctx.action;
    let direction = action.direction;

    if let Some(m) = direction.frame_multiply_values() {
        return Rect::new(
            bounds.origin.x + bounds.size.width * m.origin.x,
            bounds.origin.y + bounds.size.height * m.origin.y,
            bounds.size.width * m.size.width,
            bounds.size.height * m.size.height,
        );
    }

    if direction.will_adjust_size() {
        if let Some(props) = &ctx.resolved_props {
            if !props.is_resizable {
                return props.frame;
            }
        }
        let from = ctx
            .last_applied_frame
            .unwrap_or(ctx.cached_target_frame.raw);
        let touching = from.edges_touching(bounds);
        let edges = Edges::ALL.subtract(touching);
        *sides = Some(edges);
        let proportional = matches!(
            direction,
            WindowDirection::ScaleUp | WindowDirection::ScaleDown
        );
        return calculate_size_adjustment(ctx, from, bounds, proportional, Some(edges));
    }

    if direction.will_shrink() || direction.will_grow() {
        if let Some(props) = &ctx.resolved_props {
            if !props.is_resizable {
                return props.frame;
            }
        }
        let from = ctx
            .last_applied_frame
            .unwrap_or(ctx.cached_target_frame.raw);
        let edges = match direction {
            WindowDirection::ShrinkTop | WindowDirection::GrowTop => Edges::TOP,
            WindowDirection::ShrinkBottom | WindowDirection::GrowBottom => Edges::BOTTOM,
            WindowDirection::ShrinkLeft | WindowDirection::GrowLeft => Edges::LEADING,
            WindowDirection::ShrinkHorizontal | WindowDirection::GrowHorizontal => {
                Edges::LEADING | Edges::TRAILING
            }
            WindowDirection::ShrinkVertical | WindowDirection::GrowVertical => {
                Edges::TOP | Edges::BOTTOM
            }
            _ => Edges::TRAILING,
        };
        *sides = Some(edges);
        return calculate_size_adjustment(ctx, from, bounds, false, Some(edges));
    }

    if direction.will_move() {
        let from = ctx
            .last_applied_frame
            .unwrap_or(ctx.cached_target_frame.raw);
        return calculate_position_adjustment(ctx, from);
    }

    if direction.is_customizable() {
        return calculate_custom_frame(
            ctx,
            action,
            bounds,
            ctx.resolved_record.as_ref(),
            ctx.resolved_props.as_ref(),
        );
    }

    if direction == WindowDirection::Center {
        let size = match ctx.resolved_props {
            Some(props) => props.frame.size,
            None => Size::new(bounds.size.width / 2.0, bounds.size.height / 2.0),
        };
        return Rect::new(
            bounds.mid_x() - size.width / 2.0,
            bounds.mid_y() - size.height / 2.0,
            size.width,
            size.height,
        );
    }

    if direction == WindowDirection::MacOSCenter {
        let size = match ctx.resolved_props {
            Some(props) => props.frame.size,
            None => Size::new(bounds.size.width / 2.0, bounds.size.height / 2.0),
        };
        let y_off = macos_center_y_offset(size.height, bounds.size.height);
        return Rect::new(
            bounds.mid_x() - size.width / 2.0,
            bounds.mid_y() - size.height / 2.0 + y_off,
            size.width,
            size.height,
        );
    }

    if direction == WindowDirection::Undo {
        if let Some(props) = &ctx.resolved_props {
            return get_last_action_frame(ctx, bounds, props);
        }
    }

    if direction == WindowDirection::InitialFrame {
        if let Some(props) = &ctx.resolved_props {
            return get_initial_frame(ctx.resolved_record.as_ref(), props);
        }
    }

    if direction == WindowDirection::MaximizeHeight {
        if let Some(props) = &ctx.resolved_props {
            return Rect::new(
                props.frame.min_x() - ctx.padding.window / 2.0,
                bounds.min_y(),
                props.frame.size.width + ctx.padding.window,
                bounds.size.height,
            );
        }
    }

    if direction == WindowDirection::MaximizeWidth {
        if let Some(props) = &ctx.resolved_props {
            return Rect::new(
                bounds.min_x(),
                props.frame.min_y() - ctx.padding.window / 2.0,
                bounds.size.width,
                props.frame.size.height + ctx.padding.window,
            );
        }
    }

    if direction == WindowDirection::Unstash {
        if let Some(props) = &ctx.resolved_props {
            return get_initial_frame(ctx.resolved_record.as_ref(), props);
        }
    }

    if direction == WindowDirection::FillAvailableSpace && ctx.window.is_some() {
        return get_fill_available_space_frame(ctx);
    }

    Rect::ZERO
}

fn get_initial_frame(record: Option<&ResolvedRecord>, props: &ResolvedProps) -> Rect {
    record.and_then(|r| r.initial_frame).unwrap_or(props.frame)
}

fn get_last_action_frame(ctx: &ResizeContext, bounds: Rect, props: &ResolvedProps) -> Rect {
    if let Some(prev) = ctx
        .resolved_record
        .as_ref()
        .and_then(|r| r.last_action.clone())
    {
        let derived = ctx.derived(prev, bounds);
        let (frame, _) = calculate_frame_for(&derived);
        frame
    } else {
        props.frame
    }
}

/// Non-mutating variant of [`compute_frame`] used internally and by undo recursion.
fn calculate_frame_for(ctx: &ResizeContext) -> (Rect, Option<Edges>) {
    let bounds = ctx.padded_bounds;
    if !ctx.action.direction.has_target_frame() {
        return (Rect::new(bounds.mid_x(), bounds.mid_y(), 0.0, 0.0), None);
    }
    let mut sides = if ctx.action.will_manipulate_existing_frame() {
        ctx.sides_to_adjust
    } else {
        None
    };
    let mut result = calculate_target_frame(ctx, &mut sides);
    if result.size.width < 0.0 || result.size.height < 0.0 || !result.is_finite() {
        result = Rect::new(bounds.mid_x(), bounds.mid_y(), 0.0, 0.0);
    }
    (result, sides)
}

fn calculate_custom_frame(
    ctx: &ResizeContext,
    action: &WindowAction,
    bounds: Rect,
    record: Option<&ResolvedRecord>,
    props: Option<&ResolvedProps>,
) -> Rect {
    let mut result = Rect::new(bounds.origin.x, bounds.origin.y, 0.0, 0.0);

    // Size calculation
    match action.size_mode {
        Some(CustomWindowActionSizeMode::PreserveSize) if props.is_some() => {
            result.size = props.map(|p| p.frame.size).unwrap_or_default();
        }
        Some(CustomWindowActionSizeMode::InitialSize) if props.is_some() => {
            if let Some(initial) = record.and_then(|r| r.initial_frame) {
                result.size = initial.size;
            }
        }
        _ => {
            if action.unit == Some(CustomWindowActionUnit::Pixels) {
                if props.is_none() {
                    let main = ctx.main_screen_frame;
                    if main.size.width > 0.0 {
                        result.size.width =
                            (action.width.unwrap_or(0.0) / main.size.width) * bounds.size.width;
                    }
                    if main.size.height > 0.0 {
                        result.size.height =
                            (action.height.unwrap_or(0.0) / main.size.height) * bounds.size.height;
                    }
                } else {
                    result.size.width = action.width.unwrap_or(0.0);
                    result.size.height = action.height.unwrap_or(0.0);
                }
            } else {
                if let Some(width) = action.width {
                    result.size.width = bounds.size.width * (width / 100.0);
                }
                if let Some(height) = action.height {
                    result.size.height = bounds.size.height * (height / 100.0);
                }
            }
        }
    }

    // Position calculation
    if action.position_mode == Some(CustomWindowActionPositionMode::Coordinates) {
        if action.unit == Some(CustomWindowActionUnit::Pixels) {
            if props.is_none() {
                let main = ctx.main_screen_frame;
                if main.size.width > 0.0 {
                    result.origin.x =
                        (action.x_point.unwrap_or(0.0) / main.size.width) * bounds.size.width;
                }
                if main.size.height > 0.0 {
                    result.origin.y =
                        (action.y_point.unwrap_or(0.0) / main.size.height) * bounds.size.height;
                }
            } else {
                result.origin.x += action.x_point.unwrap_or(0.0);
                result.origin.y += action.y_point.unwrap_or(0.0);
            }
        } else {
            if let Some(x_point) = action.x_point {
                result.origin.x += bounds.size.width * (x_point / 100.0);
            }
            if let Some(y_point) = action.y_point {
                result.origin.y += bounds.size.height * (y_point / 100.0);
            }
        }
    } else {
        let anchor = if action.direction == WindowDirection::Stash {
            normalize_stash_anchor(action.anchor)
        } else {
            action.anchor.unwrap_or(CustomWindowActionAnchor::Center)
        };
        match anchor {
            CustomWindowActionAnchor::Top => {
                result.origin.x = bounds.mid_x() - result.size.width / 2.0;
            }
            CustomWindowActionAnchor::TopRight => {
                result.origin.x = bounds.max_x() - result.size.width;
            }
            CustomWindowActionAnchor::Right => {
                result.origin.x = bounds.max_x() - result.size.width;
                result.origin.y = bounds.mid_y() - result.size.height / 2.0;
            }
            CustomWindowActionAnchor::BottomRight => {
                result.origin.x = bounds.max_x() - result.size.width;
                result.origin.y = bounds.max_y() - result.size.height;
            }
            CustomWindowActionAnchor::Bottom => {
                result.origin.x = bounds.mid_x() - result.size.width / 2.0;
                result.origin.y = bounds.max_y() - result.size.height;
            }
            CustomWindowActionAnchor::BottomLeft => {
                result.origin.y = bounds.max_y() - result.size.height;
            }
            CustomWindowActionAnchor::Left => {
                result.origin.y = bounds.mid_y() - result.size.height / 2.0;
            }
            CustomWindowActionAnchor::Center => {
                result.origin.x = bounds.mid_x() - result.size.width / 2.0;
                result.origin.y = bounds.mid_y() - result.size.height / 2.0;
            }
            CustomWindowActionAnchor::MacOSCenter => {
                let y_off = macos_center_y_offset(result.size.height, bounds.size.height);
                result.origin.x = bounds.mid_x() - result.size.width / 2.0;
                result.origin.y = bounds.mid_y() - result.size.height / 2.0 + y_off;
            }
            // topLeft / none: origin stays at bounds.origin.
            CustomWindowActionAnchor::None | CustomWindowActionAnchor::TopLeft => {}
        }
    }

    result
}

fn get_fill_available_space_frame(ctx: &ResizeContext) -> Rect {
    let current = ctx
        .resolved_props
        .map(|p| p.frame)
        .unwrap_or(ctx.cached_target_frame.raw);
    let screen_frame = ctx.bounds;
    let obstacles: Vec<Rect> = ctx
        .other_window_frames
        .iter()
        .filter(|frame| !frame.intersects(current))
        .map(|frame| frame.intersection(screen_frame))
        .collect();

    let mut min_x = screen_frame.min_x();
    let mut min_y = screen_frame.min_y();
    let mut max_x = screen_frame.max_x();
    let mut max_y = screen_frame.max_y();
    for frame in &obstacles {
        if frame.max_x() <= current.min_x() {
            min_x = min_x.max(frame.max_x());
        }
        if frame.max_y() <= current.min_y() {
            min_y = min_y.max(frame.max_y());
        }
        if frame.min_x() >= current.max_x() {
            max_x = max_x.min(frame.min_x());
        }
        if frame.min_y() >= current.max_y() {
            max_y = max_y.min(frame.min_y());
        }
    }

    #[derive(Copy, Clone, PartialEq)]
    struct Boundary {
        min: f64,
        max: f64,
    }
    let unique = |boundaries: [Boundary; 6]| -> Vec<Boundary> {
        let mut out: Vec<Boundary> = Vec::new();
        for boundary in boundaries {
            if !out.contains(&boundary) {
                out.push(boundary);
            }
        }
        out
    };
    let x_boundaries = unique([
        Boundary {
            min: min_x,
            max: max_x,
        },
        Boundary {
            min: current.min_x(),
            max: max_x,
        },
        Boundary {
            min: min_x,
            max: current.max_x(),
        },
        Boundary {
            min: current.min_x(),
            max: screen_frame.max_x(),
        },
        Boundary {
            min: screen_frame.min_x(),
            max: current.max_x(),
        },
        Boundary {
            min: screen_frame.min_x(),
            max: screen_frame.max_x(),
        },
    ]);
    let y_boundaries = unique([
        Boundary {
            min: min_y,
            max: max_y,
        },
        Boundary {
            min: current.min_y(),
            max: max_y,
        },
        Boundary {
            min: min_y,
            max: current.max_y(),
        },
        Boundary {
            min: current.min_y(),
            max: screen_frame.max_y(),
        },
        Boundary {
            min: screen_frame.min_y(),
            max: current.max_y(),
        },
        Boundary {
            min: screen_frame.min_y(),
            max: screen_frame.max_y(),
        },
    ]);

    let mut best: Option<Rect> = None;
    for x_bound in &x_boundaries {
        for y_bound in &y_boundaries {
            let candidate = Rect::new(
                x_bound.min,
                y_bound.min,
                x_bound.max - x_bound.min,
                y_bound.max - y_bound.min,
            );
            // B-3: filter non-positive candidates explicitly.
            if candidate.size.width <= 0.0 || candidate.size.height <= 0.0 {
                continue;
            }
            if obstacles.iter().any(|frame| frame.intersects(candidate)) {
                continue;
            }
            let better = match best {
                None => true,
                Some(current_best) => candidate.area() > current_best.area(),
            };
            if better {
                best = Some(candidate);
            }
        }
    }
    best.unwrap_or(current)
}

fn calculate_size_adjustment(
    ctx: &ResizeContext,
    frame_to_resize_from: Rect,
    bounds: Rect,
    proportional_if_possible: bool,
    sides_to_adjust: Option<Edges>,
) -> Rect {
    let direction = ctx.action.direction;
    let negative = matches!(
        direction,
        WindowDirection::Larger | WindowDirection::ScaleUp
    ) || direction.will_grow();
    let step = ctx.size_increment * if negative { -1.0 } else { 1.0 };
    let min_size = Size::new(ctx.preview_padding + 100.0, ctx.preview_padding + 100.0);

    let scale_all_edges_if_possible = |rect: Rect| -> Option<Rect> {
        if !proportional_if_possible || rect.size.width <= 0.0 || rect.size.height <= 0.0 {
            return None;
        }
        let sx = (rect.size.width - 2.0 * step) / rect.size.width;
        let sy = (rect.size.height - 2.0 * step) / rect.size.height;
        let mut target = sx.min(sy);
        if !target.is_finite() || target <= 0.0 {
            return None;
        }
        let min_scale_w = min_size.width / rect.size.width;
        let min_scale_h = min_size.height / rect.size.height;
        let min_uniform = min_scale_w.max(min_scale_h);
        target = target.max(min_uniform);
        let center = rect.center();
        let scaled = Size::new(rect.size.width * target, rect.size.height * target);
        Some(Rect::new(
            center.x - scaled.width / 2.0,
            center.y - scaled.height / 2.0,
            scaled.width,
            scaled.height,
        ))
    };

    let mut result = frame_to_resize_from;
    if let Some(edges) = sides_to_adjust {
        let resize_all_edges = edges.is_empty() || edges.contains(Edges::ALL);
        if resize_all_edges {
            result = scale_all_edges_if_possible(result)
                .unwrap_or_else(|| result.inset_centered(step, min_size));
        } else {
            result = result.padding(edges, step);
            if result.size.width < min_size.width {
                result.size.width = min_size.width;
                result.origin.x = frame_to_resize_from.mid_x() - min_size.width / 2.0;
            }
            if result.size.height < min_size.height {
                result.size.height = min_size.height;
                result.origin.y = frame_to_resize_from.mid_y() - min_size.height / 2.0;
            }
        }
    }
    result = result.intersection(bounds);
    if result.approx_eq_size(frame_to_resize_from.size, 2.0) {
        result = frame_to_resize_from;
    }
    result
}

fn calculate_position_adjustment(ctx: &ResizeContext, frame_to_resize_from: Rect) -> Rect {
    let mut result = frame_to_resize_from;
    match ctx.action.direction {
        WindowDirection::MoveUp => result.origin.y -= ctx.size_increment,
        WindowDirection::MoveDown => result.origin.y += ctx.size_increment,
        WindowDirection::MoveRight => result.origin.x += ctx.size_increment,
        WindowDirection::MoveLeft => result.origin.x -= ctx.size_increment,
        _ => {}
    }
    result
}

/// Stashed frame for a revealed frame and bounds (docs/04 §4.15, B-4 uses the
/// padded revealed frame consistently).
pub fn stashed_frame(
    revealed_frame: Rect,
    bounds: Rect,
    edge: crate::direction::StashEdge,
    peek_size: f64,
    max_peek_percent: f64,
) -> Rect {
    use crate::direction::StashEdge;
    let mut frame = revealed_frame;
    let min_peek_size: f64 = 1.0;
    match edge {
        StashEdge::Left | StashEdge::Right => {
            let max_peek_size = frame.size.width * max_peek_percent;
            let clamped = min_peek_size.max(peek_size.min(max_peek_size));
            if edge == StashEdge::Left {
                frame.origin.x = bounds.min_x() - frame.size.width + clamped;
            } else {
                frame.origin.x = bounds.max_x() - clamped;
            }
        }
        StashEdge::Bottom => {
            let max_peek_size = frame.size.height * max_peek_percent;
            let clamped = min_peek_size.max(peek_size.min(max_peek_size));
            frame.origin.y = bounds.max_y() - clamped;
        }
    }
    frame
}

// ---------------------------------------------------------------------------
// Window engine geometry helpers (docs/04 §6.5–§6.7)
// ---------------------------------------------------------------------------

/// Whether the resize should change size before moving (keeps more of the
/// window on screen in between).
pub fn should_size_first(
    current: Rect,
    target: Rect,
    bounds: Rect,
    will_change_screens: bool,
) -> bool {
    if will_change_screens {
        return true;
    }
    if current.approx_eq_size(target.size, 1.0) {
        return false;
    }
    if bounds.area() <= 0.0 {
        return false;
    }
    if !bounds.inset_xy(-1.0, -1.0).contains_rect(current) {
        return true;
    }
    let sized_first = Rect::new(
        current.origin.x,
        current.origin.y,
        target.size.width,
        target.size.height,
    )
    .overflow(bounds);
    let moved_first = Rect::new(
        target.origin.x,
        target.origin.y,
        current.size.width,
        current.size.height,
    )
    .overflow(bounds);
    if (sized_first - moved_first).abs() > 1.0 {
        return sized_first < moved_first;
    }
    true
}

/// Frame origin after the app accepts a (possibly constrained) size.
pub fn origin_after_accepting(accepted_size: Size, target_frame: Rect, bounds: Rect) -> Point {
    let placed_size = Size::new(
        accepted_size.width.max(target_frame.size.width),
        accepted_size.height.max(target_frame.size.height),
    );
    let same_size = placed_size.width - target_frame.size.width < 2.0
        && placed_size.height - target_frame.size.height < 2.0;
    if !same_size
        && placed_size.width <= bounds.size.width
        && placed_size.height <= bounds.size.height
    {
        return anchored_frame(
            placed_size,
            target_frame,
            target_frame.edges_touching(bounds),
            bounds,
        )
        .origin;
    }
    target_frame.origin
}

/// Anchors an accepted actual size within the requested frame according to
/// which edges of the requested frame touch the bounds.
pub fn anchored_frame(
    actual_size: Size,
    requested_frame: Rect,
    target_edges: Edges,
    bounds: Rect,
) -> Rect {
    let mut frame = Rect::new(
        requested_frame.origin.x,
        requested_frame.origin.y,
        actual_size.width,
        actual_size.height,
    );
    if target_edges.contains(Edges::LEADING) && target_edges.contains(Edges::TRAILING) {
        frame.origin.x = requested_frame.mid_x() - actual_size.width / 2.0;
    } else if target_edges.contains(Edges::LEADING) {
        frame.origin.x = requested_frame.min_x();
    } else if target_edges.contains(Edges::TRAILING) {
        frame.origin.x = requested_frame.max_x() - actual_size.width;
    } else {
        frame.origin.x = requested_frame.mid_x() - actual_size.width / 2.0;
    }

    if target_edges.contains(Edges::TOP) && target_edges.contains(Edges::BOTTOM) {
        frame.origin.y = requested_frame.mid_y() - actual_size.height / 2.0;
    } else if target_edges.contains(Edges::TOP) {
        frame.origin.y = requested_frame.min_y();
    } else if target_edges.contains(Edges::BOTTOM) {
        frame.origin.y = requested_frame.max_y() - actual_size.height;
    } else {
        frame.origin.y = requested_frame.mid_y() - actual_size.height / 2.0;
    }

    frame.push_inside(bounds)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::Rect;

    fn r(x: f64, y: f64, w: f64, h: f64) -> Rect {
        Rect::new(x, y, w, h)
    }

    fn ctx_with(action: WindowDirection, frame: Rect, bounds: Rect) -> ResizeContext {
        let mut ctx = ResizeContext::new(
            Some(1),
            Some(frame),
            bounds,
            PaddingConfiguration::ZERO,
            WindowAction::new(action),
            None,
            Point::default(),
        );
        ctx.refresh(
            Some(ResolvedProps {
                frame,
                is_resizable: true,
                is_fullscreen: false,
            }),
            None,
        );
        ctx
    }

    #[test]
    fn frame_multiply_left_half() {
        let bounds = r(0.0, 0.0, 1920.0, 1080.0);
        let mut ctx = ctx_with(
            WindowDirection::LeftHalf,
            r(100.0, 100.0, 400.0, 400.0),
            bounds,
        );
        let (frame, _) = compute_frame(&mut ctx);
        assert_eq!(frame, r(0.0, 0.0, 960.0, 1080.0));
    }

    #[test]
    fn v10_maximize_no_padding() {
        let bounds = r(0.0, 0.0, 1920.0, 1080.0);
        let mut ctx = ctx_with(WindowDirection::Maximize, r(0.0, 0.0, 1.0, 1.0), bounds);
        let computed = ctx.get_target_frame();
        assert_eq!(computed.raw, bounds);
        assert_eq!(computed.padded, bounds);
    }

    #[test]
    fn v12_center_keeps_size() {
        let bounds = r(0.0, 0.0, 1920.0, 1080.0);
        let mut ctx = ctx_with(
            WindowDirection::Center,
            r(100.0, 100.0, 800.0, 600.0),
            bounds,
        );
        let (frame, _) = compute_frame(&mut ctx);
        assert_eq!(frame, r(560.0, 240.0, 800.0, 600.0));
    }

    #[test]
    fn v13_macos_center_offset() {
        let bounds = r(0.0, 0.0, 1920.0, 1080.0);
        let mut ctx = ctx_with(
            WindowDirection::MacOSCenter,
            r(100.0, 100.0, 800.0, 600.0),
            bounds,
        );
        let (frame, _) = compute_frame(&mut ctx);
        assert_eq!(frame, r(560.0, 120.0, 800.0, 600.0));
    }

    #[test]
    fn v14_macos_center_without_props_uses_half_size() {
        let bounds = r(0.0, 0.0, 1920.0, 1080.0);
        let mut ctx = ResizeContext::new(
            None,
            None,
            bounds,
            PaddingConfiguration::ZERO,
            WindowAction::new(WindowDirection::MacOSCenter),
            None,
            Point::default(),
        );
        let (frame, _) = compute_frame(&mut ctx);
        assert_eq!(frame, r(480.0, 135.0, 960.0, 540.0));
    }

    #[test]
    fn v15_larger_all_edges() {
        let bounds = r(0.0, 0.0, 1920.0, 1080.0);
        let mut ctx = ctx_with(
            WindowDirection::Larger,
            r(560.0, 340.0, 800.0, 400.0),
            bounds,
        );
        let (frame, sides) = compute_frame(&mut ctx);
        assert_eq!(frame, r(540.0, 320.0, 840.0, 440.0));
        assert_eq!(sides, Some(Edges::ALL));
    }

    #[test]
    fn v16_scale_up_proportional() {
        let bounds = r(0.0, 0.0, 1920.0, 1080.0);
        let mut ctx = ctx_with(
            WindowDirection::ScaleUp,
            r(560.0, 340.0, 800.0, 400.0),
            bounds,
        );
        let (frame, _) = compute_frame(&mut ctx);
        assert_eq!(frame, r(540.0, 330.0, 840.0, 420.0));
    }

    #[test]
    fn v17_scale_down_proportional() {
        let bounds = r(0.0, 0.0, 1920.0, 1080.0);
        let mut ctx = ctx_with(
            WindowDirection::ScaleDown,
            r(560.0, 340.0, 800.0, 400.0),
            bounds,
        );
        let (frame, _) = compute_frame(&mut ctx);
        assert_eq!(frame, r(600.0, 360.0, 720.0, 360.0));
    }

    #[test]
    fn v18_smaller_with_touching_edges() {
        let bounds = r(0.0, 0.0, 1920.0, 1080.0);
        let mut ctx = ctx_with(WindowDirection::Smaller, r(0.0, 0.0, 900.0, 1000.0), bounds);
        let (frame, sides) = compute_frame(&mut ctx);
        assert_eq!(frame, r(0.0, 0.0, 880.0, 980.0));
        assert_eq!(sides, Some(Edges::TRAILING | Edges::BOTTOM));
    }

    #[test]
    fn v19_shrink_horizontal_hits_min_size() {
        let bounds = r(0.0, 0.0, 1920.0, 1080.0);
        let mut ctx = ctx_with(
            WindowDirection::ShrinkHorizontal,
            r(100.0, 100.0, 120.0, 400.0),
            bounds,
        );
        let (frame, _) = compute_frame(&mut ctx);
        assert_eq!(frame, r(105.0, 100.0, 110.0, 400.0));
    }

    #[test]
    fn v20_shrink_left_and_v21_grow_left() {
        let bounds = r(0.0, 0.0, 1920.0, 1080.0);
        let mut ctx = ctx_with(
            WindowDirection::ShrinkLeft,
            r(100.0, 100.0, 600.0, 400.0),
            bounds,
        );
        let (frame, _) = compute_frame(&mut ctx);
        assert_eq!(frame, r(120.0, 100.0, 580.0, 400.0));
        let mut ctx = ctx_with(
            WindowDirection::GrowLeft,
            r(100.0, 100.0, 600.0, 400.0),
            bounds,
        );
        let (frame, _) = compute_frame(&mut ctx);
        assert_eq!(frame, r(80.0, 100.0, 620.0, 400.0));
    }

    #[test]
    fn v22_move_actions() {
        let bounds = r(0.0, 0.0, 1920.0, 1080.0);
        let mut ctx = ctx_with(
            WindowDirection::MoveDown,
            r(100.0, 100.0, 600.0, 400.0),
            bounds,
        );
        let (frame, _) = compute_frame(&mut ctx);
        assert_eq!(frame, r(100.0, 120.0, 600.0, 400.0));
        let mut ctx = ctx_with(
            WindowDirection::MoveLeft,
            r(100.0, 100.0, 600.0, 400.0),
            bounds,
        );
        let (frame, _) = compute_frame(&mut ctx);
        assert_eq!(frame, r(80.0, 100.0, 600.0, 400.0));
    }

    #[test]
    fn v23_larger_already_full_falls_back() {
        let bounds = r(0.0, 0.0, 1920.0, 1080.0);
        let mut ctx = ctx_with(WindowDirection::Larger, bounds, bounds);
        let (frame, _) = compute_frame(&mut ctx);
        assert_eq!(frame, bounds);
    }

    #[test]
    fn non_resizable_window_returns_current_frame() {
        let bounds = r(0.0, 0.0, 1920.0, 1080.0);
        let frame = r(100.0, 100.0, 300.0, 200.0);
        let mut ctx = ctx_with(WindowDirection::Larger, frame, bounds);
        ctx.refresh(
            Some(ResolvedProps {
                frame,
                is_resizable: false,
                is_fullscreen: false,
            }),
            None,
        );
        let (computed, _) = compute_frame(&mut ctx);
        assert_eq!(computed, frame);
    }

    #[test]
    fn custom_percentage_anchor_center() {
        let bounds = r(0.0, 0.0, 1000.0, 1000.0);
        let mut action = WindowAction::new(WindowDirection::Custom);
        action.unit = Some(CustomWindowActionUnit::Percentage);
        action.size_mode = Some(CustomWindowActionSizeMode::Custom);
        action.width = Some(50.0);
        action.height = Some(50.0);
        action.position_mode = Some(CustomWindowActionPositionMode::Generic);
        action.anchor = Some(CustomWindowActionAnchor::Center);
        let mut ctx = ResizeContext::new(
            None,
            Some(r(0.0, 0.0, 1.0, 1.0)),
            bounds,
            PaddingConfiguration::ZERO,
            action,
            None,
            Point::default(),
        );
        ctx.refresh(None, None);
        let (frame, _) = compute_frame(&mut ctx);
        assert_eq!(frame, r(250.0, 250.0, 500.0, 500.0));
    }

    #[test]
    fn custom_coordinates_pixels_absolute() {
        let bounds = r(10.0, 20.0, 1000.0, 800.0);
        let mut action = WindowAction::new(WindowDirection::Custom);
        action.unit = Some(CustomWindowActionUnit::Pixels);
        action.size_mode = Some(CustomWindowActionSizeMode::Custom);
        action.width = Some(400.0);
        action.height = Some(300.0);
        action.position_mode = Some(CustomWindowActionPositionMode::Coordinates);
        action.x_point = Some(50.0);
        action.y_point = Some(60.0);
        let mut ctx = ResizeContext::new(
            None,
            Some(r(0.0, 0.0, 1.0, 1.0)),
            bounds,
            PaddingConfiguration::ZERO,
            action,
            None,
            Point::default(),
        );
        ctx.refresh(
            Some(ResolvedProps {
                frame: r(0.0, 0.0, 10.0, 10.0),
                is_resizable: true,
                is_fullscreen: false,
            }),
            None,
        );
        let (frame, _) = compute_frame(&mut ctx);
        assert_eq!(frame, r(60.0, 80.0, 400.0, 300.0));
    }

    #[test]
    fn stash_anchor_normalizes_to_top_left() {
        assert_eq!(
            normalize_stash_anchor(Some(CustomWindowActionAnchor::Center)),
            CustomWindowActionAnchor::TopLeft
        );
        assert_eq!(
            normalize_stash_anchor(Some(CustomWindowActionAnchor::BottomRight)),
            CustomWindowActionAnchor::BottomRight
        );
        assert_eq!(
            normalize_stash_anchor(None),
            CustomWindowActionAnchor::TopLeft
        );
    }

    #[test]
    fn initial_frame_and_unstash() {
        let bounds = r(0.0, 0.0, 1920.0, 1080.0);
        let frame = r(100.0, 100.0, 300.0, 200.0);
        let initial = r(50.0, 60.0, 700.0, 500.0);
        let mut ctx = ctx_with(WindowDirection::InitialFrame, frame, bounds);
        ctx.resolved_record = Some(ResolvedRecord {
            initial_frame: Some(initial),
            ..ResolvedRecord::default()
        });
        let (f, _) = compute_frame(&mut ctx);
        assert_eq!(f, initial);
        let mut ctx = ctx_with(WindowDirection::Unstash, frame, bounds);
        ctx.resolved_record = Some(ResolvedRecord {
            initial_frame: Some(initial),
            ..ResolvedRecord::default()
        });
        let (f, _) = compute_frame(&mut ctx);
        assert_eq!(f, initial);
        // No record -> current frame.
        let mut ctx = ctx_with(WindowDirection::InitialFrame, frame, bounds);
        let (f, _) = compute_frame(&mut ctx);
        assert_eq!(f, frame);
    }

    #[test]
    fn maximize_height_and_width() {
        let bounds = r(8.0, 33.0, 1904.0, 1039.0);
        let frame = r(200.0, 300.0, 800.0, 500.0);
        let padding = PaddingConfiguration {
            window: 10.0,
            external_bar: 0.0,
            top: 8.0,
            bottom: 8.0,
            right: 8.0,
            left: 8.0,
            configure_screen_padding: false,
        };
        let mut ctx = ResizeContext::new(
            Some(1),
            Some(frame),
            r(0.0, 25.0, 1920.0, 1055.0),
            padding,
            WindowAction::new(WindowDirection::MaximizeHeight),
            None,
            Point::default(),
        );
        ctx.refresh(
            Some(ResolvedProps {
                frame,
                is_resizable: true,
                is_fullscreen: false,
            }),
            None,
        );
        let (f, _) = compute_frame(&mut ctx);
        // V11 raw: (195, 33, 810, 1039)
        assert_eq!(f, r(195.0, 33.0, 810.0, 1039.0));
        let computed = ctx.get_target_frame();
        // padded: inner padding 5 on left/right only -> (200,33,800,1039)
        assert_eq!(computed.padded, r(200.0, 33.0, 800.0, 1039.0));

        let mut ctx = ctx_with(WindowDirection::MaximizeWidth, frame, bounds);
        let (f, _) = compute_frame(&mut ctx);
        assert_eq!(f, r(8.0, 300.0, 1904.0, 500.0));
    }

    #[test]
    fn undo_replays_last_action_recursively() {
        let bounds = r(0.0, 0.0, 1920.0, 1080.0);
        let mut ctx = ctx_with(WindowDirection::Undo, r(100.0, 100.0, 400.0, 400.0), bounds);
        ctx.resolved_record = Some(ResolvedRecord {
            initial_frame: Some(r(0.0, 0.0, 500.0, 500.0)),
            last_action: Some(WindowAction::new(WindowDirection::RightHalf)),
            current_action: None,
        });
        let (f, _) = compute_frame(&mut ctx);
        assert_eq!(f, r(960.0, 0.0, 960.0, 1080.0));
        // No last action -> current frame.
        ctx.resolved_record = Some(ResolvedRecord::default());
        let (f, _) = compute_frame(&mut ctx);
        assert_eq!(f, r(100.0, 100.0, 400.0, 400.0));
    }

    #[test]
    fn fill_available_space_picks_largest_free_area() {
        let bounds = r(0.0, 0.0, 1000.0, 1000.0);
        let mut ctx = ctx_with(
            WindowDirection::FillAvailableSpace,
            r(0.0, 0.0, 500.0, 500.0),
            bounds,
        );
        // Obstacle on the right half, non-intersecting with current.
        ctx.set_other_window_frames(vec![r(500.0, 0.0, 500.0, 1000.0)]);
        let (f, _) = compute_frame(&mut ctx);
        // Best candidate: left half full height (0,0,500,1000) or whole? Whole intersects obstacle.
        assert_eq!(f.area(), 500_000.0);
        assert!(f.size.width > 0.0 && f.size.height > 0.0);
    }

    #[test]
    fn fill_available_space_filters_negative_candidates() {
        let bounds = r(0.0, 0.0, 1000.0, 1000.0);
        let mut ctx = ctx_with(
            WindowDirection::FillAvailableSpace,
            r(100.0, 100.0, 800.0, 800.0),
            bounds,
        );
        // Obstacles near both sides cause min > max in candidates.
        ctx.set_other_window_frames(vec![r(950.0, 0.0, 50.0, 1000.0), r(0.0, 0.0, 50.0, 1000.0)]);
        let (f, _) = compute_frame(&mut ctx);
        assert!(f.size.width > 0.0 && f.size.height > 0.0);
        assert_eq!(f, r(50.0, 0.0, 900.0, 1000.0));
    }

    #[test]
    fn reentrancy_clears_dirty_before_resolve_and_no_target_keeps_cache() {
        let bounds = r(0.0, 0.0, 1920.0, 1080.0);
        let frame = r(100.0, 100.0, 400.0, 400.0);
        let mut ctx = ctx_with(WindowDirection::NoSelection, frame, bounds);
        ctx.needs_recompute = true;
        let computed = ctx.get_target_frame();
        // has_target_frame false -> cache stays the initial frame.
        assert_eq!(computed.raw, frame);
    }

    #[test]
    fn computed_padded_frame_uses_inner_padding() {
        let bounds = r(0.0, 0.0, 1920.0, 1080.0);
        let padding = PaddingConfiguration {
            window: 10.0,
            ..PaddingConfiguration::ZERO
        };
        let mut ctx = ResizeContext::new(
            Some(1),
            Some(r(0.0, 0.0, 1.0, 1.0)),
            bounds,
            padding,
            WindowAction::new(WindowDirection::LeftHalf),
            None,
            Point::default(),
        );
        ctx.refresh(
            Some(ResolvedProps {
                frame: r(0.0, 0.0, 1.0, 1.0),
                is_resizable: true,
                is_fullscreen: false,
            }),
            None,
        );
        let computed = ctx.get_target_frame();
        assert_eq!(computed.raw, r(0.0, 0.0, 960.0, 1080.0));
        assert_eq!(computed.padded, r(0.0, 0.0, 955.0, 1080.0));
    }

    #[test]
    fn context_set_action_and_cycle_helpers() {
        let bounds = r(0.0, 0.0, 1920.0, 1080.0);
        let mut ctx = ctx_with(
            WindowDirection::NoSelection,
            r(0.0, 0.0, 400.0, 400.0),
            bounds,
        );
        let cycle = WindowAction {
            cycle: Some(vec![
                crate::action::CycleStep::from_action(WindowAction::new(WindowDirection::TopHalf)),
                crate::action::CycleStep::from_action(WindowAction::new(WindowDirection::TopThird)),
            ]),
            ..WindowAction::new(WindowDirection::Cycle)
        };
        ctx.set_action(cycle.clone(), None);
        let proposal = ctx
            .propose_cycle_action(
                &cycle,
                false,
                CycleMode::Advance(crate::cycle::Direction::Forward),
            )
            .unwrap();
        assert_eq!(proposal.action.direction, WindowDirection::TopHalf);
        let committed = ctx.commit_cycle_action(proposal, &cycle).unwrap();
        assert_eq!(committed.direction, WindowDirection::TopHalf);
        ctx.set_action(committed.clone(), Some(cycle.clone()));
        assert_eq!(ctx.get_target_frame().raw, r(0.0, 0.0, 1920.0, 540.0));
    }

    #[test]
    fn should_size_first_vectors_v1_to_v5() {
        let b = r(0.0, 0.0, 1920.0, 1080.0);
        assert!(should_size_first(
            r(0.0, 0.0, 1920.0, 1080.0),
            r(1280.0, 0.0, 640.0, 1080.0),
            b,
            false
        ));
        assert!(!should_size_first(
            r(1280.0, 0.0, 640.0, 1080.0),
            r(0.0, 0.0, 1920.0, 1080.0),
            b,
            false
        ));
        assert!(should_size_first(
            r(0.0, 600.0, 1900.0, 400.0),
            r(1100.0, 0.0, 800.0, 1080.0),
            b,
            false
        ));
        assert!(should_size_first(
            r(0.0, 0.0, 640.0, 1080.0),
            r(960.0, 0.0, 960.0, 1080.0),
            b,
            false
        ));
        assert!(should_size_first(
            r(1500.0, 0.0, 960.0, 1080.0),
            r(0.0, 0.0, 1920.0, 1080.0),
            b,
            false
        ));
        assert!(should_size_first(
            r(0.0, 0.0, 10.0, 10.0),
            r(0.0, 0.0, 10.0, 10.0),
            b,
            true
        ));
    }

    #[test]
    fn origin_after_accepting_v6_v7() {
        let b = r(0.0, 0.0, 1920.0, 1080.0);
        let target = r(1280.0, 0.0, 640.0, 1080.0);
        assert_eq!(
            origin_after_accepting(Size::new(800.0, 1080.0), target, b),
            Point::new(1120.0, 0.0)
        );
        assert_eq!(
            origin_after_accepting(Size::new(640.0, 500.0), target, b),
            Point::new(1280.0, 0.0)
        );
    }

    #[test]
    fn anchored_frame_cases() {
        let requested = r(0.0, 0.0, 100.0, 100.0);
        let bounds = r(0.0, 0.0, 100.0, 100.0);
        assert_eq!(
            anchored_frame(Size::new(80.0, 80.0), requested, Edges::ALL, bounds),
            r(10.0, 10.0, 80.0, 80.0)
        );
        assert_eq!(
            anchored_frame(
                Size::new(80.0, 80.0),
                requested,
                Edges::LEFT | Edges::TOP,
                bounds
            ),
            r(0.0, 0.0, 80.0, 80.0)
        );
        assert_eq!(
            anchored_frame(
                Size::new(80.0, 80.0),
                requested,
                Edges::RIGHT | Edges::BOTTOM,
                bounds
            ),
            r(20.0, 20.0, 80.0, 80.0)
        );
    }

    #[test]
    fn stashed_frame_edge_cases() {
        use crate::direction::StashEdge;
        let bounds = r(0.0, 0.0, 1920.0, 1080.0);
        let revealed = r(1000.0, 100.0, 800.0, 600.0);
        // Left edge, peek 20 (max 800*0.2=160) -> x = 0 - 800 + 20 = -780.
        let stashed = stashed_frame(revealed, bounds, StashEdge::Left, 20.0, 0.2);
        assert_eq!(stashed.origin.x, -780.0);
        // Right edge -> x = 1920 - 20 = 1900.
        let stashed = stashed_frame(revealed, bounds, StashEdge::Right, 20.0, 0.2);
        assert_eq!(stashed.origin.x, 1900.0);
        // Bottom -> y = 1080 - 20 = 1060.
        let stashed = stashed_frame(revealed, bounds, StashEdge::Bottom, 20.0, 0.2);
        assert_eq!(stashed.origin.y, 1060.0);
        // Peek clamps to at least 1 and at most 20% of the window size.
        let stashed = stashed_frame(revealed, bounds, StashEdge::Left, 0.0, 0.2);
        assert_eq!(stashed.origin.x, -799.0);
        let stashed = stashed_frame(revealed, bounds, StashEdge::Left, 1000.0, 0.2);
        assert_eq!(stashed.origin.x, -640.0);
    }
}
