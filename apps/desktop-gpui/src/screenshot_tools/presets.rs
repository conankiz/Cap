use cap_project::{Annotation, ArrowStyle, LineStyle};
use serde_json::{Map, Value};

use super::{
    Control, SECTION, ToolSettings, apply_color, apply_size, arrow_style_of, callout_style_of,
    color_of, controls, form_of, is_filled, keys, legacy_mask_type, redact_style_of, refit_callout,
    size_of, spotlight_shape_of, text_style_of, tool_for_annotation,
};
use crate::screenshot_annotations::Tool;

pub const STYLES_KEY: &str = "savedStyles";

/// A tool with the look it was saved with.
#[derive(Debug, Clone, PartialEq)]
pub struct SavedStyle {
    pub id: String,
    pub name: String,
    pub tool: Tool,
    /// The tool's settings, under the keys `ToolSettings` stores them with.
    look: Map<String, Value>,
}

impl SavedStyle {
    pub fn new(id: String, name: String, tool: Tool, settings: &ToolSettings) -> Self {
        let mut look = settings.to_map();
        let kept = look_keys(tool);
        look.retain(|key, _| kept.contains(&key.as_str()));
        Self {
            id,
            name,
            tool,
            look,
        }
    }

    pub fn same_look(&self, other: &SavedStyle) -> bool {
        self.tool == other.tool && self.look == other.look
    }

    /// `settings` with this style's tool and look.
    pub fn applied_to(&self, settings: &ToolSettings) -> ToolSettings {
        let mut map = settings.to_map();
        map.extend(self.look.clone());
        map.insert(keys::TOOL.into(), Value::from(self.tool.id()));
        ToolSettings::from_map(&map)
    }

    fn from_value(value: &Value) -> Option<Self> {
        let text = |key: &str| value.get(key).and_then(Value::as_str);
        let tool = Tool::ALL
            .into_iter()
            .find(|tool| Some(tool.id()) == text("tool"))?;
        Some(Self {
            id: text("id")?.to_string(),
            name: text("name")?.to_string(),
            tool,
            look: value.get("look")?.as_object()?.clone(),
        })
    }

    fn to_value(&self) -> Value {
        serde_json::json!({
            "id": self.id,
            "name": self.name,
            "tool": self.tool.id(),
            "look": self.look,
        })
    }
}

fn look_keys(tool: Tool) -> Vec<&'static str> {
    let mut kept: Vec<&'static str> = controls(tool)
        .iter()
        .filter_map(|control| {
            Some(match control {
                Control::Color => keys::COLOR,
                Control::Size if tool == Tool::Counter => keys::COUNTER_SIZE,
                Control::Size => keys::STROKE_WIDTH,
                Control::TextSize if tool == Tool::Callout => keys::CALLOUT_SIZE,
                Control::TextSize => keys::TEXT_SIZE,
                Control::LineStyle => keys::LINE_STYLE,
                Control::ArrowStyle => keys::ARROW_STYLE,
                Control::TextStyle => keys::TEXT_STYLE,
                Control::RedactStyle => keys::REDACT_STYLE,
                Control::Intensity => keys::REDACT_LEVEL,
                Control::SpotlightShape => keys::SPOTLIGHT_SHAPE,
                Control::Dim => keys::SPOTLIGHT_DIM,
                Control::CounterStyle => keys::COUNTER_STYLE,
                Control::CalloutStyle => keys::CALLOUT_STYLE,
                Control::ShapeForm => keys::SHAPE_FORM,
                Control::Fill if tool == Tool::Callout => keys::CALLOUT_FILLED,
                Control::Fill => keys::SHAPE_FILLED,
                Control::Opacity | Control::Lock | Control::Styles => return None,
            })
        })
        .collect();
    if tool == Tool::Highlighter {
        kept.push(keys::HIGHLIGHTER_OPACITY);
    }
    kept
}

pub fn chosen_line_style(annotation: &Annotation) -> LineStyle {
    annotation
        .style
        .as_ref()
        .and_then(|style| style.line_style)
        .unwrap_or(LineStyle::Solid)
}

/// `settings` with the look of `annotation`.
pub fn settings_of(annotation: &Annotation, settings: &ToolSettings) -> ToolSettings {
    let mut settings = settings.clone();
    let tool = tool_for_annotation(annotation);
    let style = annotation.style.as_ref();
    for control in controls(tool) {
        match control {
            Control::Color => settings.color = color_of(annotation),
            Control::Size | Control::TextSize => {
                if let Some(size) = size_of(annotation) {
                    settings.set_size_for(tool, size);
                }
            }
            Control::LineStyle => settings.line_style = chosen_line_style(annotation),
            Control::ArrowStyle => settings.arrow_style = arrow_style_of(annotation),
            Control::TextStyle => {
                settings.text_style = text_style_of(annotation).unwrap_or(settings.text_style);
            }
            Control::RedactStyle => {
                settings.redact_style =
                    redact_style_of(annotation).unwrap_or(settings.redact_style);
            }
            Control::Intensity => {
                settings.redact_level = annotation.mask_level.unwrap_or(settings.redact_level);
            }
            Control::SpotlightShape => settings.spotlight_shape = spotlight_shape_of(annotation),
            Control::Dim => settings.spotlight_dim = annotation.opacity,
            Control::CounterStyle => {
                settings.counter_style = style
                    .and_then(|style| style.counter_style)
                    .unwrap_or(settings.counter_style);
            }
            Control::CalloutStyle => settings.callout_style = callout_style_of(annotation),
            Control::ShapeForm => settings.shape_form = form_of(annotation),
            Control::Fill if tool == Tool::Callout => {
                settings.callout_filled = is_filled(annotation);
            }
            Control::Fill => settings.shape_filled = is_filled(annotation),
            Control::Opacity | Control::Lock | Control::Styles => {}
        }
    }
    if tool == Tool::Highlighter {
        settings.highlighter_opacity = annotation.opacity;
    }
    settings
}

/// Gives `annotation` the look `settings` has for its tool.
pub fn restyle(annotation: &mut Annotation, settings: &ToolSettings) -> bool {
    let before = annotation.clone();
    let tool = tool_for_annotation(annotation);
    for control in controls(tool) {
        match control {
            Control::Color => {
                apply_color(annotation, &settings.color);
                continue;
            }
            Control::Size | Control::TextSize | Control::Intensity => {
                apply_size(annotation, settings.size_for(tool));
                continue;
            }
            Control::Dim => {
                annotation.opacity = settings.spotlight_dim;
                continue;
            }
            Control::RedactStyle => {
                annotation.mask_type = Some(legacy_mask_type(settings.redact_style));
            }
            _ => {}
        }
        let style = annotation.style.get_or_insert_with(Default::default);
        match control {
            Control::LineStyle => {
                style.line_style =
                    (settings.line_style != LineStyle::Solid).then_some(settings.line_style);
            }
            Control::ArrowStyle => {
                style.arrow_style = Some(settings.arrow_style);
                if matches!(
                    settings.arrow_style,
                    ArrowStyle::Curved | ArrowStyle::Double
                ) && style.bend.is_none()
                {
                    style.bend = Some(0.);
                }
            }
            Control::TextStyle => style.text_style = Some(settings.text_style),
            Control::RedactStyle => style.redact_style = Some(settings.redact_style),
            Control::SpotlightShape => style.spotlight_shape = Some(settings.spotlight_shape),
            Control::CounterStyle => style.counter_style = Some(settings.counter_style),
            Control::CalloutStyle => style.callout_style = Some(settings.callout_style),
            Control::ShapeForm => style.shape_form = Some(settings.shape_form),
            Control::Fill if tool == Tool::Callout => style.filled = Some(settings.callout_filled),
            Control::Fill => style.filled = Some(settings.shape_filled),
            _ => {}
        }
    }
    if tool == Tool::Highlighter {
        annotation.opacity = settings.highlighter_opacity;
    }
    if tool == Tool::Callout {
        refit_callout(annotation);
    }
    *annotation != before
}

pub fn styles_in(section: &Map<String, Value>) -> Vec<SavedStyle> {
    section
        .get(STYLES_KEY)
        .and_then(Value::as_array)
        .map(|entries| entries.iter().filter_map(SavedStyle::from_value).collect())
        .unwrap_or_default()
}

#[derive(Debug, Clone, PartialEq)]
pub enum StyleEdit {
    Add(SavedStyle),
    Rename(String, String),
    Remove(String),
}

/// Changes one entry and leaves the rest as stored, those this version cannot
/// read included.
pub fn edit_styles(section: &mut Map<String, Value>, edit: &StyleEdit) -> bool {
    let entries = section
        .entry(STYLES_KEY)
        .or_insert_with(|| Value::Array(Vec::new()));
    if !entries.is_array() {
        *entries = Value::Array(Vec::new());
    }
    let Some(entries) = entries.as_array_mut() else {
        return false;
    };
    let is = |entry: &Value, id: &str| entry.get("id").and_then(Value::as_str) == Some(id);
    match edit {
        StyleEdit::Add(style) => {
            entries.insert(0, style.to_value());
            true
        }
        StyleEdit::Rename(id, name) => {
            let found = entries
                .iter_mut()
                .find(|entry| is(entry, id))
                .and_then(Value::as_object_mut);
            found.is_some_and(|entry| {
                entry.insert("name".into(), Value::from(name.clone()));
                true
            })
        }
        StyleEdit::Remove(id) => {
            let before = entries.len();
            entries.retain(|entry| !is(entry, id));
            entries.len() != before
        }
    }
}

pub fn load_styles() -> Vec<SavedStyle> {
    if cfg!(test) {
        return Vec::new();
    }
    styles_in(&crate::store::store_section(SECTION))
}

/// Saves the change and returns the list as it is stored now. `None` when it
/// could not be saved.
pub fn save_style_edit(current: &[SavedStyle], edit: &StyleEdit) -> Option<Vec<SavedStyle>> {
    let mut stored = Vec::new();
    let mut change = |section: &mut Map<String, Value>| {
        let changed = edit_styles(section, edit);
        stored = styles_in(section);
        changed
    };
    // Editor unit tests reach this; they must never write the real store.
    if cfg!(test) {
        let mut section = Map::new();
        section.insert(
            STYLES_KEY.into(),
            current.iter().map(SavedStyle::to_value).collect(),
        );
        change(&mut section);
        return Some(stored);
    }
    crate::store::update_store_section(SECTION, change).then_some(stored)
}
