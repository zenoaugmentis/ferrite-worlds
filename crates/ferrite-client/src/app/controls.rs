use std::collections::HashSet;
use std::time::{Duration, Instant};

use glam::Vec3;
use winit::keyboard::KeyCode;
use winit::window::{CursorGrabMode, Window};

use super::TITLE;
use crate::camera::Camera;
use crate::renderer::Scene;

pub(super) struct Controls {
    pub scene: Scene,
    pub camera: Camera,
    flight: Option<Flight>,
}

// Dropping a capture session also drops held keys, timers and frame counters.
struct Flight {
    held: HashSet<KeyCode>,
    last_step: Instant,
    sample_start: Instant,
    frames: u32,
}

impl Flight {
    fn new(now: Instant) -> Self {
        Self {
            held: HashSet::new(),
            last_step: now,
            sample_start: now,
            frames: 0,
        }
    }

    fn step(&mut self, camera: &mut Camera, now: Instant) {
        // Avoid jumping after a blocked frame, resize, or debugger pause.
        let dt = now.duration_since(self.last_step).as_secs_f32().min(0.1);
        self.last_step = now;
        if self.held.is_empty() {
            return;
        }
        let down = |key| self.held.contains(&key);
        let axis = |positive: bool, negative: bool| (positive as i8 - negative as i8) as f32;
        let input = Vec3::new(
            axis(down(KeyCode::KeyD), down(KeyCode::KeyA)),
            axis(
                down(KeyCode::Space),
                down(KeyCode::ShiftLeft) || down(KeyCode::ShiftRight),
            ),
            axis(down(KeyCode::KeyW), down(KeyCode::KeyS)),
        );
        let speed = if down(KeyCode::ControlLeft) || down(KeyCode::ControlRight) {
            6.0
        } else {
            2.0
        };
        camera.fly(input, dt * speed);
    }

    fn presented(&mut self, now: Instant) -> Option<(f64, f64)> {
        self.frames += 1;
        let elapsed = now.duration_since(self.sample_start);
        if elapsed < Duration::from_secs(1) {
            return None;
        }
        let fps = f64::from(self.frames) / elapsed.as_secs_f64();
        self.frames = 0;
        self.sample_start = now;
        Some((fps, 1000.0 / fps))
    }
}

impl Default for Controls {
    fn default() -> Self {
        let scene = Scene::default();
        Self {
            scene,
            camera: scene.camera(),
            flight: None,
        }
    }
}

impl Controls {
    pub fn capture(&mut self, window: &Window) {
        if self.flight.is_some() || !window.has_focus() {
            return;
        }
        if let Err(error) = window
            .set_cursor_grab(CursorGrabMode::Locked)
            .or_else(|_| window.set_cursor_grab(CursorGrabMode::Confined))
        {
            eprintln!("Cannot capture cursor: {error}");
            return;
        }
        window.set_cursor_visible(false);
        self.flight = Some(Flight::new(Instant::now()));
        window.set_title("Ferrite Worlds | Fly | Esc to release");
        window.request_redraw();
    }

    pub fn release(&mut self, window: &Window) {
        if self.flight.take().is_none() {
            return;
        }
        if let Err(error) = window.set_cursor_grab(CursorGrabMode::None) {
            eprintln!("Cannot release cursor: {error}");
        }
        window.set_cursor_visible(true);
        window.set_title(TITLE);
    }

    pub fn mouse_motion(&mut self, delta: (f64, f64)) {
        if self.flight.is_some() {
            self.camera.turn(delta);
        }
    }

    pub fn key(&mut self, window: &Window, key: KeyCode, pressed: bool) {
        if pressed {
            let scene = match key {
                KeyCode::Digit0 | KeyCode::Numpad0 => Some(Scene::Sky),
                KeyCode::Digit1 | KeyCode::Numpad1 => Some(Scene::Triangle),
                KeyCode::Digit2 | KeyCode::Numpad2 => Some(Scene::Square),
                KeyCode::Digit3 | KeyCode::Numpad3 => Some(Scene::Cube),
                KeyCode::Digit4 | KeyCode::Numpad4 => Some(Scene::Overlap),
                KeyCode::KeyR => Some(self.scene),
                KeyCode::Escape => return self.release(window),
                _ => None,
            };
            if let Some(scene) = scene {
                self.scene = scene;
                self.camera = scene.camera();
                if let Some(flight) = &mut self.flight {
                    flight.held.clear();
                    flight.last_step = Instant::now();
                }
                println!("Scene: {scene:?}");
                window.request_redraw();
                return;
            }
        }
        if let Some(flight) = &mut self.flight {
            // Integrate up to the transition, including taps shorter than one frame.
            flight.step(&mut self.camera, Instant::now());
            if pressed {
                flight.held.insert(key);
            } else {
                flight.held.remove(&key);
            }
        }
    }

    pub fn step(&mut self) {
        if let Some(flight) = &mut self.flight {
            flight.step(&mut self.camera, Instant::now());
        }
    }

    pub fn presented(&mut self, window: &Window) {
        if let Some(flight) = &mut self.flight {
            if let Some((fps, ms)) = flight.presented(Instant::now()) {
                window.set_title(&format!(
                    "{TITLE} | {fps:.1} FPS | {ms:.2} ms | Esc to release"
                ));
            }
            window.request_redraw();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Mat4;

    fn simulate(keys: &[KeyCode], frames: u32) -> Mat4 {
        let start = Instant::now();
        let mut flight = Flight::new(start);
        flight.held.extend(keys.iter().copied());
        let mut camera = Camera::looking_at(Vec3::ZERO, Vec3::NEG_Z);
        for frame in 1..=frames {
            let at = start + Duration::from_secs_f64(frame as f64 / frames as f64);
            flight.step(&mut camera, at);
        }
        camera.view_projection(1.0)
    }

    fn from_position(position: Vec3) -> Mat4 {
        Camera::looking_at(position, position - Vec3::Z).view_projection(1.0)
    }

    #[test]
    fn one_second_of_flight_has_the_same_distance_at_different_frame_rates() {
        for frames in [30, 60, 144, 240] {
            assert!(
                simulate(&[KeyCode::KeyW], frames).abs_diff_eq(from_position(-2.0 * Vec3::Z), 1e-4)
            );
            assert!(
                simulate(&[KeyCode::ControlLeft, KeyCode::KeyD], frames)
                    .abs_diff_eq(from_position(6.0 * Vec3::X), 1e-4)
            );
        }
    }

    #[test]
    fn opposite_inputs_cancel_and_a_stall_does_not_teleport() {
        use KeyCode::*;
        assert!(
            simulate(&[KeyW, KeyS, KeyA, KeyD, Space, ShiftLeft], 60)
                .abs_diff_eq(from_position(Vec3::ZERO), 1e-6)
        );
        assert!(simulate(&[KeyW], 1).abs_diff_eq(from_position(-0.2 * Vec3::Z), 1e-6));
    }

    #[test]
    fn uncaptured_motion_is_ignored_and_a_new_session_has_no_keys() {
        let mut controls = Controls::default();
        let initial = controls.camera.view_projection(1.0);
        controls.mouse_motion((100.0, 70.0));
        assert_eq!(initial, controls.camera.view_projection(1.0));
        controls.flight = Some(Flight::new(Instant::now()));
        controls.mouse_motion((100.0, 70.0));
        assert_ne!(initial, controls.camera.view_projection(1.0));
        controls.flight.as_mut().unwrap().held.insert(KeyCode::KeyW);
        controls.flight = Some(Flight::new(Instant::now()));
        let view = controls.camera.view_projection(1.0);
        controls.flight.as_mut().unwrap().step(
            &mut controls.camera,
            Instant::now() + Duration::from_millis(50),
        );
        assert_eq!(controls.camera.view_projection(1.0), view);
    }

    #[test]
    fn rate_uses_presented_frames_and_actual_elapsed_time() {
        let start = Instant::now();
        let mut flight = Flight::new(start);
        for i in 1..50 {
            assert!(
                flight
                    .presented(start + Duration::from_millis(20 * i))
                    .is_none()
            );
        }
        let sample = flight.presented(start + Duration::from_millis(1250));
        assert_eq!(sample, Some((40.0, 25.0)));
        assert_eq!(
            flight.presented(start + Duration::from_millis(2250)),
            Some((1.0, 1000.0))
        );
    }
}
