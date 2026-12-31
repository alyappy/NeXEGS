struct ScreenUniform {
    size: vec2<f32>,
    _pad: vec2<f32>,
};

@group(0) @binding(0)
var<uniform> u_screen: ScreenUniform;

@group(1) @binding(0)
var t_tex: texture_2d<f32>;
@group(1) @binding(1)
var s_tex: sampler;

struct QuadIn {
    @location(0) pos: vec2<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) color: vec4<f32>,
    @location(3) params: vec4<f32>, // x: mode (0=rgba, 1=text_r8, 2=solid), y: filter, z: strength, w: unused
};

struct QuadOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
    @location(2) params: vec4<f32>,
};

@vertex
fn sprite_vs(in: QuadIn) -> QuadOut {
    var out: QuadOut;
    let ndc_x = (in.pos.x / u_screen.size.x) * 2.0 - 1.0;
    let ndc_y = 1.0 - (in.pos.y / u_screen.size.y) * 2.0;
    out.clip_pos = vec4<f32>(ndc_x, ndc_y, 0.0, 1.0);
    out.uv = in.uv;
    out.color = in.color;
    out.params = in.params;
    return out;
}

@fragment
fn sprite_fs(in: QuadOut) -> @location(0) vec4<f32> {
    let mode = i32(in.params.x + 0.5);
    var col: vec4<f32>;
    if (mode == 2) {
        col = in.color;
    } else if (mode == 1) {
        let a = textureSample(t_tex, s_tex, in.uv).r;
        col = vec4<f32>(in.color.rgb, in.color.a * a);
    } else {
        let texel = textureSample(t_tex, s_tex, in.uv);
        col = texel * in.color;
    }

    let filt = i32(in.params.y + 0.5);
    let str = clamp(in.params.z, 0.0, 1.0);
    if (filt == 1 && str > 0.0) {
        // Sepia
        let g = dot(col.rgb, vec3<f32>(0.299, 0.587, 0.114));
        let sep = vec3<f32>(min(1.0, g * 1.15), min(1.0, g * 0.95), min(1.0, g * 0.72));
        col = vec4<f32>(mix(col.rgb, sep, str), col.a);
    } else if (filt == 2 && str > 0.0) {
        // Monochrome
        let g = dot(col.rgb, vec3<f32>(0.299, 0.587, 0.114));
        col = vec4<f32>(mix(col.rgb, vec3<f32>(g, g, g), str), col.a);
    } else if (filt == 3 && str > 0.0) {
        // Negative
        col = vec4<f32>(mix(col.rgb, vec3<f32>(1.0) - col.rgb, str), col.a);
    } else if (filt == 4 && str > 0.0) {
        // White flash
        col = vec4<f32>(mix(col.rgb, vec3<f32>(1.0, 1.0, 1.0), str), col.a);
    }

    if (col.a <= 0.001) {
        discard;
    }
    return col;
}

// ============================================================================
// Post-FX & Screen Transition Shader
// ============================================================================

struct PostUniform {
    trans_kind: u32,
    trans_progress: f32,
    rule_flags: u32,
    is_srgb_target: u32,
    fade_level: f32,  // 1.0 = normal, 0.0 = black
    flash_level: f32, // 0.0 = normal, 1.0 = full flash
    sepia: f32,
    mono_neg: u32,    // bit 0 = mono, bit 1 = negative
    viewport: vec4<f32>, // x0, y0, x1, y1 in normalized [0..1]
    shake_zoom: vec4<f32>, // shake_x, shake_y, zoom_x, zoom_y
    zoom_center_rot: vec4<f32>, // cx_norm, cy_norm, rot_rad, aspect
    fx_extra: vec4<f32>, // x=blur_radius, y=mosaic_blocks, z=trans_param, w=time_sec
    trans_in_zoom: vec4<f32>,   // in_zx, in_zy, in_cx_norm, in_cy_norm
    trans_out_zoom: vec4<f32>,  // out_zx, out_zy, out_cx_norm, out_cy_norm
    trans_rot_dir: vec4<f32>,   // in_rot_rad, out_rot_rad, dir_in, dir_out
    trans_wave: vec4<f32>,      // wave_strength, wave_fineness, 0, 0
    fade_rgb: vec4<f32>,        // fade tint r,g,b (0..1), unused
    flash_rgb: vec4<f32>,       // flash tint r,g,b (0..1), unused
};

@group(0) @binding(0)
var<uniform> u_post: PostUniform;
@group(0) @binding(1)
var t_curr: texture_2d<f32>;
@group(0) @binding(2)
var t_prev: texture_2d<f32>;
@group(0) @binding(3)
var t_rule: texture_2d<f32>;
@group(0) @binding(4)
var s_post: sampler;

struct FullscreenOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn post_vs(@builtin(vertex_index) vid: u32) -> FullscreenOut {
    var pos = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -3.0),
        vec2<f32>( 3.0,  1.0),
        vec2<f32>(-1.0,  1.0),
    );
    var out: FullscreenOut;
    let p = pos[vid];
    out.clip_pos = vec4<f32>(p, 0.0, 1.0);
    out.uv = vec2<f32>(p.x * 0.5 + 0.5, 0.5 - p.y * 0.5);
    return out;
}

fn srgb_to_linear(c: vec3<f32>) -> vec3<f32> {
    let low = c / 12.92;
    let high = pow((c + vec3<f32>(0.055)) / 1.055, vec3<f32>(2.4));
    return select(high, low, c <= vec3<f32>(0.04045));
}

fn scroll_axis(dir: i32) -> vec2<f32> {
    // Official Script/script.h SCROLL_* enum:
    // 0=STOP, 1=RIGHT, 2=RIGHTDOWN, 3=DOWN, 4=LEFTDOWN, 5=LEFT, 6=LEFTUP, 7=UP, 8=RIGHTUP
    switch (dir) {
        case 1: { return vec2<f32>( 1.0,  0.0); }
        case 2: { return vec2<f32>( 1.0,  1.0); }
        case 3: { return vec2<f32>( 0.0,  1.0); }
        case 4: { return vec2<f32>(-1.0,  1.0); }
        case 5: { return vec2<f32>(-1.0,  0.0); }
        case 6: { return vec2<f32>(-1.0, -1.0); }
        case 7: { return vec2<f32>( 0.0, -1.0); }
        case 8: { return vec2<f32>( 1.0, -1.0); }
        default: { return vec2<f32>(0.0, 0.0); }
    }
}

fn zoom_rot_uv(base: vec2<f32>, zx: f32, zy: f32, center: vec2<f32>, rot: f32, asp: f32) -> vec2<f32> {
    var d = base - center;
    if (abs(rot) > 0.0001) {
        let c = cos(-rot);
        let s = sin(-rot);
        let ax = d.x * asp;
        let ay = d.y;
        d = vec2<f32>((ax * c - ay * s) / asp, ax * s + ay * c);
    }
    return d / vec2<f32>(max(0.001, zx), max(0.001, zy)) + center;
}

fn apply_screen_filters(rgb_in: vec3<f32>) -> vec3<f32> {
    var c = rgb_in;
    if (u_post.sepia > 0.0) {
        let g = dot(c, vec3<f32>(0.299, 0.587, 0.114));
        let sep = vec3<f32>(min(1.0, g * 1.15), min(1.0, g * 0.95), min(1.0, g * 0.72));
        c = mix(c, sep, clamp(u_post.sepia, 0.0, 1.0));
    }
    if ((u_post.mono_neg & 1u) != 0u) {
        let g = dot(c, vec3<f32>(0.299, 0.587, 0.114));
        c = vec3<f32>(g, g, g);
    }
    if ((u_post.mono_neg & 2u) != 0u) {
        c = vec3<f32>(1.0) - c;
    }
    return c;
}

fn sample_with_fx(tex: texture_2d<f32>, samp: sampler, base_uv: vec2<f32>, blur_r: f32, mosaic: f32) -> vec3<f32> {
    var suv = base_uv;
    if (mosaic > 1.5) {
        let step_x = mosaic / 1920.0;
        let step_y = mosaic / 1080.0;
        suv = vec2<f32>(
            (floor(suv.x / step_x) + 0.5) * step_x,
            (floor(suv.y / step_y) + 0.5) * step_y
        );
    }
    if (suv.x < 0.0 || suv.x > 1.0 || suv.y < 0.0 || suv.y > 1.0) {
        return vec3<f32>(0.0, 0.0, 0.0);
    }
    if (blur_r <= 0.0002) {
        return textureSample(tex, samp, suv).rgb;
    }
    let rx = blur_r;
    let ry = blur_r * 1.7777;
    var acc = textureSample(tex, samp, suv).rgb * 0.24;
    acc += textureSample(tex, samp, clamp(suv + vec2<f32>( rx,  0.0), vec2<f32>(0.0), vec2<f32>(1.0))).rgb * 0.12;
    acc += textureSample(tex, samp, clamp(suv + vec2<f32>(-rx,  0.0), vec2<f32>(0.0), vec2<f32>(1.0))).rgb * 0.12;
    acc += textureSample(tex, samp, clamp(suv + vec2<f32>( 0.0,  ry), vec2<f32>(0.0), vec2<f32>(1.0))).rgb * 0.12;
    acc += textureSample(tex, samp, clamp(suv + vec2<f32>( 0.0, -ry), vec2<f32>(0.0), vec2<f32>(1.0))).rgb * 0.12;
    acc += textureSample(tex, samp, clamp(suv + vec2<f32>( rx * 0.7,  ry * 0.7), vec2<f32>(0.0), vec2<f32>(1.0))).rgb * 0.07;
    acc += textureSample(tex, samp, clamp(suv + vec2<f32>(-rx * 0.7,  ry * 0.7), vec2<f32>(0.0), vec2<f32>(1.0))).rgb * 0.07;
    acc += textureSample(tex, samp, clamp(suv + vec2<f32>( rx * 0.7, -ry * 0.7), vec2<f32>(0.0), vec2<f32>(1.0))).rgb * 0.07;
    acc += textureSample(tex, samp, clamp(suv + vec2<f32>(-rx * 0.7, -ry * 0.7), vec2<f32>(0.0), vec2<f32>(1.0))).rgb * 0.07;
    return acc;
}

@fragment
fn post_fs(in: FullscreenOut) -> @location(0) vec4<f32> {
    // Letterbox / pillarbox check
    if (in.uv.x < u_post.viewport.x || in.uv.x > u_post.viewport.z ||
        in.uv.y < u_post.viewport.y || in.uv.y > u_post.viewport.w) {
        return vec4<f32>(0.0, 0.0, 0.0, 1.0);
    }
    let vw = max(0.0001, u_post.viewport.z - u_post.viewport.x);
    let vh = max(0.0001, u_post.viewport.w - u_post.viewport.y);
    // screen_uv is clean screen-space [0..1] for t_prev (already baked with scene A camera) & t_rule!
    let screen_uv = vec2<f32>(
        (in.uv.x - u_post.viewport.x) / vw,
        (in.uv.y - u_post.viewport.y) / vh
    );
    let asp = max(0.01, u_post.zoom_center_rot.w);

    // world_uv applies scene B camera zoom + rotate + shake ONLY to t_curr!
    let world_uv = zoom_rot_uv(
        screen_uv,
        u_post.shake_zoom.z,
        u_post.shake_zoom.w,
        u_post.zoom_center_rot.xy,
        u_post.zoom_center_rot.z,
        asp
    ) - u_post.shake_zoom.xy;

    let blur_r = u_post.fx_extra.x;
    let base_mosaic = u_post.fx_extra.y;
    let p = clamp(u_post.trans_progress, 0.0, 1.0);
    let tk = u_post.trans_kind;

    let in_zx = max(0.01, u_post.trans_in_zoom.x);
    let in_zy = max(0.01, u_post.trans_in_zoom.y);
    let in_c = u_post.trans_in_zoom.zw;
    let out_zx = max(0.01, u_post.trans_out_zoom.x);
    let out_zy = max(0.01, u_post.trans_out_zoom.y);
    let out_c = u_post.trans_out_zoom.zw;
    let in_rot = u_post.trans_rot_dir.x;
    let out_rot = u_post.trans_rot_dir.y;
    let dir_in = i32(round(u_post.trans_rot_dir.z));
    let dir_out = i32(round(u_post.trans_rot_dir.w));
    let wave_str = max(0.5, u_post.trans_wave.x);
    let wave_fine = max(1.0, u_post.trans_wave.y);

    // Dynamic UV warps for Zoom / Rotate / Wave / Mosaic transitions
    var curr_uv = world_uv;
    var prev_uv = screen_uv;
    var eff_mosaic = base_mosaic;

    // Zoom* (13=ZoomFadeIn, 14=ZoomFadeOut, 15=ZoomCrossFade, 33=ZoomFlashIn, 34=ZoomFlashOut, 35=ZoomAddIn, 36=ZoomAddOut)
    if (tk == 13u || tk == 33u || tk == 35u) {
        let zx = mix(in_zx, 1.0, p);
        let zy = mix(in_zy, 1.0, p);
        curr_uv = zoom_rot_uv(world_uv, zx, zy, in_c, 0.0, asp);
    } else if (tk == 14u || tk == 34u || tk == 36u) {
        let zx = mix(1.0, in_zx, p);
        let zy = mix(1.0, in_zy, p);
        curr_uv = zoom_rot_uv(world_uv, zx, zy, in_c, 0.0, asp);
    } else if (tk == 15u) {
        let czx = mix(in_zx, 1.0, p);
        let czy = mix(in_zy, 1.0, p);
        let pzx = mix(1.0, out_zx, p);
        let pzy = mix(1.0, out_zy, p);
        curr_uv = zoom_rot_uv(world_uv, czx, czy, in_c, 0.0, asp);
        prev_uv = zoom_rot_uv(screen_uv, pzx, pzy, out_c, 0.0, asp);
    } else if (tk == 26u || tk == 37u || tk == 39u) {
        // RotateFadeIn (26), RotateFlashIn (37), RotateAddIn (39)
        let zx = mix(in_zx, 1.0, p);
        let zy = mix(in_zy, 1.0, p);
        let ang = in_rot * (1.0 - p);
        curr_uv = zoom_rot_uv(world_uv, zx, zy, in_c, ang, asp);
    } else if (tk == 27u || tk == 38u || tk == 40u) {
        // RotateFadeOut (27), RotateFlashOut (38), RotateAddOut (40)
        let zx = mix(1.0, in_zx, p);
        let zy = mix(1.0, in_zy, p);
        let ang = in_rot * p;
        curr_uv = zoom_rot_uv(world_uv, zx, zy, in_c, ang, asp);
    } else if (tk == 28u) {
        // RotateCrossFade (28)
        let czx = mix(in_zx, 1.0, p);
        let czy = mix(in_zy, 1.0, p);
        let pzx = mix(1.0, out_zx, p);
        let pzy = mix(1.0, out_zy, p);
        curr_uv = zoom_rot_uv(world_uv, czx, czy, in_c, in_rot * (1.0 - p), asp);
        prev_uv = zoom_rot_uv(screen_uv, pzx, pzy, out_c, out_rot * p, asp);
    } else if (tk == 16u || tk == 18u || tk == 42u) {
        // MosaicFadeIn (16), MosaicFlashIn (18), MosaicAddIn (42)
        eff_mosaic = max(base_mosaic, (1.0 - p) * 48.0);
    } else if (tk == 17u || tk == 41u || tk == 43u) {
        // MosaicFadeOut (17), MosaicFlashOut (41), MosaicAddOut (43)
        eff_mosaic = max(base_mosaic, p * 48.0);
    } else if (tk == 19u) {
        // MosaicCrossFade (19)
        let tri = 1.0 - abs(p * 2.0 - 1.0);
        eff_mosaic = max(base_mosaic, tri * 44.0);
    } else if (tk == 23u || tk == 24u || tk == 25u || tk == 54u || tk == 55u) {
        // WaveFadeIn (23), WaveFadeOut (24), WaveCrossFade (25), WaveFlashIn (54), WaveFlashOut (55)
        let is_out = (tk == 24u || tk == 55u);
        let env = select(1.0 - p, p, is_out);
        let amp = select(env, 1.0 - abs(p * 2.0 - 1.0), tk == 25u) * (wave_str * 0.0065);
        let freq = wave_fine * 6.0;
        let disp = sin(screen_uv.y * freq + p * 12.56637) * amp;
        curr_uv.x = clamp(world_uv.x + disp, 0.0, 1.0);
        prev_uv.x = clamp(screen_uv.x - disp, 0.0, 1.0);
    }

    var curr = apply_screen_filters(sample_with_fx(t_curr, s_post, curr_uv, blur_r, eff_mosaic));
    var out_rgb = curr;

    if (tk == 0u) {
        // Static fade (with optional FadeRGB tint) + flash (with optional FlashRGB tint)
        let fl = clamp(u_post.fade_level, 0.0, 1.0);
        out_rgb = curr * u_post.fade_rgb.rgb * fl;
        let fsh = clamp(u_post.flash_level, 0.0, 1.0);
        out_rgb = mix(out_rgb, u_post.flash_rgb.rgb, fsh);
    } else if (tk == 1u || tk == 13u || tk == 16u || tk == 23u || tk == 26u) {
        // *FadeIn (black -> curr)
        out_rgb = curr * p;
    } else if (tk == 2u || tk == 14u || tk == 17u || tk == 24u || tk == 27u) {
        // *FadeOut (curr -> black)
        out_rgb = curr * (1.0 - p);
    } else if (tk == 3u || tk == 18u || tk == 33u || tk == 37u || tk == 54u) {
        // *FlashIn (white -> curr)
        out_rgb = mix(vec3<f32>(1.0), curr, p);
    } else if (tk == 4u || tk == 34u || tk == 38u || tk == 41u || tk == 55u) {
        // *FlashOut (curr -> white)
        out_rgb = mix(curr, vec3<f32>(1.0), p);
    } else if (tk == 31u || tk == 35u || tk == 39u || tk == 42u) {
        // AddIn / ZoomAddIn / RotateAddIn / MosaicAddIn (additive bloom white -> curr)
        out_rgb = clamp(curr + vec3<f32>(1.0 - p), vec3<f32>(0.0), vec3<f32>(1.0));
    } else if (tk == 32u || tk == 36u || tk == 40u || tk == 43u) {
        // AddOut / ZoomAddOut / RotateAddOut / MosaicAddOut (curr -> additive white)
        out_rgb = clamp(curr + vec3<f32>(p), vec3<f32>(0.0), vec3<f32>(1.0));
    } else if (tk == 5u || tk == 15u || tk == 19u || tk == 25u || tk == 28u) {
        // CrossFade / ZoomCrossFade / MosaicCrossFade / WaveCrossFade / RotateCrossFade (prev -> curr)
        let prev = sample_with_fx(t_prev, s_post, prev_uv, 0.0, eff_mosaic);
        out_rgb = mix(prev, curr, p);
    } else if (tk >= 6u && tk <= 10u) {
        // Rule transitions (6=RuleFadeIn, 7=RuleFadeOut, 8=RuleFlashIn, 9=RuleFlashOut, 10=RuleCrossFade)
        var ruv = clamp(screen_uv, vec2<f32>(0.0), vec2<f32>(1.0));
        if ((u_post.rule_flags & 0x00010000u) != 0u) { ruv.x = 1.0 - ruv.x; }
        if ((u_post.rule_flags & 0x00020000u) != 0u) { ruv.y = 1.0 - ruv.y; }
        var rv = textureSample(t_rule, s_post, ruv).r;
        if ((u_post.rule_flags & 0x00040000u) != 0u) { rv = 1.0 - rv; }
        let edge = 0.14;
        let threshold = p * (1.0 + edge) - edge * 0.5;
        let mask = clamp((threshold - rv + edge * 0.5) / edge, 0.0, 1.0);
        if (tk == 6u) {
            out_rgb = curr * mask;
        } else if (tk == 7u) {
            out_rgb = curr * (1.0 - mask);
        } else if (tk == 8u) {
            out_rgb = mix(vec3<f32>(1.0), curr, mask);
        } else if (tk == 9u) {
            out_rgb = mix(curr, vec3<f32>(1.0), mask);
        } else {
            let prev = textureSample(t_prev, s_post, clamp(screen_uv, vec2<f32>(0.0), vec2<f32>(1.0))).rgb;
            out_rgb = mix(prev, curr, mask);
        }
    } else if (tk == 11u || tk == 12u) {
        // CurtainFadeIn (11) / CurtainFadeOut (12): symmetric horizontal curtain
        let d = abs(screen_uv.x - 0.5) * 2.0;
        let open = select(1.0 - p, p, tk == 11u);
        let mask = clamp((open - d) * 32.0 + 0.5, 0.0, 1.0);
        out_rgb = curr * mask;
    } else if (tk == 50u || tk == 51u) {
        // SideCurtainFadeIn (50) / SideCurtainFadeOut (51): side=0 left-to-right, side=1 right-to-left
        let coord = select(screen_uv.x, 1.0 - screen_uv.x, dir_in != 0);
        let open = select(1.0 - p, p, tk == 50u);
        let mask = clamp((open - coord) * 32.0 + 0.5, 0.0, 1.0);
        out_rgb = curr * mask;
    } else if (tk == 20u || tk == 21u || tk == 22u || (tk >= 44u && tk <= 49u)) {
        // Scroll transitions with exact Script/script.h SCROLL_* (0..8) vectors:
        // 20=ScrollFadeIn, 21=ScrollFadeOut, 22=ScrollCrossFade
        // 44=ScrollFlashIn, 45=ScrollFlashOut, 46=ScrollAddIn, 47=ScrollAddOut
        // 48=ScrollIn (no fade), 49=ScrollOut (no fade), 56=ScrollCross (no fade)
        let ax_in = scroll_axis(dir_in);
        let enter_uv = world_uv + ax_in * (1.0 - p);
        let leave_uv = world_uv - ax_in * p;
        if (tk == 20u) {
            let s = apply_screen_filters(sample_with_fx(t_curr, s_post, enter_uv, blur_r, base_mosaic));
            out_rgb = s * p;
        } else if (tk == 21u) {
            let s = apply_screen_filters(sample_with_fx(t_curr, s_post, leave_uv, blur_r, base_mosaic));
            out_rgb = s * (1.0 - p);
        } else if (tk == 44u) {
            let s = apply_screen_filters(sample_with_fx(t_curr, s_post, enter_uv, blur_r, base_mosaic));
            out_rgb = mix(vec3<f32>(1.0), s, p);
        } else if (tk == 45u) {
            let s = apply_screen_filters(sample_with_fx(t_curr, s_post, leave_uv, blur_r, base_mosaic));
            out_rgb = mix(s, vec3<f32>(1.0), p);
        } else if (tk == 46u) {
            let s = apply_screen_filters(sample_with_fx(t_curr, s_post, enter_uv, blur_r, base_mosaic));
            out_rgb = clamp(s + vec3<f32>(1.0 - p), vec3<f32>(0.0), vec3<f32>(1.0));
        } else if (tk == 47u) {
            let s = apply_screen_filters(sample_with_fx(t_curr, s_post, leave_uv, blur_r, base_mosaic));
            out_rgb = clamp(s + vec3<f32>(p), vec3<f32>(0.0), vec3<f32>(1.0));
        } else if (tk == 48u) {
            out_rgb = apply_screen_filters(sample_with_fx(t_curr, s_post, enter_uv, blur_r, base_mosaic));
        } else if (tk == 49u) {
            out_rgb = apply_screen_filters(sample_with_fx(t_curr, s_post, leave_uv, blur_r, base_mosaic));
        } else {
            // 22 = ScrollCrossFade (independent in/out directions + crossfade)
            let ax_out = scroll_axis(select(dir_out, dir_in, dir_out == 0));
            let prev_leave_uv = screen_uv - ax_out * p;
            let in_c = enter_uv.x >= 0.0 && enter_uv.x <= 1.0 && enter_uv.y >= 0.0 && enter_uv.y <= 1.0;
            let in_p = prev_leave_uv.x >= 0.0 && prev_leave_uv.x <= 1.0 && prev_leave_uv.y >= 0.0 && prev_leave_uv.y <= 1.0;
            let sc = select(vec3<f32>(0.0), apply_screen_filters(sample_with_fx(t_curr, s_post, enter_uv, blur_r, base_mosaic)), in_c);
            let sp = select(vec3<f32>(0.0), sample_with_fx(t_prev, s_post, prev_leave_uv, 0.0, base_mosaic), in_p);
            if (in_c && in_p) {
                out_rgb = mix(sp, sc, p);
            } else if (in_c) {
                out_rgb = sc;
            } else {
                out_rgb = sp;
            }
        }
    } else if (tk == 56u) {
        // ScrollCross (no alpha blend — crisp push/slide seam!)
        let ax_in = scroll_axis(dir_in);
        let ax_out = scroll_axis(select(dir_out, dir_in, dir_out == 0));
        let enter_uv = world_uv + ax_in * (1.0 - p);
        let prev_leave_uv = screen_uv - ax_out * p;
        let in_c = enter_uv.x >= 0.0 && enter_uv.x <= 1.0 && enter_uv.y >= 0.0 && enter_uv.y <= 1.0;
        if (in_c) {
            out_rgb = apply_screen_filters(sample_with_fx(t_curr, s_post, enter_uv, blur_r, base_mosaic));
        } else {
            out_rgb = sample_with_fx(t_prev, s_post, prev_leave_uv, 0.0, base_mosaic);
        }
    } else if (tk == 29u || tk == 30u || tk == 52u || tk == 53u) {
        // TurnFadeIn (29), TurnFadeOut (30), TurnFlashIn (52), TurnFlashOut (53)
        // Official Script/script.h TURN_*: 0=RIGHT, 1=DOWN, 2=LEFT, 3=UP
        let is_in = (tk == 29u || tk == 52u);
        let is_flash = (tk == 52u || tk == 53u);
        let t = select(1.0 - p, p, is_in);
        let scale = max(0.001, sin(t * 1.5707963));
        var fuv = world_uv;
        if (dir_in == 1 || dir_in == 3) {
            fuv.y = (world_uv.y - 0.5) / scale + 0.5;
        } else {
            fuv.x = (world_uv.x - 0.5) / scale + 0.5;
        }
        let bg = select(vec3<f32>(0.0), vec3<f32>(1.0), is_flash);
        if (fuv.x >= 0.0 && fuv.x <= 1.0 && fuv.y >= 0.0 && fuv.y <= 1.0) {
            let s = apply_screen_filters(sample_with_fx(t_curr, s_post, fuv, blur_r, base_mosaic));
            let shade = mix(0.35, 1.0, scale);
            out_rgb = select(s * shade, mix(vec3<f32>(1.0), s, scale), is_flash);
        } else {
            out_rgb = bg;
        }
    }

    if (u_post.is_srgb_target != 0u) {
        out_rgb = srgb_to_linear(clamp(out_rgb, vec3<f32>(0.0), vec3<f32>(1.0)));
    }
    return vec4<f32>(out_rgb, 1.0);
}

// ============================================================================
// GPU YUV420p -> RGBA8 Video Conversion Shader (BT.601 / BT.709, TV / Full)
// ============================================================================

struct YuvUniform {
    flags: u32, // bit 0 = full range (JPEG), bit 1 = BT.709
    _pad0: u32,
    _pad1: u32,
    _pad2: u32,
};

@group(0) @binding(0)
var<uniform> u_yuv: YuvUniform;
@group(0) @binding(1)
var t_y: texture_2d<f32>;
@group(0) @binding(2)
var t_u: texture_2d<f32>;
@group(0) @binding(3)
var t_v: texture_2d<f32>;
@group(0) @binding(4)
var s_yuv: sampler;

@fragment
fn yuv_fs(in: FullscreenOut) -> @location(0) vec4<f32> {
    let raw_y = textureSample(t_y, s_yuv, in.uv).r;
    let raw_u = textureSample(t_u, s_yuv, in.uv).r;
    let raw_v = textureSample(t_v, s_yuv, in.uv).r;

    let is_full = (u_yuv.flags & 1u) != 0u;
    let is_bt709 = (u_yuv.flags & 2u) != 0u;

    var y = raw_y;
    var cb = raw_u - 0.5;
    var cr = raw_v - 0.5;
    if (!is_full) {
        y = (raw_y - 16.0 / 255.0) * (255.0 / 219.0);
        cb = (raw_u - 128.0 / 255.0) * (255.0 / 224.0);
        cr = (raw_v - 128.0 / 255.0) * (255.0 / 224.0);
    }

    var rgb: vec3<f32>;
    if (is_bt709) {
        rgb = vec3<f32>(
            y + 1.5748 * cr,
            y - 0.187324 * cb - 0.468124 * cr,
            y + 1.8556 * cb
        );
    } else {
        rgb = vec3<f32>(
            y + 1.402 * cr,
            y - 0.344136 * cb - 0.714136 * cr,
            y + 1.772 * cb
        );
    }
    return vec4<f32>(clamp(rgb, vec3<f32>(0.0), vec3<f32>(1.0)), 1.0);
}

// ============================================================================
// Plane Mask Composite Shader (Premultiplied plane content * mask luma)
// ============================================================================

@group(0) @binding(0)
var t_mask_content: texture_2d<f32>;
@group(0) @binding(1)
var t_mask_alpha: texture_2d<f32>;
@group(0) @binding(2)
var s_mask: sampler;

@fragment
fn mask_fs(in: FullscreenOut) -> @location(0) vec4<f32> {
    let c = textureSample(t_mask_content, s_mask, in.uv);
    let m = textureSample(t_mask_alpha, s_mask, in.uv);
    let k = clamp(dot(m.rgb, vec3<f32>(0.299, 0.587, 0.114)), 0.0, 1.0);
    return vec4<f32>(c.rgb * k, c.a * k);
}
