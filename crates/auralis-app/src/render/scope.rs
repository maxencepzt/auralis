//! Phosphor-style traces (oscilloscope, X-Y, goniometer) rendered with wgpu: each scope keeps
//! an offscreen accumulation texture that fades over time, new traces are added with a glow,
//! and the result is composited over what egui painted below.
//!
//! Each `id` owns a ping-pong pair of `Rgba16Float` textures at the rect's pixel size. In
//! `prepare` (egui's encoder, before its main pass) one render pass copies the previous texture
//! into the other one with the fade applied, then adds the traces with additive blending. In
//! `paint`, the texture is tone-mapped into the egui pass. See scope.wgsl.

use std::{
    collections::HashMap,
    sync::atomic::{AtomicUsize, Ordering},
    time::{Duration, Instant},
};

use eframe::{egui, egui_wgpu, wgpu};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Style {
    /// Connected polyline (oscilloscope, X-Y).
    Line,
    /// Separate dots (goniometer cloud).
    Dots,
}

/// Points in normalized coordinates: x and y in −1..1 across the rect, y up. Values outside
/// are clipped by the rect.
pub struct Trace<'a> {
    pub points: &'a [[f32; 2]],
    pub color: egui::Color32,
    pub style: Style,
}

const ACC_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
/// Accumulation textures of scopes not painted for this long are dropped.
const KEEP: Duration = Duration::from_secs(3);
/// Highest fade per frame: closer to 1, float16 rounding would stop the decay (x·f == x).
const MAX_FADE: f32 = 1.0 - 1.0 / 1024.0;
/// Steady brightness of a still trace is (1 − persistence)^−STEADY_EXP: longer persistence
/// brightens repeated traces (phosphor) without drowning a single sweep.
const STEADY_EXP: f32 = 0.75;

/// Creates GPU resources once; call from `AuralisApp::new` with `cc.wgpu_render_state`.
pub fn init(render_state: &egui_wgpu::RenderState) {
    let device = &render_state.device;
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("scope"),
        source: wgpu::ShaderSource::Wgsl(include_str!("scope.wgsl").into()),
    });
    let buffer_entry = |binding, ty| wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Buffer {
            ty,
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    };
    let storage = wgpu::BufferBindingType::Storage { read_only: true };
    let slot_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("scope slot"),
        entries: &[
            buffer_entry(0, wgpu::BufferBindingType::Uniform),
            buffer_entry(1, storage),
            buffer_entry(2, storage),
        ],
    });
    let texture_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("scope accumulation"),
        entries: &[wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: false },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        }],
    });
    let layout = |groups: &[Option<&wgpu::BindGroupLayout>]| {
        device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("scope"),
            bind_group_layouts: groups,
            immediate_size: 0,
        })
    };
    let with_texture = layout(&[Some(&slot_layout), Some(&texture_layout)]);
    let slot_only = layout(&[Some(&slot_layout)]);

    // egui shades in gamma space; on an sRGB target it converts to linear at the end.
    let linear_output = f64::from(u8::from(render_state.target_format.is_srgb()));
    let constants = [("LINEAR_OUTPUT", linear_output)];
    let pipeline = |layout: &wgpu::PipelineLayout,
                    vs: &str,
                    fs: &str,
                    format: wgpu::TextureFormat,
                    blend: Option<wgpu::BlendState>,
                    constants: &[(&str, f64)]| {
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some(fs),
            layout: Some(layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some(vs),
                buffers: &[],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some(fs),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: wgpu::PipelineCompilationOptions {
                    constants,
                    ..Default::default()
                },
            }),
            primitive: wgpu::PrimitiveState::default(),
            // eframe defaults: no depth buffer, no MSAA (the shader anti-aliases itself).
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        })
    };
    let additive = wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::One,
        dst_factor: wgpu::BlendFactor::One,
        operation: wgpu::BlendOperation::Add,
    };
    // Same premultiplied blending as egui's own pipeline.
    let premultiplied = wgpu::BlendState {
        color: wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
            operation: wgpu::BlendOperation::Add,
        },
        alpha: wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::OneMinusDstAlpha,
            dst_factor: wgpu::BlendFactor::One,
            operation: wgpu::BlendOperation::Add,
        },
    };
    let resources = Resources {
        fade: pipeline(&with_texture, "vs_full", "fs_fade", ACC_FORMAT, None, &[]),
        trace: pipeline(
            &slot_only,
            "vs_trace",
            "fs_trace",
            ACC_FORMAT,
            Some(wgpu::BlendState {
                color: additive,
                alpha: additive,
            }),
            &[],
        ),
        composite: pipeline(
            &with_texture,
            "vs_full",
            "fs_composite",
            render_state.target_format,
            Some(premultiplied),
            &constants,
        ),
        slot_layout,
        texture_layout,
        slots: Vec::new(),
        next: 0,
        targets: HashMap::new(),
    };
    render_state
        .renderer
        .write()
        .callback_resources
        .insert(resources);
}

/// Draws `traces` into the persistence buffer keyed by `id` (one per on-screen scope; it is
/// recreated when the rect size changes) and composites it into `rect`.
/// `persistence`: 0 = no trail, towards 1 = long phosphor trail; it is the fraction of the
/// previous image kept after 1/60 s, applied frame-rate independently using `dt_s`.
pub fn paint(
    painter: &egui::Painter,
    rect: egui::Rect,
    id: u64,
    traces: &[Trace<'_>],
    persistence: f32,
    dt_s: f32,
) {
    if !rect.is_positive() {
        return;
    }
    let (fade, gain) = fade_and_gain(persistence, dt_s);
    let mut points = Vec::with_capacity(traces.iter().map(|t| t.points.len()).sum());
    let mut gpu_traces = Vec::with_capacity(traces.len());
    for t in traces {
        gpu_traces.push(GpuTrace {
            color: t.color.to_normalized_gamma_f32(),
            offset: points.len() as u32,
            count: t.points.len() as u32,
            dots: u32::from(t.style == Style::Dots),
            _pad: 0,
        });
        // shortcut: far-off points are pulled in, which bends segments leaving the rect;
        // invisible unless a segment re-enters it. Upgrade: clip segments to the rect on the CPU.
        points.extend(t.points.iter().map(|p| {
            p.map(|v| {
                if v.is_finite() {
                    v.clamp(-4.0, 4.0)
                } else {
                    0.0
                }
            })
        }));
    }
    painter.add(egui_wgpu::Callback::new_paint_callback(
        rect,
        ScopeCallback {
            rect,
            id,
            points,
            traces: gpu_traces,
            fade,
            gain,
            slot: AtomicUsize::new(usize::MAX),
        },
    ));
}

/// Fade factor for this frame and intensity of the new traces. A trace that stays still
/// converges to the same brightness at any frame rate.
fn fade_and_gain(persistence: f32, dt_s: f32) -> (f32, f32) {
    let p = if persistence.is_finite() {
        persistence.clamp(0.0, 0.999)
    } else {
        0.0
    };
    let dt = if dt_s.is_finite() {
        dt_s.clamp(0.0, 0.25)
    } else {
        0.0
    };
    let fade = p.powf(dt * 60.0);
    // Steady state: gain / (1 − fade) = (1 − p)^−STEADY_EXP.
    let gain = (1.0 - fade) / (1.0 - p).powf(STEADY_EXP);
    (fade.min(MAX_FADE), gain)
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
    size: [f32; 2],
    origin: [f32; 2],
    ppp: f32,
    fade: f32,
    gain: f32,
    _pad: f32,
}

/// Matches `Trace` in scope.wgsl.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct GpuTrace {
    color: [f32; 4],
    offset: u32,
    count: u32,
    dots: u32,
    _pad: u32,
}

impl GpuTrace {
    /// Quads drawn: one per segment or per dot.
    fn quads(&self) -> u32 {
        if self.dots != 0 {
            self.count
        } else {
            self.count.saturating_sub(1)
        }
    }
}

/// GPU buffers for one callback; reused across frames, grown when too small.
struct Slot {
    params: wgpu::Buffer,
    traces: wgpu::Buffer,
    points: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
}

impl Slot {
    fn new(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        trace_bytes: usize,
        point_bytes: usize,
    ) -> Self {
        let buffer = |size: usize, usage| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("scope"),
                size: size as u64,
                usage: usage | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        let params = buffer(size_of::<Params>(), wgpu::BufferUsages::UNIFORM);
        // Never empty: zero-sized bindings are invalid.
        let storage = |bytes: usize| {
            buffer(
                bytes.max(256).next_power_of_two(),
                wgpu::BufferUsages::STORAGE,
            )
        };
        let traces = storage(trace_bytes);
        let points = storage(point_bytes);
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("scope slot"),
            layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: params.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: traces.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: points.as_entire_binding(),
                },
            ],
        });
        Self {
            params,
            traces,
            points,
            bind_group,
        }
    }
}

/// Accumulation ping-pong pair of one scope.
struct Target {
    size: [u32; 2],
    views: [wgpu::TextureView; 2],
    /// `bind_groups[i]` reads `views[i]`.
    bind_groups: [wgpu::BindGroup; 2],
    /// Texture holding the latest image.
    current: usize,
    last_used: Instant,
}

impl Target {
    fn new(device: &wgpu::Device, layout: &wgpu::BindGroupLayout, size: [u32; 2]) -> Self {
        // New textures are zeroed by wgpu: the scope starts black.
        let views = [0, 1].map(|_| {
            device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some("scope accumulation"),
                    size: wgpu::Extent3d {
                        width: size[0],
                        height: size[1],
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: ACC_FORMAT,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                        | wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                })
                .create_view(&wgpu::TextureViewDescriptor::default())
        });
        let bind_groups = [0, 1].map(|i| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("scope accumulation"),
                layout,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&views[i]),
                }],
            })
        });
        Self {
            size,
            views,
            bind_groups,
            current: 0,
            last_used: Instant::now(),
        }
    }
}

struct Resources {
    fade: wgpu::RenderPipeline,
    trace: wgpu::RenderPipeline,
    composite: wgpu::RenderPipeline,
    slot_layout: wgpu::BindGroupLayout,
    texture_layout: wgpu::BindGroupLayout,
    /// One slot per callback painted in a frame; grows to the max count per frame.
    slots: Vec<Slot>,
    /// Next free slot in the frame being prepared.
    next: usize,
    targets: HashMap<u64, Target>,
}

struct ScopeCallback {
    rect: egui::Rect,
    id: u64,
    points: Vec<[f32; 2]>,
    traces: Vec<GpuTrace>,
    fade: f32,
    gain: f32,
    /// Slot picked in `prepare`, read back in `paint`; `usize::MAX` = nothing to draw.
    slot: AtomicUsize,
}

impl egui_wgpu::CallbackTrait for ScopeCallback {
    fn prepare(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        screen: &egui_wgpu::ScreenDescriptor,
        encoder: &mut wgpu::CommandEncoder,
        resources: &mut egui_wgpu::CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        let Some(res) = resources.get_mut::<Resources>() else {
            return Vec::new();
        };
        let now = Instant::now();
        res.targets
            .retain(|_, t| now.duration_since(t.last_used) < KEEP);

        // Same rounding as the viewport egui sets before `paint`, but not clamped to the
        // screen, so the texture maps 1:1 to the rect's pixels even when partly off-screen.
        let ppp = screen.pixels_per_point;
        let (left, top) = (
            (self.rect.min.x * ppp).round(),
            (self.rect.min.y * ppp).round(),
        );
        let w = (self.rect.max.x * ppp).round() - left;
        let h = (self.rect.max.y * ppp).round() - top;
        if w < 1.0 || h < 1.0 {
            return Vec::new();
        }
        let size = [w as u32, h as u32];

        let index = res.next;
        res.next += 1;
        let trace_bytes = size_of_val(self.traces.as_slice());
        let point_bytes = size_of_val(self.points.as_slice());
        if index == res.slots.len() {
            res.slots.push(Slot::new(
                device,
                &res.slot_layout,
                trace_bytes,
                point_bytes,
            ));
        }
        let slot = &mut res.slots[index];
        if slot.traces.size() < trace_bytes as u64 || slot.points.size() < point_bytes as u64 {
            let grown = |b: &wgpu::Buffer, bytes: usize| bytes.max(b.size() as usize);
            *slot = Slot::new(
                device,
                &res.slot_layout,
                grown(&slot.traces, trace_bytes),
                grown(&slot.points, point_bytes),
            );
        }
        let params = Params {
            size: [w, h],
            origin: [left, top],
            ppp,
            fade: self.fade,
            gain: self.gain,
            _pad: 0.0,
        };
        queue.write_buffer(&slot.params, 0, bytemuck::bytes_of(&params));
        queue.write_buffer(&slot.traces, 0, bytemuck::cast_slice(&self.traces));
        queue.write_buffer(&slot.points, 0, bytemuck::cast_slice(&self.points));

        let target = res
            .targets
            .entry(self.id)
            .and_modify(|t| {
                if t.size != size {
                    *t = Target::new(device, &res.texture_layout, size);
                }
            })
            .or_insert_with(|| Target::new(device, &res.texture_layout, size));
        target.last_used = now;
        let src = target.current;
        target.current = 1 - src;

        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("scope accumulation"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &target.views[target.current],
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    // Every texel is rewritten by the fade pass.
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(&res.fade);
        pass.set_bind_group(0, &slot.bind_group, &[]);
        pass.set_bind_group(1, &target.bind_groups[src], &[]);
        pass.draw(0..3, 0..1);
        pass.set_pipeline(&res.trace);
        for (i, t) in self.traces.iter().enumerate() {
            let quads = t.quads();
            if quads > 0 {
                pass.draw(0..6 * quads, i as u32..i as u32 + 1);
            }
        }
        drop(pass);

        self.slot.store(index, Ordering::Relaxed);
        Vec::new()
    }

    fn finish_prepare(
        &self,
        _device: &wgpu::Device,
        _queue: &wgpu::Queue,
        _encoder: &mut wgpu::CommandEncoder,
        resources: &mut egui_wgpu::CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        // All callbacks of this frame are prepared: the next frame reuses the slots.
        if let Some(res) = resources.get_mut::<Resources>() {
            res.next = 0;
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
        let (Some(slot), Some(target)) = (
            res.slots.get(self.slot.load(Ordering::Relaxed)),
            res.targets.get(&self.id),
        ) else {
            return;
        };
        render_pass.set_pipeline(&res.composite);
        render_pass.set_bind_group(0, &slot.bind_group, &[]);
        render_pass.set_bind_group(1, &target.bind_groups[target.current], &[]);
        render_pass.draw(0..3, 0..1);
    }
}

#[cfg(test)]
mod tests {
    use super::{STEADY_EXP, fade_and_gain};

    #[test]
    fn still_trace_brightness_is_frame_rate_independent() {
        for p in [0.0f32, 0.5, 0.85, 0.95] {
            let expected = (1.0 - p).powf(-STEADY_EXP);
            for fps in [60.0, 144.0, 240.0] {
                let (fade, gain) = fade_and_gain(p, 1.0 / fps);
                let steady = gain / (1.0 - fade);
                assert!(
                    (steady - expected).abs() < 1e-3 * expected,
                    "p {p} fps {fps}"
                );
            }
        }
    }

    #[test]
    fn zero_persistence_clears_and_bad_input_is_safe() {
        assert_eq!(fade_and_gain(0.0, 1.0 / 240.0), (0.0, 1.0));
        let (fade, gain) = fade_and_gain(f32::NAN, f32::INFINITY);
        assert!(fade.is_finite() && gain.is_finite());
        assert!(fade_and_gain(1.0, 1.0 / 60.0).0 < 1.0);
    }
}
