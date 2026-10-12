// Phosphor scope. Per scope and frame, in an offscreen Rgba16Float accumulation texture:
// 1. fade: copy the previous texture of the ping-pong pair, scaled by `fade` (copying instead
//    of blending lets us clamp and flush values, see fs_fade);
// 2. trace: add the new traces with additive blending, as a Gaussian beam;
// then 3. composite: tone-map the texture into the egui pass, premultiplied like egui.
//
// Accumulation texel: rgb = Σ color × intensity, a = Σ intensity, colors in gamma space like
// egui's Color32, so rgb / a is the intensity-weighted trace color.

struct Params {
    // Accumulation texture size, px.
    size: vec2<f32>,
    // Its top-left corner in the egui framebuffer, px (may be off-screen).
    origin: vec2<f32>,
    ppp: f32,
    // Fraction of the previous image kept this frame.
    fade: f32,
    // Intensity scale of the new traces.
    gain: f32,
    _pad: f32,
}

struct Trace {
    // Gamma, premultiplied (Color32).
    color: vec4<f32>,
    // First point in `points` and point count.
    offset: u32,
    count: u32,
    // 0: polyline, 1: dots.
    dots: u32,
    _pad: u32,
}

@group(0) @binding(0) var<uniform> p: Params;
@group(0) @binding(1) var<storage, read> traces: array<Trace>;
// Normalized: −1..1 across the rect, y up.
@group(0) @binding(2) var<storage, read> points: array<vec2<f32>>;
@group(1) @binding(0) var acc: texture_2d<f32>;

// Set when the target format is *Srgb (egui then expects linear output, see egui.wgsl).
override LINEAR_OUTPUT: bool = false;

// Beam profiles, logical px. Core FWHM = 2.355 σ ≈ 1.5 px; glow is gone after ~6 px.
const CORE_SIGMA: f32 = 0.65;
const GLOW_SIGMA: f32 = 2.2;
const GLOW_GAIN: f32 = 0.1;
const DOT_SIGMA: f32 = 0.85;
const DOT_GAIN: f32 = 0.06;
const DOT_GLOW_SIGMA: f32 = 2.2;
const DOT_GLOW_GAIN: f32 = 0.006;
// Quad half-size: 3 σ of the widest Gaussian.
const REACH: f32 = 6.6;

// Below this intensity a texel is cleared (also stops float16 values from never reaching 0).
const FLUSH: f32 = 1.0e-3;
// Keeps float16 far from overflow when thousands of dots pile up on one texel.
const CAP: f32 = 4096.0;

// Tone mapping: coverage = 1 − exp(−EXPOSURE × intensity); very dense areas drift slightly
// toward white (hot phosphor) without losing the trace hue.
const EXPOSURE: f32 = 2.0;
const HOT: f32 = 0.35;
const HOT_START: f32 = 2.0;
const HOT_FULL: f32 = 12.0;

// One oversized triangle covering the viewport.
@vertex
fn vs_full(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let uv = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, 0.0, 1.0);
}

@fragment
fn fs_fade(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {
    let v = textureLoad(acc, vec2<i32>(frag.xy), 0) * p.fade;
    if !(v.a > FLUSH) {
        return vec4<f32>(0.0);
    }
    return v * min(1.0, CAP / v.a);
}

struct TraceOut {
    @builtin(position) position: vec4<f32>,
    // Lines: (along the segment from its start, across), px. Dots: offset from the center.
    @location(0) local: vec2<f32>,
    // Segment length in px; negative for dots.
    @location(1) @interpolate(flat) len: f32,
    @location(2) @interpolate(flat) color: vec4<f32>,
}

fn to_px(q: vec2<f32>) -> vec2<f32> {
    return vec2<f32>((q.x + 1.0) * 0.5 * p.size.x, (1.0 - q.y) * 0.5 * p.size.y);
}

// One quad (6 vertices) per segment or dot; the instance index selects the trace.
@vertex
fn vs_trace(@builtin(vertex_index) vi: u32, @builtin(instance_index) ti: u32) -> TraceOut {
    let tr = traces[ti];
    let quad = vi / 6u;
    let corner = vi % 6u;
    // Two triangles: (L,T) (R,T) (L,B) / (L,B) (R,T) (R,B).
    let right = corner == 1u || corner == 4u || corner == 5u;
    let bottom = corner == 2u || corner == 3u || corner == 5u;
    let r = REACH * p.ppp;
    let side = vec2<f32>(select(-r, r, right), select(-r, r, bottom));

    var out: TraceOut;
    out.color = tr.color;
    var pos: vec2<f32>;
    if tr.dots != 0u {
        out.local = side;
        out.len = -1.0;
        pos = to_px(points[tr.offset + quad]) + side;
    } else {
        let a = to_px(points[tr.offset + quad]);
        let ab = to_px(points[tr.offset + quad + 1u]) - a;
        let len = length(ab);
        let dir = select(vec2<f32>(1.0, 0.0), ab / len, len > 1.0e-6);
        let normal = vec2<f32>(-dir.y, dir.x);
        let along = select(-r, len + r, right);
        out.local = vec2<f32>(along, side.y);
        out.len = len;
        pos = a + dir * along + normal * side.y;
    }
    let ndc = pos / p.size * 2.0 - 1.0;
    out.position = vec4<f32>(ndc.x, -ndc.y, 0.0, 1.0);
    return out;
}

// Abramowitz & Stegun 7.1.26, |error| < 1.5e-7.
fn erf(x: f32) -> f32 {
    let a = abs(x);
    let t = 1.0 / (1.0 + 0.3275911 * a);
    let poly = ((((1.061405429 * t - 1.453152027) * t + 1.421413741) * t - 0.284496736) * t
        + 0.254829592) * t;
    return sign(x) * (1.0 - poly * exp(-a * a));
}

// A Gaussian of std dev `sigma` integrated along the segment, normalized so an infinite line
// peaks at 1. Consecutive segments add up to a seamless line (no bright joints).
fn beam(local: vec2<f32>, len: f32, sigma: f32) -> f32 {
    let k = 0.70710678 / sigma;
    let across = local.y / sigma;
    return exp(-0.5 * across * across) * 0.5 * (erf((len - local.x) * k) + erf(local.x * k));
}

fn gaussian(d2: f32, sigma: f32) -> f32 {
    return exp(-0.5 * d2 / (sigma * sigma));
}

@fragment
fn fs_trace(in: TraceOut) -> @location(0) vec4<f32> {
    let s = p.ppp;
    var i: f32;
    if in.len < 0.0 {
        let d2 = dot(in.local, in.local);
        i = DOT_GAIN * gaussian(d2, DOT_SIGMA * s) + DOT_GLOW_GAIN * gaussian(d2, DOT_GLOW_SIGMA * s);
    } else {
        i = beam(in.local, in.len, CORE_SIGMA * s) + GLOW_GAIN * beam(in.local, in.len, GLOW_SIGMA * s);
    }
    return in.color * (i * p.gain);
}

fn linear_from_gamma_rgb(srgb: vec3<f32>) -> vec3<f32> {
    let cutoff = srgb < vec3<f32>(0.04045);
    let lower = srgb / vec3<f32>(12.92);
    let higher = pow((srgb + vec3<f32>(0.055)) / vec3<f32>(1.055), vec3<f32>(2.4));
    return select(higher, lower, cutoff);
}

// Interleaved gradient noise in [0, 1), against banding in the glow.
fn noise(frag: vec2<f32>) -> f32 {
    return fract(52.9829189 * fract(dot(frag, vec2<f32>(0.06711056, 0.00583715))));
}

@fragment
fn fs_composite(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {
    let texel = clamp(vec2<i32>(floor(frag.xy - p.origin)), vec2<i32>(0), vec2<i32>(p.size) - 1);
    let v = textureLoad(acc, texel, 0);
    if !(v.a > FLUSH) {
        return vec4<f32>(0.0);
    }
    let hue = v.rgb / v.a;
    let color = mix(hue, vec3<f32>(1.0), HOT * smoothstep(HOT_START, HOT_FULL, v.a));
    let coverage = clamp(1.0 - exp(-EXPOSURE * v.a) + (noise(frag.xy) - 0.5) / 255.0, 0.0, 1.0);
    var rgb = color * coverage;
    if LINEAR_OUTPUT {
        rgb = linear_from_gamma_rgb(rgb);
    }
    return vec4<f32>(rgb, coverage);
}
