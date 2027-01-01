//! Touchpad gesture recognition: the pure state machine behind
//! `docs/05-input-ui.md` §5 (§5.1–§5.11) and `docs/07` M6-1.
//!
//! The module is platform independent. It consumes [`TouchFrame`]s (contact
//! positions in millimetres on the pad, produced by
//! [`crate::daemon::raw_input`]) and returns a [`GestureOutcome`] the
//! coordinator turns into `open_loop` / action application.
//!
//! It mirrors the Swift reference (`MultitouchGestureSession.swift`,
//! `MultitouchTrigger+Swipe.swift`, `MultitouchTrigger+Magnify.swift`) with the
//! Windows adaptations documented in `docs/05` §5.11:
//!
//! * the external Subsurface thresholds `minimumSwipeDistance` /
//!   `minimumMagnificationDistance` are replaced by
//!   [`DEFAULT_MINIMUM_SWIPE_DISTANCE`] / [`DEFAULT_MINIMUM_MAGNIFY_DISTANCE`]
//!   (`05 §5.4` leaves the numbers to the recognizer package);
//! * a stroke is a swipe **or** a magnify, locked when the first threshold is
//!   crossed (a raw HID report carries both metrics at once);
//! * direction changes commit the new binding or clear the selection, which is
//!   `switchSwipeGesture` / `clearSwipeAction` without the radial slot index;
//! * `visitedActions` / `isRevisitingAction` are not modelled (they only gate
//!   cycle advancing, which gestures never do on Windows).

use loop_core::bindings::{ActivationZone, GestureAction, GestureBinding, GestureKind};
use loop_core::direction::WindowDirection;
use loop_core::geom::{Point, Rect};

/// Swipe repeat step (`MultitouchTrigger.swift:48`, `docs/05` §5.4).
pub const SWIPE_STEP: f64 = 20.0;
/// Magnify repeat step (`MultitouchTrigger.swift:50`, `docs/05` §5.4).
pub const MAGNIFY_STEP: f64 = 18.0;
/// Windows stand-in for the external `recognizer.minimumSwipeDistance`
/// (`docs/05` §5.4 / §5.11): a swipe commits once the centroid moved farther
/// than this from where the stroke started.
pub const DEFAULT_MINIMUM_SWIPE_DISTANCE: f64 = 10.0;
/// Windows stand-in for the external `recognizer.minimumMagnificationDistance`.
pub const DEFAULT_MINIMUM_MAGNIFY_DISTANCE: f64 = 10.0;
/// Finger counts the settings window allows (`GestureConfigurationView.swift:142-149`).
pub const FINGER_COUNT_RANGE: std::ops::RangeInclusive<u32> = 2..=5;
/// Step index epsilon (`MultitouchGestureSession.swift:456-484`).
const STEP_EPSILON: f64 = 0.000_001;

/// One finger touching the pad, in millimetres (origin: top-left of the pad).
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct TouchPoint {
    /// Contact identifier reported by the device.
    pub id: u32,
    /// Horizontal position, millimetres from the pad's left edge.
    pub x: f64,
    /// Vertical position, millimetres from the pad's top edge.
    pub y: f64,
}

/// One frame of touches (tip-switch-on contacts only, `docs/05` §5.8
/// `activeTouches`). An empty frame means every finger lifted.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TouchFrame {
    /// The contacts that are currently touching the pad.
    pub contacts: Vec<TouchPoint>,
}

impl TouchFrame {
    /// Builds a frame from an iterator of contacts.
    pub fn new(contacts: impl IntoIterator<Item = TouchPoint>) -> Self {
        Self {
            contacts: contacts.into_iter().collect(),
        }
    }

    /// The average contact position (the swipe translation origin).
    pub fn centroid(&self) -> Option<TouchPoint> {
        let count = self.contacts.len();
        if count == 0 {
            return None;
        }
        let divisor = count as f64;
        let x = self.contacts.iter().map(|point| point.x).sum::<f64>() / divisor;
        let y = self.contacts.iter().map(|point| point.y).sum::<f64>() / divisor;
        Some(TouchPoint { id: 0, x, y })
    }

    /// The magnify distance: `2 × mean(|p − centroid|)`, the finger spread
    /// the `05 §5.6` pinch/spread logic runs on.
    pub fn spread(&self) -> Option<f64> {
        let centroid = self.centroid()?;
        let count = self.contacts.len() as f64;
        let sum = self
            .contacts
            .iter()
            .map(|point| (point.x - centroid.x).hypot(point.y - centroid.y))
            .sum::<f64>();
        Some(2.0 * sum / count)
    }
}

/// Thresholds and steps of the recognizer (`docs/05` §5.4).
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct GestureConfig {
    /// Swipe repeat step, millimetres (`20`).
    pub swipe_step: f64,
    /// Magnify repeat step, millimetres (`18`).
    pub magnify_step: f64,
    /// Distance the centroid has to travel before a swipe commits (`10`).
    pub minimum_swipe_distance: f64,
    /// Spread change before a magnify commits (`10`).
    pub minimum_magnify_distance: f64,
}

impl Default for GestureConfig {
    fn default() -> Self {
        Self {
            swipe_step: SWIPE_STEP,
            magnify_step: MAGNIFY_STEP,
            minimum_swipe_distance: DEFAULT_MINIMUM_SWIPE_DISTANCE,
            minimum_magnify_distance: DEFAULT_MINIMUM_MAGNIFY_DISTANCE,
        }
    }
}

/// What the coordinator knows about the stroke when it starts
/// (`MultitouchGestureActivationContext`, `docs/05` §5.7). Latch only: the
/// session reads it on the first frame of a stroke.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct StrokeContext {
    /// The cursor was inside the target window's title bar when the stroke
    /// started (`startedInTitlebar`).
    pub started_in_titlebar: bool,
    /// The window under the cursor belongs to an excluded app.
    pub started_over_excluded_app: bool,
    /// A target window was found (`targetWindow != nil`).
    pub has_target_window: bool,
    /// Loop was already open when the stroke started (`checkIfLoopOpen`).
    pub loop_already_open: bool,
}

/// Whether `cursor` is inside the title bar band of `frame`: the top
/// `titlebar_height` pixels of the window (`docs/05` §5.7 `isInTitlebar`;
/// Windows windows are top-left anchored, so the Swift bottom-left
/// `frame.minY` band becomes the top band).
pub fn cursor_in_titlebar(cursor: Point, frame: Rect, titlebar_height: f64) -> bool {
    cursor.x >= frame.min_x()
        && cursor.x <= frame.max_x()
        && cursor.y >= frame.min_y()
        && cursor.y <= frame.min_y() + titlebar_height
}

/// What the coordinator has to do for one frame.
#[derive(Clone, Debug, PartialEq, Default)]
pub enum GestureOutcome {
    /// Nothing to do.
    #[default]
    None,
    /// Run `binding`: open the radial menu (`RadialMenuActions`) or apply the
    /// binding's resolved action. `repeat` marks a step of an already
    /// committed action, `reverse` steps it backwards.
    Fire {
        /// The gesture binding that fired.
        binding: Box<GestureBinding>,
        /// Stepping back towards the origin (`crossedSteps < 0`).
        reverse: bool,
        /// A repeated step of the already committed action.
        repeat: bool,
    },
    /// The stroke ended: all fingers lifted or the finger count changed.
    End {
        /// The finger count increased, which force-closes Loop
        /// (`endStroke`: `reason == .fingerCountChanged(.increased)`).
        finger_count_increased: bool,
    },
}

/// How a stroke resolves its metric.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum Mode {
    /// No threshold crossed yet.
    Undecided,
    /// Translating contacts (swipe).
    Swipe,
    /// Changing finger spread (magnify).
    Magnify,
}

/// The binding a stroke committed to, and the kind that selected it.
#[derive(Clone, Debug, PartialEq)]
struct Committed {
    binding: GestureBinding,
    kind: GestureKind,
}

/// Per-stroke state (`MultitouchGestureSession`).
struct Stroke {
    finger_count: u32,
    context: StrokeContext,
    origin: TouchPoint,
    origin_spread: f64,
    previous: TouchPoint,
    mode: Mode,
    locked: bool,
    committed: Option<Committed>,
    swipe_step_index: Option<i32>,
    swipe_move_back_reset: bool,
    first_commit_magnify: Option<f64>,
    magnify_step_index: Option<i32>,
    magnify_move_back_reset: bool,
}

impl Stroke {
    fn begin(finger_count: u32, context: StrokeContext, centroid: TouchPoint, spread: f64) -> Self {
        // `begin` rejects a stroke that starts over an excluded app, and one
        // without a window when Loop is closed (every gesture action on
        // Windows needs a target window; `docs/05` §5.11).
        let locked = context.started_over_excluded_app
            || (!context.has_target_window && !context.loop_already_open);
        Self {
            finger_count,
            context,
            origin: centroid,
            origin_spread: spread,
            previous: centroid,
            mode: Mode::Undecided,
            locked,
            committed: None,
            swipe_step_index: None,
            swipe_move_back_reset: false,
            first_commit_magnify: None,
            magnify_step_index: None,
            magnify_move_back_reset: false,
        }
    }
}

/// The gesture stroke state machine (`docs/05` §5.10, §5.11).
pub struct GestureSession {
    config: GestureConfig,
    stroke: Option<Stroke>,
}

impl Default for GestureSession {
    fn default() -> Self {
        Self::new()
    }
}

impl GestureSession {
    /// Creates a session with the `05 §5.4` defaults.
    pub fn new() -> Self {
        Self::with_config(GestureConfig::default())
    }

    /// Creates a session with explicit thresholds.
    pub fn with_config(config: GestureConfig) -> Self {
        Self {
            config,
            stroke: None,
        }
    }

    /// Whether a stroke is in progress.
    pub fn is_active(&self) -> bool {
        self.stroke.is_some()
    }

    /// The finger count of the stroke in progress.
    pub fn finger_count(&self) -> Option<u32> {
        self.stroke.as_ref().map(|stroke| stroke.finger_count)
    }

    /// The binding the current stroke committed to, if any.
    pub fn resolved_binding(&self) -> Option<&GestureBinding> {
        self.stroke
            .as_ref()
            .and_then(|stroke| stroke.committed.as_ref())
            .map(|committed| &committed.binding)
    }

    /// Drops the stroke in progress without emitting anything (pause, settings
    /// reload, `enableGestures` turned off).
    pub fn reset(&mut self) {
        self.stroke = None;
    }

    /// Ends the stroke in progress (`endStroke`, `docs/05` §5.10).
    pub fn end(&mut self) -> GestureOutcome {
        match self.stroke.take() {
            Some(_) => GestureOutcome::End {
                finger_count_increased: false,
            },
            None => GestureOutcome::None,
        }
    }

    /// Processes one frame of touches.
    ///
    /// `context` is read only on the first frame of a stroke; `bindings` is
    /// the full gesture list from the settings (`active_gestures` drops the
    /// conflicting ones, `05 §5.1`).
    pub fn process_frame(
        &mut self,
        frame: &TouchFrame,
        context: &StrokeContext,
        bindings: &[GestureBinding],
    ) -> GestureOutcome {
        let count = frame.contacts.len() as u32;
        if let Some(stroke) = &self.stroke
            && stroke.finger_count != count
        {
            // `requiresExactFingerCountToContinue`: any change ends the stroke.
            let finger_count_increased = count > stroke.finger_count;
            self.stroke = None;
            return GestureOutcome::End {
                finger_count_increased,
            };
        }
        if !FINGER_COUNT_RANGE.contains(&count) {
            self.stroke = None;
            return GestureOutcome::None;
        }
        let (Some(centroid), Some(spread)) = (frame.centroid(), frame.spread()) else {
            return GestureOutcome::None;
        };
        if self.stroke.is_none() {
            self.stroke = Some(Stroke::begin(count, *context, centroid, spread));
        }
        let config = self.config;
        let Some(stroke) = self.stroke.as_mut() else {
            return GestureOutcome::None;
        };
        if stroke.locked {
            return GestureOutcome::None;
        }

        let active = GestureBinding::active_gestures(bindings);
        let candidates: Vec<&GestureBinding> = active
            .iter()
            .filter(|binding| binding.finger_count == count && allows(binding, &stroke.context))
            .collect();

        let translation = (centroid.x - stroke.origin.x, centroid.y - stroke.origin.y);
        let distance = translation.0.hypot(translation.1);
        let velocity = (
            centroid.x - stroke.previous.x,
            centroid.y - stroke.previous.y,
        );
        stroke.previous = centroid;
        let delta = spread - stroke.origin_spread;

        if stroke.mode == Mode::Undecided {
            let moving_outward = translation.0 * velocity.0 + translation.1 * velocity.1 >= 0.0;
            let swipe_ready = distance > config.minimum_swipe_distance && moving_outward;
            let magnify_ready = delta.abs() >= config.minimum_magnify_distance;
            stroke.mode = match (swipe_ready, magnify_ready) {
                (false, false) => return GestureOutcome::None,
                (true, false) => Mode::Swipe,
                (false, true) => Mode::Magnify,
                // Both metrics crossed in the same frame: the one further past
                // its threshold owns the stroke (`docs/05` §5.11).
                (true, true) => {
                    if distance - config.minimum_swipe_distance
                        >= delta.abs() - config.minimum_magnify_distance
                    {
                        Mode::Swipe
                    } else {
                        Mode::Magnify
                    }
                }
            };
        }

        match stroke.mode {
            Mode::Undecided => GestureOutcome::None,
            Mode::Swipe => {
                handle_swipe(config, stroke, &candidates, translation, distance, velocity)
            }
            Mode::Magnify => handle_magnify(config, stroke, &candidates, spread, delta),
        }
    }
}

/// `MultitouchGestureActivationContext.allows(gesture)` (`docs/05` §5.7).
fn allows(binding: &GestureBinding, context: &StrokeContext) -> bool {
    binding.effective_activation_zone() == ActivationZone::Anywhere || context.started_in_titlebar
}

/// Picks the binding of a kind: an exact match first, else the radial menu
/// gesture of that finger count (`radialMenuOverride`, `docs/05` §5.5).
fn resolve(candidates: &[&GestureBinding], kind: GestureKind) -> Option<GestureBinding> {
    if let Some(binding) = candidates.iter().find(|binding| binding.kind == kind) {
        return Some((*binding).clone());
    }
    candidates
        .iter()
        .find(|binding| binding.kind == GestureKind::RadialMenu)
        .map(|binding| (*binding).clone())
}

/// `GestureBinding.Kind.radialMenuAngle` quadrants (`Swipe.swift:360-376`):
/// the nearest cardinal direction of the translation, `0 = up`, clockwise.
fn swipe_direction(translation: (f64, f64)) -> GestureKind {
    let (x, y) = translation;
    let angle = x.atan2(-y).rem_euclid(std::f64::consts::TAU);
    let quarter = std::f64::consts::FRAC_PI_4;
    if angle < quarter || angle >= 7.0 * quarter {
        GestureKind::SwipeUp
    } else if angle < 3.0 * quarter {
        GestureKind::SwipeRight
    } else if angle < 5.0 * quarter {
        GestureKind::SwipeDown
    } else {
        GestureKind::SwipeLeft
    }
}

/// `multitouchTrigger.cycle` counts as repeatable for magnify
/// (`MultitouchTrigger+Magnify.swift:62-64`); linked targets are not resolved
/// at this layer (`docs/05` §5.11).
fn allows_magnify_repeat(binding: &GestureBinding) -> bool {
    match &binding.action {
        GestureAction::RadialMenuActions => false,
        GestureAction::SingleAction { target } => target.direct_action().is_some_and(|action| {
            action.allows_rapid_repeat() || action.direction == WindowDirection::Cycle
        }),
    }
}

/// `swipeStepIndex` (`MultitouchGestureSession.swift:456-460`).
fn swipe_step_index(distance: f64, baseline: f64, step: f64) -> i32 {
    if step <= 0.0 {
        return 0;
    }
    let normalized = (distance - baseline) / step;
    (normalized + STEP_EPSILON).floor().max(0.0) as i32
}

/// `directionalMagnifyStepIndex` (`MultitouchGestureSession.swift:475-484`):
/// magnify out steps backwards, magnify in forwards.
fn magnify_step_index(distance: f64, baseline: f64, kind: GestureKind, step: f64) -> i32 {
    let direction = match kind {
        GestureKind::MagnifyOut => -1.0,
        GestureKind::MagnifyIn => 1.0,
        _ => return 0,
    };
    if step <= 0.0 {
        return 0;
    }
    let normalized = (distance - baseline) * direction / step;
    (normalized + STEP_EPSILON).floor().max(0.0) as i32
}

fn fired(binding: GestureBinding, reverse: bool, repeat: bool) -> GestureOutcome {
    GestureOutcome::Fire {
        binding: Box::new(binding),
        reverse,
        repeat,
    }
}

/// Swipe processing (`MultitouchTrigger+Swipe.swift`, `docs/05` §5.5).
fn handle_swipe(
    config: GestureConfig,
    stroke: &mut Stroke,
    candidates: &[&GestureBinding],
    translation: (f64, f64),
    distance: f64,
    velocity: (f64, f64),
) -> GestureOutcome {
    let baseline = config.minimum_swipe_distance;
    let moving_outward = translation.0 * velocity.0 + translation.1 * velocity.1 >= 0.0;

    // Back inside the first commit ring: drop the selection and stay reset
    // until the fingers leave the ring again (`:217-231`, `:296-308`).
    if stroke.swipe_move_back_reset {
        if distance <= baseline {
            return GestureOutcome::None;
        }
        stroke.swipe_move_back_reset = false;
    } else if stroke.committed.is_some() && distance <= baseline {
        stroke.committed = None;
        stroke.swipe_step_index = None;
        stroke.swipe_move_back_reset = true;
        return GestureOutcome::None;
    }

    let direction = swipe_direction(translation);
    let Some(committed) = stroke.committed.clone() else {
        // Leaving "no selection" needs the threshold crossed while moving out.
        if distance <= baseline || !moving_outward {
            return GestureOutcome::None;
        }
        let Some(binding) = resolve(candidates, direction) else {
            return GestureOutcome::None;
        };
        stroke.swipe_step_index = Some(swipe_step_index(distance, baseline, config.swipe_step));
        stroke.committed = Some(Committed {
            binding: binding.clone(),
            kind: direction,
        });
        stroke.swipe_move_back_reset = false;
        return fired(binding, false, false);
    };

    if direction == committed.kind {
        // Same direction: advance along the swipe step ring.
        if committed.binding.kind == GestureKind::RadialMenu {
            return GestureOutcome::None;
        }
        let new_index = swipe_step_index(distance, baseline, config.swipe_step);
        let previous = stroke.swipe_step_index.unwrap_or(new_index);
        let crossed = new_index - previous;
        if crossed == 0 {
            return GestureOutcome::None;
        }
        stroke.swipe_step_index = Some(new_index);
        return fired(committed.binding, crossed < 0, true);
    }

    // Direction changed: switch to the new binding, keep the radial gesture if
    // it resolved both directions, or clear the selection when the new
    // direction is unbound (`clearSwipeAction`, `docs/05` §5.5).
    match resolve(candidates, direction) {
        Some(binding) if binding.id == committed.binding.id => {
            if let Some(committed) = stroke.committed.as_mut() {
                committed.kind = direction;
            }
            GestureOutcome::None
        }
        Some(binding) => {
            stroke.swipe_step_index = Some(swipe_step_index(distance, baseline, config.swipe_step));
            stroke.committed = Some(Committed {
                binding: binding.clone(),
                kind: direction,
            });
            fired(binding, false, false)
        }
        None => {
            stroke.committed = None;
            stroke.swipe_step_index = None;
            GestureOutcome::None
        }
    }
}

/// Magnify processing (`MultitouchTrigger+Magnify.swift`, `docs/05` §5.6).
fn handle_magnify(
    config: GestureConfig,
    stroke: &mut Stroke,
    candidates: &[&GestureBinding],
    spread: f64,
    delta: f64,
) -> GestureOutcome {
    // Fingers apart is `magnifyIn` (spread), together is `magnifyOut` (pinch);
    // `distance >= originDistance ? magnifyIn : magnifyOut` (`:43,163`).
    let kind = if delta >= 0.0 {
        GestureKind::MagnifyIn
    } else {
        GestureKind::MagnifyOut
    };

    // Returning inside the activation ring drops the selection (`:266-294`).
    if stroke.magnify_move_back_reset {
        if delta.abs() <= config.minimum_magnify_distance {
            return GestureOutcome::None;
        }
        stroke.magnify_move_back_reset = false;
    } else if stroke.committed.is_some() && delta.abs() <= config.minimum_magnify_distance {
        stroke.committed = None;
        stroke.magnify_step_index = None;
        stroke.first_commit_magnify = None;
        stroke.magnify_move_back_reset = true;
        return GestureOutcome::None;
    }

    let Some(committed) = stroke.committed.clone() else {
        if delta.abs() < config.minimum_magnify_distance {
            return GestureOutcome::None;
        }
        let Some(binding) = resolve(candidates, kind) else {
            return GestureOutcome::None;
        };
        // `commitMagnify` / `commitRadialMagnify`: the first commit arms step 0.
        stroke.first_commit_magnify = Some(spread);
        stroke.magnify_step_index = Some(0);
        stroke.committed = Some(Committed {
            binding: binding.clone(),
            kind,
        });
        stroke.magnify_move_back_reset = false;
        return fired(binding, false, false);
    };

    if kind == committed.kind {
        if !allows_magnify_repeat(&committed.binding)
            || committed.binding.kind == GestureKind::RadialMenu
        {
            return GestureOutcome::None;
        }
        let baseline = stroke.first_commit_magnify.unwrap_or(spread);
        let new_index = magnify_step_index(spread, baseline, kind, config.magnify_step);
        let previous = stroke.magnify_step_index.unwrap_or(new_index);
        let crossed = new_index - previous;
        if crossed == 0 {
            return GestureOutcome::None;
        }
        stroke.magnify_step_index = Some(new_index);
        return fired(committed.binding, crossed < 0, true);
    }

    // Reversal needs the opposite threshold crossed again (`:308-334`).
    if delta.abs() < config.minimum_magnify_distance {
        return GestureOutcome::None;
    }
    match resolve(candidates, kind) {
        Some(binding) if binding.id == committed.binding.id => {
            if let Some(committed) = stroke.committed.as_mut() {
                committed.kind = kind;
            }
            GestureOutcome::None
        }
        Some(binding) => {
            stroke.first_commit_magnify = Some(spread);
            stroke.magnify_step_index = Some(0);
            stroke.committed = Some(Committed {
                binding: binding.clone(),
                kind,
            });
            fired(binding, false, false)
        }
        None => {
            stroke.committed = None;
            stroke.magnify_step_index = None;
            stroke.first_commit_magnify = None;
            GestureOutcome::None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use loop_core::action::{BindingTarget, WindowAction};
    use loop_core::bindings::{default_gestures, default_uuid};

    const TITLEBAR_ONLY: StrokeContext = StrokeContext {
        started_in_titlebar: true,
        started_over_excluded_app: false,
        has_target_window: true,
        loop_already_open: false,
    };

    fn context(started_in_titlebar: bool) -> StrokeContext {
        StrokeContext {
            started_in_titlebar,
            ..TITLEBAR_ONLY
        }
    }

    fn binding(
        seq: u32,
        finger_count: u32,
        kind: GestureKind,
        direction: WindowDirection,
        zone: ActivationZone,
    ) -> GestureBinding {
        GestureBinding::new(
            default_uuid(seq),
            None,
            finger_count,
            kind,
            GestureAction::SingleAction {
                target: BindingTarget::Action {
                    action: WindowAction::new(direction),
                },
            },
            zone,
        )
    }

    /// Two fingers 10 mm apart, moving by `(dx, dy)` from `(x, y)`.
    fn two_finger_frame(x: f64, y: f64) -> TouchFrame {
        TouchFrame::new([
            TouchPoint {
                id: 1,
                x: x - 5.0,
                y,
            },
            TouchPoint {
                id: 2,
                x: x + 5.0,
                y,
            },
        ])
    }

    /// Three fingers around `(x, y)`.
    fn three_finger_frame(x: f64, y: f64) -> TouchFrame {
        TouchFrame::new([
            TouchPoint {
                id: 1,
                x,
                y: y - 5.0,
            },
            TouchPoint {
                id: 2,
                x: x - 5.0,
                y: y + 5.0,
            },
            TouchPoint {
                id: 3,
                x: x + 5.0,
                y: y + 5.0,
            },
        ])
    }

    /// Two fingers whose half-spread is `half` millimetres around `(x, y)`.
    fn spread_frame(half: f64) -> TouchFrame {
        TouchFrame::new([
            TouchPoint {
                id: 1,
                x: 50.0 - half,
                y: 35.0,
            },
            TouchPoint {
                id: 2,
                x: 50.0 + half,
                y: 35.0,
            },
        ])
    }

    fn fire(outcome: GestureOutcome) -> (GestureBinding, bool, bool) {
        match outcome {
            GestureOutcome::Fire {
                binding,
                reverse,
                repeat,
            } => (*binding, reverse, repeat),
            other => panic!("expected Fire, got {other:?}"),
        }
    }

    #[test]
    fn defaults_match_the_documented_thresholds() {
        let config = GestureConfig::default();
        assert_eq!(config.swipe_step, 20.0);
        assert_eq!(config.magnify_step, 18.0);
        assert_eq!(FINGER_COUNT_RANGE, 2..=5);
    }

    #[test]
    fn frame_centroid_and_spread() {
        let frame = two_finger_frame(40.0, 30.0);
        let centroid = frame.centroid().unwrap();
        assert!((centroid.x - 40.0).abs() < 1e-9);
        assert!((centroid.y - 30.0).abs() < 1e-9);
        // Two contacts 10 mm apart: 2 × mean(5, 5) = 10 mm.
        assert!((frame.spread().unwrap() - 10.0).abs() < 1e-9);
        assert!(TouchFrame::default().centroid().is_none());
    }

    #[test]
    fn cursor_in_titlebar_is_the_top_band() {
        let frame = Rect::new(100.0, 200.0, 800.0, 600.0);
        assert!(cursor_in_titlebar(Point::new(150.0, 210.0), frame, 50.0));
        assert!(cursor_in_titlebar(Point::new(150.0, 250.0), frame, 50.0));
        assert!(!cursor_in_titlebar(Point::new(150.0, 251.0), frame, 50.0));
        assert!(!cursor_in_titlebar(Point::new(50.0, 210.0), frame, 50.0));
    }

    #[test]
    fn two_finger_swipe_in_titlebar_opens_the_default_radial_menu() {
        let mut session = GestureSession::new();
        let bindings = default_gestures();
        let ctx = context(true);
        // Below the activation distance: nothing fires.
        assert_eq!(
            session.process_frame(&two_finger_frame(50.0, 25.0), &ctx, &bindings),
            GestureOutcome::None
        );
        // 11 mm up (past the 10 mm activation ring): the default 2-finger
        // radial gesture commits.
        let (binding, reverse, repeat) =
            fire(session.process_frame(&two_finger_frame(50.0, 14.0), &ctx, &bindings));
        assert_eq!(binding.kind, GestureKind::RadialMenu);
        assert_eq!(binding.action, GestureAction::RadialMenuActions);
        assert!(!reverse && !repeat);
        assert_eq!(session.finger_count(), Some(2));
        assert_eq!(session.resolved_binding().unwrap().finger_count, 2);
    }

    #[test]
    fn two_finger_gestures_need_the_titlebar_even_when_anywhere_is_set() {
        let mut session = GestureSession::new();
        // `effectiveActivationZone`: fingerCount <= 2 is always title bar only.
        let bindings = vec![binding(
            1,
            2,
            GestureKind::SwipeUp,
            WindowDirection::Maximize,
            ActivationZone::Anywhere,
        )];
        let ctx = context(false);
        for y in [25.0, 15.0, 5.0, -20.0] {
            assert_eq!(
                session.process_frame(&two_finger_frame(50.0, y), &ctx, &bindings),
                GestureOutcome::None
            );
        }
        // Starting in the title bar fires the same binding.
        let mut session = GestureSession::new();
        let ctx = context(true);
        session.process_frame(&two_finger_frame(50.0, 25.0), &ctx, &bindings);
        let (binding, _, _) =
            fire(session.process_frame(&two_finger_frame(50.0, 14.0), &ctx, &bindings));
        assert_eq!(binding.kind, GestureKind::SwipeUp);
    }

    #[test]
    fn three_finger_swipe_left_fires_the_directional_binding_anywhere() {
        let mut session = GestureSession::new();
        let bindings = vec![binding(
            1,
            3,
            GestureKind::SwipeLeft,
            WindowDirection::LeftHalf,
            ActivationZone::Anywhere,
        )];
        let ctx = context(false);
        assert_eq!(
            session.process_frame(&three_finger_frame(50.0, 30.0), &ctx, &bindings),
            GestureOutcome::None
        );
        // 15 mm to the left: left of the 10 mm activation ring.
        let (binding, reverse, repeat) =
            fire(session.process_frame(&three_finger_frame(35.0, 30.0), &ctx, &bindings));
        assert_eq!(binding.kind, GestureKind::SwipeLeft);
        assert_eq!(binding.finger_count, 3);
        assert!(!reverse && !repeat);
    }

    #[test]
    fn three_finger_swipe_in_the_wrong_direction_does_not_fire() {
        let mut session = GestureSession::new();
        let bindings = vec![binding(
            1,
            3,
            GestureKind::SwipeLeft,
            WindowDirection::LeftHalf,
            ActivationZone::Anywhere,
        )];
        let ctx = context(false);
        session.process_frame(&three_finger_frame(50.0, 30.0), &ctx, &bindings);
        assert_eq!(
            session.process_frame(&three_finger_frame(50.0, 15.0), &ctx, &bindings),
            GestureOutcome::None
        );
    }

    #[test]
    fn conflicting_bindings_are_disabled() {
        let mut session = GestureSession::new();
        // Same finger count and kind twice: both are dropped by
        // `active_gestures`, exactly like the settings window shows them.
        let bindings = vec![
            binding(
                1,
                3,
                GestureKind::SwipeUp,
                WindowDirection::Maximize,
                ActivationZone::Anywhere,
            ),
            binding(
                2,
                3,
                GestureKind::SwipeUp,
                WindowDirection::TopHalf,
                ActivationZone::Anywhere,
            ),
        ];
        let ctx = context(false);
        session.process_frame(&three_finger_frame(50.0, 30.0), &ctx, &bindings);
        assert_eq!(
            session.process_frame(&three_finger_frame(50.0, 15.0), &ctx, &bindings),
            GestureOutcome::None
        );
    }

    #[test]
    fn a_directional_binding_overrides_the_radial_menu_of_its_finger_count() {
        let mut bindings = vec![
            GestureBinding::new(
                default_uuid(30),
                None,
                3,
                GestureKind::RadialMenu,
                GestureAction::RadialMenuActions,
                ActivationZone::Anywhere,
            ),
            binding(
                31,
                3,
                GestureKind::SwipeLeft,
                WindowDirection::LeftHalf,
                ActivationZone::Anywhere,
            ),
        ];
        let radar = bindings.remove(0);
        bindings.push(radar);

        // Swipe up resolves the radial menu …
        let mut session = GestureSession::new();
        let ctx = context(false);
        session.process_frame(&three_finger_frame(50.0, 30.0), &ctx, &bindings);
        let (forced, _, _) =
            fire(session.process_frame(&three_finger_frame(50.0, 15.0), &ctx, &bindings));
        assert_eq!(forced.kind, GestureKind::RadialMenu);

        // … while swipe left hands the stroke to the directional binding.
        let mut session = GestureSession::new();
        session.process_frame(&three_finger_frame(50.0, 30.0), &ctx, &bindings);
        let (forced, _, _) =
            fire(session.process_frame(&three_finger_frame(35.0, 30.0), &ctx, &bindings));
        assert_eq!(forced.kind, GestureKind::SwipeLeft);
    }

    #[test]
    fn swipe_repeats_every_step_and_resets_inside_the_ring() {
        let mut session = GestureSession::new();
        let bindings = vec![binding(
            1,
            3,
            GestureKind::SwipeUp,
            WindowDirection::Larger,
            ActivationZone::Anywhere,
        )];
        let ctx = context(false);
        session.process_frame(&three_finger_frame(50.0, 30.0), &ctx, &bindings);
        let (_, _, repeat) =
            fire(session.process_frame(&three_finger_frame(50.0, 15.0), &ctx, &bindings));
        assert!(!repeat);

        // Baseline is the 10 mm activation ring: 19 mm up is still step 0.
        assert_eq!(
            session.process_frame(&three_finger_frame(50.0, 11.0), &ctx, &bindings),
            GestureOutcome::None
        );
        // 30 mm up crosses one 20 mm step (floor((30-10)/20) = 1).
        let (_, reverse, repeat) =
            fire(session.process_frame(&three_finger_frame(50.0, 0.0), &ctx, &bindings));
        assert!(repeat && !reverse);
        // 50 mm up crosses the second step.
        let (_, reverse, repeat) =
            fire(session.process_frame(&three_finger_frame(50.0, -20.0), &ctx, &bindings));
        assert!(repeat && !reverse);

        // Back inside the first commit ring: the selection is cleared and the
        // stroke is suppressed while the fingers stay inside the ring.
        assert_eq!(
            session.process_frame(&three_finger_frame(50.0, 25.0), &ctx, &bindings),
            GestureOutcome::None
        );
        assert!(session.resolved_binding().is_none());
        assert_eq!(
            session.process_frame(&three_finger_frame(50.0, 22.0), &ctx, &bindings),
            GestureOutcome::None
        );
        // Leaving the ring again commits a fresh action.
        let (_, _, repeat) =
            fire(session.process_frame(&three_finger_frame(50.0, 15.0), &ctx, &bindings));
        assert!(!repeat);
    }

    #[test]
    fn changing_direction_switches_or_clears_the_selection() {
        let bindings = vec![
            binding(
                1,
                3,
                GestureKind::SwipeUp,
                WindowDirection::Maximize,
                ActivationZone::Anywhere,
            ),
            binding(
                2,
                3,
                GestureKind::SwipeLeft,
                WindowDirection::LeftHalf,
                ActivationZone::Anywhere,
            ),
        ];
        let ctx = context(false);

        // Up, then left: the stroke switches to the left binding.
        let mut session = GestureSession::new();
        session.process_frame(&three_finger_frame(50.0, 30.0), &ctx, &bindings);
        let (first, _, _) =
            fire(session.process_frame(&three_finger_frame(50.0, 15.0), &ctx, &bindings));
        assert_eq!(first.kind, GestureKind::SwipeUp);
        let (second, _, _) =
            fire(session.process_frame(&three_finger_frame(35.0, 30.0), &ctx, &bindings));
        assert_eq!(second.kind, GestureKind::SwipeLeft);

        // Down is unbound: the selection is cleared and the stroke stays alive.
        assert_eq!(
            session.process_frame(&three_finger_frame(50.0, 45.0), &ctx, &bindings),
            GestureOutcome::None
        );
        assert!(session.resolved_binding().is_none());
        assert!(session.is_active());
    }

    #[test]
    fn pinch_and_spread_commit_their_magnify_bindings() {
        let bindings = vec![
            binding(
                1,
                2,
                GestureKind::MagnifyOut,
                WindowDirection::Smaller,
                ActivationZone::Titlebar,
            ),
            binding(
                2,
                2,
                GestureKind::MagnifyIn,
                WindowDirection::Larger,
                ActivationZone::Titlebar,
            ),
        ];
        let ctx = context(true);

        // Half-spread 10 mm (spread 20 mm) → fingers together (12 mm spread):
        // delta 8 mm, below the 10 mm threshold.
        let mut session = GestureSession::new();
        assert_eq!(
            session.process_frame(&spread_frame(10.0), &ctx, &bindings),
            GestureOutcome::None
        );
        assert_eq!(
            session.process_frame(&spread_frame(6.0), &ctx, &bindings),
            GestureOutcome::None
        );
        // Spread 4 mm (delta −16 mm): pinch commits `magnifyOut`.
        let (binding, reverse, repeat) =
            fire(session.process_frame(&spread_frame(2.0), &ctx, &bindings));
        assert_eq!(binding.kind, GestureKind::MagnifyOut);
        assert!(!reverse && !repeat);

        // Fingers apart: `magnifyIn`.
        let mut session = GestureSession::new();
        session.process_frame(&spread_frame(10.0), &ctx, &bindings);
        let (binding, _, _) = fire(session.process_frame(&spread_frame(20.0), &ctx, &bindings));
        assert_eq!(binding.kind, GestureKind::MagnifyIn);
    }

    #[test]
    fn magnify_steps_after_the_first_commit_when_the_action_repeats() {
        let mut session = GestureSession::new();
        // `IncreaseSize` allows rapid repeat, so the step ring advances.
        let bindings = vec![binding(
            1,
            2,
            GestureKind::MagnifyIn,
            WindowDirection::Larger,
            ActivationZone::Titlebar,
        )];
        let ctx = context(true);
        session.process_frame(&spread_frame(10.0), &ctx, &bindings);
        // Spread 20 mm → 40 mm: delta 20 mm, first commit at step 0 with a
        // 40 mm baseline.
        let (_, _, repeat) = fire(session.process_frame(&spread_frame(20.0), &ctx, &bindings));
        assert!(!repeat);
        // Spread 60 mm: (60 − 40) / 18 = 1 step forward.
        let (_, reverse, repeat) =
            fire(session.process_frame(&spread_frame(30.0), &ctx, &bindings));
        assert!(repeat && !reverse);
    }

    #[test]
    fn finger_count_change_ends_the_stroke() {
        let mut session = GestureSession::new();
        let bindings = default_gestures();
        let ctx = context(true);
        session.process_frame(&two_finger_frame(50.0, 30.0), &ctx, &bindings);
        assert!(session.is_active());

        // A third finger lands: the stroke ends and reports the increase.
        assert_eq!(
            session.process_frame(&three_finger_frame(50.0, 30.0), &ctx, &bindings),
            GestureOutcome::End {
                finger_count_increased: true
            }
        );
        assert!(!session.is_active());

        // Lifting every finger ends a stroke without an increase.
        session.process_frame(&two_finger_frame(50.0, 30.0), &ctx, &bindings);
        assert_eq!(
            session.process_frame(&TouchFrame::default(), &ctx, &bindings),
            GestureOutcome::End {
                finger_count_increased: false
            }
        );
        // A frame after the end is inert.
        assert_eq!(
            session.process_frame(&TouchFrame::default(), &ctx, &bindings),
            GestureOutcome::None
        );
    }

    #[test]
    fn a_stroke_without_a_target_window_is_ignored() {
        let mut session = GestureSession::new();
        let bindings = default_gestures();
        let ctx = StrokeContext {
            has_target_window: false,
            ..TITLEBAR_ONLY
        };
        session.process_frame(&two_finger_frame(50.0, 30.0), &ctx, &bindings);
        assert_eq!(
            session.process_frame(&two_finger_frame(50.0, 15.0), &ctx, &bindings),
            GestureOutcome::None
        );
        // With Loop already open the same stroke fires.
        let mut session = GestureSession::new();
        let ctx = StrokeContext {
            has_target_window: false,
            loop_already_open: true,
            ..TITLEBAR_ONLY
        };
        session.process_frame(&two_finger_frame(50.0, 30.0), &ctx, &bindings);
        let (binding, _, _) =
            fire(session.process_frame(&two_finger_frame(50.0, 15.0), &ctx, &bindings));
        assert_eq!(binding.kind, GestureKind::RadialMenu);
    }

    #[test]
    fn a_stroke_over_an_excluded_app_is_ignored() {
        let mut session = GestureSession::new();
        let bindings = default_gestures();
        let ctx = StrokeContext {
            started_over_excluded_app: true,
            ..TITLEBAR_ONLY
        };
        session.process_frame(&two_finger_frame(50.0, 30.0), &ctx, &bindings);
        assert_eq!(
            session.process_frame(&two_finger_frame(50.0, 15.0), &ctx, &bindings),
            GestureOutcome::None
        );
        // `reset` drops the stroke without an End outcome.
        session.reset();
        assert!(!session.is_active());
        assert_eq!(session.end(), GestureOutcome::None);
    }

    #[test]
    fn a_swipe_inside_the_ring_never_commits() {
        let mut session = GestureSession::new();
        let bindings = default_gestures();
        let ctx = context(true);
        // Fingers wander inside the 10 mm activation ring and come back.
        for y in [30.0, 25.0, 22.0, 28.0, 30.0] {
            assert_eq!(
                session.process_frame(&two_finger_frame(50.0, y), &ctx, &bindings),
                GestureOutcome::None
            );
        }
        assert!(session.resolved_binding().is_none());
        // Crossing the ring commits once (translation · velocity > 0).
        let (binding, _, _) =
            fire(session.process_frame(&two_finger_frame(50.0, 10.0), &ctx, &bindings));
        assert_eq!(binding.kind, GestureKind::RadialMenu);
    }
}
