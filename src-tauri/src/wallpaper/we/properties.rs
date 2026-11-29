//! Convert WE project-level properties to Mural PropertyDef entries.

use std::collections::HashMap;

use super::helpers::we_color_to_hex;
use super::types::WeProject;
use crate::wallpaper::manifest::{PropertyDef, SelectOption};

pub fn convert_properties(
    project: &WeProject,
    warnings: &mut Vec<String>,
) -> HashMap<String, PropertyDef> {
    let mut out = HashMap::new();

    let we_props = match project.general.as_ref().and_then(|g| g.properties.as_ref()) {
        Some(p) => p,
        None => return out,
    };

    for (key, wp) in we_props {
        // Skip the built-in schemecolor property
        if key == "schemecolor" {
            continue;
        }

        let label = wp.text.clone().unwrap_or_else(|| key.clone());

        let prop_type = wp.prop_type.as_deref().unwrap_or("");
        match prop_type {
            "color" => {
                let default_hex = wp
                    .value
                    .as_ref()
                    .and_then(|v| v.as_str())
                    .and_then(we_color_to_hex)
                    .unwrap_or_else(|| "#ffffff".to_string());
                out.insert(
                    key.clone(),
                    PropertyDef::Color {
                        label,
                        default: default_hex,
                        uniform: None,
                    },
                );
            }
            "slider" => {
                let default_val = wp.value.as_ref().and_then(|v| v.as_f64()).unwrap_or(0.0);
                out.insert(
                    key.clone(),
                    PropertyDef::Slider {
                        label,
                        default: default_val,
                        min: wp.min.unwrap_or(0.0),
                        max: wp.max.unwrap_or(1.0),
                        step: wp.step,
                        uniform: None,
                    },
                );
            }
            "bool" | "checkbox" => {
                let default_val = wp.value.as_ref().and_then(|v| v.as_bool()).unwrap_or(false);
                out.insert(
                    key.clone(),
                    PropertyDef::Toggle {
                        label,
                        default: default_val,
                        uniform: None,
                    },
                );
            }
            "combo" | "select" => {
                let options: Vec<SelectOption> = wp
                    .options
                    .as_ref()
                    .map(|opts| {
                        opts.iter()
                            .map(|o| SelectOption {
                                label: o.label.clone().unwrap_or_default(),
                                value: o
                                    .value
                                    .as_ref()
                                    .map(|v| v.to_string().trim_matches('"').to_string())
                                    .unwrap_or_default(),
                            })
                            .collect()
                    })
                    .unwrap_or_default();

                let default_val = wp
                    .value
                    .as_ref()
                    .map(|v| v.to_string().trim_matches('"').to_string())
                    .unwrap_or_default();
                let numeric = wp.value.as_ref().map_or(true, |v| v.is_number())
                    && wp.options.as_ref().is_some_and(|o| {
                        !o.is_empty() && o.iter().all(|o| o.value.as_ref().is_some_and(|v| v.is_number()))
                    });

                out.insert(
                    key.clone(),
                    PropertyDef::Select {
                        label,
                        default: default_val,
                        options,
                        uniform: None,
                        numeric,
                    },
                );
            }
            // WE delivers file/directory pickers like text (a path, '' when
            // unset). Skipping them left 1509243786's `custom` image at its
            // initial `{}`, which is truthy, so it loaded file:///[object Object].
            "textinput" | "text" | "file" | "directory" => {
                let default_val = wp
                    .value
                    .as_ref()
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                out.insert(
                    key.clone(),
                    PropertyDef::Text {
                        label,
                        default: default_val,
                    },
                );
            }
            other => {
                warnings.push(format!(
                    "Property '{}': unknown WE type '{}', skipped",
                    key, other
                ));
            }
        }
    }

    out
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::super::types::{WeGeneral, WeProperty};
    use super::*;

    fn make_project(props: HashMap<String, WeProperty>) -> WeProject {
        WeProject {
            wallpaper_type: "scene".into(),
            file: None,
            title: None,
            description: None,
            preview: None,
            tags: None,
            general: Some(WeGeneral {
                supports_audio_processing: false,
                orthogonal_projection: None,
                properties: Some(props),
            }),
        }
    }

    #[test]
    fn file_and_directory_pickers_are_delivered_as_text() {
        let mut props = HashMap::new();
        for (k, t) in [("image", "file"), ("dir", "directory")] {
            props.insert(
                k.into(),
                WeProperty {
                    prop_type: Some(t.into()),
                    text: None,
                    value: Some("".into()),
                    min: None,
                    max: None,
                    step: None,
                    options: None,
                },
            );
        }
        let mut warnings = Vec::new();
        let result = convert_properties(&make_project(props), &mut warnings);
        assert!(warnings.is_empty(), "{warnings:?}");
        for k in ["image", "dir"] {
            assert!(matches!(result.get(k), Some(PropertyDef::Text { default, .. }) if default.is_empty()));
        }
    }

    #[test]
    fn combo_remembers_numeric_values() {
        let combo = |value: serde_json::Value, opts: Vec<serde_json::Value>| WeProperty {
            prop_type: Some("combo".into()),
            text: None,
            value: Some(value),
            min: None,
            max: None,
            step: None,
            options: Some(
                opts.into_iter()
                    .map(|v| super::super::types::WeComboOption { label: None, value: Some(v) })
                    .collect(),
            ),
        };
        let mut props = HashMap::new();
        // 1509243786's wallpapermode: numbers, compared with `case 1:`.
        props.insert("mode".into(), combo(1.into(), vec![1.into(), 2.into()]));
        props.insert("name".into(), combo("a".into(), vec!["a".into(), "b".into()]));
        props.insert("mixed".into(), combo(1.into(), vec![1.into(), "2".into()]));
        let result = convert_properties(&make_project(props), &mut Vec::new());
        let numeric = |k: &str| match result.get(k) {
            Some(PropertyDef::Select { numeric, default, .. }) => (*numeric, default.clone()),
            _ => panic!("expected select {k}"),
        };
        assert_eq!(numeric("mode"), (true, "1".to_string()));
        assert!(!numeric("name").0);
        assert!(!numeric("mixed").0);
    }

    #[test]
    fn test_convert_properties_color() {
        let mut props = HashMap::new();
        props.insert(
            "tintColor".into(),
            WeProperty {
                prop_type: Some("color".into()),
                text: Some("Tint Color".into()),
                value: Some(serde_json::Value::String("1 0.5 0".into())),
                min: None,
                max: None,
                step: None,
                options: None,
            },
        );
        let project = make_project(props);
        let mut warnings = Vec::new();
        let result = convert_properties(&project, &mut warnings);
        assert!(warnings.is_empty());
        match result.get("tintColor") {
            Some(PropertyDef::Color { label, default, .. }) => {
                assert_eq!(label, "Tint Color");
                assert_eq!(default, "#ff8000");
            }
            _ => panic!("Expected color property"),
        }
    }

    #[test]
    fn test_convert_properties_slider() {
        let mut props = HashMap::new();
        props.insert(
            "speed".into(),
            WeProperty {
                prop_type: Some("slider".into()),
                text: Some("Speed".into()),
                value: Some(serde_json::json!(0.5)),
                min: Some(0.0),
                max: Some(2.0),
                step: Some(0.1),
                options: None,
            },
        );
        let project = make_project(props);
        let mut warnings = Vec::new();
        let result = convert_properties(&project, &mut warnings);
        match result.get("speed") {
            Some(PropertyDef::Slider {
                default,
                min,
                max,
                step,
                ..
            }) => {
                assert!((default - 0.5).abs() < 1e-9);
                assert!((min - 0.0).abs() < 1e-9);
                assert!((max - 2.0).abs() < 1e-9);
                assert!((step.unwrap() - 0.1).abs() < 1e-9);
            }
            _ => panic!("Expected slider property"),
        }
    }

    #[test]
    fn test_convert_properties_bool() {
        let mut props = HashMap::new();
        props.insert(
            "enabled".into(),
            WeProperty {
                prop_type: Some("bool".into()),
                text: Some("Enabled".into()),
                value: Some(serde_json::Value::Bool(true)),
                min: None,
                max: None,
                step: None,
                options: None,
            },
        );
        let project = make_project(props);
        let mut warnings = Vec::new();
        let result = convert_properties(&project, &mut warnings);
        match result.get("enabled") {
            Some(PropertyDef::Toggle { default, .. }) => assert!(*default),
            _ => panic!("Expected toggle property"),
        }
    }

    #[test]
    fn test_convert_properties_skips_schemecolor() {
        let mut props = HashMap::new();
        props.insert(
            "schemecolor".into(),
            WeProperty {
                prop_type: Some("color".into()),
                text: None,
                value: Some(serde_json::Value::String("1 1 1".into())),
                min: None,
                max: None,
                step: None,
                options: None,
            },
        );
        let project = make_project(props);
        let mut warnings = Vec::new();
        let result = convert_properties(&project, &mut warnings);
        assert!(!result.contains_key("schemecolor"));
    }
}
