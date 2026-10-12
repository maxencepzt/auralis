//! Spectrum curves (live, peak, reference, comparison) rendered with wgpu.

use std::sync::atomic::{AtomicUsize, Ordering};

use eframe::{egui, egui_wgpu, wgpu};

use crate::theme::{PEAK, SIGNAL, TEXT_MUTED};

/// Curves in dB, each sampled at the same number of points spread evenly from the left to
/// the right edge of the rect (the caller already put them on a log-frequency axis).
pub struct Curves<'a> {
    /// Live signal: `SIGNAL` line with a soft glow and a gradient fill down to transparent.
    pub live: &'a [f32],
    /// Peak hold: thin `PEAK` line, dimmed while `compare` (also `PEAK`) is shown.
    pub peak: Option<&'a [f32]>,
    /// Frozen reference "B": dashed `TEXT_MUTED` line.
    pub reference: Option<&'a [f32]>,
    /// Comparison input ("Entrée 2"): solid `PEAK` line with a light fill, no glow.
    pub compare: Option<&'a [f32]>,
    /// dB at the top and bottom edges of the rect (e.g. 0 and −96). Values outside are clamped.
    pub db_top: f32,
    pub db_bottom: f32,
}

/// Creates GPU resources once; call from `AuralisApp::new` with `cc.wgpu_render_state`.
pub fn init(render_state: &egui_wgpu::RenderState) {
    let device = &render_state.device;
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("spectrum"),
        source: wgpu::ShaderSource::Wgsl(include_str!("spectrum.wgsl").into()),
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
    let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("spectrum"),
        entries: &[
            buffer_entry(0, wgpu::BufferBindingType::Uniform),
            buffer_entry(1, wgpu::BufferBindingType::Storage { read_only: true }),
        ],
    });
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("spectrum"),
        bind_group_layouts: &[Some(&layout)],
        immediate_size: 0,
    });
    // egui shades in gamma space; on an sRGB target it converts to linear at the end.
    let linear_output = f64::from(u8::from(render_state.target_format.is_srgb()));
    let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("spectrum"),
        layout: Some(&pipeline_layout),
        vertex: wgpu::VertexState {
            module: &module,
            entry_point: Some("vs_main"),
            buffers: &[],
            compilation_options: wgpu::PipelineCompilationOptions::default(),
        },
        fragment: Some(wgpu::FragmentState {
            module: &module,
            entry_point: Some("fs_main"),
            targets: &[Some(wgpu::ColorTargetState {
                format: render_state.target_format,
                // Same premultiplied blending as egui's own pipeline.
                blend: Some(wgpu::BlendState {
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
                }),
                write_mask: wgpu::ColorWrites::ALL,
            })],
            compilation_options: wgpu::PipelineCompilationOptions {
                constants: &[("LINEAR_OUTPUT", linear_output)],
                ..Default::default()
            },
        }),
        primitive: wgpu::PrimitiveState::default(),
        // eframe defaults: no depth buffer, no MSAA (the shader anti-aliases itself).
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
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
            slots: Vec::new(),
            next: 0,
        });
}

/// Adds a paint callback drawing `curves` inside `rect` (clipped to it). The background and
/// grid are painted by the caller before this call, labels after.
pub fn paint(painter: &egui::Painter, rect: egui::Rect, curves: &Curves<'_>) {
    let n = curves.live.len();
    let span = curves.db_top - curves.db_bottom;
    if n < 2 || !rect.is_positive() || span == 0.0 {
        return;
    }
    let ppp = painter.pixels_per_point();
    let (w, h) = (rect.width() * ppp, rect.height() * ppp);
    let y = |db: &f32| y_px(*db, curves.db_top, span, h);
    let same_len = |c: &&[f32]| c.len() == n;
    let peak = curves.peak.filter(same_len);
    let reference = curves.reference.filter(same_len);
    let compare = curves.compare.filter(same_len);

    // Layout read by the shader: live y, peak y, reference y, compare y, reference arc length.
    let mut data = Vec::with_capacity(CURVE_ARRAYS * n);
    data.extend(curves.live.iter().map(y));
    data.extend(peak.unwrap_or(&[]).iter().map(y));
    data.resize(2 * n, 0.0);
    data.extend(reference.unwrap_or(&[]).iter().map(y));
    data.resize(3 * n, 0.0);
    data.extend(compare.unwrap_or(&[]).iter().map(y));
    data.resize(4 * n, 0.0);
    let dx = w / (n - 1) as f32;
    let mut along = 0.0;
    data.push(along);
    for i in 1..n {
        along += dx.hypot(data[2 * n + i] - data[2 * n + i - 1]);
        data.push(along);
    }

    painter.add(egui_wgpu::Callback::new_paint_callback(
        rect,
        SpectrumCallback {
            rect,
            data,
            has_peak: peak.is_some(),
            has_reference: reference.is_some(),
            has_compare: compare.is_some(),
            slot: AtomicUsize::new(usize::MAX),
        },
    ));
}

/// Float arrays of `n` values per callback (see the layout in `paint`).
const CURVE_ARRAYS: usize = 5;

/// dB to px below the top edge, clamped to `[0, h]`; NaN goes to the bottom.
fn y_px(db: f32, db_top: f32, span: f32, h: f32) -> f32 {
    let t = (db_top - db) / span;
    if t.is_nan() { h } else { t.clamp(0.0, 1.0) * h }
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
    origin: [f32; 2],
    size: [f32; 2],
    viewport: [f32; 2],
    ppp: f32,
    n: u32,
    fill_top: f32,
    fill_top_compare: f32,
    _pad: [f32; 2],
    colors: [[f32; 4]; 4],
}

/// GPU buffers for one callback; reused across frames.
struct Slot {
    params: wgpu::Buffer,
    data: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
}

impl Slot {
    fn new(device: &wgpu::Device, layout: &wgpu::BindGroupLayout, floats: usize) -> Self {
        let buffer = |size, usage| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("spectrum"),
                size,
                usage: usage | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        let params = buffer(size_of::<Params>() as u64, wgpu::BufferUsages::UNIFORM);
        let data = buffer(
            (floats.next_power_of_two() * size_of::<f32>()) as u64,
            wgpu::BufferUsages::STORAGE,
        );
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("spectrum"),
            layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: params.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: data.as_entire_binding(),
                },
            ],
        });
        Self {
            params,
            data,
            bind_group,
        }
    }
}

struct Resources {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    /// One slot per callback painted in a frame; grows to the max count per frame.
    slots: Vec<Slot>,
    /// Next free slot in the frame being prepared.
    next: usize,
}

struct SpectrumCallback {
    rect: egui::Rect,
    data: Vec<f32>,
    has_peak: bool,
    has_reference: bool,
    has_compare: bool,
    /// Slot picked in `prepare`, read back in `paint`.
    slot: AtomicUsize,
}

fn gamma_rgba(c: egui::Color32) -> [f32; 4] {
    c.to_array().map(|v| f32::from(v) / 255.0)
}

impl egui_wgpu::CallbackTrait for SpectrumCallback {
    fn prepare(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        screen: &egui_wgpu::ScreenDescriptor,
        _encoder: &mut wgpu::CommandEncoder,
        resources: &mut egui_wgpu::CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        let Some(res) = resources.get_mut::<Resources>() else {
            return Vec::new();
        };
        let index = res.next;
        res.next += 1;
        if index == res.slots.len() {
            res.slots
                .push(Slot::new(device, &res.layout, self.data.len()));
        }
        let slot = &mut res.slots[index];
        if slot.data.size() < size_of_val(self.data.as_slice()) as u64 {
            *slot = Slot::new(device, &res.layout, self.data.len());
        }

        let ppp = screen.pixels_per_point;
        let n = self.data.len() / CURVE_ARRAYS;
        let top = |curve: usize| {
            self.data[curve * n..(curve + 1) * n]
                .iter()
                .fold(f32::INFINITY, |a, &b| a.min(b))
        };
        // Both curves are amber: the peak line steps back while the comparison is shown.
        let peak_color = if self.has_compare {
            PEAK.gamma_multiply(0.45)
        } else {
            PEAK
        };
        // Same rounding as the viewport egui sets before `paint`.
        let viewport =
            egui::epaint::ViewportInPixels::from_points(&self.rect, ppp, screen.size_in_pixels);
        let params = Params {
            origin: [
                self.rect.min.x * ppp - viewport.left_px as f32,
                self.rect.min.y * ppp - viewport.top_px as f32,
            ],
            size: [self.rect.width() * ppp, self.rect.height() * ppp],
            viewport: [viewport.width_px as f32, viewport.height_px as f32],
            ppp,
            n: n as u32,
            fill_top: top(0),
            fill_top_compare: top(3),
            _pad: [0.0; 2],
            colors: [
                gamma_rgba(SIGNAL),
                gamma_rgba(peak_color),
                gamma_rgba(TEXT_MUTED),
                gamma_rgba(PEAK),
            ],
        };
        queue.write_buffer(&slot.params, 0, bytemuck::bytes_of(&params));
        queue.write_buffer(&slot.data, 0, bytemuck::cast_slice(&self.data));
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
        let Some(slot) = res.slots.get(self.slot.load(Ordering::Relaxed)) else {
            return;
        };
        render_pass.set_pipeline(&res.pipeline);
        render_pass.set_bind_group(0, &slot.bind_group, &[]);
        // The instance index selects the curve: 0 live, 1 peak, 2 reference, 3 compare.
        let vertices = 0..6 * (self.data.len() / CURVE_ARRAYS - 1) as u32;
        render_pass.draw(vertices.clone(), 0..1);
        if self.has_compare {
            render_pass.draw(vertices.clone(), 3..4);
        }
        if self.has_reference {
            render_pass.draw(vertices.clone(), 2..3);
        }
        if self.has_peak {
            render_pass.draw(vertices, 1..2);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::y_px;

    #[test]
    fn maps_db_to_pixels_clamped() {
        assert_eq!(y_px(0.0, 0.0, 96.0, 480.0), 0.0);
        assert_eq!(y_px(-48.0, 0.0, 96.0, 480.0), 240.0);
        assert_eq!(y_px(12.0, 0.0, 96.0, 480.0), 0.0);
        assert_eq!(y_px(-200.0, 0.0, 96.0, 480.0), 480.0);
        assert_eq!(y_px(f32::NEG_INFINITY, 0.0, 96.0, 480.0), 480.0);
        assert_eq!(y_px(f32::NAN, 0.0, 96.0, 480.0), 480.0);
    }
}
