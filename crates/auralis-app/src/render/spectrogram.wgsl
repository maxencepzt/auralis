// Scrolling spectrogram. The history texture is `rows` texels wide and `capacity` texels
// tall: texel (row, slot) is the dB value of frequency bin `row` in column `slot`. Columns
// are written in a ring; `cursor` is the next slot to write, so the newest column is at
// `cursor - 1`. Scrolling is just this ring offset, no data ever moves.

struct Uniforms {
    signal: vec4<f32>,   // playhead color, gamma-space RGBA
    size_px: vec2<f32>,  // viewport size in physical pixels
    db_floor: f32,
    db_scale: f32,       // 1 / (db_ceiling - db_floor)
    ppp: f32,            // pixels per point
    palette_v: f32,      // v coordinate of the palette row
    visible: f32,        // columns shown across the rect
    count: u32,          // valid columns in the ring
    cursor: u32,
    capacity: u32,
    rows: u32,
    flags: u32,          // bit 0: vertical, bit 1: sRGB render target
};

@group(0) @binding(0) var<uniform> u: Uniforms;
@group(0) @binding(1) var history: texture_2d<f32>;
@group(0) @binding(2) var palette: texture_2d<f32>;
@group(0) @binding(3) var palette_sampler: sampler;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>, // (0,0) top-left of the rect, (1,1) bottom-right
};

// One oversized triangle covering the viewport egui set to the callback rect.
@vertex
fn vs_main(@builtin(vertex_index) i: u32) -> VsOut {
    let uv = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    var out: VsOut;
    out.pos = vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, 0.0, 1.0);
    out.uv = uv;
    return out;
}

const EMPTY_DB: f32 = -1.0e4;

// `age` 0 = newest column.
fn column_db(age: i32, row: i32) -> f32 {
    if age >= i32(u.count) {
        return EMPTY_DB;
    }
    let cap = i32(u.capacity);
    let slot = (i32(u.cursor) - 1 - age + cap) % cap;
    return textureLoad(history, vec2<i32>(row, slot), 0).r;
}

// Manual bilinear filtering (R32Float is not filterable). Texel centers sit on integers.
fn bilinear(x: f32, y: f32) -> f32 {
    let xc = max(x, 0.0);
    let yc = clamp(y, 0.0, f32(u.rows - 1u));
    let x0 = floor(xc);
    let y0 = floor(yc);
    let fx = xc - x0;
    let fy = yc - y0;
    let a0 = i32(x0);
    let r0 = i32(y0);
    let r1 = min(r0 + 1, i32(u.rows) - 1);
    let near = mix(column_db(a0, r0), column_db(a0, r1), fy);
    let far = mix(column_db(a0 + 1, r0), column_db(a0 + 1, r1), fy);
    return mix(near, far, fx);
}

fn linear_from_gamma(srgb: vec3<f32>) -> vec3<f32> {
    let cutoff = srgb < vec3<f32>(0.04045);
    let lower = srgb / vec3<f32>(12.92);
    let higher = pow((srgb + vec3<f32>(0.055)) / vec3<f32>(1.055), vec3<f32>(2.4));
    return select(higher, lower, cutoff);
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    // `along`: 0 at the newest edge, 1 at the oldest. `across`: 0 at the lowest frequency.
    var along: f32;
    var across: f32;
    var time_px: f32;
    var freq_px: f32;
    if (u.flags & 1u) != 0u {
        along = in.uv.y;
        across = in.uv.x;
        time_px = u.size_px.y;
        freq_px = u.size_px.x;
    } else {
        along = 1.0 - in.uv.x;
        across = 1.0 - in.uv.y;
        time_px = u.size_px.x;
        freq_px = u.size_px.y;
    }

    let rows = f32(u.rows);
    let x = along * u.visible - 0.5;
    let y = across * rows - 0.5;

    // When minified, take the max over the pixel footprint so short events and thin
    // harmonics never vanish or shimmer while scrolling. Magnified: plain bilinear.
    let foot_x = u.visible / max(time_px, 1.0);
    let foot_y = rows / max(freq_px, 1.0);
    let nx = clamp(i32(ceil(foot_x)), 1, 16);
    let ny = clamp(i32(ceil(foot_y)), 1, 8);
    var db = EMPTY_DB;
    for (var i = 0; i < nx; i++) {
        let sx = x + ((f32(i) + 0.5) / f32(nx) - 0.5) * foot_x;
        for (var j = 0; j < ny; j++) {
            let sy = y + ((f32(j) + 0.5) / f32(ny) - 0.5) * foot_y;
            db = max(db, bilinear(sx, sy));
        }
    }

    let t = clamp((db - u.db_floor) * u.db_scale, 0.0, 1.0);
    // Palette texels hold gamma-space colors and are filtered in gamma space, like egui.
    var color = textureSampleLevel(palette, palette_sampler, vec2<f32>((t * 255.0 + 0.5) / 256.0, u.palette_v), 0.0).rgb;

    // Playhead: ~1.5 pt line on the newest edge plus a soft glow fading over ~8 pt.
    let d = along * time_px;
    let core = clamp(1.5 * u.ppp + 0.5 - d, 0.0, 1.0);
    let glow = 0.4 * exp(-d / (2.7 * u.ppp));
    color = mix(color, u.signal.rgb, max(core, glow));

    if (u.flags & 2u) != 0u {
        color = linear_from_gamma(color);
    }
    return vec4<f32>(color, 1.0);
}
