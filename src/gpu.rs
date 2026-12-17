//! Putting frames on the screen with the GPU, through wgpu: Vulkan where
//! there is a driver for it (NVIDIA, AMD and Intel alike), OpenGL where
//! not. What is drawn is kept in a texture on the card; each frame only
//! the parts that changed are sent to it, and it is drawn to the window
//! at the screen's pace. Without a GPU to use, jot puts its frames up
//! with the CPU as before.

use winit::window::Window;

use crate::canvas::Canvas;
use crate::layout::Rect;

const SHADER: &str = r#"
@group(0) @binding(0) var frame: texture_2d<f32>;

@vertex
fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    // One triangle over the whole window.
    let p = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4<f32>(p * 2.0 - 1.0, 0.0, 1.0);
}

@fragment
fn fs(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    let c = textureLoad(frame, vec2<i32>(at.xy), 0);
    return vec4<f32>(c.rgb, 1.0);
}
"#;

/// A vertical pixel shift inside `rect` (`dy < 0` moves content up, `dy > 0`
/// moves content down) executed directly in GPU VRAM before uploading only the
/// newly exposed damage rows.
#[derive(Clone, Copy, Debug)]
pub struct ScrollCopy {
    pub rect: Rect,
    pub dy: i32,
}

pub struct Gpu {
    surface: wgpu::Surface<'static>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    texture: wgpu::Texture,
    scroll_tmp: Option<wgpu::Texture>,
    /// Reusable staging buffer + CPU staging vec for single-submit scroll+damage uploads.
    stage_buf: Option<(wgpu::Buffer, u64)>,
    stage_cpu: Vec<u8>,
    bind: wgpu::BindGroup,
    /// What the card has, and a name for it, for --debug.
    pub name: String,
}

/// GPU adapter and device initialized on a background thread so window
/// startup shows its first frame immediately via the CPU without blocking
/// ~240 ms on Vulkan/driver discovery.
pub struct GpuReady {
    instance: wgpu::Instance,
    adapter: wgpu::Adapter,
    device: wgpu::Device,
    queue: wgpu::Queue,
    module: wgpu::ShaderModule,
    layout: wgpu::BindGroupLayout,
    pipeline_layout: wgpu::PipelineLayout,
    info: wgpu::AdapterInfo,
}

/// Initializes wgpu instance, adapter, device, and shader module on a background
/// thread and invokes `done` when ready (or `None` if no hardware GPU is usable).
pub fn init_async(display: winit::event_loop::OwnedDisplayHandle, done: impl FnOnce(Option<GpuReady>) + Send + 'static) {
    let _ = std::thread::Builder::new().name("gpu-init".into()).spawn(move || {
        let fail = |at: &str| {
            if crate::debug() {
                eprintln!("no GPU: {at}");
            }
        };
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_with_display_handle_from_env(Box::new(display)));
        let adapter = match pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::LowPower,
            compatible_surface: None,
            force_fallback_adapter: false,
            apply_limit_buckets: false,
        })) {
            Ok(a) => a,
            Err(e) => {
                fail(&format!("adapter: {e}"));
                done(None);
                return;
            }
        };
        let info = adapter.get_info();
        if info.device_type == wgpu::DeviceType::Cpu && std::env::var_os("JOT_GPU_ANY").is_none() {
            fail(&format!("{} is the CPU", info.name));
            done(None);
            return;
        }
        let (device, queue) = match pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())) {
            Ok(dq) => dq,
            Err(e) => {
                fail(&format!("device: {e}"));
                done(None);
                return;
            }
        };
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("present"), source: wgpu::ShaderSource::Wgsl(SHADER.into()) });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("frame"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: false }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false },
                count: None,
            }],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("present"), bind_group_layouts: &[Some(&layout)], ..Default::default() });
        done(Some(GpuReady { instance, adapter, device, queue, module, layout, pipeline_layout, info }));
    });
}

impl Gpu {
    /// Finishes GPU setup on the main thread from a background-initialized
    /// `GpuReady`, attaching it to `window`.
    ///
    /// # Safety
    /// The window must outlive what this returns.
    pub unsafe fn from_ready(ready: GpuReady, window: &Window, width: u32, height: u32) -> Option<Gpu> {
        let fail = |at: &str| {
            if crate::debug() {
                eprintln!("no GPU: {at}");
            }
        };
        let Ok(target) = wgpu::SurfaceTargetUnsafe::from_window(window) else { fail("no window handle"); return None };
        let surface = match ready.instance.create_surface_unsafe(target) {
            Ok(s) => s,
            Err(e) => {
                fail(&format!("surface: {e}"));
                return None;
            }
        };
        if !ready.adapter.is_surface_supported(&surface) {
            fail("adapter does not support surface");
            return None;
        }
        let mut config = surface.get_default_config(&ready.adapter, width.max(1), height.max(1))?;
        let caps = surface.get_capabilities(&ready.adapter);
        if let Some(f) = caps.formats.iter().find(|f| !f.is_srgb()) {
            config.format = *f;
        }
        config.present_mode = if caps.present_modes.contains(&wgpu::PresentMode::Mailbox) { wgpu::PresentMode::Mailbox } else { wgpu::PresentMode::AutoVsync };
        config.desired_maximum_frame_latency = 1;
        surface.configure(&ready.device, &config);
        let pipeline = ready.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("present"),
            layout: Some(&ready.pipeline_layout),
            vertex: wgpu::VertexState { module: &ready.module, entry_point: Some("vs"), buffers: &[], compilation_options: Default::default() },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &ready.module,
                entry_point: Some("fs"),
                targets: &[Some(wgpu::ColorTargetState { format: config.format, blend: None, write_mask: wgpu::ColorWrites::ALL })],
                compilation_options: Default::default(),
            }),
            multiview_mask: None,
            cache: None,
        });
        let (texture, bind) = Self::frame(&ready.device, &ready.layout, config.width, config.height);
        let name = format!("{} ({:?}, {:?})", ready.info.name, ready.info.backend, config.present_mode);
        Some(Gpu { surface, device: ready.device, queue: ready.queue, config, pipeline, layout: ready.layout, texture, scroll_tmp: None, stage_buf: None, stage_cpu: Vec::new(), bind, name })
    }

    /// A GPU to draw `window` with, or None when there is none to use.
    ///
    /// # Safety
    /// The window must outlive what this returns.
    #[allow(dead_code)]
    pub unsafe fn new(window: &Window, display: winit::event_loop::OwnedDisplayHandle, width: u32, height: u32) -> Option<Gpu> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_with_display_handle_from_env(Box::new(display)));
        let fail = |at: &str| {
            if crate::debug() {
                eprintln!("no GPU: {at}");
            }
        };
        let Ok(target) = wgpu::SurfaceTargetUnsafe::from_window(window) else { fail("no window handle"); return None };
        let surface = match instance.create_surface_unsafe(target) {
            Ok(s) => s,
            Err(e) => {
                fail(&format!("surface: {e}"));
                return None;
            }
        };
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::LowPower,
            compatible_surface: Some(&surface),
            force_fallback_adapter: false,
            apply_limit_buckets: false,
        }))
        .map_err(|e| fail(&format!("adapter: {e}")))
        .ok()?;
        let info = adapter.get_info();
        // A GPU done in software is slower than jot's own drawing.
        if info.device_type == wgpu::DeviceType::Cpu && std::env::var_os("JOT_GPU_ANY").is_none() {
            fail(&format!("{} is the CPU", info.name));
            return None;
        }
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).map_err(|e| fail(&format!("device: {e}"))).ok()?;
        let mut config = surface.get_default_config(&adapter, width.max(1), height.max(1))?;
        // The frame's colors go to the screen as they are, with no sRGB
        // conversion on the way.
        let caps = surface.get_capabilities(&adapter);
        if let Some(f) = caps.formats.iter().find(|f| !f.is_srgb()) {
            config.format = *f;
        }
        // A frame on the screen at the next refresh, not queued behind
        // others: Mailbox where the card has it (the newest frame shown, no
        // tearing, and drawing never waits on the screen), else vsync with
        // one frame in hand. Vsync's default two had a row lit under the
        // pointer reach the screen two refreshes late, and a frame drawn
        // while two waited held up the window until the screen took one.
        config.present_mode = if caps.present_modes.contains(&wgpu::PresentMode::Mailbox) { wgpu::PresentMode::Mailbox } else { wgpu::PresentMode::AutoVsync };
        config.desired_maximum_frame_latency = 1;
        surface.configure(&device, &config);
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("present"), source: wgpu::ShaderSource::Wgsl(SHADER.into()) });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("frame"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: false }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false },
                count: None,
            }],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("present"), bind_group_layouts: &[Some(&layout)], ..Default::default() });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("present"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState { module: &module, entry_point: Some("vs"), buffers: &[], compilation_options: Default::default() },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs"),
                targets: &[Some(wgpu::ColorTargetState { format: config.format, blend: None, write_mask: wgpu::ColorWrites::ALL })],
                compilation_options: Default::default(),
            }),
            multiview_mask: None,
            cache: None,
        });
        let (texture, bind) = Self::frame(&device, &layout, config.width, config.height);
        let name = format!("{} ({:?}, {:?})", info.name, info.backend, config.present_mode);
        Some(Gpu { surface, device, queue, config, pipeline, layout, texture, scroll_tmp: None, stage_buf: None, stage_cpu: Vec::new(), bind, name })
    }

    fn frame(device: &wgpu::Device, layout: &wgpu::BindGroupLayout, width: u32, height: u32) -> (wgpu::Texture, wgpu::BindGroup) {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("frame"),
            size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            // The canvas's 0x00RRGGBB, little-endian, is B, G, R, then 0.
            format: wgpu::TextureFormat::Bgra8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("frame"), layout, entries: &[wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&view) }] });
        (texture, bind)
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        let (width, height) = (width.max(1), height.max(1));
        if (width, height) == (self.config.width, self.config.height) {
            return;
        }
        self.config.width = width;
        self.config.height = height;
        self.surface.configure(&self.device, &self.config);
        // The frame's texture is only made again when the window outgrows
        // it, and then with room to spare: the shader reads it pixel for
        // pixel from the top left, so a larger one serves as well, and a
        // drag at the window's edge does not make one each frame.
        let (tw, th) = (self.texture.width(), self.texture.height());
        if width > tw || height > th {
            let most = self.device.limits().max_texture_dimension_2d;
            let room = |n: u32, had: u32| n.max(had).next_multiple_of(256).min(most).max(n);
            (self.texture, self.bind) = Self::frame(&self.device, &self.layout, room(width, tw), room(height, th));
        }
    }

    /// The parts of `canvas` that changed sent to the card, and the whole
    /// of it drawn to the window. False when the window could not be drawn
    /// to this time.
    pub fn present(&mut self, canvas: &Canvas, damage: &[Rect], scrolls: &[ScrollCopy]) -> bool {
        if damage.is_empty() && scrolls.is_empty() {
            return true;
        }
        if (canvas.width as u32, canvas.height as u32) != (self.config.width, self.config.height) {
            self.resize(canvas.width as u32, canvas.height as u32);
        }
        let bytes = unsafe { std::slice::from_raw_parts(canvas.pixels.as_ptr() as *const u8, canvas.pixels.len() * 4) };
        let row = canvas.width as u32 * 4;
        // Coalesce vertically adjacent or overlapping damage rects sharing the
        // same horizontal span `[x0, x1)` (e.g. consecutive dirty terminal rows).
        let mut coalesced: [(u32, u32, u32, u32); 16] = [(0, 0, 0, 0); 16];
        let mut coalesced_n = 0usize;
        let mut coalesced_extra: Vec<(u32, u32, u32, u32)> = Vec::new();
        let mut pending: Option<(u32, u32, u32, u32)> = None;
        let mut push_rect = |r: (u32, u32, u32, u32)| {
            if coalesced_n < coalesced.len() {
                coalesced[coalesced_n] = r;
                coalesced_n += 1;
            } else {
                coalesced_extra.push(r);
            }
        };
        for d in damage {
            let x0 = d.x.clamp(0, canvas.width) as u32;
            let x1 = (d.x + d.w).clamp(0, canvas.width) as u32;
            let y0 = d.y.clamp(0, canvas.height) as u32;
            let y1 = (d.y + d.h).clamp(0, canvas.height) as u32;
            if x0 >= x1 || y0 >= y1 {
                continue;
            }
            if let Some((px0, py0, px1, py1)) = pending {
                if px0 == x0 && px1 == x1 && y0 <= py1 && y1 >= py0 {
                    pending = Some((px0, py0.min(y0), px1, py1.max(y1)));
                    continue;
                }
                push_rect((px0, py0, px1, py1));
            }
            pending = Some((x0, y0, x1, y1));
        }
        if let Some(r) = pending {
            push_rect(r);
        }

        // Check whether any scroll copy is actually non-empty.
        let mut max_w = 0u32;
        let mut max_h = 0u32;
        for s in scrolls {
            let x0 = s.rect.x.clamp(0, canvas.width);
            let x1 = (s.rect.x + s.rect.w).clamp(0, canvas.width);
            let y0 = s.rect.y.clamp(0, canvas.height);
            let y1 = (s.rect.y + s.rect.h).clamp(0, canvas.height);
            let shift = s.dy.abs();
            if x1 > x0 && y1 - y0 > shift && shift > 0 {
                max_w = max_w.max((x1 - x0) as u32);
                max_h = max_h.max((y1 - y0 - shift) as u32);
            }
        }
        let has_scroll = max_w > 0 && max_h > 0;
        let mut encoder = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("present") });
        let mut has_gpu_ops = false;

        if has_scroll {
            let need_alloc = self.scroll_tmp.as_ref().is_none_or(|t| t.width() < max_w || t.height() < max_h);
            if need_alloc {
                let most = self.device.limits().max_texture_dimension_2d;
                let tw = max_w.next_multiple_of(256).min(most).max(max_w);
                let th = max_h.next_multiple_of(256).min(most).max(max_h);
                self.scroll_tmp = Some(self.device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("scroll_tmp"),
                    size: wgpu::Extent3d { width: tw, height: th, depth_or_array_layers: 1 },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::Bgra8Unorm,
                    usage: wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::COPY_SRC,
                    view_formats: &[],
                }));
            }
            if let Some(tmp) = &self.scroll_tmp {
                for s in scrolls {
                    let x0 = s.rect.x.clamp(0, canvas.width);
                    let x1 = (s.rect.x + s.rect.w).clamp(0, canvas.width);
                    let y0 = s.rect.y.clamp(0, canvas.height);
                    let y1 = (s.rect.y + s.rect.h).clamp(0, canvas.height);
                    let shift = s.dy.abs();
                    if x1 <= x0 || y1 - y0 <= shift || shift == 0 {
                        continue;
                    }
                    let (src_y, dst_y) = if s.dy < 0 { ((y0 + shift) as u32, y0 as u32) } else { (y0 as u32, (y0 + shift) as u32) };
                    let size = wgpu::Extent3d { width: (x1 - x0) as u32, height: (y1 - y0 - shift) as u32, depth_or_array_layers: 1 };
                    encoder.copy_texture_to_texture(
                        wgpu::TexelCopyTextureInfo { texture: &self.texture, mip_level: 0, origin: wgpu::Origin3d { x: x0 as u32, y: src_y, z: 0 }, aspect: wgpu::TextureAspect::All },
                        wgpu::TexelCopyTextureInfo { texture: tmp, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
                        size,
                    );
                    encoder.copy_texture_to_texture(
                        wgpu::TexelCopyTextureInfo { texture: tmp, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
                        wgpu::TexelCopyTextureInfo { texture: &self.texture, mip_level: 0, origin: wgpu::Origin3d { x: x0 as u32, y: dst_y, z: 0 }, aspect: wgpu::TextureAspect::All },
                        size,
                    );
                    has_gpu_ops = true;
                }
            }
            // Stage newly exposed damage rows into a reusable GPU buffer and copy
            // them in the SAME CommandEncoder right after the scroll copies (1 submit!).
            let all_rects = coalesced[..coalesced_n].iter().chain(coalesced_extra.iter());
            let mut total_stage: usize = 0;
            for &(x0, y0, x1, y1) in all_rects.clone() {
                let padded_row = ((x1 - x0) * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT) as usize;
                total_stage += padded_row * (y1 - y0) as usize;
            }
            if total_stage > 0 {
                let need_len = total_stage as u64;
                if self.stage_buf.as_ref().is_none_or(|(_, cap)| *cap < need_len) {
                    let cap = need_len.next_power_of_two().max(64 * 1024);
                    let buf = self.device.create_buffer(&wgpu::BufferDescriptor {
                        label: Some("scroll_stage"),
                        size: cap,
                        usage: wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST,
                        mapped_at_creation: false,
                    });
                    self.stage_buf = Some((buf, cap));
                }
                if let Some((buf, _)) = &self.stage_buf {
                    // Zero-copy fast path: single full-width 256B-aligned damage band uploads
                    // directly from `bytes` without copying through `stage_cpu`.
                    let cw = canvas.width as u32;
                    if coalesced_n == 1 && coalesced_extra.is_empty() && coalesced[0].0 == 0 && coalesced[0].2 == cw && row % wgpu::COPY_BYTES_PER_ROW_ALIGNMENT == 0 {
                        let (_, y0, _, y1) = coalesced[0];
                        let h = y1 - y0;
                        let start = (y0 * row) as usize;
                        let end = (y1 * row) as usize;
                        self.queue.write_buffer(buf, 0, &bytes[start..end]);
                        encoder.copy_buffer_to_texture(
                            wgpu::TexelCopyBufferInfo {
                                buffer: buf,
                                layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: None },
                            },
                            wgpu::TexelCopyTextureInfo { texture: &self.texture, mip_level: 0, origin: wgpu::Origin3d { x: 0, y: y0, z: 0 }, aspect: wgpu::TextureAspect::All },
                            wgpu::Extent3d { width: cw, height: h, depth_or_array_layers: 1 },
                        );
                        has_gpu_ops = true;
                    } else {
                        self.stage_cpu.clear();
                        self.stage_cpu.reserve(total_stage);
                        // SAFETY: every row slice `[off..off + row_bytes]` and trailing padding `[off + row_bytes..off + padded_row]` is written below before reading.
                        unsafe { self.stage_cpu.set_len(total_stage) };
                        let mut off = 0usize;
                        let mut stack_up = [(0u64, 0u32, 0u32, 0u32, 0u32, 0u32); 16];
                        let mut heap_up: Vec<(u64, u32, u32, u32, u32, u32)> = Vec::new();
                        let mut n_up = 0usize;
                        for &(x0, y0, x1, y1) in all_rects {
                            let w = x1 - x0;
                            let h = y1 - y0;
                            let row_bytes = (w * 4) as usize;
                            let padded_row = (row_bytes as u32).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT) as usize;
                            let pad = padded_row - row_bytes;
                            let base_off = off as u64;
                            let row_stride = row as usize;
                            let x_byte = (x0 * 4) as usize;
                            for dy in 0..h as usize {
                                let src_off = (y0 as usize + dy) * row_stride + x_byte;
                                self.stage_cpu[off..off + row_bytes].copy_from_slice(&bytes[src_off..src_off + row_bytes]);
                                if pad > 0 {
                                    self.stage_cpu[off + row_bytes..off + padded_row].fill(0);
                                }
                                off += padded_row;
                            }
                            let item = (base_off, padded_row as u32, x0, y0, w, h);
                            if heap_up.is_empty() && n_up < stack_up.len() {
                                stack_up[n_up] = item;
                                n_up += 1;
                            } else {
                                if heap_up.is_empty() {
                                    heap_up.extend_from_slice(&stack_up[..n_up]);
                                }
                                heap_up.push(item);
                            }
                        }
                        self.queue.write_buffer(buf, 0, &self.stage_cpu);
                        let uploads = if !heap_up.is_empty() { &heap_up[..] } else { &stack_up[..n_up] };
                        for &(base_off, padded_row, x0, y0, w, h) in uploads {
                            encoder.copy_buffer_to_texture(
                                wgpu::TexelCopyBufferInfo {
                                    buffer: buf,
                                    layout: wgpu::TexelCopyBufferLayout { offset: base_off, bytes_per_row: Some(padded_row), rows_per_image: None },
                                },
                                wgpu::TexelCopyTextureInfo { texture: &self.texture, mip_level: 0, origin: wgpu::Origin3d { x: x0, y: y0, z: 0 }, aspect: wgpu::TextureAspect::All },
                                wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
                            );
                        }
                        has_gpu_ops = true;
                    }
                }
            }
        } else {
            for &(x0, y0, x1, y1) in coalesced[..coalesced_n].iter().chain(coalesced_extra.iter()) {
                self.queue.write_texture(
                    wgpu::TexelCopyTextureInfo { texture: &self.texture, mip_level: 0, origin: wgpu::Origin3d { x: x0, y: y0, z: 0 }, aspect: wgpu::TextureAspect::All },
                    bytes,
                    wgpu::TexelCopyBufferLayout { offset: (y0 * row + x0 * 4) as u64, bytes_per_row: Some(row), rows_per_image: None },
                    wgpu::Extent3d { width: x1 - x0, height: y1 - y0, depth_or_array_layers: 1 },
                );
            }
        }

        let frame = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(f) | wgpu::CurrentSurfaceTexture::Suboptimal(f) => f,
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                if has_gpu_ops {
                    self.queue.submit([encoder.finish()]);
                }
                self.surface.configure(&self.device, &self.config);
                return false;
            }
            _ => {
                if has_gpu_ops {
                    self.queue.submit([encoder.finish()]);
                }
                return false;
            }
        };
        let view = frame.texture.create_view(&wgpu::TextureViewDescriptor::default());
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("present"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::DontCare(unsafe { wgpu::LoadOpDontCare::enabled() }), store: wgpu::StoreOp::Store },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                ..Default::default()
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &self.bind, &[]);
            pass.draw(0..3, 0..1);
        }
        self.queue.submit([encoder.finish()]);
        self.queue.present(frame);
        true
    }
}
