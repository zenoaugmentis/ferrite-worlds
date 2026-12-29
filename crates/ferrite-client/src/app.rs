mod controls;

use std::error::Error;
use std::sync::Arc;
use std::time::{Duration, Instant};

use winit::application::ApplicationHandler;
use winit::dpi::PhysicalSize;
use winit::event::{DeviceEvent, DeviceId, ElementState, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::keyboard::PhysicalKey;
use winit::window::{Window, WindowId};

use crate::gpu_trace::record;
use crate::renderer::{Frame, Renderer};
use controls::Controls;

const RESIZE_QUIET: Duration = Duration::from_millis(90);
const TITLE: &str = "Ferrite Worlds";
const INITIAL_SIZE: PhysicalSize<u32> = PhysicalSize::new(1280, 720);

pub fn run(backends: wgpu::Backends) -> Result<(), Box<dyn Error>> {
    let event_loop = EventLoop::with_user_event()
        .build()
        .map_err(|error| format!("Cannot start the window event loop: {error}"))?;
    let mut app = App {
        renderer: None,
        backends,
        errors: event_loop.create_proxy(),
        error: None,
        redraw: Redraw::default(),
        controls: Controls::default(),
    };
    record(format_args!("start {backends:?}"));
    event_loop.run_app(&mut app)?;
    record(format_args!("event loop stopped"));
    drop(app.renderer.take());
    record(format_args!("renderer dropped"));
    if let Some(error) = app.error {
        return Err(error.into());
    }
    Ok(())
}

struct App {
    renderer: Option<Renderer>,
    backends: wgpu::Backends,
    errors: EventLoopProxy<String>,
    error: Option<String>,
    redraw: Redraw,
    controls: Controls,
}

#[derive(Default)]
struct Redraw {
    last_size: Option<PhysicalSize<u32>>,
    zero_size: bool,
    occluded: bool,
    deadline: Option<Instant>,
}

impl Redraw {
    fn visible(&self) -> bool {
        !self.zero_size && !self.occluded
    }

    fn resize(&mut self, size: PhysicalSize<u32>, now: Instant) {
        self.last_size = Some(size);
        self.zero_size = size.width == 0 || size.height == 0;
        // The size in a resize notification can already be stale by the next paint.
        // Skip intermediate swapchain configurations and draw the latest real size.
        self.deadline = self.visible().then_some(now + RESIZE_QUIET);
    }

    fn prepare_frame(&mut self, size: PhysicalSize<u32>, now: Instant) -> bool {
        if !self.due(now) {
            return false;
        }
        // A queued redraw can observe a new physical size before Resized arrives.
        // Apply the same quiet period even when no resize notification follows.
        if self.last_size.is_some_and(|last| last != size) {
            self.resize(size, now);
            return false;
        }
        self.last_size = Some(size);
        self.deadline = None;
        true
    }

    fn due(&self, now: Instant) -> bool {
        self.visible() && self.deadline.is_none_or(|deadline| now >= deadline)
    }

    fn set_occluded(&mut self, hidden: bool) {
        self.occluded = hidden;
        if hidden {
            self.deadline = None;
        }
    }
}

impl App {
    fn fail(&mut self, event_loop: &ActiveEventLoop, error: String) {
        record(format_args!("fatal: {error}"));
        self.error.get_or_insert(error);
        event_loop.exit();
    }
}

impl ApplicationHandler<String> for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.renderer.is_some() || event_loop.exiting() {
            return;
        }

        let attributes = Window::default_attributes()
            .with_title(TITLE)
            .with_inner_size(INITIAL_SIZE)
            .with_resizable(true);
        let window = match event_loop.create_window(attributes) {
            Ok(window) => Arc::new(window),
            Err(error) => {
                return self.fail(
                    event_loop,
                    format!("Cannot create the {TITLE} window: {error}"),
                );
            }
        };
        let size = window.inner_size();
        println!("{TITLE} opened ({}x{})", size.width, size.height);
        match pollster::block_on(Renderer::new(window, self.backends, self.errors.clone())) {
            Ok(renderer) => {
                renderer.window.request_redraw();
                self.renderer = Some(renderer);
            }
            Err(error) => self.fail(event_loop, error),
        }
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, error: String) {
        self.fail(event_loop, error);
    }

    fn device_event(&mut self, _: &ActiveEventLoop, _: DeviceId, event: DeviceEvent) {
        if let DeviceEvent::MouseMotion { delta } = event {
            self.controls.mouse_motion(delta);
        }
    }

    fn exiting(&mut self, _: &ActiveEventLoop) {
        if let Some(renderer) = &self.renderer {
            self.controls.release(&renderer.window);
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        let Some(renderer) = &mut self.renderer else {
            return;
        };
        if renderer.window.id() != id || event_loop.exiting() {
            return;
        }
        match event {
            WindowEvent::CloseRequested | WindowEvent::Destroyed => {
                record(format_args!("close"));
                event_loop.exit();
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } if self.redraw.visible() => self.controls.capture(&renderer.window),
            WindowEvent::KeyboardInput {
                event,
                is_synthetic: false,
                ..
            } if !event.repeat => {
                if let PhysicalKey::Code(key) = event.physical_key {
                    self.controls
                        .key(&renderer.window, key, event.state.is_pressed());
                }
            }
            WindowEvent::Focused(focused) => {
                record(format_args!("focus={focused}"));
                if !focused {
                    self.controls.release(&renderer.window);
                } else if self.redraw.due(Instant::now()) {
                    renderer.window.request_redraw();
                }
            }
            WindowEvent::Resized(size) => {
                record(format_args!("resize {}x{}", size.width, size.height));
                self.redraw.resize(size, Instant::now());
                if !self.redraw.visible() {
                    self.controls.release(&renderer.window);
                }
            }
            WindowEvent::Occluded(hidden) => {
                record(format_args!("occluded={hidden}"));
                self.redraw.set_occluded(hidden);
                if hidden {
                    self.controls.release(&renderer.window);
                }
                if self.redraw.due(Instant::now()) {
                    renderer.window.request_redraw();
                }
            }
            WindowEvent::ScaleFactorChanged { .. } if self.redraw.due(Instant::now()) => {
                renderer.window.request_redraw();
            }
            WindowEvent::RedrawRequested => {
                let size = renderer.window.inner_size();
                if !self.redraw.prepare_frame(size, Instant::now()) {
                    if !self.redraw.visible() {
                        self.controls.release(&renderer.window);
                    }
                    return;
                }
                record(format_args!("redraw"));
                self.controls.step();
                match renderer.draw(size, self.controls.scene, self.controls.camera) {
                    Ok(Frame::Presented) => self.controls.presented(&renderer.window),
                    Ok(Frame::Suspended) => self.controls.release(&renderer.window),
                    Ok(Frame::Retry) => {
                        self.redraw.deadline = Some(Instant::now() + Duration::from_millis(100))
                    }
                    Err(error) => self.fail(event_loop, error),
                }
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        // Flight requests the next frame only after presentation. Defer retries and resize bursts.
        if let Some(deadline) = self.redraw.deadline {
            if Instant::now() < deadline {
                event_loop.set_control_flow(ControlFlow::WaitUntil(deadline));
                return;
            }
            self.redraw.deadline = None;
            if let Some(renderer) = &self.renderer {
                renderer.window.request_redraw();
            }
        }
        event_loop.set_control_flow(ControlFlow::Wait);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hidden_window_cancels_retry_until_both_conditions_clear() {
        let mut state = Redraw {
            deadline: Some(Instant::now()),
            ..Default::default()
        };
        state.set_occluded(true);
        assert!(state.deadline.is_none());
        state.resize(INITIAL_SIZE, Instant::now());
        assert!(!state.visible());
        state.resize(PhysicalSize::new(0, 0), Instant::now());
        state.set_occluded(false);
        assert!(!state.visible());
        state.resize(INITIAL_SIZE, Instant::now());
        assert!(state.visible());
    }

    #[test]
    fn resize_burst_defers_paint_until_last_event_settles() {
        let start = Instant::now();
        let mut state = Redraw::default();
        for (i, (width, height)) in [(1280, 720), (1196, 695), (832, 528), (886, 532)]
            .into_iter()
            .enumerate()
        {
            let at = start + Duration::from_millis(i as u64 * 30);
            state.resize(PhysicalSize::new(width, height), at);
            state.set_occluded(false);
            assert!(!state.due(at));
        }
        let last = start + Duration::from_millis(90);
        assert!(!state.due(last + RESIZE_QUIET - Duration::from_millis(1)));
        assert!(state.due(last + RESIZE_QUIET));
    }

    #[test]
    fn paint_before_resize_notification_waits_for_the_settled_size() {
        let start = Instant::now();
        let mut state = Redraw::default();
        assert!(state.prepare_frame(INITIAL_SIZE, start));
        let intermediate = PhysicalSize::new(1280, 719);
        assert!(!state.prepare_frame(intermediate, start));
        let last = start + Duration::from_millis(29);
        let final_size = PhysicalSize::new(886, 532);
        state.resize(final_size, last);
        assert!(!state.prepare_frame(final_size, start + RESIZE_QUIET));
        assert!(state.prepare_frame(final_size, last + RESIZE_QUIET));
        assert!(state.deadline.is_none());
        let next = last + Duration::from_secs(1);
        assert!(!state.prepare_frame(INITIAL_SIZE, next));
        assert!(state.prepare_frame(INITIAL_SIZE, next + RESIZE_QUIET));
    }

    #[test]
    fn zero_extent_cancels_pending_frame() {
        for size in [PhysicalSize::new(0, 720), PhysicalSize::new(1280, 0)] {
            let mut state = Redraw {
                deadline: Some(Instant::now()),
                ..Default::default()
            };
            state.resize(size, Instant::now());
            assert!(!state.visible());
            assert!(state.deadline.is_none());
        }
    }
}
