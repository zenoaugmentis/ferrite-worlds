use std::error::Error;

use winit::application::ApplicationHandler;
use winit::dpi::PhysicalSize;
use winit::error::OsError;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::window::{Window, WindowId};

const TITLE: &str = "Ferrite Worlds";
const INITIAL_SIZE: PhysicalSize<u32> = PhysicalSize::new(1280, 720);

pub fn run() -> Result<(), Box<dyn Error>> {
    let event_loop =
        EventLoop::new().map_err(|error| format!("Cannot start the window event loop: {error}"))?;
    // Nothing to animate yet. Sleep until the OS sends an event.
    event_loop.set_control_flow(ControlFlow::Wait);
    let mut app = App::default();
    event_loop.run_app(&mut app)?;
    if let Some(error) = app.startup_error {
        return Err(format!("Cannot create the {TITLE} window: {error}").into());
    }
    Ok(())
}

#[derive(Default)]
struct App {
    window: Option<Window>,
    startup_error: Option<OsError>,
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() || event_loop.exiting() {
            return;
        }

        let attributes = Window::default_attributes()
            .with_title(TITLE)
            .with_inner_size(INITIAL_SIZE)
            .with_resizable(true);
        match event_loop.create_window(attributes) {
            Ok(window) => {
                let size = window.inner_size();
                println!("{TITLE} opened ({}x{})", size.width, size.height);
                self.window = Some(window);
            }
            Err(error) => {
                self.startup_error = Some(error);
                event_loop.exit();
            }
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        if self.window.as_ref().map(Window::id) != Some(id) {
            return;
        }
        match event {
            WindowEvent::CloseRequested | WindowEvent::Destroyed => event_loop.exit(),
            WindowEvent::Focused(focused) => println!("Window focused: {focused}"),
            WindowEvent::Resized(size) => {
                println!("Window resized: {}x{}", size.width, size.height)
            }
            _ => {}
        }
    }
}
