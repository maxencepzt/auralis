//! Scrolling spectrogram: circular GPU texture fed column by column with `write_texture`,
//! scrolled by a UV offset in the shader, colored through a palette texture.
//!
//! Layout: the `R32Float` history texture is `rows` wide and `capacity` tall, so one
//! spectrogram column is one texel row and the column-major input is uploaded as-is, with
//! no staging copy. Columns form a ring indexed by `cursor` (next slot to write); the shader
//! derives each pixel's slot from `cursor` and treats slots older than `count` as empty.

use std::sync::atomic::{AtomicUsize, Ordering};

use eframe::{
    egui::{self, Color32},
    egui_wgpu::{self, wgpu},
};
use wgpu::util::DeviceExt as _;

use crate::theme::SIGNAL;

#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Palette {
    /// Glace
    #[default]
    Ice,
    Magma,
    /// Gris
    Gray,
}

impl Palette {
    const ALL: [Self; 3] = [Self::Ice, Self::Magma, Self::Gray];

    /// The seven color stops from the design system, weakest to strongest.
    pub fn stops(self) -> [egui::Color32; 7] {
        let c = Color32::from_rgb;
        match self {
            Self::Ice => [
                c(0x0B, 0x0D, 0x12),
                c(0x13, 0x23, 0x4A),
                c(0x1F, 0x5B, 0x8F),
                c(0x2F, 0xA7, 0xC6),
                c(0x8E, 0xE3, 0xD0),
                c(0xF2, 0xC4, 0x6B),
                c(0xFF, 0xF4, 0xD6),
            ],
            Self::Magma => [
                c(6, 4, 16),
                c(40, 11, 84),
                c(101, 21, 110),
                c(159, 42, 99),
                c(212, 72, 66),
                c(245, 125, 21),
                c(252, 240, 164),
            ],
            Self::Gray => [
                c(10, 11, 14),
                c(34, 37, 44),
                c(66, 71, 82),
                c(104, 110, 122),
                c(150, 156, 166),
                c(200, 204, 210),
                c(246, 247, 249),
            ],
        }
    }

    fn index(self) -> usize {
        self as usize
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    /// Most recent columns shown across the rect (≤ capacity).
    pub visible_columns: u32,
    /// dB mapped to the first palette stop and to the last one.
    pub db_floor: f32,
    pub db_ceiling: f32,
    pub palette: Palette,
    /// false: time runs right to left, newest column at the right edge, low frequencies at
    /// the bottom. true: newest row at the top edge, time runs downward, low frequencies at
    /// the left.
    pub vertical: bool,
}

const PALETTE_WIDTH: u32 = 256;

/// Matches `Uniforms` in spectrogram.wgsl.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Uniforms {
    signal: [f32; 4],
    size_px: [f32; 2],
    db_floor: f32,
    db_scale: f32,
    ppp: f32,
    palette_v: f32,
    visible: f32,
    count: u32,
    cursor: u32,
    capacity: u32,
    rows: u32,
    flags: u32,
}

/// One uniform buffer + bind group per spectrogram painted in a frame.
struct Slot {
    buffer: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
}

/// Lives in the egui_wgpu callback resources.
struct Resources {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    history: wgpu::Texture,
    history_view: wgpu::TextureView,
    palette_view: wgpu::TextureView,
    sampler: wgpu::Sampler,
    srgb_target: bool,
    rows: u32,
    capacity: u32,
    /// Next ring slot to write.
    cursor: u32,
    /// Valid columns, ≤ capacity.
    count: u32,
    /// Grows to the max number of spectrograms painted in one frame, then is reused.
    slots: Vec<Slot>,
    /// Slots handed out during the current frame's `prepare` calls.
    next_slot: usize,
}

/// Creates the history texture (`rows` × `capacity` columns) and palette textures.
pub fn init(render_state: &egui_wgpu::RenderState, rows: u32, capacity: u32) {
    assert!(rows > 0 && capacity > 0, "empty spectrogram");
    let device = &render_state.device;

    let history = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("spectrogram history"),
        size: wgpu::Extent3d {
            width: rows,
            height: capacity,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::R32Float,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });

    // One row per palette, stops interpolated in gamma space (as egui blends).
    let mut texels = Vec::with_capacity((PALETTE_WIDTH as usize) * 4 * Palette::ALL.len());
    for palette in Palette::ALL {
        let stops = palette.stops();
        for i in 0..PALETTE_WIDTH {
            let pos = i as f32 / (PALETTE_WIDTH - 1) as f32 * 6.0;
            let k = (pos as usize).min(5);
            let f = pos - k as f32;
            let (a, b) = (stops[k], stops[k + 1]);
            let lerp =
                |x: u8, y: u8| (f32::from(x) + (f32::from(y) - f32::from(x)) * f).round() as u8;
            texels.extend([
                lerp(a.r(), b.r()),
                lerp(a.g(), b.g()),
                lerp(a.b(), b.b()),
                255,
            ]);
        }
    }
    let palette = device.create_texture_with_data(
        &render_state.queue,
        &wgpu::TextureDescriptor {
            label: Some("spectrogram palettes"),
            size: wgpu::Extent3d {
                width: PALETTE_WIDTH,
                height: Palette::ALL.len() as u32,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        },
        wgpu::util::TextureDataOrder::LayerMajor,
        &texels,
    );
    let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
        label: Some("spectrogram palette sampler"),
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        ..Default::default()
    });

    let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("spectrogram"),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 2,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 3,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                count: None,
            },
        ],
    });
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("spectrogram"),
        source: wgpu::ShaderSource::Wgsl(include_str!("spectrogram.wgsl").into()),
    });
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("spectrogram"),
        bind_group_layouts: &[Some(&layout)],
        immediate_size: 0,
    });
    let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("spectrogram"),
        layout: Some(&pipeline_layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs_main"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("fs_main"),
            compilation_options: Default::default(),
            targets: &[Some(render_state.target_format.into())],
        }),
        multiview_mask: None,
        cache: None,
    });

    render_state
        .renderer
        .write()
        .callback_resources
        .insert(Resources {
            pipeline,
            layout,
            history_view: history.create_view(&Default::default()),
            history,
            palette_view: palette.create_view(&Default::default()),
            sampler,
            srgb_target: render_state.target_format.is_srgb(),
            rows,
            capacity,
            cursor: 0,
            count: 0,
            slots: Vec::new(),
            next_slot: 0,
        });
}

/// Forgets all columns (scale or FFT change).
pub fn clear(render_state: &egui_wgpu::RenderState) {
    if let Some(res) = render_state
        .renderer
        .write()
        .callback_resources
        .get_mut::<Resources>()
    {
        // The shader draws columns older than `count` as empty; no texture write needed.
        res.count = 0;
    }
}

/// Appends columns, oldest first; `columns.len()` is a multiple of `rows`, values in dB,
/// row 0 = lowest frequency. Only the new columns are uploaded.
pub fn upload(render_state: &egui_wgpu::RenderState, columns: &[f32]) {
    if columns.is_empty() {
        return;
    }
    let mut renderer = render_state.renderer.write();
    let Some(res) = renderer.callback_resources.get_mut::<Resources>() else {
        return;
    };
    let rows = res.rows as usize;
    debug_assert_eq!(columns.len() % rows, 0, "partial spectrogram column");
    let n = columns.len() / rows;
    // More than a full ring: only the newest `capacity` columns survive.
    let skip = n.saturating_sub(res.capacity as usize);
    let mut columns = &columns[skip * rows..];
    let mut n = (n - skip) as u32;

    while n > 0 {
        // At most two copies: up to the end of the ring, then from slot 0.
        let chunk = n.min(res.capacity - res.cursor);
        let (head, tail) = columns.split_at(chunk as usize * rows);
        render_state.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &res.history,
                mip_level: 0,
                origin: wgpu::Origin3d {
                    x: 0,
                    y: res.cursor,
                    z: 0,
                },
                aspect: wgpu::TextureAspect::All,
            },
            bytemuck::cast_slice(head),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(res.rows * 4),
                rows_per_image: None,
            },
            wgpu::Extent3d {
                width: res.rows,
                height: chunk,
                depth_or_array_layers: 1,
            },
        );
        res.cursor = (res.cursor + chunk) % res.capacity;
        res.count = (res.count + chunk).min(res.capacity);
        columns = tail;
        n -= chunk;
    }
}

/// Adds a paint callback drawing the latest `view.visible_columns` columns into `rect`,
/// plus a glowing playhead on the newest edge.
pub fn paint(painter: &egui::Painter, rect: egui::Rect, view: &View) {
    painter.add(egui_wgpu::Callback::new_paint_callback(
        rect,
        SpectrogramCallback {
            rect,
            clip_rect: painter.clip_rect(),
            view: *view,
            slot: AtomicUsize::new(0),
        },
    ));
}

struct SpectrogramCallback {
    rect: egui::Rect,
    clip_rect: egui::Rect,
    view: View,
    /// Uniform slot claimed in `prepare`, used in `paint`.
    slot: AtomicUsize,
}

impl egui_wgpu::CallbackTrait for SpectrogramCallback {
    fn prepare(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        screen_descriptor: &egui_wgpu::ScreenDescriptor,
        _egui_encoder: &mut wgpu::CommandEncoder,
        resources: &mut egui_wgpu::CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        let Some(res) = resources.get_mut::<Resources>() else {
            return Vec::new();
        };
        let slot = res.next_slot;
        res.next_slot += 1;
        if slot == res.slots.len() {
            let buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("spectrogram uniforms"),
                size: size_of::<Uniforms>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("spectrogram"),
                layout: &res.layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: buffer.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(&res.history_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::TextureView(&res.palette_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: wgpu::BindingResource::Sampler(&res.sampler),
                    },
                ],
            });
            res.slots.push(Slot { buffer, bind_group });
        }
        self.slot.store(slot, Ordering::Relaxed);

        // Same rounding egui uses for the callback viewport.
        let viewport = egui::PaintCallbackInfo {
            viewport: self.rect,
            clip_rect: self.clip_rect,
            pixels_per_point: screen_descriptor.pixels_per_point,
            screen_size_px: screen_descriptor.size_in_pixels,
        }
        .viewport_in_pixels();
        let v = &self.view;
        let range = (v.db_ceiling - v.db_floor).abs().max(1e-3);
        let uniforms = Uniforms {
            signal: SIGNAL.to_normalized_gamma_f32(),
            size_px: [viewport.width_px as f32, viewport.height_px as f32],
            db_floor: v.db_floor,
            db_scale: 1.0 / range,
            ppp: screen_descriptor.pixels_per_point,
            palette_v: (v.palette.index() as f32 + 0.5) / Palette::ALL.len() as f32,
            visible: v.visible_columns.clamp(1, res.capacity) as f32,
            count: res.count,
            cursor: res.cursor,
            capacity: res.capacity,
            rows: res.rows,
            flags: u32::from(v.vertical) | (u32::from(res.srgb_target) << 1),
        };
        queue.write_buffer(&res.slots[slot].buffer, 0, bytemuck::bytes_of(&uniforms));
        Vec::new()
    }

    fn finish_prepare(
        &self,
        _device: &wgpu::Device,
        _queue: &wgpu::Queue,
        _egui_encoder: &mut wgpu::CommandEncoder,
        resources: &mut egui_wgpu::CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        // All prepares of this frame are done: next frame reuses the pool from slot 0.
        if let Some(res) = resources.get_mut::<Resources>() {
            res.next_slot = 0;
        }
        Vec::new()
    }

    fn paint(
        &self,
        _info: egui::PaintCallbackInfo,
        render_pass: &mut wgpu::RenderPass<'static>,
        resources: &egui_wgpu::CallbackResources,
    ) {
        let Some(res) = resources.get::<Resources>() else {
            return;
        };
        let Some(slot) = res.slots.get(self.slot.load(Ordering::Relaxed)) else {
            return;
        };
        render_pass.set_pipeline(&res.pipeline);
        render_pass.set_bind_group(0, &slot.bind_group, &[]);
        render_pass.draw(0..3, 0..1);
    }
}
