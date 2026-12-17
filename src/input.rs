//! canvas-host event lines to egui events.

use egui::{Event, Key, Modifiers, MouseWheelUnit, PointerButton, RawInput};
use serde_json::Value;

fn modifiers(event: &Value) -> Modifiers {
    let flag = |name| event[name].as_bool().unwrap_or(false);
    let (alt, ctrl, shift, meta, is_mac) = (flag("alt"), flag("ctrl"), flag("shift"), flag("meta"), flag("isMac"));
    Modifiers {
        alt,
        ctrl,
        shift,
        mac_cmd: is_mac && meta,
        command: if is_mac { meta } else { ctrl },
    }
}

/// Translate one canvas-host event line into egui events on `raw`.
///
/// `zoom` is egui's zoom factor: it converts canvas-host CSS pixels to egui points.
/// Handles `pointerdown`, `pointerup`, `pointermove`, `pointercancel`, `wheel`, `keydown`,
/// `keyup`, `focus` and `blur`; anything else, and malformed lines, are ignored.
///
/// A key press types text when `KeyboardEvent.key` is one character and Ctrl/Cmd is not
/// held. Named keys (`Shift`, `AltGraph`, `F1`, ...) are longer; so is the text of a key
/// that types several characters at once (rare layouts), which then types nothing.
pub fn apply_event(raw: &mut RawInput, event: &str, zoom: f32) {
    let Ok(event) = serde_json::from_str::<Value>(event) else {
        return;
    };
    let x = event["x"].as_f64().unwrap_or(0.0) as f32 / zoom;
    let y = event["y"].as_f64().unwrap_or(0.0) as f32 / zoom;
    let mods = modifiers(&event);

    match event["type"].as_str().unwrap_or_default() {
        kind @ ("pointerdown" | "pointerup") => {
            let button = match event["button"].as_i64().unwrap_or(0) {
                0 => PointerButton::Primary,
                1 => PointerButton::Middle,
                2 => PointerButton::Secondary,
                3 => PointerButton::Extra1,
                4 => PointerButton::Extra2,
                _ => return,
            };
            let pos = egui::pos2(x, y);
            raw.events.push(Event::PointerMoved(pos));
            raw.events.push(Event::PointerButton {
                pos,
                button,
                pressed: kind == "pointerdown",
                modifiers: mods,
            });
        }
        "pointermove" => raw.events.push(Event::PointerMoved(egui::pos2(x, y))),
        "pointercancel" => raw.events.push(Event::PointerGone),
        "wheel" => {
            let unit = match event["deltaMode"].as_i64().unwrap_or(0) {
                0 => MouseWheelUnit::Point,
                1 => MouseWheelUnit::Line,
                _ => MouseWheelUnit::Page,
            };
            let dx = event["dx"].as_f64().unwrap_or(0.0) as f32;
            let dy = event["dy"].as_f64().unwrap_or(0.0) as f32;
            raw.events.push(Event::MouseWheel {
                unit,
                delta: -egui::vec2(dx, dy),
                modifiers: mods,
            });
        }
        kind @ ("keydown" | "keyup") => {
            let pressed = kind == "keydown";
            let key = event["key"].as_str().unwrap_or_default();
            if pressed && !mods.ctrl && !mods.command && key.chars().count() == 1 {
                raw.events.push(Event::Text(key.to_owned()));
            }
            let physical = Key::from_name(event["code"].as_str().unwrap_or_default());
            if let Some(active) = Key::from_name(key).or(physical) {
                raw.events.push(Event::Key {
                    key: active,
                    physical_key: physical,
                    pressed,
                    repeat: false,
                    modifiers: mods,
                });
            }
        }
        "focus" | "blur" => {
            let focused = event["type"] == "focus";
            raw.focused = focused;
            raw.events.push(Event::WindowFocused(focused));
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn events(lines: &[&str], zoom: f32) -> Vec<Event> {
        let mut raw = RawInput::default();
        lines.iter().for_each(|line| apply_event(&mut raw, line, zoom));
        raw.events
    }

    #[test]
    fn text_only_for_single_character_keys() {
        let typed = events(&[r#"{"type":"keydown","key":"a","code":"KeyA"}"#], 1.0);
        assert!(matches!(&typed[0], Event::Text(text) if text == "a"));
        assert!(matches!(
            typed[1],
            Event::Key {
                key: Key::A,
                pressed: true,
                ..
            }
        ));

        // AltGr is a named key: no text, and egui has no key for it.
        assert!(events(&[r#"{"type":"keydown","key":"AltGraph","code":"AltRight"}"#], 1.0).is_empty());
        // Ctrl+A is a shortcut, not text.
        let shortcut = events(&[r#"{"type":"keydown","key":"a","code":"KeyA","ctrl":true}"#], 1.0);
        assert!(matches!(shortcut.as_slice(), [Event::Key { key: Key::A, .. }]));
    }

    #[test]
    fn pointer_positions_are_divided_by_zoom() {
        let click = events(&[r#"{"type":"pointerdown","x":200,"y":100,"button":0}"#], 2.0);
        assert!(matches!(click[0], Event::PointerMoved(pos) if pos == egui::pos2(100.0, 50.0)));
        assert!(matches!(
            click[1],
            Event::PointerButton {
                pressed: true,
                button: PointerButton::Primary,
                ..
            }
        ));
    }

    #[test]
    fn wheel_delta_is_flipped_and_junk_ignored() {
        let wheel = events(&["not json", r#"{"type":"wheel","dx":1,"dy":-3,"deltaMode":1}"#], 1.0);
        assert!(
            matches!(wheel.as_slice(), [Event::MouseWheel { unit: MouseWheelUnit::Line, delta, .. }] if *delta == egui::vec2(-1.0, 3.0))
        );
    }

    #[test]
    fn focus_and_unknown_buttons() {
        let mut raw = RawInput::default();
        apply_event(&mut raw, r#"{"type":"focus"}"#, 1.0);
        assert!(raw.focused);
        apply_event(&mut raw, r#"{"type":"blur"}"#, 1.0);
        assert!(!raw.focused);
        assert!(matches!(
            raw.events.as_slice(),
            [Event::WindowFocused(true), Event::WindowFocused(false)]
        ));

        assert!(events(&[r#"{"type":"pointerup","x":1,"y":1,"button":9}"#], 1.0).is_empty());
    }

    #[test]
    fn command_follows_ctrl_off_mac_and_meta_on_mac() {
        let ctrl = events(&[r#"{"type":"keydown","key":"c","code":"KeyC","ctrl":true}"#], 1.0);
        assert!(matches!(&ctrl[0], Event::Key { modifiers, .. } if modifiers.command && !modifiers.mac_cmd));
        let meta = events(
            &[r#"{"type":"keydown","key":"c","code":"KeyC","meta":true,"isMac":true}"#],
            1.0,
        );
        assert!(matches!(&meta[0], Event::Key { modifiers, .. } if modifiers.command && modifiers.mac_cmd));
    }
}
