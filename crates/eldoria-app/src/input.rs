//! Raw input bookkeeping (keys + mouse buttons).

use std::collections::HashSet;

use winit::event::{ElementState, MouseButton};
use winit::keyboard::KeyCode;

/// Tracks held keys and buttons.
#[derive(Debug, Default)]
pub struct InputState {
    keys: HashSet<KeyCode>,
    mouse: HashSet<MouseButton>,
}

impl InputState {
    pub fn set_key(&mut self, key: KeyCode, state: ElementState) {
        match state {
            ElementState::Pressed => {
                self.keys.insert(key);
            }
            ElementState::Released => {
                self.keys.remove(&key);
            }
        }
    }

    pub fn set_mouse(&mut self, button: MouseButton, state: ElementState) {
        match state {
            ElementState::Pressed => {
                self.mouse.insert(button);
            }
            ElementState::Released => {
                self.mouse.remove(&button);
            }
        }
    }

    pub fn key_down(&self, key: KeyCode) -> bool {
        self.keys.contains(&key)
    }

    pub fn mouse_down(&self, button: MouseButton) -> bool {
        self.mouse.contains(&button)
    }

    /// Forward movement axis: +1 forward (W), -1 backward (S).
    pub fn move_forward(&self) -> f32 {
        (self.key_down(KeyCode::KeyW) as i32 - self.key_down(KeyCode::KeyS) as i32) as f32
    }

    /// Strafe axis: +1 right (D), -1 left (A).
    pub fn move_strafe(&self) -> f32 {
        (self.key_down(KeyCode::KeyD) as i32 - self.key_down(KeyCode::KeyA) as i32) as f32
    }
}

/// Hotbar digit for a key code (0..=9).
pub fn digit_of(key: KeyCode) -> Option<usize> {
    match key {
        KeyCode::Digit1 => Some(0),
        KeyCode::Digit2 => Some(1),
        KeyCode::Digit3 => Some(2),
        KeyCode::Digit4 => Some(3),
        KeyCode::Digit5 => Some(4),
        KeyCode::Digit6 => Some(5),
        KeyCode::Digit7 => Some(6),
        KeyCode::Digit8 => Some(7),
        KeyCode::Digit9 => Some(8),
        KeyCode::Digit0 => Some(9),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn movement_axes() {
        let mut i = InputState::default();
        i.set_key(KeyCode::KeyW, ElementState::Pressed);
        assert_eq!(i.move_forward(), 1.0);
        assert_eq!(i.move_strafe(), 0.0);
        i.set_key(KeyCode::KeyS, ElementState::Pressed);
        assert_eq!(i.move_forward(), 0.0);
        i.set_key(KeyCode::KeyA, ElementState::Pressed);
        assert_eq!(i.move_strafe(), -1.0);
        i.set_key(KeyCode::KeyW, ElementState::Released);
        assert_eq!(i.move_forward(), -1.0);
    }
}
