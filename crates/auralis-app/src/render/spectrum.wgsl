// Spectrum curves. Each curve is drawn as one vertical strip per segment (strips tile the rect
// horizontally without overlap, so nothing is blended twice). The fragment shader measures the
// distance to the nearby segments of the polyline and composes fill, glow and line itself.
//
// Coordinates are physical pixels relative to the rect's top-left corner ("local").
// Colors are sRGB gamma like egui's Color32; output is premultiplied, blended like egui.

struct Params {
    // Rect top-left relative to the viewport egui set for the callback, in px.
    origin: vec2<f32>,
    // Rect size in px.
    size: vec2<f32>,
    // Viewport size in px.
    viewport: vec2<f32>,
    ppp: f32,
    // Points per curve (>= 2).
    n: u32,
    // Highest point (smallest y) of the live / compare curve: where its fill gradient starts.
    fill_top: f32,
    fill_top_compare: f32,
    // live, peak, reference, compare (gamma, premultiplied alpha).
    colors: array<vec4<f32>, 4>,
}

// Layout: live y[n], peak y[n], reference y[n], compare y[n], reference arc length[n]; local px.
@group(0) @binding(0) var<uniform> p: Params;
@group(0) @binding(1) var<storage, read> data: array<f32>;

// Set when the target format is *Srgb (egui then expects linear output, see egui.wgsl).
override LINEAR_OUTPUT: bool = false;

const LIVE: u32 = 0u;
const REFERENCE: u32 = 2u;
const COMPARE: u32 = 3u;
// Logical px.
const LIVE_WIDTH: f32 = 1.5;
const THIN_WIDTH: f32 = 1.0;
const GLOW_RADIUS: f32 = 6.0;
const GLOW_ALPHA: f32 = 0.22;
const FILL_ALPHA: f32 = 0.28;
const COMPARE_FILL_ALPHA: f32 = 0.10;
const DASH: f32 = 6.0;
const GAP: f32 = 4.0;
// shortcut: bounds the per-pixel segment search; only hit with far more points than pixels.
const MAX_REACH_SEGMENTS: i32 = 128;

struct VertexOut {
    @builtin(position) position: vec4<f32>,
    @location(0) local: vec2<f32>,
    @location(1) @interpolate(flat) curve: u32,
    // Lowest point (largest y) of the line near this strip.
    @location(2) @interpolate(flat) line_bottom: f32,
}

fn seg_width() -> f32 {
    return p.size.x / f32(p.n - 1u);
}

fn point(curve: u32, i: i32) -> vec2<f32> {
    return vec2<f32>(f32(i) * seg_width(), data[curve * p.n + u32(i)]);
}

fn line_width(curve: u32) -> f32 {
    return select(THIN_WIDTH, LIVE_WIDTH, curve == LIVE || curve == COMPARE) * p.ppp;
}

fn has_fill(curve: u32) -> bool {
    return curve == LIVE || curve == COMPARE;
}

// How far from the line (px) this curve still paints something.
fn reach(curve: u32) -> f32 {
    let glow = select(0.0, GLOW_RADIUS * p.ppp, curve == LIVE);
    return 0.5 * line_width(curve) + glow + 1.0;
}

// Number of neighbor segments on each side that can be within `reach`.
fn reach_segments(curve: u32) -> i32 {
    return min(i32(ceil(reach(curve) / seg_width())), MAX_REACH_SEGMENTS);
}

@vertex
fn vs_main(@builtin(vertex_index) vi: u32, @builtin(instance_index) curve: u32) -> VertexOut {
    let seg = i32(vi / 6u);
    let corner = vi % 6u;
    // Two triangles: (L,T) (R,T) (L,B) / (L,B) (R,T) (R,B).
    let right = corner == 1u || corner == 4u || corner == 5u;
    let bottom = corner == 2u || corner == 3u || corner == 5u;

    let k = reach_segments(curve);
    let last = i32(p.n) - 1;
    var y_min = 1e30;
    var y_max = -1e30;
    for (var j = max(seg - k, 0); j <= min(seg + 1 + k, last); j++) {
        let y = data[curve * p.n + u32(j)];
        y_min = min(y_min, y);
        y_max = max(y_max, y);
    }
    let r = reach(curve);

    // Integer column so neighbor strips share bit-identical edges (no seams).
    let x = f32(seg + select(0, 1, right)) * seg_width();
    var y = y_min - r;
    if bottom {
        y = select(y_max + r, p.size.y, has_fill(curve));
    }

    var out: VertexOut;
    out.local = vec2<f32>(x, y);
    let ndc = (p.origin + out.local) / p.viewport * 2.0 - 1.0;
    out.position = vec4<f32>(ndc.x, -ndc.y, 0.0, 1.0);
    out.curve = curve;
    out.line_bottom = y_max;
    return out;
}

fn linear_from_gamma_rgb(srgb: vec3<f32>) -> vec3<f32> {
    let cutoff = srgb < vec3<f32>(0.04045);
    let lower = srgb / vec3<f32>(12.92);
    let higher = pow((srgb + vec3<f32>(0.055)) / vec3<f32>(1.055), vec3<f32>(2.4));
    return select(higher, lower, cutoff);
}

// Interleaved gradient noise in [0, 1), against banding in the fill gradient.
fn noise(frag: vec2<f32>) -> f32 {
    return fract(52.9829189 * fract(dot(frag, vec2<f32>(0.06711056, 0.00583715))));
}

fn shade(curve: u32, alpha: f32) -> vec4<f32> {
    let c = p.colors[curve];
    var rgb = c.rgb * alpha;
    if LINEAR_OUTPUT {
        rgb = linear_from_gamma_rgb(rgb);
    }
    return vec4<f32>(rgb, c.a * alpha);
}

@fragment
fn fs_main(in: VertexOut) -> @location(0) vec4<f32> {
    let curve = in.curve;
    let pos = in.local;
    let w = seg_width();
    let last_seg = i32(p.n) - 2;
    let col = clamp(i32(floor(pos.x / w)), 0, last_seg);

    // Fill under the curve. The gradient is the same for every column (from the curve's highest
    // point down to the bottom edge): a per-column gradient shows vertical streaks on noisy data.
    var fill = 0.0;
    if has_fill(curve) {
        let a = point(curve, col);
        let b = point(curve, col + 1);
        let y_curve = mix(a.y, b.y, clamp((pos.x - a.x) / w, 0.0, 1.0));
        let top = select(p.fill_top_compare, p.fill_top, curve == LIVE);
        let depth = clamp((pos.y - top) / max(p.size.y - top, 1.0), 0.0, 1.0);
        let edge = clamp(pos.y - y_curve + 0.5, 0.0, 1.0);
        fill = select(COMPARE_FILL_ALPHA, FILL_ALPHA, curve == LIVE) * (1.0 - depth) * edge;
        fill = max(fill + (noise(in.position.xy) - 0.5) / 255.0 * edge, 0.0);
    }
    if pos.y > in.line_bottom + reach(curve) {
        return shade(curve, fill);
    }

    // Distance to the polyline (closest of the nearby segments).
    let k = reach_segments(curve);
    var dist = 1e30;
    var along = 0.0;
    for (var j = max(col - k, 0); j <= min(col + k, last_seg); j++) {
        let a = point(curve, j);
        let ab = point(curve, j + 1) - a;
        let t = clamp(dot(pos - a, ab) / dot(ab, ab), 0.0, 1.0);
        let d = length(pos - a - ab * t);
        if d < dist {
            dist = d;
            if curve == REFERENCE {
                along = data[4u * p.n + u32(j)] + t * length(ab);
            }
        }
    }

    var line = clamp(0.5 * line_width(curve) + 0.5 - dist, 0.0, 1.0);
    if curve == REFERENCE {
        // Dashes along the curve, anti-aliased at their ends.
        let dash = DASH * p.ppp;
        let period = (DASH + GAP) * p.ppp;
        let m = along % period;
        let inside = select(m - period, min(m, dash - m), m < dash + 0.5 * GAP * p.ppp);
        line *= clamp(inside + 0.5, 0.0, 1.0);
    }
    var glow = 0.0;
    if curve == LIVE {
        let g = 1.0 - clamp(dist / (GLOW_RADIUS * p.ppp), 0.0, 1.0);
        glow = GLOW_ALPHA * g * g;
    }
    // Same color for all layers: alpha of line over glow over fill.
    let alpha = 1.0 - (1.0 - fill) * (1.0 - glow) * (1.0 - line);
    return shade(curve, alpha);
}
