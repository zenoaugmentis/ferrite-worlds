mod geometry;
mod scene;

use geometry::Geometry;
pub use scene::Scene;
use std::sync::Arc;

use crate::gpu_trace::record;

use wgpu::{Backend, Backends, CurrentSurfaceTexture, DeviceType};
use winit::dpi::PhysicalSize;
use winit::event_loop::EventLoopProxy;
use winit::window::Window;

pub fn backends(mode: &str) -> Result<Backends, String> {
    let compiled = wgpu::Instance::enabled_backend_features();
    let requested = match mode {
        "auto" => Backends::VULKAN | Backends::DX12,
        "vulkan" => Backends::VULKAN,
        "dx12" => Backends::DX12,
        _ => return Err("Expected --backend auto|vulkan|dx12".into()),
    };
    let enabled = compiled & requested;
    if enabled.is_empty() {
        return Err(format!("Backend {mode} is unavailable in this build"));
    }
    Ok(enabled)
}

fn priority(kind: DeviceType, backend: Backend) -> (u8, bool) {
    let rank = match kind {
        DeviceType::DiscreteGpu => 0,
        DeviceType::IntegratedGpu => 1,
        DeviceType::VirtualGpu | DeviceType::Other => 2,
        DeviceType::Cpu => 3,
    };
    (rank, backend != Backend::Vulkan)
}

pub enum Frame {
    Presented,
    Suspended,
    Retry,
}

#[derive(Debug, PartialEq, Eq)]
enum SurfaceAction {
    Suspend,
    Reconfigure,
    Reuse,
}

fn surface_action(
    configured: Option<PhysicalSize<u32>>,
    size: PhysicalSize<u32>,
    minimized: bool,
) -> SurfaceAction {
    if minimized || size.width == 0 || size.height == 0 {
        SurfaceAction::Suspend
    } else if configured == Some(size) {
        SurfaceAction::Reuse
    } else {
        SurfaceAction::Reconfigure
    }
}

pub struct Renderer {
    pub window: Arc<Window>,
    instance: wgpu::Instance,
    surface: wgpu::Surface<'static>,
    adapter: wgpu::Adapter,
    device: wgpu::Device,
    queue: wgpu::Queue,
    configured: Option<PhysicalSize<u32>>,
    present_mode: wgpu::PresentMode,
    first_frame: bool,
    surface_lost: bool,
    scene: Scene,
    geometry: Option<Geometry>,
}

impl Renderer {
    pub async fn new(
        window: Arc<Window>,
        backends: Backends,
        errors: EventLoopProxy<String>,
    ) -> Result<Self, String> {
        let present_mode = match std::env::var("FERRITE_PRESENT_MODE").as_deref() {
            Ok("immediate") => wgpu::PresentMode::Immediate,
            Ok("fifo") | Err(std::env::VarError::NotPresent) => wgpu::PresentMode::Fifo,
            _ => return Err("FERRITE_PRESENT_MODE must be fifo or immediate".into()),
        };
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends,
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        let surface = instance
            .create_surface(window.clone())
            .map_err(|e| format!("Cannot create window surface for {backends:?}. Check the graphics driver or try --backend auto. {e}"))?;
        let mut adapters = instance.enumerate_adapters(backends).await;
        adapters.sort_by_key(|a| {
            let info = a.get_info();
            priority(info.device_type, info.backend)
        });
        adapters.retain(|adapter| {
            let info = adapter.get_info();
            let supported = adapter.is_surface_supported(&surface);
            println!(
                "Adapter: {} ({:?}, {:?}), surface={supported}",
                info.name, info.device_type, info.backend
            );
            supported
        });

        for adapter in adapters {
            let info = adapter.get_info();
            let modes = surface.get_capabilities(&adapter).present_modes;
            record(format_args!(
                "{} {:?} modes={modes:?}",
                info.name, info.backend
            ));
            if !modes.contains(&present_mode) {
                return Err(format!(
                    "{present_mode:?} unsupported by {} ({:?}), supported modes: {modes:?}",
                    info.name, info.backend
                ));
            }
            let limits = adapter.limits();
            let required = wgpu::Limits::default().using_resolution(limits.clone());
            if !required.check_limits(&limits) {
                eprintln!("Skipping adapter: insufficient device limits");
                continue;
            }
            let desc = wgpu::DeviceDescriptor {
                label: Some("Ferrite Worlds"),
                required_limits: required,
                ..Default::default()
            };
            let (device, queue) = match adapter.request_device(&desc).await {
                Ok(pair) => pair,
                Err(error) => {
                    eprintln!("Device request failed: {error}");
                    continue;
                }
            };
            let lost = errors.clone();
            device.set_device_lost_callback(move |reason, message| {
                if reason != wgpu::DeviceLostReason::Destroyed {
                    record(format_args!("device lost {reason:?}: {message}"));
                    let _ = lost.send_event(format!("GPU device lost ({reason:?}): {message}"));
                }
            });
            device.on_uncaptured_error(Arc::new(move |error: wgpu::Error| {
                record(format_args!("GPU error: {error}"));
                let _ = errors.send_event(format!("GPU error: {error}"));
            }));
            println!(
                "GPU: {} | {:?} | {:?}",
                info.name, info.backend, info.device_type
            );
            println!("Driver: {} {}", info.driver, info.driver_info);
            println!(
                "Adapter limits: max texture 2D={}, max buffer={} MiB",
                limits.max_texture_dimension_2d,
                limits.max_buffer_size / (1024 * 1024)
            );
            if info.device_type == DeviceType::Cpu {
                eprintln!("Warning: software rendering on CPU");
            }
            return Ok(Self {
                window,
                instance,
                surface,
                adapter,
                device,
                queue,
                configured: None,
                present_mode,
                first_frame: true,
                surface_lost: false,
                scene: Scene::default(),
                geometry: None,
            });
        }
        Err(format!(
            "No usable graphics adapter for {backends:?}. Check your graphics driver or try --backend auto"
        ))
    }

    pub fn select_scene(&mut self, scene: Scene) {
        self.scene = scene;
        println!("Scene: {scene:?}");
        self.window.request_redraw();
    }

    fn invalidate(&mut self) {
        self.configured = None;
    }

    pub fn draw(&mut self) -> Result<Frame, String> {
        let size = self.window.inner_size();
        let action = surface_action(
            self.configured,
            size,
            self.window.is_minimized() == Some(true),
        );
        record(format_args!(
            "surface {action:?} {}x{}",
            size.width, size.height
        ));
        // Minimize is not surface loss. A same-size restore can reuse the swapchain.
        if action == SurfaceAction::Suspend {
            return Ok(Frame::Suspended);
        }
        if action == SurfaceAction::Reconfigure {
            let max = self.device.limits().max_texture_dimension_2d;
            if size.width > max || size.height > max {
                return Err(format!("Window size {size:?} exceeds device limit {max}"));
            }
            let mut config = self
                .surface
                .get_default_config(&self.adapter, size.width, size.height)
                .ok_or("Adapter no longer supports this surface")?;
            config.present_mode = self.present_mode;
            record(format_args!("configure begin {:?}", config.present_mode));
            self.surface.configure(&self.device, &config);
            record(format_args!("configure end"));
            match &mut self.geometry {
                Some(g) if g.format == config.format => g.resize(&self.device, size),
                _ => self.geometry = Some(Geometry::new(&self.device, config.format, size)),
            }
            self.configured = Some(size);
            if self.first_frame {
                println!(
                    "Surface: {}x{} | {:?} | {:?}",
                    size.width, size.height, config.format, config.present_mode
                );
            }
        }

        record(format_args!("acquire begin"));
        let acquired = self.surface.get_current_texture();
        let frame = match acquired {
            CurrentSurfaceTexture::Success(frame) => frame,
            CurrentSurfaceTexture::Suboptimal(frame) => {
                record(format_args!("acquire suboptimal"));
                // Finish presenting this image before reconfiguring on the next redraw.
                self.invalidate();
                frame
            }
            CurrentSurfaceTexture::Timeout | CurrentSurfaceTexture::Occluded => {
                record(format_args!("acquire {acquired:?}"));
                return Ok(Frame::Retry);
            }
            CurrentSurfaceTexture::Outdated => {
                record(format_args!("acquire outdated"));
                self.invalidate();
                return Ok(Frame::Retry);
            }
            CurrentSurfaceTexture::Lost => {
                record(format_args!("acquire lost"));
                if self.surface_lost {
                    return Err("Window surface was lost again before recovery".into());
                }
                self.surface_lost = true;
                self.surface = self
                    .instance
                    .create_surface(self.window.clone())
                    .map_err(|e| format!("Cannot restore surface: {e}"))?;
                self.invalidate();
                return Ok(Frame::Retry);
            }
            CurrentSurfaceTexture::Validation => return Err("Surface validation failed".into()),
        };

        record(format_args!("acquire end"));
        let geometry = self
            .geometry
            .as_ref()
            .ok_or("Missing geometry for configured surface")?;
        let view = frame.texture.create_view(&Default::default());
        let mut encoder = self.device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("Sky and geometry"),
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &geometry.depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Discard,
                    }),
                    stencil_ops: None,
                }),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(sky_color(frame.texture.format())),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            geometry.draw(&mut pass, &self.queue, self.scene);
        }
        record(format_args!("submit begin"));
        self.queue.submit([encoder.finish()]);
        record(format_args!("submit end"));
        self.window.pre_present_notify();
        record(format_args!("present begin"));
        self.queue.present(frame);
        record(format_args!("present end"));
        self.surface_lost = false;
        if self.first_frame {
            println!("First frame presented");
            println!(
                "Scene: {:?} | 0 sky, 1 triangle, 2 square, 3 cube, 4 overlap",
                self.scene
            );
            self.first_frame = false;
        }
        Ok(Frame::Presented)
    }
}

// Target sRGB #80BFFF. An sRGB attachment encodes linear clear values itself.
fn sky_color(format: wgpu::TextureFormat) -> wgpu::Color {
    let (r, g) = if format.has_srgb_suffix() {
        (0.21586, 0.52100)
    } else {
        (128.0 / 255.0, 191.0 / 255.0)
    };
    wgpu::Color {
        r,
        g,
        b: 1.0,
        a: 1.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wgpu::TextureFormat;

    #[test]
    fn restore_keeps_the_existing_configuration_until_size_changes_or_surface_is_invalid() {
        let size = PhysicalSize::new(1280, 720);
        let existing = Some(size);
        use SurfaceAction::*;
        assert_eq!(
            surface_action(existing, PhysicalSize::new(0, 0), false),
            Suspend
        );
        assert_eq!(surface_action(existing, size, true), Suspend);
        assert_eq!(surface_action(existing, size, false), Reuse);
        assert_eq!(
            surface_action(existing, PhysicalSize::new(900, 560), false),
            Reconfigure
        );
        assert_eq!(surface_action(None, size, false), Reconfigure);
    }

    #[test]
    fn auto_prefers_hardware_then_vulkan_for_equal_device_types() {
        let discrete = priority(DeviceType::DiscreteGpu, Backend::Dx12);
        assert!(discrete < priority(DeviceType::Cpu, Backend::Vulkan));
        assert!(discrete < priority(DeviceType::IntegratedGpu, Backend::Vulkan));
        assert!(priority(DeviceType::DiscreteGpu, Backend::Vulkan) < discrete);
    }

    #[test]
    fn explicit_backend_never_enables_a_fallback() {
        assert_eq!(backends("vulkan").unwrap(), Backends::VULKAN);
        #[cfg(target_os = "windows")]
        assert_eq!(backends("dx12").unwrap(), Backends::DX12);
        #[cfg(target_os = "linux")]
        assert!(backends("dx12").is_err());
        assert_eq!(
            backends("auto").unwrap(),
            wgpu::Instance::enabled_backend_features() & (Backends::VULKAN | Backends::DX12)
        );
    }

    #[test]
    fn sky_has_the_same_display_color_on_both_surface_formats() {
        let linear = sky_color(TextureFormat::Bgra8UnormSrgb);
        let encoded = sky_color(TextureFormat::Bgra8Unorm);
        for (channel, srgb, expected) in [
            (linear.r, encoded.r, 128),
            (linear.g, encoded.g, 191),
            (linear.b, encoded.b, 255),
        ] {
            let converted = 1.055 * channel.powf(1.0 / 2.4) - 0.055;
            assert_eq!((converted * 255.0).round() as u8, expected);
            assert_eq!((srgb * 255.0).round() as u8, expected);
        }
        assert_eq!((linear.a, encoded.a), (1.0, 1.0));
    }
}
