//! Loop's automation model: `loop://` routes, targets, target options and the
//! JSON response envelope (see `docs/06-automation-cli.md`).
//!
//! Two details are worth knowing while reading this module:
//!
//! * Every key of a response model is always serialized, with `null` for a
//!   missing value, so scripts can rely on the shape (docs/06 §3.1, §3.3).
//! * The older named-action routes (`loop://action/<name>`,
//!   `loop://keybind/<name>` and `loop://direction/custom…`) have no
//!   [`LoopRoute`] equivalent. They are parsed by [`parse_legacy_named_action`];
//!   [`LoopRoute::parse`] covers the standard routes plus the legacy routes that
//!   do map onto one (docs/06 §8.2).

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;

use crate::direction::WindowDirection;

// ---------------------------------------------------------------------------
// Kinds, subjects and targets
// ---------------------------------------------------------------------------

/// The kinds of binding `run` can trigger, spelled as written before the `:`
/// in a target (docs/06 §4.2).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum LoopBindingKind {
    Keybind,
    Gesture,
    RadialMenu,
}

impl LoopBindingKind {
    /// Every kind, in the source's declaration order.
    pub const ALL: [Self; 3] = [Self::Keybind, Self::Gesture, Self::RadialMenu];

    /// The raw spelling (`keybind`, `gesture`, `radial-menu`).
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Keybind => "keybind",
            Self::Gesture => "gesture",
            Self::RadialMenu => "radial-menu",
        }
    }

    /// Exact raw-value lookup, which is what the CLI accepts.
    pub fn from_raw(raw: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.as_str() == raw)
    }

    /// Lenient lookup, used by targets and routes: the kind is lowercased first.
    pub fn parse(raw: &str) -> Result<Self, LoopAutomationError> {
        Self::from_raw(&raw.to_ascii_lowercase()).ok_or_else(|| {
            LoopAutomationError::invalid_request(format!("Unknown binding kind: {raw}"))
        })
    }

    /// As in "Unknown keybind".
    pub const fn noun(&self) -> &'static str {
        match self {
            Self::Keybind => "keybind",
            Self::Gesture => "gesture",
            Self::RadialMenu => "radial menu action",
        }
    }

    /// The `list` subject that shows this kind of binding.
    pub const fn list_subject(&self) -> LoopListSubject {
        match self {
            Self::Keybind => LoopListSubject::Keybinds,
            Self::Gesture => LoopListSubject::Gestures,
            Self::RadialMenu => LoopListSubject::RadialMenu,
        }
    }
}

impl fmt::Display for LoopBindingKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// What `list` can show (docs/06 §4.3).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum LoopListSubject {
    Windows,
    Screens,
    Actions,
    Keybinds,
    Gestures,
    RadialMenu,
}

impl LoopListSubject {
    /// Every subject, in the source's declaration order (it decides the order of
    /// the suggested routes).
    pub const ALL: [Self; 6] = [
        Self::Windows,
        Self::Screens,
        Self::Actions,
        Self::Keybinds,
        Self::Gestures,
        Self::RadialMenu,
    ];

    /// The raw token (`windows`, …, `radial-menu`).
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Windows => "windows",
            Self::Screens => "screens",
            Self::Actions => "actions",
            Self::Keybinds => "keybinds",
            Self::Gestures => "gestures",
            Self::RadialMenu => "radial-menu",
        }
    }

    /// Exact raw-value lookup, which is what the CLI accepts (`RADIAL-MENU` is
    /// not a subject).
    pub fn from_raw(raw: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|subject| subject.as_str() == raw)
    }

    /// Lenient lookup, used by routes: the token is lowercased first.
    pub fn parse(raw: &str) -> Result<Self, LoopAutomationError> {
        Self::from_raw(&raw.to_ascii_lowercase()).ok_or_else(|| {
            LoopAutomationError::invalid_request(format!("Unknown list type: {raw}"))
        })
    }

    /// As in "No windows" / "No radial menu actions".
    pub const fn plural_noun(&self) -> &'static str {
        match self {
            Self::Windows => "windows",
            Self::Screens => "screens",
            Self::Actions => "actions",
            Self::Keybinds => "keybinds",
            Self::Gestures => "gestures",
            Self::RadialMenu => "radial menu actions",
        }
    }
}

impl fmt::Display for LoopListSubject {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Something `run` can trigger, spelled like an action in Loop's settings file:
/// `left-half` or `keybind:portrait` (docs/06 §4.2).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum LoopTarget {
    /// A built-in action, by its kebab-case key.
    Action(String),
    /// A keybind, gesture or radial menu action, by its id.
    Binding { kind: LoopBindingKind, id: String },
}

impl LoopTarget {
    /// Parses a target written as `left-half` or `keybind:portrait`.
    ///
    /// Only whitespace at both ends is trimmed; an id keeps its case and inner
    /// spaces. Action keys are neither lowercased nor validated here, because
    /// matching them is up to the built-in action table.
    pub fn parse(input: &str) -> Result<Self, LoopAutomationError> {
        let trimmed = trim_whitespaces(input);
        if trimmed.is_empty() {
            return Err(LoopAutomationError::invalid_request(format!(
                "Invalid action: {input}"
            )));
        }

        let Some((kind, id)) = trimmed.split_once(':') else {
            return Ok(Self::Action(trimmed.to_string()));
        };

        let kind = LoopBindingKind::parse(kind).map_err(|_| {
            LoopAutomationError::invalid_request(format!("Invalid action: {input}"))
        })?;
        if id.is_empty() {
            return Err(LoopAutomationError::invalid_request(format!(
                "Invalid action: {input}"
            )));
        }

        Ok(Self::Binding {
            kind,
            id: id.to_string(),
        })
    }

    /// The target as it is written in a route (`keybind:portrait`) or passed to
    /// `run` (`left-half`).
    pub fn display_string(&self) -> String {
        match self {
            Self::Action(key) => key.clone(),
            Self::Binding { kind, id } => format!("{kind}:{id}"),
        }
    }
}

impl fmt::Display for LoopTarget {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.display_string())
    }
}

impl FromStr for LoopTarget {
    type Err = LoopAutomationError;

    fn from_str(input: &str) -> Result<Self, Self::Err> {
        Self::parse(input)
    }
}

/// Written as its target string, which is how it travels on the wire.
impl Serialize for LoopTarget {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.display_string())
    }
}

impl<'de> Deserialize<'de> for LoopTarget {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(deserializer)?;
        Self::parse(&raw).map_err(|error| <D::Error as serde::de::Error>::custom(error.message))
    }
}

// ---------------------------------------------------------------------------
// Target options (the query string)
// ---------------------------------------------------------------------------

/// Which window and screen `run` acts on, sent as `?windowID=`, `?bundleID=`
/// and `?screenID=` (docs/06 §1.4, §4.4).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LoopTargetOptions {
    pub window_id: Option<u32>,
    pub bundle_id: Option<String>,
    pub screen_id: Option<u32>,
}

impl LoopTargetOptions {
    /// True when neither a window, an app nor a screen was given.
    pub fn is_empty(&self) -> bool {
        self.window_id.is_none() && self.bundle_id.is_none() && self.screen_id.is_none()
    }

    /// Checks the combinations a request may not use. The conflict is reported
    /// before the empty app, like the source does.
    pub fn validate(&self) -> Result<(), LoopAutomationError> {
        if self.window_id.is_some() && self.bundle_id.is_some() {
            return Err(LoopAutomationError::invalid_request(
                "windowID and bundleID can’t be used together",
            ));
        }
        if let Some(bundle_id) = &self.bundle_id {
            if trim_whitespaces(bundle_id).is_empty() {
                return Err(LoopAutomationError::invalid_request("Empty bundle ID"));
            }
        }
        Ok(())
    }

    /// The query items in their fixed order: `windowID`, `bundleID`, `screenID`;
    /// absent options are left out.
    pub fn query_items(&self) -> Vec<(&'static str, String)> {
        let mut items = Vec::new();
        if let Some(window_id) = self.window_id {
            items.push(("windowID", window_id.to_string()));
        }
        if let Some(bundle_id) = &self.bundle_id {
            items.push(("bundleID", bundle_id.clone()));
        }
        if let Some(screen_id) = self.screen_id {
            items.push(("screenID", screen_id.to_string()));
        }
        items
    }

    /// The encoded query string without the leading `?`, or `None` when there is
    /// nothing to send.
    pub fn query_string(&self) -> Option<String> {
        let items = self.query_items();
        if items.is_empty() {
            return None;
        }
        let encoded: Vec<String> = items
            .iter()
            .map(|(name, value)| format!("{name}={}", encode_query_value(value)))
            .collect();
        Some(encoded.join("&"))
    }

    /// Parses a query string (with or without the leading `?`).
    ///
    /// Names are matched case-insensitively and only their first occurrence
    /// counts; a parameter without `=` counts as an empty string. Unknown names,
    /// malformed ids and forbidden combinations are rejected so that a typo can
    /// never act on some other window.
    pub fn parse_query(query: &str) -> Result<Self, LoopAutomationError> {
        let query = query.strip_prefix('?').unwrap_or(query);

        let mut window_raw: Option<String> = None;
        let mut bundle_raw: Option<String> = None;
        let mut screen_raw: Option<String> = None;

        for parameter in query.split('&') {
            if parameter.is_empty() {
                continue;
            }
            let (raw_name, raw_value) = parameter.split_once('=').unwrap_or((parameter, ""));
            let name = percent_decode(raw_name);
            let value = percent_decode(raw_value);
            match name.to_ascii_lowercase().as_str() {
                "windowid" => {
                    if window_raw.is_none() {
                        window_raw = Some(value);
                    }
                }
                "bundleid" => {
                    if bundle_raw.is_none() {
                        bundle_raw = Some(value);
                    }
                }
                "screenid" => {
                    if screen_raw.is_none() {
                        screen_raw = Some(value);
                    }
                }
                _ => {
                    return Err(LoopAutomationError::invalid_request(format!(
                        "Unknown parameter: {name}"
                    )));
                }
            }
        }

        let mut options = Self {
            window_id: None,
            bundle_id: bundle_raw,
            screen_id: None,
        };

        if let Some(raw) = window_raw {
            match raw.parse::<u32>() {
                Ok(window_id) => options.window_id = Some(window_id),
                Err(_) => {
                    return Err(LoopAutomationError::invalid_request(format!(
                        "Invalid window ID: {raw}"
                    ))
                    .with_replacement_route("loop://list/windows"));
                }
            }
        }

        if let Some(raw) = screen_raw {
            match raw.parse::<u32>() {
                Ok(screen_id) => options.screen_id = Some(screen_id),
                Err(_) => {
                    return Err(LoopAutomationError::invalid_request(format!(
                        "Invalid screen ID: {raw}"
                    ))
                    .with_replacement_route("loop://list/screens"));
                }
            }
        }

        options.validate()?;
        Ok(options)
    }
}

// ---------------------------------------------------------------------------
// Routes
// ---------------------------------------------------------------------------

/// Every command the automation API accepts (docs/06 §4.1).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum LoopRoute {
    List(LoopListSubject),
    Run(LoopTarget),
}

impl LoopRoute {
    /// The route as path components: `["list", "windows"]` or
    /// `["run", "keybind:portrait"]`.
    pub fn components(&self) -> Vec<String> {
        match self {
            Self::List(subject) => vec!["list".to_string(), subject.as_str().to_string()],
            Self::Run(target) => vec!["run".to_string(), target.display_string()],
        }
    }

    /// The readable, unencoded form, such as `loop://run/keybind:portrait`.
    /// Use [`LoopRoute::url`] to send a route.
    pub fn display_string(&self) -> String {
        format!("loop://{}", self.components().join("/"))
    }

    /// Builds the URL to send: `loop://<host>/<percent-encoded component>[?query]`.
    ///
    /// `/` inside a target id is encoded too, so the id stays one path
    /// component. Options are validated first, so an unusable combination can
    /// never be sent.
    pub fn url(&self, options: &LoopTargetOptions) -> Result<String, LoopAutomationError> {
        options.validate()?;
        if matches!(self, Self::List(_)) && !options.is_empty() {
            return Err(LoopAutomationError::invalid_request(
                "list doesn’t take windowID, bundleID or screenID",
            ));
        }

        let components = self.components();
        let mut parts = components.iter();
        let mut url = String::from("loop://");
        if let Some(host) = parts.next() {
            url.push_str(host);
        }
        for component in parts {
            url.push('/');
            url.push_str(&encode_path_segment(component));
        }
        if let Some(query) = options.query_string() {
            url.push('?');
            url.push_str(&query);
        }
        Ok(url)
    }

    /// Parses a `loop://…` URL or a bare `list/…` / `run/…` path (docs/06 §8.2).
    ///
    /// Legacy routes that map onto a current route (`loop://direction/right`,
    /// `loop://screen/next`, `loop://list/all`) are accepted as well. The
    /// query is validated and rejected when it doesn't belong to the route.
    pub fn parse(input: &str) -> Result<Self, LoopAutomationError> {
        Self::parse_with_options(input).map(|(route, _)| route)
    }

    /// Parses a `loop://…` request into its route and its target options.
    ///
    /// The query is parsed before the route is checked, and a `list` route
    /// refuses any option, exactly like the source does (docs/06 §8.2).
    pub fn parse_with_options(
        input: &str,
    ) -> Result<(Self, LoopTargetOptions), LoopAutomationError> {
        let trimmed = input.trim();
        let without_fragment = trimmed.split('#').next().unwrap_or(trimmed);
        let rest = strip_scheme(without_fragment)?;
        let (path, query) = match rest.split_once('?') {
            Some((path, query)) => (path, query),
            None => (rest, ""),
        };

        let options = LoopTargetOptions::parse_query(query)?;

        let components: Vec<String> = path
            .split('/')
            .filter(|segment| !segment.is_empty())
            .map(percent_decode)
            .collect();
        let route = route_from_components(&components)?;

        if matches!(route, Self::List(_)) && !options.is_empty() {
            return Err(LoopAutomationError::invalid_request(
                "list doesn’t take windowID, bundleID or screenID",
            ));
        }

        Ok((route, options))
    }

    /// The shell-safe command line that runs this route, such as
    /// `loop run 'keybind:my layout'` (docs/06 §4.1).
    pub fn command_line_invocation(&self, executable_name: &str) -> String {
        let mut parts = vec![executable_name.to_string()];
        parts.extend(
            self.components()
                .iter()
                .map(|component| shell_quoted(component)),
        );
        parts.join(" ")
    }
}

impl fmt::Display for LoopRoute {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.display_string())
    }
}

impl FromStr for LoopRoute {
    type Err = LoopAutomationError;

    fn from_str(input: &str) -> Result<Self, Self::Err> {
        Self::parse(input)
    }
}

/// The `list` routes, in the order [`LoopListSubject::ALL`] declares them
/// (docs/06 §4.3).
pub fn list_route_strings() -> Vec<String> {
    LoopListSubject::ALL
        .iter()
        .map(|subject| LoopRoute::List(*subject).display_string())
        .collect()
}

/// The example `run` routes the source suggests (docs/06 §8.2).
pub fn run_route_strings() -> Vec<String> {
    vec![
        LoopRoute::Run(LoopTarget::Action("right-half".to_string())).display_string(),
        LoopRoute::Run(LoopTarget::Action("next-screen".to_string())).display_string(),
        LoopRoute::Run(LoopTarget::Binding {
            kind: LoopBindingKind::Keybind,
            id: "<id>".to_string(),
        })
        .display_string(),
        LoopRoute::Run(LoopTarget::Binding {
            kind: LoopBindingKind::RadialMenu,
            id: "<id>".to_string(),
        })
        .display_string(),
    ]
}

/// Which keybinds an older `action/<name>` or `keybind/<name>` URL matched by
/// name (docs/06 §8.2).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LegacyNameScope {
    /// `action/` and `direction/custom…`: custom and stash actions by name,
    /// falling back to built-in actions.
    CustomOrBuiltIn,
    /// `keybind/`: any keybind, by name.
    Keybinds,
}

/// Parses an older named-action URL (`loop://action/<name>`,
/// `loop://keybind/<name>`, `loop://direction/custom…` or `stash…`), which has
/// no [`LoopRoute`] equivalent because it matches keybinds by name rather than
/// by id (docs/06 §8.2).
pub fn parse_legacy_named_action(input: &str) -> Option<(String, LegacyNameScope)> {
    let trimmed = input.trim();
    let without_fragment = trimmed.split('#').next().unwrap_or(trimmed);
    let rest = strip_scheme(without_fragment).ok()?;
    let path = rest.split('?').next().unwrap_or(rest);
    let components: Vec<String> = path
        .split('/')
        .filter(|segment| !segment.is_empty())
        .map(percent_decode)
        .collect();

    let mut parts = components.into_iter();
    let (Some(command), Some(argument), None) = (parts.next(), parts.next(), parts.next()) else {
        return None;
    };

    match command.to_ascii_lowercase().as_str() {
        "direction" => {
            let lower = argument.to_ascii_lowercase();
            (lower.starts_with("custom") || lower.starts_with("stash"))
                .then_some((argument, LegacyNameScope::CustomOrBuiltIn))
        }
        "action" => Some((argument, LegacyNameScope::CustomOrBuiltIn)),
        "keybind" => Some((argument, LegacyNameScope::Keybinds)),
        _ => None,
    }
}

/// `LoopRoute(components:)`: exactly two segments, `list` or `run`.
fn standard_route(components: &[String]) -> Option<LoopRoute> {
    if components.len() != 2 {
        return None;
    }
    match components[0].to_ascii_lowercase().as_str() {
        "list" => LoopListSubject::parse(&components[1])
            .ok()
            .map(LoopRoute::List),
        "run" => LoopTarget::parse(&components[1]).ok().map(LoopRoute::Run),
        _ => None,
    }
}

/// `LoopAutomationRequest.legacyRoute(from:)`: the older routes that map onto a
/// current route (docs/06 §8.2).
fn legacy_route(components: &[String]) -> Option<LoopRoute> {
    if components.len() != 2 {
        return None;
    }
    let argument = &components[1];
    match components[0].to_ascii_lowercase().as_str() {
        "direction" => {
            let lower = argument.to_ascii_lowercase();
            // These went to the custom/stash action lookup, not to a direction.
            if lower.starts_with("custom") || lower.starts_with("stash") {
                return None;
            }
            matching_direction_command(argument)
                .map(|direction| LoopRoute::Run(LoopTarget::Action(direction.automation_key())))
        }
        "screen" => match argument.to_ascii_lowercase().as_str() {
            "next" => Some(LoopRoute::Run(LoopTarget::Action(
                WindowDirection::NextScreen.automation_key(),
            ))),
            "previous" => Some(LoopRoute::Run(LoopTarget::Action(
                WindowDirection::PreviousScreen.automation_key(),
            ))),
            _ => None,
        },
        "list" => match argument.to_ascii_lowercase().as_str() {
            "actions" | "all" => Some(LoopRoute::List(LoopListSubject::Actions)),
            _ => None,
        },
        _ => None,
    }
}

/// `WindowDirection.matchingDirectionCommand(_:)`: also accepts `left`, `right`,
/// `top` and `bottom` for the halves, like `loop://direction/` always has.
fn matching_direction_command(name: &str) -> Option<WindowDirection> {
    if let Some(direction) = WindowDirection::matching(name) {
        return Some(direction);
    }
    match name.to_ascii_lowercase().as_str() {
        "left" => Some(WindowDirection::LeftHalf),
        "right" => Some(WindowDirection::RightHalf),
        "top" => Some(WindowDirection::TopHalf),
        "bottom" => Some(WindowDirection::BottomHalf),
        other => WindowDirection::matching(&other.replace("half", "")),
    }
}

fn route_from_components(components: &[String]) -> Result<LoopRoute, LoopAutomationError> {
    if let Some(route) = standard_route(components) {
        return Ok(route);
    }
    if let Some(route) = legacy_route(components) {
        return Ok(route);
    }
    Err(invalid_route_error(components))
}

/// `AutomationRequest.invalidRouteError(_:)` (docs/06 §8.2).
fn invalid_route_error(components: &[String]) -> LoopAutomationError {
    let Some(command) = components.first() else {
        return invalid_route("No command given", both_route_strings());
    };

    let command = command.to_ascii_lowercase();
    let arguments = components.get(1..).unwrap_or(&[]);

    match command.as_str() {
        "list" => {
            let message = if arguments.is_empty() {
                "No list type given".to_string()
            } else {
                format!("Unknown list type: {}", arguments.join("/"))
            };
            invalid_route(message, list_route_strings())
        }
        "run" => {
            let message = if arguments.is_empty() {
                "No action given".to_string()
            } else {
                format!("Invalid action: {}", arguments.join("/"))
            };
            invalid_route(message, run_route_strings())
        }
        _ => invalid_route(format!("Unknown command: {command}"), both_route_strings()),
    }
}

fn invalid_route(message: impl Into<String>, available: Vec<String>) -> LoopAutomationError {
    LoopAutomationError::invalid_request(message).with_available_routes(available)
}

fn both_route_strings() -> Vec<String> {
    let mut routes = list_route_strings();
    routes.extend(run_route_strings());
    routes
}

/// Validates the `loop://` scheme (docs/06 §8.2) and returns the rest of the
/// request. A bare `list/…` or `run/…` path is accepted as well.
fn strip_scheme(input: &str) -> Result<&str, LoopAutomationError> {
    if let Some((prefix, rest)) = input.split_at_checked(7) {
        if prefix.eq_ignore_ascii_case("loop://") {
            return Ok(rest);
        }
    }

    let first_segment = input.split(['/', '?']).next().unwrap_or(input);
    if input.contains("://") || first_segment.contains(':') {
        return Err(LoopAutomationError::invalid_request(
            "URLs must start with loop://",
        ));
    }
    Ok(input)
}

// ---------------------------------------------------------------------------
// Identity helpers
// ---------------------------------------------------------------------------

/// Splits a camel-case name into lowercase kebab-case words, the same way the
/// settings file spells ids and actions (docs/06 §4.5).
///
/// Accented Latin letters are folded to their base letter first (`Café Layout`
/// -> `cafe-layout`); anything else non-ASCII separates words, so `日本語` ->
/// `""`. A new word starts at an uppercase letter followed by a lowercase one
/// and at a digit/letter transition. `HTTPServer` -> `http-server`,
/// `macOSCenter` -> `macos-center`, `MoveToSpace12` -> `move-to-space-12`.
pub fn kebab_case(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let folded: Vec<Option<char>> = chars.iter().map(|ch| fold_diacritic(*ch)).collect();

    let mut words: Vec<String> = Vec::new();
    let mut word = String::new();

    for (index, folded_char) in folded.iter().copied().enumerate() {
        let Some(folded_char) = folded_char else {
            if !word.is_empty() {
                words.push(std::mem::take(&mut word));
            }
            continue;
        };
        if !folded_char.is_ascii_alphanumeric() {
            if !word.is_empty() {
                words.push(std::mem::take(&mut word));
            }
            continue;
        }

        let next_is_lower = folded
            .get(index + 1)
            .copied()
            .flatten()
            .is_some_and(|next| next.is_ascii_lowercase());
        let changes_digit_letter = word
            .chars()
            .last()
            .is_some_and(|last| last.is_ascii_digit() != folded_char.is_ascii_digit());
        if ((folded_char.is_ascii_uppercase() && next_is_lower) || changes_digit_letter)
            && !word.is_empty()
        {
            words.push(std::mem::take(&mut word));
        }

        word.push(folded_char.to_ascii_lowercase());
    }

    if !word.is_empty() {
        words.push(word);
    }
    words.join("-")
}

/// Folds a letter that decomposes into an ASCII letter plus diacritics to that
/// ASCII letter, keeping its case. ASCII characters come back unchanged; any
/// other character comes back as `None` so that it separates words.
fn fold_diacritic(ch: char) -> Option<char> {
    if ch.is_ascii() {
        return Some(ch);
    }
    let base = match ch {
        'à' | 'À' | 'á' | 'Á' | 'â' | 'Â' | 'ã' | 'Ã' | 'ä' | 'Ä' | 'å' | 'Å' | 'ā' | 'Ā' | 'ă'
        | 'Ă' | 'ą' | 'Ą' => 'a',
        'ç' | 'Ç' | 'ć' | 'Ć' | 'ĉ' | 'Ĉ' | 'ċ' | 'Ċ' | 'č' | 'Č' => 'c',
        'ď' | 'Ď' => 'd',
        'è' | 'È' | 'é' | 'É' | 'ê' | 'Ê' | 'ë' | 'Ë' | 'ē' | 'Ē' | 'ĕ' | 'Ĕ' | 'ė' | 'Ė' | 'ę'
        | 'Ę' | 'ě' | 'Ě' => 'e',
        'ĝ' | 'Ĝ' | 'ğ' | 'Ğ' | 'ġ' | 'Ġ' | 'ģ' | 'Ģ' => 'g',
        'ĥ' | 'Ĥ' => 'h',
        'ì' | 'Ì' | 'í' | 'Í' | 'î' | 'Î' | 'ï' | 'Ï' | 'ĩ' | 'Ĩ' | 'ī' | 'Ī' | 'ĭ' | 'Ĭ' | 'į'
        | 'Į' => 'i',
        'ĵ' | 'Ĵ' => 'j',
        'ķ' | 'Ķ' => 'k',
        'ĺ' | 'Ĺ' | 'ļ' | 'Ļ' | 'ľ' | 'Ľ' => 'l',
        'ñ' | 'Ñ' | 'ń' | 'Ń' | 'ņ' | 'Ņ' | 'ň' | 'Ň' => 'n',
        'ò' | 'Ò' | 'ó' | 'Ó' | 'ô' | 'Ô' | 'õ' | 'Õ' | 'ö' | 'Ö' | 'ō' | 'Ō' | 'ŏ' | 'Ŏ' | 'ő'
        | 'Ő' => 'o',
        'ŕ' | 'Ŕ' | 'ŗ' | 'Ŗ' | 'ř' | 'Ř' => 'r',
        'ś' | 'Ś' | 'ŝ' | 'Ŝ' | 'ş' | 'Ş' | 'š' | 'Š' => 's',
        'ţ' | 'Ţ' | 'ť' | 'Ť' => 't',
        'ù' | 'Ù' | 'ú' | 'Ú' | 'û' | 'Û' | 'ü' | 'Ü' | 'ũ' | 'Ũ' | 'ū' | 'Ū' | 'ŭ' | 'Ŭ' | 'ů'
        | 'Ů' | 'ű' | 'Ű' | 'ų' | 'Ų' => 'u',
        'ŵ' | 'Ŵ' => 'w',
        'ý' | 'Ý' | 'ÿ' | 'Ÿ' | 'ŷ' | 'Ŷ' => 'y',
        'ź' | 'Ź' | 'ż' | 'Ż' | 'ž' | 'Ž' => 'z',
        _ => return None,
    };
    Some(if ch.is_uppercase() {
        base.to_ascii_uppercase()
    } else {
        base
    })
}

/// `CharacterSet.whitespaces`-style trim: horizontal whitespace only, so a
/// newline is not silently dropped.
fn trim_whitespaces(text: &str) -> &str {
    text.trim_matches(|ch: char| ch.is_whitespace() && ch != '\n' && ch != '\r')
}

// ---------------------------------------------------------------------------
// URL encoding
// ---------------------------------------------------------------------------

const HEX_DIGITS: &[u8; 16] = b"0123456789ABCDEF";

/// Percent-encodes a path segment: `:` stays raw, space becomes `%20` and `/`
/// becomes `%2F`, so an id stays one component (docs/06 §1.3).
fn encode_path_segment(segment: &str) -> String {
    encode_percent(segment, |byte| {
        byte.is_ascii_alphanumeric()
            || matches!(
                byte,
                b'-' | b'.'
                    | b'_'
                    | b'~'
                    | b'!'
                    | b'$'
                    | b'&'
                    | b'\''
                    | b'('
                    | b')'
                    | b'*'
                    | b'+'
                    | b','
                    | b';'
                    | b'='
                    | b':'
                    | b'@'
            )
    })
}

/// Encodes a query value the way `URLComponents` does for `queryItems`.
fn encode_query_value(value: &str) -> String {
    encode_percent(value, |byte| {
        byte.is_ascii_alphanumeric()
            || matches!(
                byte,
                b'-' | b'.'
                    | b'_'
                    | b'~'
                    | b'!'
                    | b'$'
                    | b'\''
                    | b'('
                    | b')'
                    | b'*'
                    | b'+'
                    | b','
                    | b';'
                    | b':'
                    | b'@'
                    | b'/'
                    | b'?'
            )
    })
}

fn encode_percent(value: &str, is_safe: impl Fn(u8) -> bool) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        if is_safe(byte) {
            out.push(char::from(byte));
        } else {
            out.push('%');
            out.push(char::from(HEX_DIGITS[usize::from(byte >> 4)]));
            out.push(char::from(HEX_DIGITS[usize::from(byte & 0x0f)]));
        }
    }
    out
}

/// Decodes `%XX` escapes; anything that isn't a complete escape is kept as it
/// is, and invalid UTF-8 is replaced rather than rejected.
fn percent_decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut index = 0;

    while index < bytes.len() {
        let byte = bytes[index];
        if byte == b'%' && index + 2 < bytes.len() {
            if let (Some(high), Some(low)) =
                (hex_value(bytes[index + 1]), hex_value(bytes[index + 2]))
            {
                out.push((high << 4) | low);
                index += 3;
                continue;
            }
        }
        out.push(byte);
        index += 1;
    }

    String::from_utf8_lossy(&out).into_owned()
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// Quotes a CLI argument when it holds whitespace or a shell-significant
/// character (docs/06 §4.1).
fn shell_quoted(text: &str) -> String {
    let needs_quotes = text
        .chars()
        .any(|ch| ch.is_whitespace() || matches!(ch, '\'' | '"' | '\\' | '$' | '`'));
    if needs_quotes {
        format!("'{}'", text.replace('\'', "'\\''"))
    } else {
        text.to_string()
    }
}

// ---------------------------------------------------------------------------
// Response models
// ---------------------------------------------------------------------------

/// Writes whole coordinates as JSON integers (`1440`), the way `JSONEncoder`
/// writes a `CGFloat`; fractional coordinates stay decimal.
fn serialize_coordinate<S: Serializer>(value: &f64, serializer: S) -> Result<S::Ok, S::Error> {
    const LARGEST_EXACT_INTEGER: f64 = 9_007_199_254_740_992.0;
    if value.is_finite() && value.fract() == 0.0 && value.abs() < LARGEST_EXACT_INTEGER {
        serializer.serialize_i64(*value as i64)
    } else {
        serializer.serialize_f64(*value)
    }
}

/// A window or screen frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct LoopRect {
    #[serde(serialize_with = "serialize_coordinate")]
    pub x: f64,
    #[serde(serialize_with = "serialize_coordinate")]
    pub y: f64,
    #[serde(serialize_with = "serialize_coordinate")]
    pub width: f64,
    #[serde(serialize_with = "serialize_coordinate")]
    pub height: f64,
}

impl From<crate::geom::Rect> for LoopRect {
    fn from(rect: crate::geom::Rect) -> Self {
        Self {
            x: rect.origin.x,
            y: rect.origin.y,
            width: rect.size.width,
            height: rect.size.height,
        }
    }
}

/// A window `list windows` can show. Every key is always written, with `null`
/// for the values macOS doesn't have.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoopWindowSummary {
    pub id: u32,
    #[serde(rename = "bundleID", default)]
    pub bundle_id: Option<String>,
    #[serde(default)]
    pub app_name: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    pub frame: LoopRect,
}

/// A screen `list screens` can show.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoopScreenSummary {
    pub id: u32,
    pub name: String,
    pub frame: LoopRect,
    pub is_main: bool,
}

/// A built-in action that `run` can trigger by its `key`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoopActionSummary {
    pub key: String,
    pub name: String,
    pub category: String,
}

/// The action a binding runs. `key` is a built-in action's key, or `custom`,
/// `cycle` or `stash`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoopBoundAction {
    pub key: String,
    pub name: String,
}

/// A keybind, gesture or radial menu action.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoopBindingSummary {
    pub kind: LoopBindingKind,
    /// `None` for gestures that open the radial menu, as they don't run an
    /// action themselves.
    #[serde(default)]
    pub id: Option<String>,
    /// What to pass to `run`, such as `keybind:portrait`.
    #[serde(default)]
    pub target: Option<String>,
    #[serde(default)]
    pub action: Option<LoopBoundAction>,
    /// Set when the action comes from another binding, such as `keybind:portrait`.
    #[serde(default)]
    pub linked_target: Option<String>,
    /// How it's triggered, such as the keys, the gesture or the radial menu slot.
    #[serde(default)]
    pub trigger: Option<String>,
    /// Whether the keybind or gesture currently triggers anything. Inactive
    /// bindings can still be run.
    pub is_active: bool,
    /// Why it isn't active, or why it can't be run.
    #[serde(default)]
    pub note: Option<String>,
}

/// What `run` did.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LoopRunResult {
    pub target: String,
    pub action: LoopBoundAction,
    #[serde(default)]
    pub window: Option<LoopWindowSummary>,
}

/// The payload of a successful response; its `kind` sits next to the payload's
/// keys in the same object (docs/06 §3.2).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum LoopAutomationResult {
    WindowList {
        windows: Vec<LoopWindowSummary>,
    },
    ScreenList {
        screens: Vec<LoopScreenSummary>,
    },
    ActionList {
        actions: Vec<LoopActionSummary>,
    },
    BindingList {
        #[serde(rename = "bindingKind")]
        binding_kind: LoopBindingKind,
        bindings: Vec<LoopBindingSummary>,
    },
    Run {
        target: String,
        action: LoopBoundAction,
        #[serde(default)]
        window: Option<LoopWindowSummary>,
    },
}

impl LoopAutomationResult {
    /// The `kind` tag written in the JSON object.
    pub const fn kind(&self) -> &'static str {
        match self {
            Self::WindowList { .. } => "windowList",
            Self::ScreenList { .. } => "screenList",
            Self::ActionList { .. } => "actionList",
            Self::BindingList { .. } => "bindingList",
            Self::Run { .. } => "run",
        }
    }
}

/// Stable reasons for a failure, so scripts don't have to match on messages.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LoopAutomationErrorCode {
    /// The request isn't a valid command, or one of its values is malformed.
    InvalidRequest,
    /// The action, binding, window, screen or app doesn't exist.
    NotFound,
    /// The action needs a window, and there isn't one to act on.
    NoWindow,
    /// The window belongs to an app excluded in Loop's settings.
    ExcludedApp,
    /// The window is in full screen, and Loop is set to ignore those.
    FullscreenWindow,
    /// Loop can't run commands: it isn't running, its CLI tool isn't set up, or
    /// it lacks the access it needs.
    Unavailable,
    /// The command didn't finish in time, and may still complete.
    Timeout,
    /// The command ran but didn't succeed.
    Failed,
}

impl LoopAutomationErrorCode {
    /// Every code, in the source's declaration order.
    pub const ALL: [Self; 8] = [
        Self::InvalidRequest,
        Self::NotFound,
        Self::NoWindow,
        Self::ExcludedApp,
        Self::FullscreenWindow,
        Self::Unavailable,
        Self::Timeout,
        Self::Failed,
    ];

    /// The raw spelling written in the JSON `code` field.
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::InvalidRequest => "invalidRequest",
            Self::NotFound => "notFound",
            Self::NoWindow => "noWindow",
            Self::ExcludedApp => "excludedApp",
            Self::FullscreenWindow => "fullscreenWindow",
            Self::Unavailable => "unavailable",
            Self::Timeout => "timeout",
            Self::Failed => "failed",
        }
    }

    /// Reads a code from a newer Loop as `failed`, rather than failing to read
    /// the whole response (docs/06 §3.5).
    pub fn from_code(raw: &str) -> Self {
        Self::ALL
            .into_iter()
            .find(|code| code.as_str() == raw)
            .unwrap_or(Self::Failed)
    }

    /// `sysexits.h` codes, so scripts can tell bad usage and Loop being
    /// unavailable or slow apart from a failed command.
    pub const fn exit_code(&self) -> i32 {
        match self {
            Self::InvalidRequest => 64,
            Self::Unavailable => 69,
            Self::Timeout => 75,
            Self::NotFound
            | Self::NoWindow
            | Self::ExcludedApp
            | Self::FullscreenWindow
            | Self::Failed => 1,
        }
    }
}

impl fmt::Display for LoopAutomationErrorCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl Serialize for LoopAutomationErrorCode {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for LoopAutomationErrorCode {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(deserializer)?;
        Ok(Self::from_code(&raw))
    }
}

/// A failure response's error, with every key always present.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoopAutomationError {
    pub code: LoopAutomationErrorCode,
    #[serde(default)]
    pub message: String,
    /// A route to run instead, such as the list of what exists.
    #[serde(default)]
    pub replacement_route: Option<String>,
    /// Routes that do exist. An empty list is written as `null`.
    #[serde(
        default,
        serialize_with = "serialize_available_routes",
        deserialize_with = "deserialize_available_routes"
    )]
    pub available_routes: Option<Vec<String>>,
}

impl LoopAutomationError {
    pub fn new(code: LoopAutomationErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            replacement_route: None,
            available_routes: None,
        }
    }

    /// A malformed request: the code every route, target and option error uses.
    pub fn invalid_request(message: impl Into<String>) -> Self {
        Self::new(LoopAutomationErrorCode::InvalidRequest, message)
    }

    pub fn with_replacement_route(mut self, route: impl Into<String>) -> Self {
        self.replacement_route = Some(route.into());
        self
    }

    pub fn with_available_routes(mut self, routes: Vec<String>) -> Self {
        self.available_routes = if routes.is_empty() {
            None
        } else {
            Some(routes)
        };
        self
    }

    /// The process exit code for this error.
    pub const fn exit_code(&self) -> i32 {
        self.code.exit_code()
    }
}

impl fmt::Display for LoopAutomationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for LoopAutomationError {}

/// An empty list of available routes is written as `null`, like the source does.
fn serialize_available_routes<S: Serializer>(
    routes: &Option<Vec<String>>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    match routes {
        Some(routes) if !routes.is_empty() => routes.serialize(serializer),
        _ => serializer.serialize_none(),
    }
}

fn deserialize_available_routes<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Vec<String>>, D::Error> {
    let routes = Option::<Vec<String>>::deserialize(deserializer)?;
    Ok(routes.filter(|routes| !routes.is_empty()))
}

/// The response envelope. All four keys are always written, with `null` for the
/// payload that isn't there (docs/06 §3.1).
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LoopAutomationResponse {
    pub version: u32,
    pub success: bool,
    pub result: Option<LoopAutomationResult>,
    pub error: Option<LoopAutomationError>,
}

impl LoopAutomationResponse {
    /// The version this shape describes; it is bumped only when the shape
    /// changes in a way that could break scripts.
    pub const VERSION: u32 = 1;

    pub fn success(result: LoopAutomationResult) -> Self {
        Self {
            version: Self::VERSION,
            success: true,
            result: Some(result),
            error: None,
        }
    }

    pub fn error(code: LoopAutomationErrorCode, message: impl Into<String>) -> Self {
        Self::from_error(LoopAutomationError::new(code, message))
    }

    pub fn from_error(error: LoopAutomationError) -> Self {
        Self {
            version: Self::VERSION,
            success: false,
            result: None,
            error: Some(error),
        }
    }

    pub fn is_success(&self) -> bool {
        self.success
    }

    /// The process exit code a CLI should use for this response.
    pub fn exit_code(&self) -> i32 {
        if self.success {
            0
        } else {
            self.error
                .as_ref()
                .map_or(1, |error| error.code.exit_code())
        }
    }
}

/// The raw shape read before the payloads are checked, so that a result kind or
/// error code from a newer Loop reads as `null` / `failed` instead of failing
/// the whole response (docs/06 §3.5).
#[derive(Deserialize)]
struct RawAutomationResponse {
    #[serde(default = "default_version")]
    version: u32,
    #[serde(default)]
    success: bool,
    #[serde(default)]
    result: Option<Value>,
    #[serde(default)]
    error: Option<Value>,
}

fn default_version() -> u32 {
    LoopAutomationResponse::VERSION
}

impl<'de> Deserialize<'de> for LoopAutomationResponse {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = RawAutomationResponse::deserialize(deserializer)?;
        let result = raw
            .result
            .and_then(|value| serde_json::from_value::<LoopAutomationResult>(value).ok());
        let error = raw
            .error
            .and_then(|value| serde_json::from_value::<LoopAutomationError>(value).ok());
        Ok(Self {
            version: raw.version,
            success: raw.success,
            result,
            error,
        })
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    // ----- docs/06 fixtures -------------------------------------------------

    const WINDOW_LIST_JSON: &str = r#"{
      "error" : null,
      "result" : {
        "kind" : "windowList",
        "windows" : [
          {
            "appName" : "Safari",
            "bundleID" : "com.apple.Safari",
            "frame" : { "height" : 900, "width" : 1440, "x" : 0, "y" : 0 },
            "id" : 1234,
            "title" : "Apple – Start"
          },
          {
            "appName" : null,
            "bundleID" : null,
            "frame" : { "height" : 300, "width" : 400, "x" : 100, "y" : 120 },
            "id" : 5678,
            "title" : null
          }
        ]
      },
      "success" : true,
      "version" : 1
    }"#;

    const SCREEN_LIST_JSON: &str = r#"{
      "error" : null,
      "result" : {
        "kind" : "screenList",
        "screens" : [
          {
            "frame" : { "height" : 982, "width" : 1512, "x" : 0, "y" : 0 },
            "id" : 1,
            "isMain" : true,
            "name" : "Built-in Retina Display"
          },
          {
            "frame" : { "height" : 1080, "width" : 1920, "x" : 1512, "y" : 0 },
            "id" : 2,
            "isMain" : false,
            "name" : "DELL U2720Q"
          }
        ]
      },
      "success" : true,
      "version" : 1
    }"#;

    const ACTION_LIST_JSON: &str = r#"{
      "error" : null,
      "result" : {
        "actions" : [
          { "category" : "Halves", "key" : "left-half", "name" : "Left Half" },
          { "category" : "Halves", "key" : "right-half", "name" : "Right Half" },
          { "category" : "Screen Switching", "key" : "next-screen", "name" : "Next Screen" }
        ],
        "kind" : "actionList"
      },
      "success" : true,
      "version" : 1
    }"#;

    const RUN_KEYBIND_JSON: &str = r#"{
      "error" : null,
      "result" : {
        "action" : { "key" : "custom", "name" : "Portrait" },
        "kind" : "run",
        "target" : "keybind:portrait",
        "window" : {
          "appName" : "Safari",
          "bundleID" : "com.apple.Safari",
          "frame" : { "height" : 600, "width" : 740, "x" : 0, "y" : 0 },
          "id" : 1234,
          "title" : "Apple – Start"
        }
      },
      "success" : true,
      "version" : 1
    }"#;

    const RUN_DESKTOP_JSON: &str = r#"{
      "error" : null,
      "result" : {
        "action" : { "key" : "switch-to-next-space", "name" : "Switch to Next Desktop" },
        "kind" : "run",
        "target" : "switch-to-next-space",
        "window" : null
      },
      "success" : true,
      "version" : 1
    }"#;

    const BINDING_LIST_JSON: &str = r#"{
      "error" : null,
      "result" : {
        "bindingKind" : "keybind",
        "bindings" : [
          {
            "action" : { "key" : "maximize", "name" : "Maximize" },
            "id" : "maximize",
            "isActive" : true,
            "kind" : "keybind",
            "linkedTarget" : null,
            "note" : null,
            "target" : "keybind:maximize",
            "trigger" : "Trigger + ↩"
          },
          {
            "action" : { "key" : "cycle", "name" : "Halves" },
            "id" : "halves",
            "isActive" : false,
            "kind" : "keybind",
            "linkedTarget" : null,
            "note" : "No keys",
            "target" : "keybind:halves",
            "trigger" : null
          },
          {
            "action" : { "key" : "custom", "name" : "Portrait" },
            "id" : "portrait",
            "isActive" : true,
            "kind" : "keybind",
            "linkedTarget" : null,
            "note" : null,
            "target" : "keybind:portrait",
            "trigger" : "Trigger + P"
          },
          {
            "action" : null,
            "id" : "link",
            "isActive" : true,
            "kind" : "keybind",
            "linkedTarget" : "gesture:top-half",
            "note" : null,
            "target" : "keybind:link",
            "trigger" : "Trigger + L"
          }
        ],
        "kind" : "bindingList"
      },
      "success" : true,
      "version" : 1
    }"#;

    const RADIAL_MENU_LIST_JSON: &str = r#"{
      "error" : null,
      "result" : {
        "bindingKind" : "radial-menu",
        "bindings" : [
          {
            "action" : { "key" : "maximize", "name" : "Maximize" },
            "id" : "maximize",
            "isActive" : true,
            "kind" : "radial-menu",
            "linkedTarget" : null,
            "note" : null,
            "target" : "radial-menu:maximize",
            "trigger" : "Slot 1"
          },
          {
            "action" : { "key" : "cycle", "name" : "Top Cycle" },
            "id" : "top-cycle",
            "isActive" : true,
            "kind" : "radial-menu",
            "linkedTarget" : null,
            "note" : null,
            "target" : "radial-menu:top-cycle",
            "trigger" : "Center"
          }
        ],
        "kind" : "bindingList"
      },
      "success" : true,
      "version" : 1
    }"#;

    const NOT_FOUND_JSON: &str = r#"{
      "error" : {
        "availableRoutes" : null,
        "code" : "notFound",
        "message" : "Unknown action: sideways",
        "replacementRoute" : "loop://list/actions"
      },
      "result" : null,
      "success" : false,
      "version" : 1
    }"#;

    const INVALID_REQUEST_JSON: &str = r#"{
      "error" : {
        "availableRoutes" : [
          "loop://list/windows",
          "loop://list/screens",
          "loop://list/actions",
          "loop://list/keybinds",
          "loop://list/gestures",
          "loop://list/radial-menu",
          "loop://run/right-half",
          "loop://run/next-screen",
          "loop://run/keybind:<id>",
          "loop://run/radial-menu:<id>"
        ],
        "code" : "invalidRequest",
        "message" : "Unknown command: dance",
        "replacementRoute" : null
      },
      "result" : null,
      "success" : false,
      "version" : 1
    }"#;

    /// Decodes a documented example, serializes it back and checks that the
    /// JSON is unchanged.
    fn round_trip(text: &str) -> LoopAutomationResponse {
        let expected: Value = serde_json::from_str(text).expect("example is valid JSON");
        let response: LoopAutomationResponse = serde_json::from_str(text).expect("example decodes");
        let actual = serde_json::to_value(&response).expect("response serializes");
        assert_eq!(actual, expected);
        response
    }

    fn parse_route(input: &str) -> LoopRoute {
        LoopRoute::parse(input).expect("route parses")
    }

    fn route_error(input: &str) -> LoopAutomationError {
        LoopRoute::parse(input).expect_err("route is rejected")
    }

    // ----- kebab case -------------------------------------------------------

    #[test]
    fn kebab_case_splits_words_like_the_settings_file() {
        assert_eq!(kebab_case("HTTPServer"), "http-server");
        assert_eq!(kebab_case("macOSCenter"), "macos-center");
        assert_eq!(kebab_case("MoveToSpace12"), "move-to-space-12");
        assert_eq!(kebab_case("Top Cycle"), "top-cycle");
        assert_eq!(
            kebab_case("Maximize + macOS Center"),
            "maximize-macos-center"
        );
        assert_eq!(kebab_case("Café Layout"), "cafe-layout");
        assert_eq!(kebab_case("Left 1/3"), "left-1-3");
        assert_eq!(kebab_case("日本語"), "");
        assert_eq!(kebab_case(""), "");
        assert_eq!(kebab_case("ÉCLAIR"), "eclair");
    }

    // ----- kinds and subjects ----------------------------------------------

    #[test]
    fn list_subject_raw_values_and_order() {
        let raw: Vec<&str> = LoopListSubject::ALL.iter().map(|s| s.as_str()).collect();
        assert_eq!(
            raw,
            vec![
                "windows",
                "screens",
                "actions",
                "keybinds",
                "gestures",
                "radial-menu"
            ]
        );
        assert_eq!(
            LoopListSubject::RadialMenu.plural_noun(),
            "radial menu actions"
        );
        assert_eq!(LoopListSubject::Windows.to_string(), "windows");
    }

    #[test]
    fn list_subject_parse_is_lenient_but_from_raw_is_not() {
        assert_eq!(
            LoopListSubject::from_raw("radial-menu"),
            Some(LoopListSubject::RadialMenu)
        );
        assert_eq!(LoopListSubject::from_raw("RADIAL-MENU"), None);
        assert_eq!(
            LoopListSubject::parse("RADIAL-MENU").expect("routes lowercase the token"),
            LoopListSubject::RadialMenu
        );
        let error = LoopListSubject::parse("everything").expect_err("unknown subject");
        assert_eq!(error.code, LoopAutomationErrorCode::InvalidRequest);
        assert_eq!(error.message, "Unknown list type: everything");
    }

    #[test]
    fn binding_kind_raw_values_and_nouns() {
        let raw: Vec<&str> = LoopBindingKind::ALL.iter().map(|k| k.as_str()).collect();
        assert_eq!(raw, vec!["keybind", "gesture", "radial-menu"]);
        assert_eq!(LoopBindingKind::RadialMenu.noun(), "radial menu action");
        assert_eq!(
            LoopBindingKind::Keybind.list_subject(),
            LoopListSubject::Keybinds
        );
        assert_eq!(
            LoopBindingKind::Gesture.list_subject(),
            LoopListSubject::Gestures
        );
        assert_eq!(
            LoopBindingKind::RadialMenu.list_subject(),
            LoopListSubject::RadialMenu
        );
        assert_eq!(
            LoopBindingKind::parse("Radial-Menu").expect("lowercased"),
            LoopBindingKind::RadialMenu
        );
        assert!(LoopBindingKind::from_raw("Radial-Menu").is_none());
        assert!(LoopBindingKind::parse("menu").is_err());
    }

    #[test]
    fn binding_kind_serde_uses_raw_spellings() {
        assert_eq!(
            serde_json::to_value(LoopBindingKind::Keybind).unwrap(),
            json!("keybind")
        );
        assert_eq!(
            serde_json::to_value(LoopBindingKind::Gesture).unwrap(),
            json!("gesture")
        );
        assert_eq!(
            serde_json::to_value(LoopBindingKind::RadialMenu).unwrap(),
            json!("radial-menu")
        );
        let decoded: LoopBindingKind = serde_json::from_str("\"radial-menu\"").unwrap();
        assert_eq!(decoded, LoopBindingKind::RadialMenu);
    }

    // ----- targets ---------------------------------------------------------

    #[test]
    fn target_parses_like_settings_file_actions() {
        assert_eq!(
            LoopTarget::parse("left-half"),
            Ok(LoopTarget::Action("left-half".to_string()))
        );
        assert_eq!(
            LoopTarget::parse("keybind:portrait"),
            Ok(LoopTarget::Binding {
                kind: LoopBindingKind::Keybind,
                id: "portrait".to_string(),
            })
        );
        assert_eq!(
            LoopTarget::parse("Radial-Menu:top-cycle"),
            Ok(LoopTarget::Binding {
                kind: LoopBindingKind::RadialMenu,
                id: "top-cycle".to_string(),
            })
        );
        assert_eq!(
            LoopTarget::parse("  gesture:left-half  ")
                .expect("trimmed")
                .display_string(),
            "gesture:left-half"
        );
        assert_eq!(
            LoopTarget::parse("keybind:left 1/3").expect("inner spaces stay"),
            LoopTarget::Binding {
                kind: LoopBindingKind::Keybind,
                id: "left 1/3".to_string(),
            }
        );

        for bad in ["menu:top-cycle", "keybind:", " ", "", "keybind"] {
            let result = LoopTarget::parse(bad);
            if bad == "keybind" {
                // Without a `:` the whole string is an action key, exactly like the source.
                assert_eq!(result, Ok(LoopTarget::Action("keybind".to_string())));
                continue;
            }
            let error = result.expect_err("target is rejected");
            assert_eq!(error.code, LoopAutomationErrorCode::InvalidRequest);
        }
    }

    #[test]
    fn target_round_trips_through_its_string_form() {
        for target in [
            LoopTarget::Action("right-half".to_string()),
            LoopTarget::Binding {
                kind: LoopBindingKind::Keybind,
                id: "portrait".to_string(),
            },
            LoopTarget::Binding {
                kind: LoopBindingKind::Gesture,
                id: "top-half".to_string(),
            },
        ] {
            let encoded = serde_json::to_value(&target).unwrap();
            assert_eq!(encoded, json!(target.display_string()));
            let decoded: LoopTarget = serde_json::from_value(encoded).unwrap();
            assert_eq!(decoded, target);
            assert_eq!(target.to_string(), target.display_string());
            assert_eq!(
                target.display_string().parse::<LoopTarget>().unwrap(),
                target
            );
        }
    }

    // ----- target options --------------------------------------------------

    #[test]
    fn options_query_round_trip() {
        let cases = [
            LoopTargetOptions::default(),
            LoopTargetOptions {
                window_id: Some(12),
                ..LoopTargetOptions::default()
            },
            LoopTargetOptions {
                bundle_id: Some("com.apple.Safari".to_string()),
                screen_id: Some(3),
                ..LoopTargetOptions::default()
            },
            LoopTargetOptions {
                window_id: Some(12),
                screen_id: Some(3),
                ..LoopTargetOptions::default()
            },
        ];

        for options in cases {
            let query = options.query_string();
            let parsed = LoopTargetOptions::parse_query(query.as_deref().unwrap_or(""))
                .expect("options survive the trip");
            assert_eq!(parsed, options);
        }

        assert!(LoopTargetOptions::default().is_empty());
        assert_eq!(LoopTargetOptions::default().query_string(), None);
    }

    #[test]
    fn options_query_items_use_the_documented_order() {
        let options = LoopTargetOptions {
            window_id: Some(1),
            bundle_id: None,
            screen_id: Some(2),
        };
        assert_eq!(
            options.query_string().as_deref(),
            Some("windowID=1&screenID=2")
        );

        let options = LoopTargetOptions {
            window_id: None,
            bundle_id: Some("My App".to_string()),
            screen_id: None,
        };
        assert_eq!(options.query_string().as_deref(), Some("bundleID=My%20App"));
        assert_eq!(
            LoopTargetOptions::parse_query("bundleID=My%20App").unwrap(),
            options
        );
    }

    #[test]
    fn options_reject_unknown_parameters() {
        let error = LoopTargetOptions::parse_query("window=12").expect_err("unknown parameter");
        assert_eq!(error.code, LoopAutomationErrorCode::InvalidRequest);
        assert_eq!(error.message, "Unknown parameter: window");
    }

    #[test]
    fn options_reject_malformed_ids_with_a_replacement_route() {
        let error = LoopTargetOptions::parse_query("windowID=abc").expect_err("bad window id");
        assert_eq!(error.code, LoopAutomationErrorCode::InvalidRequest);
        assert_eq!(error.message, "Invalid window ID: abc");
        assert_eq!(
            error.replacement_route.as_deref(),
            Some("loop://list/windows")
        );

        let error = LoopTargetOptions::parse_query("screenID=main").expect_err("bad screen id");
        assert_eq!(error.code, LoopAutomationErrorCode::InvalidRequest);
        assert_eq!(error.message, "Invalid screen ID: main");
        assert_eq!(
            error.replacement_route.as_deref(),
            Some("loop://list/screens")
        );
    }

    #[test]
    fn options_reject_conflicting_and_empty_bundle_ids() {
        let error = LoopTargetOptions::parse_query("windowID=1&bundleID=com.apple.Safari")
            .expect_err("windowID and bundleID conflict");
        assert_eq!(error.code, LoopAutomationErrorCode::InvalidRequest);
        assert_eq!(
            error.message,
            "windowID and bundleID can’t be used together"
        );

        // The conflict is reported before the empty app.
        let error = LoopTargetOptions::parse_query("windowID=1&bundleID=")
            .expect_err("conflict wins over empty bundle");
        assert_eq!(
            error.message,
            "windowID and bundleID can’t be used together"
        );

        for query in ["bundleID", "bundleID=", "bundleID=%20"] {
            let error = LoopTargetOptions::parse_query(query).expect_err("empty bundle id");
            assert_eq!(error.code, LoopAutomationErrorCode::InvalidRequest);
            assert_eq!(error.message, "Empty bundle ID", "query: {query}");
        }

        let options = LoopTargetOptions {
            window_id: Some(1),
            bundle_id: Some("com.apple.Safari".to_string()),
            screen_id: None,
        };
        assert_eq!(
            options
                .validate()
                .expect_err("validate catches the conflict")
                .message,
            "windowID and bundleID can’t be used together"
        );
    }

    #[test]
    fn options_ignore_parameter_name_case_and_later_duplicates() {
        assert_eq!(
            LoopTargetOptions::parse_query("BUNDLEID=com.apple.Safari")
                .unwrap()
                .bundle_id,
            Some("com.apple.Safari".to_string())
        );
        assert_eq!(
            LoopTargetOptions::parse_query("windowID=7&windowID=8")
                .unwrap()
                .window_id,
            Some(7)
        );
        assert_eq!(
            LoopTargetOptions::parse_query("?windowID=7")
                .unwrap()
                .window_id,
            Some(7)
        );
    }

    // ----- routes ----------------------------------------------------------

    #[test]
    fn route_parse_accepts_urls_and_bare_paths() {
        assert_eq!(
            parse_route("loop://list/keybinds"),
            LoopRoute::List(LoopListSubject::Keybinds)
        );
        assert_eq!(
            parse_route("loop://list/radial-menu"),
            LoopRoute::List(LoopListSubject::RadialMenu)
        );
        assert_eq!(
            parse_route("LOOP://LIST/Screens"),
            LoopRoute::List(LoopListSubject::Screens)
        );
        assert_eq!(
            parse_route("list/windows"),
            LoopRoute::List(LoopListSubject::Windows)
        );
        assert_eq!(
            parse_route("loop://run/right-half"),
            LoopRoute::Run(LoopTarget::Action("right-half".to_string()))
        );
        assert_eq!(
            parse_route("loop://run/keybind:left%201%2F3"),
            LoopRoute::Run(LoopTarget::Binding {
                kind: LoopBindingKind::Keybind,
                id: "left 1/3".to_string(),
            })
        );
        assert_eq!(
            "loop://list/keybinds".parse::<LoopRoute>().unwrap(),
            LoopRoute::List(LoopListSubject::Keybinds)
        );
    }

    #[test]
    fn route_parse_reads_the_query_into_options() {
        let (route, options) =
            LoopRoute::parse_with_options("loop://run/keybind:portrait?windowID=7")
                .expect("documented request");
        assert_eq!(
            route,
            LoopRoute::Run(LoopTarget::Binding {
                kind: LoopBindingKind::Keybind,
                id: "portrait".to_string(),
            })
        );
        assert_eq!(options.window_id, Some(7));
        assert_eq!(options.bundle_id, None);
        assert_eq!(options.screen_id, None);

        let (route, options) =
            LoopRoute::parse_with_options("loop://run/keybind:portrait?windowID=12&screenID=3")
                .expect("documented request");
        assert_eq!(
            route,
            LoopRoute::Run(LoopTarget::Binding {
                kind: LoopBindingKind::Keybind,
                id: "portrait".to_string(),
            })
        );
        assert_eq!(options.window_id, Some(12));
        assert_eq!(options.screen_id, Some(3));

        let (route, options) =
            LoopRoute::parse_with_options("loop://list/windows").expect("list without options");
        assert_eq!(route, LoopRoute::List(LoopListSubject::Windows));
        assert!(options.is_empty());

        let (_, options) = LoopRoute::parse_with_options(
            "loop://run/radial-menu:top-cycle?bundleID=com.apple.Safari",
        )
        .expect("bundleID request");
        assert_eq!(options.bundle_id, Some("com.apple.Safari".to_string()));
    }

    #[test]
    fn route_display_string_is_readable_and_unencoded() {
        assert_eq!(
            LoopRoute::List(LoopListSubject::RadialMenu).display_string(),
            "loop://list/radial-menu"
        );
        assert_eq!(
            LoopRoute::Run(LoopTarget::Binding {
                kind: LoopBindingKind::Keybind,
                id: "portrait".to_string(),
            })
            .display_string(),
            "loop://run/keybind:portrait"
        );
        assert_eq!(
            LoopRoute::Run(LoopTarget::Action("maximize".to_string())).display_string(),
            "loop://run/maximize"
        );
        assert_eq!(
            LoopRoute::Run(LoopTarget::Action("maximize".to_string())).to_string(),
            "loop://run/maximize"
        );
        assert_eq!(
            parse_route(
                &LoopRoute::Run(LoopTarget::Binding {
                    kind: LoopBindingKind::Keybind,
                    id: "portrait".to_string(),
                })
                .display_string()
            ),
            LoopRoute::Run(LoopTarget::Binding {
                kind: LoopBindingKind::Keybind,
                id: "portrait".to_string(),
            })
        );
    }

    #[test]
    fn route_url_builds_the_documented_requests() {
        let none = LoopTargetOptions::default();

        assert_eq!(
            LoopRoute::List(LoopListSubject::Windows)
                .url(&none)
                .unwrap(),
            "loop://list/windows"
        );
        assert_eq!(
            LoopRoute::List(LoopListSubject::RadialMenu)
                .url(&none)
                .unwrap(),
            "loop://list/radial-menu"
        );

        let maximize = LoopRoute::Run(LoopTarget::Action("maximize".to_string()));
        assert_eq!(
            maximize
                .url(&LoopTargetOptions {
                    window_id: Some(1234),
                    ..LoopTargetOptions::default()
                })
                .unwrap(),
            "loop://run/maximize?windowID=1234"
        );
        assert_eq!(
            maximize
                .url(&LoopTargetOptions {
                    bundle_id: Some("com.apple.Safari".to_string()),
                    ..LoopTargetOptions::default()
                })
                .unwrap(),
            "loop://run/maximize?bundleID=com.apple.Safari"
        );
        assert_eq!(
            maximize
                .url(&LoopTargetOptions {
                    window_id: Some(1),
                    screen_id: Some(2),
                    ..LoopTargetOptions::default()
                })
                .unwrap(),
            "loop://run/maximize?windowID=1&screenID=2"
        );

        assert_eq!(
            LoopRoute::Run(LoopTarget::Action("left-half".to_string()))
                .url(&LoopTargetOptions {
                    screen_id: Some(2),
                    ..LoopTargetOptions::default()
                })
                .unwrap(),
            "loop://run/left-half?screenID=2"
        );

        assert_eq!(
            LoopRoute::Run(LoopTarget::Binding {
                kind: LoopBindingKind::Keybind,
                id: "portrait".to_string(),
            })
            .url(&LoopTargetOptions {
                window_id: Some(7),
                ..LoopTargetOptions::default()
            })
            .unwrap(),
            "loop://run/keybind:portrait?windowID=7"
        );

        assert_eq!(
            LoopRoute::Run(LoopTarget::Binding {
                kind: LoopBindingKind::Keybind,
                id: "left 1/3".to_string(),
            })
            .url(&none)
            .unwrap(),
            "loop://run/keybind:left%201%2F3"
        );

        assert_eq!(
            LoopRoute::Run(LoopTarget::Binding {
                kind: LoopBindingKind::RadialMenu,
                id: "top-cycle".to_string(),
            })
            .url(&LoopTargetOptions {
                bundle_id: Some("com.apple.Safari".to_string()),
                ..LoopTargetOptions::default()
            })
            .unwrap(),
            "loop://run/radial-menu:top-cycle?bundleID=com.apple.Safari"
        );
    }

    #[test]
    fn route_urls_round_trip_through_parse() {
        let routes = [
            (
                LoopRoute::List(LoopListSubject::RadialMenu),
                LoopTargetOptions::default(),
            ),
            (
                LoopRoute::Run(LoopTarget::Action("next-screen".to_string())),
                LoopTargetOptions {
                    window_id: Some(12),
                    bundle_id: None,
                    screen_id: None,
                },
            ),
            (
                LoopRoute::Run(LoopTarget::Binding {
                    kind: LoopBindingKind::Keybind,
                    id: "left 1/3".to_string(),
                }),
                LoopTargetOptions {
                    window_id: Some(12),
                    screen_id: Some(3),
                    bundle_id: None,
                },
            ),
            (
                LoopRoute::Run(LoopTarget::Binding {
                    kind: LoopBindingKind::Gesture,
                    id: "top-half".to_string(),
                }),
                LoopTargetOptions {
                    window_id: None,
                    bundle_id: Some("com.apple.Safari".to_string()),
                    screen_id: None,
                },
            ),
        ];

        for (route, options) in routes {
            let url = route.url(&options).expect("url builds");
            let (parsed, parsed_options) =
                LoopRoute::parse_with_options(&url).expect("url parses back");
            assert_eq!(parsed, route, "url: {url}");
            assert_eq!(parsed_options, options, "url: {url}");
        }
    }

    #[test]
    fn route_url_rejects_options_on_list_routes() {
        let error = LoopRoute::List(LoopListSubject::Windows)
            .url(&LoopTargetOptions {
                screen_id: Some(1),
                ..LoopTargetOptions::default()
            })
            .expect_err("list takes no options");
        assert_eq!(error.code, LoopAutomationErrorCode::InvalidRequest);
        assert_eq!(
            error.message,
            "list doesn’t take windowID, bundleID or screenID"
        );
    }

    #[test]
    fn route_parse_errors_say_why() {
        let cases: [(&str, &str); 8] = [
            ("https://run/maximize", "URLs must start with loop://"),
            ("loop://run/maximize?window=12", "Unknown parameter: window"),
            ("loop://run/maximize?windowID=abc", "Invalid window ID: abc"),
            ("loop://run/maximize?bundleID", "Empty bundle ID"),
            (
                "loop://run/maximize?windowID=1&bundleID=com.apple.Safari",
                "windowID and bundleID can’t be used together",
            ),
            (
                "loop://list/windows?screenID=1",
                "list doesn’t take windowID, bundleID or screenID",
            ),
            ("loop://list/everything", "Unknown list type: everything"),
            ("loop://run", "No action given"),
        ];

        for (input, message) in cases {
            let error = route_error(input);
            assert_eq!(
                error.code,
                LoopAutomationErrorCode::InvalidRequest,
                "{input}"
            );
            assert_eq!(error.message, message, "{input}");
        }
    }

    #[test]
    fn route_parse_errors_offer_what_exists() {
        let error = route_error("loop://dance/now");
        assert_eq!(error.message, "Unknown command: dance");
        let available = error.available_routes.clone().expect("available routes");
        assert_eq!(available.len(), 10);
        assert_eq!(
            available,
            vec![
                "loop://list/windows",
                "loop://list/screens",
                "loop://list/actions",
                "loop://list/keybinds",
                "loop://list/gestures",
                "loop://list/radial-menu",
                "loop://run/right-half",
                "loop://run/next-screen",
                "loop://run/keybind:<id>",
                "loop://run/radial-menu:<id>",
            ]
        );

        let error = route_error("loop://");
        assert_eq!(error.message, "No command given");
        assert_eq!(error.available_routes.map(|routes| routes.len()), Some(10));

        let error = route_error("loop://list");
        assert_eq!(error.message, "No list type given");
        assert_eq!(error.available_routes, Some(list_route_strings()));

        let error = route_error("loop://list/x/y");
        assert_eq!(error.message, "Unknown list type: x/y");
        assert_eq!(error.available_routes, Some(list_route_strings()));

        let error = route_error("loop://run/menu:top-cycle");
        assert_eq!(error.message, "Invalid action: menu:top-cycle");
        assert_eq!(error.available_routes, Some(run_route_strings()));

        let error = route_error("loop://run/keybind:");
        assert_eq!(error.message, "Invalid action: keybind:");

        let error = route_error("https://run/maximize");
        assert_eq!(error.available_routes, None);
        assert_eq!(error.replacement_route, None);
    }

    // ----- legacy routes ---------------------------------------------------

    #[test]
    fn legacy_routes_map_onto_current_routes() {
        let cases = [
            ("loop://direction/right", "right-half"),
            ("loop://direction/LeftHalf", "left-half"),
            ("loop://direction/maximize", "maximize"),
            ("loop://direction/top", "top-half"),
            ("loop://screen/next", "next-screen"),
            ("loop://screen/previous", "previous-screen"),
        ];

        for (input, key) in cases {
            assert_eq!(
                parse_route(input),
                LoopRoute::Run(LoopTarget::Action(key.to_string())),
                "{input}"
            );
        }

        assert_eq!(
            parse_route("loop://list/all"),
            LoopRoute::List(LoopListSubject::Actions)
        );
    }

    #[test]
    fn unknown_legacy_routes_are_rejected() {
        for input in [
            "loop://direction/sideways",
            "loop://screen/sideways",
            "loop://direction/customLayout",
            "loop://action/Portrait",
            "loop://keybind/Portrait",
        ] {
            let error = route_error(input);
            assert_eq!(
                error.code,
                LoopAutomationErrorCode::InvalidRequest,
                "{input}"
            );
            assert!(error.message.starts_with("Unknown command: "), "{input}");
        }
    }

    #[test]
    fn legacy_named_actions_are_parsed_separately() {
        assert_eq!(
            parse_legacy_named_action("loop://action/Portrait"),
            Some(("Portrait".to_string(), LegacyNameScope::CustomOrBuiltIn))
        );
        assert_eq!(
            parse_legacy_named_action("loop://keybind/Portrait"),
            Some(("Portrait".to_string(), LegacyNameScope::Keybinds))
        );
        assert_eq!(
            parse_legacy_named_action("loop://direction/customLayout"),
            Some(("customLayout".to_string(), LegacyNameScope::CustomOrBuiltIn))
        );
        assert_eq!(
            parse_legacy_named_action("loop://direction/stashThing"),
            Some(("stashThing".to_string(), LegacyNameScope::CustomOrBuiltIn))
        );
        assert_eq!(parse_legacy_named_action("loop://direction/right"), None);
        assert_eq!(parse_legacy_named_action("loop://list/windows"), None);
    }

    // ----- CLI invocations -------------------------------------------------

    #[test]
    fn command_line_invocation_quotes_targets() {
        assert_eq!(
            LoopRoute::List(LoopListSubject::RadialMenu).command_line_invocation("loop"),
            "loop list radial-menu"
        );
        assert_eq!(
            LoopRoute::Run(LoopTarget::Binding {
                kind: LoopBindingKind::Keybind,
                id: "portrait".to_string(),
            })
            .command_line_invocation("loop"),
            "loop run keybind:portrait"
        );
        assert_eq!(
            LoopRoute::Run(LoopTarget::Binding {
                kind: LoopBindingKind::Keybind,
                id: "my layout".to_string(),
            })
            .command_line_invocation("loop"),
            "loop run 'keybind:my layout'"
        );
        assert_eq!(
            LoopRoute::Run(LoopTarget::Binding {
                kind: LoopBindingKind::Keybind,
                id: "it's".to_string(),
            })
            .command_line_invocation("loop"),
            r"loop run 'keybind:it'\''s'"
        );
    }

    // ----- response models -------------------------------------------------

    #[test]
    fn window_list_example_round_trips() {
        let response = round_trip(WINDOW_LIST_JSON);
        assert!(response.success);
        assert_eq!(response.version, 1);
        assert_eq!(response.exit_code(), 0);
        let Some(LoopAutomationResult::WindowList { windows }) = &response.result else {
            panic!("expected a window list");
        };
        assert_eq!(windows.len(), 2);
        assert_eq!(windows[0].id, 1234);
        assert_eq!(windows[0].bundle_id.as_deref(), Some("com.apple.Safari"));
        assert_eq!(windows[0].frame.width, 1440.0);
        assert_eq!(windows[1].bundle_id, None);
        assert_eq!(windows[1].title, None);
        assert_eq!(windows[1].frame.x, 100.0);
    }

    #[test]
    fn screen_list_example_round_trips() {
        let response = round_trip(SCREEN_LIST_JSON);
        let Some(LoopAutomationResult::ScreenList { screens }) = &response.result else {
            panic!("expected a screen list");
        };
        assert_eq!(screens.len(), 2);
        assert!(screens[0].is_main);
        assert_eq!(screens[1].name, "DELL U2720Q");
        assert_eq!(screens[1].frame.y, 0.0);
    }

    #[test]
    fn action_list_example_round_trips() {
        let response = round_trip(ACTION_LIST_JSON);
        let Some(LoopAutomationResult::ActionList { actions }) = &response.result else {
            panic!("expected an action list");
        };
        assert_eq!(actions.len(), 3);
        assert_eq!(actions[0].key, "left-half");
        assert_eq!(actions[2].category, "Screen Switching");
    }

    #[test]
    fn run_examples_round_trip() {
        let response = round_trip(RUN_KEYBIND_JSON);
        let Some(LoopAutomationResult::Run {
            target,
            action,
            window,
        }) = &response.result
        else {
            panic!("expected a run result");
        };
        assert_eq!(target, "keybind:portrait");
        assert_eq!(action.key, "custom");
        assert_eq!(window.as_ref().map(|window| window.id), Some(1234));

        let response = round_trip(RUN_DESKTOP_JSON);
        let Some(LoopAutomationResult::Run {
            target,
            action,
            window,
        }) = &response.result
        else {
            panic!("expected a run result");
        };
        assert_eq!(target, "switch-to-next-space");
        assert_eq!(action.name, "Switch to Next Desktop");
        assert!(window.is_none());
    }

    #[test]
    fn binding_list_examples_round_trip() {
        let response = round_trip(BINDING_LIST_JSON);
        let Some(LoopAutomationResult::BindingList {
            binding_kind,
            bindings,
        }) = &response.result
        else {
            panic!("expected a binding list");
        };
        assert_eq!(*binding_kind, LoopBindingKind::Keybind);
        assert_eq!(bindings.len(), 4);
        assert_eq!(bindings[1].note.as_deref(), Some("No keys"));
        assert_eq!(bindings[2].id.as_deref(), Some("portrait"));
        assert!(bindings[3].action.is_none());
        assert_eq!(
            bindings[3].linked_target.as_deref(),
            Some("gesture:top-half")
        );
        assert!(bindings[0].is_active);

        let response = round_trip(RADIAL_MENU_LIST_JSON);
        let Some(LoopAutomationResult::BindingList {
            binding_kind,
            bindings,
        }) = &response.result
        else {
            panic!("expected a binding list");
        };
        assert_eq!(*binding_kind, LoopBindingKind::RadialMenu);
        assert_eq!(bindings[1].trigger.as_deref(), Some("Center"));
    }

    #[test]
    fn gesture_rows_write_every_key() {
        let row = r#"{
          "action" : null,
          "id" : null,
          "isActive" : true,
          "kind" : "gesture",
          "linkedTarget" : null,
          "note" : "Can’t be run",
          "target" : null,
          "trigger" : "2-finger Radial Menu, Title bar"
        }"#;
        let expected: Value = serde_json::from_str(row).unwrap();
        let summary: LoopBindingSummary = serde_json::from_str(row).unwrap();
        assert_eq!(serde_json::to_value(&summary).unwrap(), expected);
        assert_eq!(summary.kind, LoopBindingKind::Gesture);
        assert!(summary.id.is_none());
        assert_eq!(summary.note.as_deref(), Some("Can’t be run"));
    }

    #[test]
    fn error_examples_round_trip() {
        let response = round_trip(NOT_FOUND_JSON);
        assert!(!response.success);
        assert!(response.result.is_none());
        let error = response.error.as_ref().expect("error");
        assert_eq!(error.code, LoopAutomationErrorCode::NotFound);
        assert_eq!(error.message, "Unknown action: sideways");
        assert_eq!(
            error.replacement_route.as_deref(),
            Some("loop://list/actions")
        );
        assert_eq!(error.available_routes, None);
        assert_eq!(response.exit_code(), 1);

        let response = round_trip(INVALID_REQUEST_JSON);
        let error = response.error.as_ref().expect("error");
        assert_eq!(error.code, LoopAutomationErrorCode::InvalidRequest);
        assert_eq!(error.exit_code(), 64);
        let available = error.available_routes.as_ref().expect("available routes");
        assert_eq!(available.len(), 10);
        assert_eq!(available[0], "loop://list/windows");
        assert_eq!(available[9], "loop://run/radial-menu:<id>");
    }

    #[test]
    fn window_summary_keeps_nulls() {
        let summary = LoopWindowSummary {
            id: 7,
            bundle_id: None,
            app_name: None,
            title: None,
            frame: LoopRect::default(),
        };
        assert_eq!(
            serde_json::to_value(&summary).unwrap(),
            json!({
                "id": 7,
                "bundleID": null,
                "appName": null,
                "title": null,
                "frame": {"x": 0, "y": 0, "width": 0, "height": 0}
            })
        );
    }

    #[test]
    fn binding_summary_keeps_nulls() {
        let summary = LoopBindingSummary {
            kind: LoopBindingKind::Keybind,
            id: None,
            target: None,
            action: None,
            linked_target: None,
            trigger: None,
            is_active: false,
            note: None,
        };
        assert_eq!(
            serde_json::to_value(&summary).unwrap(),
            json!({
                "kind": "keybind",
                "id": null,
                "target": null,
                "action": null,
                "linkedTarget": null,
                "trigger": null,
                "isActive": false,
                "note": null
            })
        );
    }

    #[test]
    fn rect_writes_whole_coordinates_as_integers() {
        assert_eq!(
            serde_json::to_value(LoopRect {
                x: 0.0,
                y: 120.0,
                width: 1440.0,
                height: 900.0
            })
            .unwrap(),
            json!({"x": 0, "y": 120, "width": 1440, "height": 900})
        );
        assert_eq!(
            serde_json::to_value(LoopRect {
                x: 0.5,
                y: -1.25,
                width: 1512.0,
                height: 0.0
            })
            .unwrap(),
            json!({"x": 0.5, "y": -1.25, "width": 1512, "height": 0})
        );
    }

    #[test]
    fn result_kind_tags_match_the_documented_strings() {
        assert_eq!(
            serde_json::to_value(LoopAutomationResult::WindowList { windows: vec![] }).unwrap(),
            json!({"kind": "windowList", "windows": []})
        );
        assert_eq!(
            serde_json::to_value(LoopAutomationResult::ScreenList { screens: vec![] }).unwrap(),
            json!({"kind": "screenList", "screens": []})
        );
        assert_eq!(
            serde_json::to_value(LoopAutomationResult::ActionList { actions: vec![] }).unwrap(),
            json!({"kind": "actionList", "actions": []})
        );
        assert_eq!(
            serde_json::to_value(LoopAutomationResult::BindingList {
                binding_kind: LoopBindingKind::Gesture,
                bindings: vec![],
            })
            .unwrap(),
            json!({"kind": "bindingList", "bindingKind": "gesture", "bindings": []})
        );
        let run = LoopAutomationResult::Run {
            target: "maximize".to_string(),
            action: LoopBoundAction {
                key: "maximize".to_string(),
                name: "Maximize".to_string(),
            },
            window: None,
        };
        assert_eq!(
            serde_json::to_value(&run).unwrap(),
            json!({
                "kind": "run",
                "target": "maximize",
                "action": {"key": "maximize", "name": "Maximize"},
                "window": null
            })
        );
        assert_eq!(run.kind(), "run");
    }

    #[test]
    fn error_codes_use_sysexits_exit_codes() {
        assert_eq!(LoopAutomationErrorCode::InvalidRequest.exit_code(), 64);
        assert_eq!(LoopAutomationErrorCode::Unavailable.exit_code(), 69);
        assert_eq!(LoopAutomationErrorCode::Timeout.exit_code(), 75);
        for code in [
            LoopAutomationErrorCode::NotFound,
            LoopAutomationErrorCode::NoWindow,
            LoopAutomationErrorCode::ExcludedApp,
            LoopAutomationErrorCode::FullscreenWindow,
            LoopAutomationErrorCode::Failed,
        ] {
            assert_eq!(code.exit_code(), 1, "{code}");
        }

        let raw: Vec<String> = LoopAutomationErrorCode::ALL
            .iter()
            .map(|code| {
                serde_json::to_value(code)
                    .unwrap()
                    .as_str()
                    .unwrap()
                    .to_string()
            })
            .collect();
        assert_eq!(
            raw,
            vec![
                "invalidRequest",
                "notFound",
                "noWindow",
                "excludedApp",
                "fullscreenWindow",
                "unavailable",
                "timeout",
                "failed",
            ]
        );
    }

    #[test]
    fn success_responses_carry_only_a_result() {
        let response = LoopAutomationResponse::success(LoopAutomationResult::Run {
            target: "keybind:portrait".to_string(),
            action: LoopBoundAction {
                key: "custom".to_string(),
                name: "Portrait".to_string(),
            },
            window: None,
        });
        assert!(response.is_success());
        assert_eq!(response.exit_code(), 0);
        assert_eq!(
            serde_json::to_value(&response).unwrap(),
            json!({
                "version": 1,
                "success": true,
                "result": {
                    "kind": "run",
                    "target": "keybind:portrait",
                    "action": {"key": "custom", "name": "Portrait"},
                    "window": null
                },
                "error": null
            })
        );
    }

    #[test]
    fn error_responses_carry_only_an_error() {
        let response = LoopAutomationResponse::error(
            LoopAutomationErrorCode::NotFound,
            "Unknown action: sideways",
        );
        assert!(!response.is_success());
        assert_eq!(response.exit_code(), 1);
        assert_eq!(
            serde_json::to_value(&response).unwrap(),
            json!({
                "version": 1,
                "success": false,
                "result": null,
                "error": {
                    "code": "notFound",
                    "message": "Unknown action: sideways",
                    "replacementRoute": null,
                    "availableRoutes": null
                }
            })
        );

        let response = LoopAutomationResponse::from_error(
            LoopAutomationError::invalid_request("Unknown command: dance")
                .with_available_routes(list_route_strings()),
        );
        assert_eq!(response.exit_code(), 64);
        let value = serde_json::to_value(&response).unwrap();
        assert_eq!(
            value["error"]["availableRoutes"][0],
            json!("loop://list/windows")
        );
        assert_eq!(value["result"], Value::Null);

        // An empty list of routes is written as `null`, like the source does.
        let error = LoopAutomationError::new(LoopAutomationErrorCode::Failed, "Nope")
            .with_available_routes(vec![]);
        assert_eq!(error.available_routes, None);
    }

    #[test]
    fn newer_responses_still_decode() {
        let unknown_code = r#"{ "version" : 1, "success" : false, "result" : null, "error" : { "code" : "somethingNew", "message" : "Nope" } }"#;
        let response: LoopAutomationResponse = serde_json::from_str(unknown_code).unwrap();
        assert!(!response.success);
        assert_eq!(
            response.error.as_ref().map(|error| error.code),
            Some(LoopAutomationErrorCode::Failed)
        );

        let unknown_kind = r#"{ "version" : 1, "success" : true, "result" : { "kind" : "somethingNew" }, "error" : null }"#;
        let response: LoopAutomationResponse = serde_json::from_str(unknown_kind).unwrap();
        assert!(response.success);
        assert!(response.result.is_none());
        assert!(response.error.is_none());
    }

    #[test]
    fn missing_keys_decode_as_nil() {
        let json = r#"{ "version" : 1, "success" : false, "error" : { "code" : "failed", "message" : "Nope" } }"#;
        let response: LoopAutomationResponse = serde_json::from_str(json).unwrap();
        assert!(response.result.is_none());
        let error = response.error.expect("error");
        assert_eq!(error.code, LoopAutomationErrorCode::Failed);
        assert_eq!(error.replacement_route, None);
        assert_eq!(error.available_routes, None);

        let json = r#"{ "success" : true, "result" : null }"#;
        let response: LoopAutomationResponse = serde_json::from_str(json).unwrap();
        assert_eq!(response.version, 1);
        assert!(response.result.is_none());
    }
}
