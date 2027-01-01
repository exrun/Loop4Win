//! Precision Touchpad Raw Input decoding (`docs/05` §5.11, `docs/07` M6-1).
//!
//! `loop_win::raw_input` delivers the raw HID input reports of a touchpad plus
//! its HID report descriptor. This module turns them into [`TouchFrame`]s for
//! [`crate::daemon::gestures`]:
//!
//! * [`TouchpadDecoder::parse`] walks the HID report descriptor and records the
//!   bit offset and size of every input field inside the Touch Pad application
//!   collection (`Usage Page 0x0D`, `Usage 0x05`);
//! * [`TouchpadDecoder::decode`] reads `Contact Count` (`0x0D/0x54`),
//!   `Contact Identifier` (`0x0D/0x51`), `Tip Switch` (`0x0D/0x42`), `X`
//!   (`0x01/0x30`) and `Y` (`0x01/0x31`) and scales the logical positions onto
//!   a nominal pad extent in millimetres, the unit the `docs/05` §5.4
//!   thresholds use;
//! * [`Touchpad`] is the daemon-facing handle: it spawns the raw input thread
//!   and sends every decoded frame as [`DaemonMsg::Gesture`].

use std::collections::HashMap;
use std::fmt;
use std::sync::mpsc::Sender;

use loop_core::bindings::GestureBinding;
use loop_win::raw_input::{RawInputReport, RawInputTouchpad};

use crate::daemon::DaemonMsg;
use crate::daemon::gestures::TouchFrame;
use crate::daemon::gestures::TouchPoint;

/// HID usage page of digitizers.
pub const DIGITIZER_PAGE: u16 = 0x0D;
/// HID usage page of generic desktop controls (`X` / `Y`).
pub const GENERIC_DESKTOP_PAGE: u16 = 0x01;
/// `Usage (Touch Pad)` inside [`DIGITIZER_PAGE`].
pub const USAGE_TOUCHPAD: u16 = 0x05;
/// `Usage (Contact Count)`.
pub const USAGE_CONTACT_COUNT: u16 = 0x54;
/// `Usage (Contact Identifier)`.
pub const USAGE_CONTACT_IDENTIFIER: u16 = 0x51;
/// `Usage (Tip Switch)`.
pub const USAGE_TIP_SWITCH: u16 = 0x42;
/// `Usage (X)` inside [`GENERIC_DESKTOP_PAGE`].
pub const USAGE_X: u16 = 0x30;
/// `Usage (Y)` inside [`GENERIC_DESKTOP_PAGE`].
pub const USAGE_Y: u16 = 0x31;

/// Nominal touchpad width used to map the PTP logical range onto the
/// millimetre thresholds of `docs/05` §5.4 (`docs/05` §5.11).
pub const NOMINAL_TOUCHPAD_WIDTH_MM: f64 = 100.0;
/// Nominal touchpad height (`docs/05` §5.11).
pub const NOMINAL_TOUCHPAD_HEIGHT_MM: f64 = 70.0;

const ITEM_TYPE_MAIN: u8 = 0;
const ITEM_TYPE_GLOBAL: u8 = 1;
const ITEM_TYPE_LOCAL: u8 = 2;

const MAIN_INPUT: u8 = 0x8;
const MAIN_COLLECTION: u8 = 0xA;
const MAIN_END_COLLECTION: u8 = 0xC;
const COLLECTION_APPLICATION: u32 = 0x01;

const GLOBAL_USAGE_PAGE: u8 = 0x0;
const GLOBAL_LOGICAL_MIN: u8 = 0x1;
const GLOBAL_LOGICAL_MAX: u8 = 0x2;
const GLOBAL_REPORT_SIZE: u8 = 0x7;
const GLOBAL_REPORT_ID: u8 = 0x8;
const GLOBAL_REPORT_COUNT: u8 = 0x9;
const GLOBAL_PUSH: u8 = 0xA;
const GLOBAL_POP: u8 = 0xB;

const LOCAL_USAGE: u8 = 0x0;
const LOCAL_USAGE_MIN: u8 = 0x1;
const LOCAL_USAGE_MAX: u8 = 0x2;

/// Why a HID report descriptor could not be used.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum DescriptorError {
    /// An item claims more bytes than the descriptor holds.
    Truncated,
    /// The descriptor has no Touch Pad application collection (`0x0D/0x05`).
    NoTouchpadCollection,
    /// The Touch Pad collection declares no position input report.
    NoPositionFields,
}

impl fmt::Display for DescriptorError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Truncated => f.write_str("the HID report descriptor is truncated"),
            Self::NoTouchpadCollection => {
                f.write_str("the HID report descriptor has no touch pad collection")
            }
            Self::NoPositionFields => {
                f.write_str("the touch pad collection declares no X/Y input fields")
            }
        }
    }
}

impl std::error::Error for DescriptorError {}

/// A HID usage (`page`, `id`).
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct HidUsage {
    /// Usage page.
    pub page: u16,
    /// Usage id inside the page.
    pub id: u16,
}

impl HidUsage {
    const fn new(page: u16, id: u16) -> Self {
        Self { page, id }
    }

    /// A raw 32-bit usage item: the upper 16 bits are the page when the item
    /// is a full-range usage, otherwise `page` applies.
    fn from_raw(raw: u32, page: u16) -> Self {
        if raw > u32::from(u16::MAX) {
            Self {
                page: (raw >> 16) as u16,
                id: (raw & 0xFFFF) as u16,
            }
        } else {
            Self {
                page,
                id: raw as u16,
            }
        }
    }
}

/// One input field of a HID report.
#[derive(Clone, Debug, PartialEq)]
pub struct HidField {
    /// The field's usage.
    pub usage: HidUsage,
    /// First bit of the field inside the report, counted from the byte after
    /// the report ID.
    pub bit_offset: u32,
    /// Width of the field in bits.
    pub bit_size: u32,
    /// Logical minimum of the field.
    pub logical_min: i32,
    /// Logical maximum of the field.
    pub logical_max: i32,
}

/// The input layout of one report ID.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ReportLayout {
    /// Report ID (`0` when the device declares none).
    pub report_id: u8,
    /// Total size of the report in bits.
    pub bit_size: u32,
    /// The input fields, in declaration order.
    pub fields: Vec<HidField>,
}

/// The touchpad input reports of a device.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TouchpadLayout {
    /// Whether the device prefixes its reports with a report ID byte.
    pub uses_report_ids: bool,
    /// The input reports of the Touch Pad collection.
    pub reports: Vec<ReportLayout>,
}

/// The state of the HID descriptor parser.
#[derive(Clone, Copy, Debug, Default)]
struct Globals {
    usage_page: u16,
    logical_min: i32,
    logical_max: i32,
    report_size: u32,
    report_count: u32,
    report_id: u8,
}

#[derive(Clone, Debug, Default)]
struct Parser {
    globals: Globals,
    globals_stack: Vec<Globals>,
    usages: Vec<u32>,
    usage_min: Option<u32>,
    usage_max: Option<u32>,
}

impl Parser {
    fn clear_locals(&mut self) {
        self.usages.clear();
        self.usage_min = None;
        self.usage_max = None;
    }

    /// The usages of the current main item: the explicit ones plus the
    /// `Usage Minimum`..`Usage Maximum` range, with the active usage page
    /// applied.
    fn expanded_usages(&self) -> Vec<HidUsage> {
        let page = self.globals.usage_page;
        let mut usages: Vec<HidUsage> = self
            .usages
            .iter()
            .filter(|raw| **raw != 0)
            .map(|raw| HidUsage::from_raw(*raw, page))
            .collect();
        if let (Some(min), Some(max)) = (self.usage_min, self.usage_max)
            && max >= min
            && max - min < 256
        {
            for raw in min..=max {
                usages.push(HidUsage::from_raw(raw, page));
            }
        }
        usages
    }

    fn first_usage(&self) -> Option<HidUsage> {
        self.expanded_usages().into_iter().next()
    }
}

/// Sign-extends `bits` bits of `value`.
fn sign_extend(value: u32, bits: u32) -> i32 {
    if bits == 0 || bits >= 32 {
        return value as i32;
    }
    let shift = 32 - bits;
    ((value << shift) as i32) >> shift
}

/// Parses the HID report descriptor of a touchpad into its input layout.
pub fn parse_descriptor(descriptor: &[u8]) -> Result<TouchpadLayout, DescriptorError> {
    let mut parser = Parser::default();
    let mut reports: Vec<ReportLayout> = Vec::new();
    let mut uses_report_ids = false;
    let mut saw_touchpad = false;
    let mut depth = 0usize;
    let mut touchpad_depth: Option<usize> = None;

    let mut index = 0usize;
    while index < descriptor.len() {
        let prefix = descriptor[index];
        index += 1;
        let size = match prefix & 0x03 {
            0 => 0usize,
            1 => 1,
            2 => 2,
            _ => 4,
        };
        let kind = (prefix >> 2) & 0x03;
        let tag = prefix >> 4;
        let Some(bytes) = descriptor.get(index..index + size) else {
            return Err(DescriptorError::Truncated);
        };
        index += size;
        let value = bytes.iter().enumerate().fold(0u32, |acc, (shift, byte)| {
            acc | (u32::from(*byte) << (8 * shift))
        });
        let signed = sign_extend(value, (size * 8) as u32);

        match kind {
            ITEM_TYPE_MAIN => {
                let inside_touchpad = touchpad_depth.is_some_and(|opened_at| depth > opened_at);
                match tag {
                    MAIN_INPUT => {
                        let constant = value & 0x01 != 0;
                        let variable = value & 0x02 != 0;
                        let globals = parser.globals;
                        if globals.report_id != 0 {
                            uses_report_ids = true;
                        }
                        let report = match reports
                            .iter_mut()
                            .find(|report| report.report_id == globals.report_id)
                        {
                            Some(report) => report,
                            None => {
                                let index = reports.len();
                                reports.push(ReportLayout {
                                    report_id: globals.report_id,
                                    ..ReportLayout::default()
                                });
                                match reports.get_mut(index) {
                                    Some(report) => report,
                                    None => continue,
                                }
                            }
                        };
                        let usages = parser.expanded_usages();
                        for position in 0..globals.report_count {
                            let usage = usages
                                .get(position as usize)
                                .or_else(|| usages.last())
                                .copied()
                                .unwrap_or_default();
                            if inside_touchpad && !constant && variable {
                                report.fields.push(HidField {
                                    usage,
                                    bit_offset: report.bit_size,
                                    bit_size: globals.report_size,
                                    logical_min: globals.logical_min,
                                    logical_max: globals.logical_max,
                                });
                            }
                            report.bit_size += globals.report_size;
                        }
                    }
                    MAIN_COLLECTION => {
                        if value & 0xFF == COLLECTION_APPLICATION
                            && parser.first_usage()
                                == Some(HidUsage::new(DIGITIZER_PAGE, USAGE_TOUCHPAD))
                        {
                            saw_touchpad = true;
                            touchpad_depth = Some(depth);
                        }
                        depth += 1;
                    }
                    MAIN_END_COLLECTION => {
                        depth = depth.saturating_sub(1);
                        if touchpad_depth == Some(depth) {
                            touchpad_depth = None;
                        }
                    }
                    _ => {}
                }
                parser.clear_locals();
            }
            ITEM_TYPE_GLOBAL => match tag {
                GLOBAL_USAGE_PAGE => parser.globals.usage_page = value as u16,
                GLOBAL_LOGICAL_MIN => parser.globals.logical_min = signed,
                GLOBAL_LOGICAL_MAX => parser.globals.logical_max = signed,
                GLOBAL_REPORT_SIZE => parser.globals.report_size = value,
                GLOBAL_REPORT_COUNT => parser.globals.report_count = value,
                GLOBAL_REPORT_ID => parser.globals.report_id = value as u8,
                GLOBAL_PUSH => parser.globals_stack.push(parser.globals),
                GLOBAL_POP => {
                    if let Some(globals) = parser.globals_stack.pop() {
                        parser.globals = globals;
                    }
                }
                _ => {}
            },
            ITEM_TYPE_LOCAL => match tag {
                LOCAL_USAGE => parser.usages.push(value),
                LOCAL_USAGE_MIN => parser.usage_min = Some(value),
                LOCAL_USAGE_MAX => parser.usage_max = Some(value),
                _ => {}
            },
            _ => {}
        }
    }

    if !saw_touchpad {
        return Err(DescriptorError::NoTouchpadCollection);
    }
    reports.retain(|report| !report.fields.is_empty());
    let has_positions = reports.iter().any(|report| {
        report
            .fields
            .iter()
            .any(|field| field.usage == HidUsage::new(GENERIC_DESKTOP_PAGE, USAGE_X))
            && report
                .fields
                .iter()
                .any(|field| field.usage == HidUsage::new(GENERIC_DESKTOP_PAGE, USAGE_Y))
    });
    if !has_positions {
        return Err(DescriptorError::NoPositionFields);
    }
    Ok(TouchpadLayout {
        uses_report_ids,
        reports,
    })
}

/// Reads `bits` bits of `bytes` starting at `offset` (HID packs fields
/// least-significant bit first).
fn extract_bits(bytes: &[u8], offset: u32, bits: u32) -> Option<u64> {
    if bits == 0 || bits > 32 {
        return None;
    }
    let end = offset.checked_add(bits)? as usize;
    if end > bytes.len() * 8 {
        return None;
    }
    let mut value = 0u64;
    for bit in 0..bits {
        let index = (offset + bit) as usize;
        let set = (bytes[index / 8] >> (index % 8)) & 1;
        value |= u64::from(set) << bit;
    }
    Some(value)
}

/// Decodes the raw HID reports of one touchpad into [`TouchFrame`]s.
#[derive(Clone, Debug)]
pub struct TouchpadDecoder {
    layout: TouchpadLayout,
}

impl TouchpadDecoder {
    /// Builds a decoder from a HID report descriptor.
    pub fn parse(descriptor: &[u8]) -> Result<Self, DescriptorError> {
        Ok(Self {
            layout: parse_descriptor(descriptor)?,
        })
    }

    /// The parsed layout.
    pub fn layout(&self) -> &TouchpadLayout {
        &self.layout
    }

    /// Decodes one raw input report (with its report ID byte when the device
    /// uses report IDs). Returns `None` for a report that carries no touch
    /// data (a different report ID, or a layout without the touch fields).
    pub fn decode(&self, data: &[u8]) -> Option<TouchFrame> {
        let (report_id, bytes) = if self.layout.uses_report_ids {
            (*data.first()?, &data[1..])
        } else {
            (0, data)
        };
        let report = self
            .layout
            .reports
            .iter()
            .find(|report| report.report_id == report_id)?;
        if (report.bit_size as usize).div_ceil(8) > bytes.len() {
            return None;
        }

        // Every attribute is collected in declaration order; contacts pair by
        // their ordinal, which works for both attribute-major descriptors
        // (`Report Count (n)` per attribute) and contact-major ones.
        let mut count: Option<i64> = None;
        let mut ids: Vec<i64> = Vec::new();
        let mut tips: Vec<i64> = Vec::new();
        let mut xs: Vec<i64> = Vec::new();
        let mut ys: Vec<i64> = Vec::new();
        let mut x_max = 0i32;
        let mut y_max = 0i32;
        for field in &report.fields {
            let raw = extract_bits(bytes, field.bit_offset, field.bit_size)?;
            let value = if field.logical_min < 0 {
                i64::from(sign_extend(raw as u32, field.bit_size))
            } else {
                raw as i64
            };
            match field.usage {
                HidUsage {
                    page: DIGITIZER_PAGE,
                    id: USAGE_CONTACT_COUNT,
                } => count = Some(value),
                HidUsage {
                    page: DIGITIZER_PAGE,
                    id: USAGE_CONTACT_IDENTIFIER,
                } => ids.push(value),
                HidUsage {
                    page: DIGITIZER_PAGE,
                    id: USAGE_TIP_SWITCH,
                } => tips.push(value),
                HidUsage {
                    page: GENERIC_DESKTOP_PAGE,
                    id: USAGE_X,
                } => {
                    x_max = field.logical_max;
                    xs.push(value);
                }
                HidUsage {
                    page: GENERIC_DESKTOP_PAGE,
                    id: USAGE_Y,
                } => {
                    y_max = field.logical_max;
                    ys.push(value);
                }
                _ => {}
            }
        }
        let capacity = xs.len().min(ys.len());
        let reported = count.map_or(capacity, |count| count.clamp(0, capacity as i64) as usize);
        let mut contacts = Vec::new();
        for index in 0..capacity {
            let tip = tips.get(index).map_or(index < reported, |tip| *tip != 0);
            if !tip {
                continue;
            }
            let id = ids.get(index).copied().unwrap_or(index as i64).max(0) as u32;
            contacts.push(TouchPoint {
                id,
                x: scale_position(xs[index], x_max, NOMINAL_TOUCHPAD_WIDTH_MM),
                y: scale_position(ys[index], y_max, NOMINAL_TOUCHPAD_HEIGHT_MM),
            });
        }
        Some(TouchFrame { contacts })
    }
}

/// Maps a logical position onto `extent` millimetres (`0..=extent`).
fn scale_position(value: i64, logical_max: i32, extent: f64) -> f64 {
    if logical_max <= 0 {
        return 0.0;
    }
    let normalized = (value as f64 / f64::from(logical_max)).clamp(0.0, 1.0);
    normalized * extent
}

/// The daemon-facing touchpad: owns the raw input thread and forwards every
/// decoded frame to the coordinator as [`DaemonMsg::Gesture`].
pub struct Touchpad {
    inner: Option<RawInputTouchpad>,
}

impl Touchpad {
    /// Registers the touchpad raw input and starts decoding on its thread.
    pub fn spawn(tx: Sender<DaemonMsg>) -> anyhow::Result<Self> {
        let mut decoders: HashMap<String, TouchpadDecoder> = HashMap::new();
        let inner = RawInputTouchpad::spawn(move |report: RawInputReport| {
            if let Some(descriptor) = &report.descriptor {
                match TouchpadDecoder::parse(descriptor) {
                    Ok(decoder) => {
                        tracing::info!(
                            device = %report.device,
                            reports = decoder.layout().reports.len(),
                            "touchpad raw input device registered"
                        );
                        decoders.insert(report.device.clone(), decoder);
                    }
                    Err(error) => {
                        tracing::warn!(
                            device = %report.device,
                            %error,
                            "touchpad report descriptor unusable; the device is ignored"
                        );
                    }
                }
            }
            let Some(decoder) = decoders.get(&report.device) else {
                return;
            };
            if let Some(frame) = decoder.decode(&report.data) {
                let _ = tx.send(DaemonMsg::Gesture(frame));
            }
        })?;
        Ok(Self { inner: Some(inner) })
    }

    /// Closes the raw input window and joins its thread.
    pub fn shutdown(&mut self) {
        if let Some(inner) = self.inner.take() {
            inner.shutdown();
        }
    }
}

impl Drop for Touchpad {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Whether the gesture list has a binding that can fire for `finger_count`
/// (used to skip raw input registration for an empty gesture list,
/// `MultitouchRecognizerRegistry.swift:67`).
pub fn has_binding_for(gestures: &[GestureBinding], finger_count: u32) -> bool {
    GestureBinding::active_gestures(gestures)
        .iter()
        .any(|binding| binding.finger_count == finger_count)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A minimal Precision Touchpad descriptor: contact count, two contacts
    /// (identifier, tip switch + 6 bits padding, X, Y with a 0..=1023 logical
    /// range) in report ID 1.
    const PTP_DESCRIPTOR: &[u8] = &[
        0x05, 0x0D, // Usage Page (Digitizer)
        0x09, 0x05, // Usage (Touch Pad)
        0xA1, 0x01, // Collection (Application)
        0x85, 0x01, //   Report ID (1)
        0x09, 0x54, //   Usage (Contact Count)
        0x15, 0x00, //   Logical Minimum (0)
        0x25, 0x05, //   Logical Maximum (5)
        0x75, 0x08, //   Report Size (8)
        0x95, 0x01, //   Report Count (1)
        0x81, 0x02, //   Input (Data, Var, Abs)
        0x09, 0x51, //   Usage (Contact Identifier)
        0x25, 0x05, //   Logical Maximum (5)
        0x75, 0x08, //   Report Size (8)
        0x95, 0x02, //   Report Count (2)
        0x81, 0x02, //   Input (Data, Var, Abs)
        0x09, 0x42, //   Usage (Tip Switch)
        0x25, 0x01, //   Logical Maximum (1)
        0x75, 0x01, //   Report Size (1)
        0x95, 0x02, //   Report Count (2)
        0x81, 0x02, //   Input (Data, Var, Abs)
        0x75, 0x06, //   Report Size (6)
        0x95, 0x01, //   Report Count (1)
        0x81, 0x03, //   Input (Const, Var, Abs) — padding
        0x05, 0x01, //   Usage Page (Generic Desktop)
        0x09, 0x30, //   Usage (X)
        0x26, 0xFF, 0x03, //   Logical Maximum (1023)
        0x75, 0x10, //   Report Size (16)
        0x95, 0x02, //   Report Count (2)
        0x81, 0x02, //   Input (Data, Var, Abs)
        0x09, 0x31, //   Usage (Y)
        0x26, 0xFF, 0x03, //   Logical Maximum (1023)
        0x75, 0x10, //   Report Size (16)
        0x95, 0x02, //   Report Count (2)
        0x81, 0x02, //   Input (Data, Var, Abs)
        0xC0, // End Collection
    ];

    /// Report 1 of [`PTP_DESCRIPTOR`]: count 2, ids 1/2, both tips down,
    /// X = 512/768, Y = 512/256.
    const TWO_CONTACT_REPORT: &[u8] = &[
        0x01, // report ID
        0x02, // contact count
        0x01, 0x02, // contact identifiers
        0x03, // tip switch bits 0 and 1
        0x00, 0x02, // X0 = 512
        0x00, 0x03, // X1 = 768
        0x00, 0x02, // Y0 = 512
        0x00, 0x01, // Y1 = 256
    ];

    #[test]
    fn descriptor_yields_the_report_bit_layout() {
        let layout = parse_descriptor(PTP_DESCRIPTOR).expect("a touchpad descriptor");
        assert!(layout.uses_report_ids);
        assert_eq!(layout.reports.len(), 1);
        let report = &layout.reports[0];
        assert_eq!(report.report_id, 1);
        // 8 count + 16 ids + 2 tips + 6 padding + 32 X + 32 Y bits.
        assert_eq!(report.bit_size, 96);
        assert_eq!(
            report
                .fields
                .iter()
                .map(|field| (field.usage, field.bit_offset, field.bit_size))
                .collect::<Vec<_>>(),
            vec![
                (HidUsage::new(DIGITIZER_PAGE, USAGE_CONTACT_COUNT), 0, 8),
                (
                    HidUsage::new(DIGITIZER_PAGE, USAGE_CONTACT_IDENTIFIER),
                    8,
                    8
                ),
                (
                    HidUsage::new(DIGITIZER_PAGE, USAGE_CONTACT_IDENTIFIER),
                    16,
                    8
                ),
                (HidUsage::new(DIGITIZER_PAGE, USAGE_TIP_SWITCH), 24, 1),
                (HidUsage::new(DIGITIZER_PAGE, USAGE_TIP_SWITCH), 25, 1),
                (HidUsage::new(GENERIC_DESKTOP_PAGE, USAGE_X), 32, 16),
                (HidUsage::new(GENERIC_DESKTOP_PAGE, USAGE_X), 48, 16),
                (HidUsage::new(GENERIC_DESKTOP_PAGE, USAGE_Y), 64, 16),
                (HidUsage::new(GENERIC_DESKTOP_PAGE, USAGE_Y), 80, 16),
            ]
        );
    }

    #[test]
    fn a_report_decodes_into_scaled_contacts() {
        let decoder = TouchpadDecoder::parse(PTP_DESCRIPTOR).expect("a touchpad decoder");
        let frame = decoder.decode(TWO_CONTACT_REPORT).expect("a frame");
        assert_eq!(frame.contacts.len(), 2);
        let first = frame.contacts[0];
        let second = frame.contacts[1];
        assert_eq!((first.id, second.id), (1, 2));
        // 512 / 1023 of the nominal 100 × 70 mm pad.
        assert!((first.x - 512.0 / 1023.0 * 100.0).abs() < 1e-6);
        assert!((first.y - 512.0 / 1023.0 * 70.0).abs() < 1e-6);
        assert!((second.x - 768.0 / 1023.0 * 100.0).abs() < 1e-6);
        assert!((second.y - 256.0 / 1023.0 * 70.0).abs() < 1e-6);
    }

    #[test]
    fn a_lifted_contact_is_not_reported() {
        let decoder = TouchpadDecoder::parse(PTP_DESCRIPTOR).expect("a touchpad decoder");
        // Only the second finger still touches the pad.
        let report = &[
            0x01, 0x01, 0x01, 0x02, 0x02, 0x00, 0x02, 0x00, 0x03, 0x00, 0x02, 0x00, 0x01,
        ];
        let frame = decoder.decode(report).expect("a frame");
        assert_eq!(frame.contacts.len(), 1);
        assert_eq!(frame.contacts[0].id, 2);
    }

    #[test]
    fn an_empty_report_means_every_finger_lifted() {
        let decoder = TouchpadDecoder::parse(PTP_DESCRIPTOR).expect("a touchpad decoder");
        let report = &[
            0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        ];
        let frame = decoder.decode(report).expect("a frame");
        assert!(frame.contacts.is_empty());
        // A different report ID and a short report are ignored.
        let mut other_id = report.to_vec();
        other_id[0] = 0x02;
        assert!(decoder.decode(&other_id).is_none());
        assert!(decoder.decode(&report[..6]).is_none());
    }

    #[test]
    fn a_descriptor_without_a_touchpad_collection_is_rejected() {
        let mouse = &[
            0x05, 0x01, // Usage Page (Generic Desktop)
            0x09, 0x02, // Usage (Mouse)
            0xA1, 0x01, // Collection (Application)
            0x09, 0x30, // Usage (X)
            0x75, 0x08, 0x95, 0x01, 0x81, 0x02, // Input (Data, Var, Abs)
            0xC0,
        ];
        assert_eq!(
            parse_descriptor(mouse),
            Err(DescriptorError::NoTouchpadCollection)
        );
    }

    #[test]
    fn a_touchpad_collection_without_positions_is_rejected() {
        let descriptor = &[
            0x05, 0x0D, 0x09, 0x05, 0xA1, 0x01, // Touch Pad collection
            0x09, 0x54, 0x75, 0x08, 0x95, 0x01, 0x81, 0x02, // Contact Count only
            0xC0,
        ];
        assert_eq!(
            parse_descriptor(descriptor),
            Err(DescriptorError::NoPositionFields)
        );
        assert_eq!(
            parse_descriptor(&[0x05, 0x0D, 0x09]),
            Err(DescriptorError::Truncated)
        );
    }

    #[test]
    fn bits_are_extracted_little_endian() {
        let bytes = [0b1010_0101u8, 0b0000_0011];
        assert_eq!(extract_bits(&bytes, 0, 4), Some(0b0101));
        assert_eq!(extract_bits(&bytes, 4, 4), Some(0b1010));
        assert_eq!(extract_bits(&bytes, 8, 8), Some(0b11));
        assert_eq!(extract_bits(&bytes, 12, 8), None);
        assert_eq!(extract_bits(&bytes, 0, 0), None);
    }

    #[test]
    fn gesture_list_lookup_ignores_conflicts() {
        use loop_core::bindings::{ActivationZone, GestureAction, GestureKind, default_gestures};
        let gestures = default_gestures();
        assert!(has_binding_for(&gestures, 2));
        assert!(!has_binding_for(&gestures, 3));
        let mut conflicting = gestures.clone();
        conflicting.push(GestureBinding::new(
            loop_core::bindings::default_uuid(99),
            None,
            2,
            GestureKind::RadialMenu,
            GestureAction::RadialMenuActions,
            ActivationZone::Titlebar,
        ));
        // Both 2-finger radial gestures conflict, so neither is active.
        assert!(!has_binding_for(&conflicting, 2));
    }
}
