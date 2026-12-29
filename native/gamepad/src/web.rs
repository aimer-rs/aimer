//! The web: the browser's Gamepad API.

use std::time::Duration;

use js_sys::{Function, Object, Promise, Reflect};
use wasm_bindgen::closure::Closure;
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{Gamepad as Connected, GamepadButton as Button, GamepadMappingType};

use crate::standard::read;
use crate::{Gamepad, GamepadId};

pub(crate) struct Backend {
    /// The number of the gamepad at each index of the browser, which gives an index to another one later.
    known: Vec<(u32, GamepadId)>,
    next: u32,
    /// Takes what a browser says when it does not shake a gamepad, which would else be an error of the page.
    refused: Closure<dyn FnMut(JsValue)>,
}

impl Backend {
    pub(crate) fn new() -> Self {
        Self {
            known: Vec::new(),
            next: 1,
            refused: Closure::new(|_| {}),
        }
    }

    pub(crate) fn poll(&mut self, found: &mut Vec<Gamepad>) {
        let connected = connected();
        self.known
            .retain(|(index, _)| connected.iter().any(|pad| pad.index() == *index));
        for pad in connected {
            let known = self.known.iter().find(|(index, _)| *index == pad.index());
            let id = known.map(|(_, id)| *id).unwrap_or_else(|| {
                let id = GamepadId(self.next);
                self.next += 1;
                self.known.push((pad.index(), id));
                id
            });
            let (buttons, axes) = (pad.buttons(), pad.axes());
            found.push(read(
                id,
                |index| {
                    let button = buttons.get(index).dyn_into::<Button>();
                    button.map_or(0.0, |button| if button.pressed() { button.value().max(0.51) } else { button.value() } as f32)
                },
                |index| axes.get(index).as_f64().unwrap_or(0.0) as f32,
            ));
        }
        found.sort_unstable_by_key(|pad| pad.id().0);
    }

    pub(crate) fn rumble(&mut self, id: GamepadId, strength: [f32; 2], duration: Duration) {
        let index = self.known.iter().find(|(_, known)| *known == id).map(|(index, _)| *index);
        let Some(pad) = connected().into_iter().find(|pad| Some(pad.index()) == index) else {
            return;
        };
        if let Some(answer) = shake(&pad, strength, duration) {
            let _ = answer.catch(&self.refused);
        }
    }
}

fn connected() -> Vec<Connected> {
    // It fails where the page is not allowed to have gamepads.
    let connected = web_sys::window().and_then(|window| window.navigator().get_gamepads().ok());
    connected
        .iter()
        .flat_map(|list| list.iter())
        .filter_map(|pad: JsValue| pad.dyn_into().ok())
        .filter(|pad: &Connected| pad.connected() && pad.mapping() == GamepadMappingType::Standard)
        .collect()
}

/// Asks the browser to shake `pad`. `None` where it has no way to: not every browser has one, and those that do
/// not agree on it, so it is looked up by name.
fn shake(pad: &Connected, strength: [f32; 2], duration: Duration) -> Option<Promise> {
    let actuator = Reflect::get(pad, &"vibrationActuator".into()).ok()?;
    let method = |name: &str| Reflect::get(&actuator, &name.into()).ok()?.dyn_into::<Function>().ok();
    let answer = if duration.is_zero() {
        method("reset")?.call0(&actuator)
    } else {
        let how = Object::new();
        for (name, value) in [
            ("duration", duration.as_millis() as f64),
            ("strongMagnitude", f64::from(strength[0])),
            ("weakMagnitude", f64::from(strength[1])),
        ] {
            Reflect::set(&how, &name.into(), &value.into()).ok()?;
        }
        method("playEffect")?.call2(&actuator, &"dual-rumble".into(), &how)
    };
    answer.ok()?.dyn_into().ok()
}
