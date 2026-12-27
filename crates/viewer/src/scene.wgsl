struct Scene {
    view_projection: mat4x4f,
    viewport: vec2f,
    line_width: f32,
    mark_radius: f32,
    floor_z: f32,
    grid_step: f32,
    fade_near: f32,
    fade_far: f32,
    grid_min: vec2f,
    grid_max: vec2f,
    grid_phase: vec2f,
    dot_radius: f32,
    casing_width: f32,
    playhead: vec3f,
    played: u32,
    background: vec4f,
    route: vec4f,
    route_ahead: vec4f,
    shadow: vec4f,
    grid_minor: vec4f,
    grid_major: vec4f,
    gap: vec4f,
    casing: vec4f,
    selected_from: Place,
    selected_to: Place,
    ramp: array<vec4f, 3>,
    ramp_from: f32,
    ramp_to: f32,
    has_ramp: u32,
    dot_opacity: f32,
}

/// A point on the route and the last sample at or before it.
struct Place {
    point: vec3f,
    sample: u32,
}

@group(0) @binding(0) var<uniform> scene: Scene;

override FLATTEN: bool = false;
override CASING: bool = false;

const OUTSIDE = vec4f(0.0, 0.0, 2.0, 1.0);

fn faded(color: vec4f, depth: f32) -> vec4f {
    let amount = smoothstep(scene.fade_near, scene.fade_far, depth);
    return mix(color, scene.background, amount * 0.55);
}

struct LineVertex {
    @builtin(position) position: vec4f,
    @location(0) depth: f32,
    @location(1) along: f32,
    @location(2) value: f32,
    @location(3) @interpolate(flat) played_until: f32,
    @location(4) @interpolate(flat) selected: vec2f,
}

/// Where a place lies between two vertices: below zero before them and above one after them.
fn share_of(place: vec3f, sample: u32, start: vec3f, end: vec3f, first: u32, last: u32) -> f32 {
    if sample >= last {
        return 2.0;
    }
    let along = end - start;
    let length_squared = dot(along, along);
    if sample < first || length_squared == 0.0 {
        return -1.0;
    }
    return clamp(dot(place - start, along) / length_squared, 0.0, 1.0);
}

fn ramp(value: f32) -> vec4f {
    let share = clamp((value - scene.ramp_from) / (scene.ramp_to - scene.ramp_from), 0.0, 1.0);
    let lower = mix(scene.ramp[0], scene.ramp[1], min(share * 2.0, 1.0));
    return mix(lower, scene.ramp[2], max(share * 2.0 - 1.0, 0.0));
}

@vertex
fn line_vertex(
    @location(0) start: vec3f,
    @location(1) start_tag: u32,
    @location(2) end: vec3f,
    @location(3) end_tag: u32,
    @builtin(vertex_index) corner: u32,
) -> LineVertex {
    return line(start, start_tag, end, end_tag, vec2f(start.z, end.z), corner);
}

@vertex
fn speed_vertex(
    @location(0) start: vec3f,
    @location(1) start_tag: u32,
    @location(2) end: vec3f,
    @location(3) end_tag: u32,
    @location(4) start_speed: f32,
    @location(5) end_speed: f32,
    @builtin(vertex_index) corner: u32,
) -> LineVertex {
    return line(start, start_tag, end, end_tag, vec2f(start_speed, end_speed), corner);
}

fn line(
    start: vec3f,
    start_tag: u32,
    end: vec3f,
    end_tag: u32,
    values: vec2f,
    corner: u32,
) -> LineVertex {
    var out: LineVertex;
    out.position = OUTSIDE;
    if (start_tag & 1u) == 0u {
        return out;
    }
    var a = start;
    var b = end;
    if FLATTEN {
        a.z = scene.floor_z;
        b.z = scene.floor_z;
    }
    var clip_a = scene.view_projection * vec4f(a, 1.0);
    var clip_b = scene.view_projection * vec4f(b, 1.0);
    if clip_a.z < 0.0 && clip_b.z < 0.0 {
        return out;
    }
    var from_share = 0.0;
    var to_share = 1.0;
    if clip_a.z < 0.0 {
        from_share = clip_a.z / (clip_a.z - clip_b.z);
        clip_a = mix(clip_a, clip_b, from_share);
    } else if clip_b.z < 0.0 {
        to_share = clip_a.z / (clip_a.z - clip_b.z);
        clip_b = mix(clip_a, clip_b, to_share);
    }

    let half_viewport = scene.viewport * 0.5;
    let screen_a = clip_a.xy / clip_a.w * half_viewport;
    let screen_b = clip_b.xy / clip_b.w * half_viewport;
    let delta = screen_b - screen_a;
    let span = length(delta);
    var direction = vec2f(1.0, 0.0);
    if span > 1e-4 {
        direction = delta / span;
    }
    let normal = vec2f(-direction.y, direction.x);
    let at_end = (corner & 1u) == 1u;
    let side = f32(corner >> 1u) * 2.0 - 1.0;
    let half_width = select(scene.line_width, scene.casing_width, CASING) * 0.5;
    let along = select(-direction, direction, at_end) * scene.line_width * 0.5;
    let offset = (normal * side * half_width + along) / half_viewport;
    var clip = select(clip_a, clip_b, at_end);
    out.depth = clip.w;
    clip = vec4f(clip.xy + offset * clip.w, clip.zw);
    out.position = clip;
    out.along = select(from_share, to_share, at_end);
    out.value = mix(values.x, values.y, out.along);
    let first = start_tag >> 1u;
    let last = end_tag >> 1u;
    out.played_until = share_of(scene.playhead, scene.played, start, end, first, last);
    let selected_from = scene.selected_from;
    let selected_to = scene.selected_to;
    out.selected = vec2f(
        share_of(selected_from.point, selected_from.sample, start, end, first, last),
        share_of(selected_to.point, selected_to.sample, start, end, first, last),
    );
    return out;
}

@fragment
fn line_fragment(in: LineVertex) -> @location(0) vec4f {
    if FLATTEN {
        return faded(scene.shadow, in.depth);
    }
    if CASING {
        if in.along < in.selected.x || in.along > in.selected.y {
            discard;
        }
        return faded(scene.casing, in.depth);
    }
    if scene.has_ramp != 0u {
        return ramp(in.value);
    }
    // Fading as much as the ground does would make flown parts look like parts ahead.
    let color = select(scene.route_ahead, scene.route, in.along < in.played_until);
    return mix(color, faded(color, in.depth), 0.35);
}

struct FloorVertex {
    @builtin(position) position: vec4f,
    @location(0) plane: vec2f,
    @location(1) depth: f32,
}

@vertex
fn floor_vertex(@builtin(vertex_index) corner: u32) -> FloorVertex {
    let share = vec2f(f32(corner & 1u), f32(corner >> 1u));
    let plane = mix(scene.grid_min, scene.grid_max, share);
    var out: FloorVertex;
    out.position = scene.view_projection * vec4f(plane, scene.floor_z, 1.0);
    out.plane = plane;
    out.depth = out.position.w;
    return out;
}

fn line_coverage(coordinate: vec2f, width: vec2f) -> f32 {
    let distance = abs(fract(coordinate - 0.5) - 0.5) / max(width, vec2f(1e-9));
    let density = 1.0 - smoothstep(vec2f(0.2), vec2f(0.6), width);
    let coverage = (1.0 - min(distance, vec2f(1.0))) * density;
    return max(coverage.x, coverage.y);
}

@fragment
fn floor_fragment(in: FloorVertex) -> @location(0) vec4f {
    let coordinate = (in.plane + scene.grid_phase) / scene.grid_step;
    let width = fwidth(coordinate);
    let edge_pixels = min(in.plane - scene.grid_min, scene.grid_max - in.plane) / max(fwidth(in.plane), vec2f(1e-9));
    let border = 1.0 - clamp(min(edge_pixels.x, edge_pixels.y) - 0.5, 0.0, 1.0);
    let minor = line_coverage(coordinate, width);
    let major = max(line_coverage(coordinate / 5.0, width / 5.0), border);
    let color = mix(scene.grid_minor, scene.grid_major, major);
    return vec4f(faded(color, in.depth).rgb, max(minor, major));
}

const LAST_VALID = 1u;
const FIRST_RECOVERED = 2u;
const ISOLATED = 4u;

struct MarkVertex {
    @builtin(position) position: vec4f,
    @location(0) offset: vec2f,
    @location(1) @interpolate(flat) kinds: u32,
    @location(2) @interpolate(flat) height: f32,
}

@vertex
fn mark_vertex(
    @location(0) center: vec3f,
    @location(1) kinds: u32,
    @builtin(vertex_index) corner: u32,
) -> MarkVertex {
    var out: MarkVertex;
    out.kinds = kinds;
    out.height = center.z;
    if scene.mark_radius == 0.0 {
        out.kinds &= ISOLATED;
    }
    var radius = 0.0;
    if (out.kinds & (LAST_VALID | FIRST_RECOVERED)) != 0u {
        radius = scene.mark_radius;
    }
    if (kinds & ISOLATED) != 0u {
        radius = max(radius, scene.dot_radius);
    }
    let side = vec2f(f32(corner & 1u), f32(corner >> 1u)) * 2.0 - 1.0;
    out.offset = side * (radius + 1.0);
    let clip = scene.view_projection * vec4f(center, 1.0);
    out.position = vec4f(clip.xy + out.offset / (scene.viewport * 0.5) * clip.w, clip.zw);
    if clip.z < 0.0 {
        out.position = OUTSIDE;
    }
    return out;
}

fn over(below: vec4f, color: vec3f, coverage: f32) -> vec4f {
    return vec4f(mix(below.rgb, color, coverage), mix(below.a, 1.0, coverage));
}

fn gap_edge(below: vec4f, distance: f32, softness: f32) -> vec4f {
    let coverage = 1.0 - smoothstep(1.0 - softness, 1.0, distance);
    let ring = smoothstep(0.62 - softness, 0.62, distance);
    return over(below, mix(scene.background.rgb, scene.gap.rgb, ring), coverage);
}

@fragment
fn mark_fragment(in: MarkVertex) -> @location(0) vec4f {
    let round = length(in.offset);
    let mark_radius = max(scene.mark_radius, 1.0);
    let ring = round / mark_radius;
    let diamond = (abs(in.offset.x) + abs(in.offset.y)) * 0.92 / mark_radius;
    let spot = round / scene.dot_radius;
    let softness = fwidth(vec3f(ring, diamond, spot));
    var color = vec4f(0.0);
    if (in.kinds & LAST_VALID) != 0u {
        color = gap_edge(color, ring, softness.x);
    }
    if (in.kinds & FIRST_RECOVERED) != 0u {
        color = gap_edge(color, diamond, softness.y);
    }
    if (in.kinds & ISOLATED) != 0u {
        let spot_color = select(scene.route, ramp(in.height), scene.has_ramp == 1u);
        let coverage = 1.0 - smoothstep(1.0 - softness.z, 1.0, spot);
        color = over(color, spot_color.rgb, coverage * scene.dot_opacity);
    }
    if color.a <= 0.0 {
        discard;
    }
    return vec4f(color.rgb / color.a, color.a);
}
