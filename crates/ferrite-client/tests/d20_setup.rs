use std::sync::Arc;

use winit::window::Window;

#[test]
fn window_can_back_an_owned_surface() {
    // Check handle compatibility without creating a window on headless CI.
    fn accepts_window<T: Into<wgpu::SurfaceTarget<'static>>>() {}
    accepts_window::<Arc<Window>>();
}

#[test]
fn native_backends_are_compiled_in() {
    let backends = wgpu::Instance::enabled_backend_features();
    assert!(backends.contains(wgpu::Backends::VULKAN));
    #[cfg(target_os = "windows")]
    assert!(backends.contains(wgpu::Backends::DX12));
}
