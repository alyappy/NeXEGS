use std::collections::BTreeMap;

use nexas_assets::ParsedMessage;
use serde::{Deserialize, Serialize};

// NeXAS OBJATTR_* bitflags from Script/script.h
pub const OBJATTR_TOP: i32 = 0x0000_0001;
pub const OBJATTR_WINDOW: i32 = 0x0000_0002;
pub const OBJATTR_NOTRANS: i32 = 0x0000_0004;
pub const OBJATTR_NOSCROLL: i32 = 0x0000_0008;
pub const OBJATTR_NOSHAKE: i32 = 0x0000_0010;
pub const OBJATTR_NOFADE: i32 = 0x0000_0020;
pub const OBJATTR_NOEFFECT: i32 = 0x0000_0040;
pub const OBJATTR_SYSTEM: i32 = 0x0000_0080;
pub const OBJATTR_RANDOMANIME: i32 = 0x0000_0100;
pub const OBJATTR_LINKVISUAL: i32 = 0x0000_0200;
pub const OBJATTR_NOLOOPANIME: i32 = 0x0000_0400;
pub const OBJATTR_NOLINKPLANE: i32 = 0x0000_0800;
pub const OBJATTR_STAND: i32 = 0x0000_1000;
pub const OBJATTR_MASK: i32 = 0x0000_2000;
pub const OBJATTR_VISUALPARTS: i32 = 0x0000_4000;
pub const OBJATTR_BG_MOVIE: i32 = 0x0000_8000;
pub const OBJATTR_ANIMEENDDELETE: i32 = 0x0001_0000;

pub const NOCHANGEVALUE: i32 = 99999;

/// Scene collections (objects, stands, object groups) are owned per plane in NeXAS, so the same
/// object id or stand slot may exist on several planes at once (e.g. `Object 1000` on planes 0..4
/// for comic-panel layouts). Keys pack `(plane_id, id)` into one ordered integer.
pub type SceneKey = i64;

#[inline]
pub fn pk(plane_id: i32, id: i32) -> SceneKey {
    ((plane_id as i64) << 32) | (id as u32 as i64)
}

#[inline]
pub fn pk_plane(key: SceneKey) -> i32 {
    (key >> 32) as i32
}

/// Video decoder id for a movie object. Plane 0 keeps the raw object id.
#[inline]
pub fn video_key(plane_id: i32, id: i32) -> i32 {
    if plane_id == 0 {
        id
    } else {
        plane_id.wrapping_mul(1_000_000).wrapping_add(id)
    }
}

// NeXAS FADE_* enum from Script/script.h
pub const FADE_NORMAL: i32 = 0;
pub const FADE_FADE: i32 = 1;
pub const FADE_FLASH: i32 = 2;
pub const FADE_ALPHA: i32 = 3;
pub const FADE_ADD: i32 = 4;
pub const FADE_DEC: i32 = 5;
pub const FADE_ALPHAADD: i32 = 6;
pub const FADE_MUL: i32 = 7;
pub const FADE_SCREEN: i32 = 8;

// NeXAS FILTER_* enum from Script/script.h
pub const FILTER_NORMAL: i32 = 0;
pub const FILTER_FADE: i32 = 1;
pub const FILTER_FLASH: i32 = 2;
pub const FILTER_SEPIA: i32 = 3;
pub const FILTER_MONO: i32 = 4;
pub const FILTER_RED: i32 = 5;
pub const FILTER_GREEN: i32 = 6;
pub const FILTER_BLUE: i32 = 7;
pub const FILTER_MONORGB: i32 = 8;
pub const FILTER_FADERGB: i32 = 9;
pub const FILTER_FLASHRGB: i32 = 10;
pub const FILTER_NEGATIVE: i32 = 11;
pub const FILTER_SEPIAALPHA: i32 = 12;

pub const FILTER_MIRROR: i32 = 0x0001_0000;
pub const FILTER_FLIP: i32 = 0x0002_0000;

/// Decode NeXAS time parameter (lower 16 bits = 10ms ticks, upper 16 bits = speed easing flags).
pub fn decode_nexas_time(raw: i32) -> (f32, i32) {
    let ticks = (raw & 0xFFFF) as f32;
    let flags = raw & !0xFFFF;
    (ticks * 10.0, flags)
}

fn ease_out_bounce(x: f32) -> f32 {
    const N1: f32 = 7.5625;
    const D1: f32 = 2.75;
    if x < 1.0 / D1 {
        N1 * x * x
    } else if x < 2.0 / D1 {
        let t = x - 1.5 / D1;
        N1 * t * t + 0.75
    } else if x < 2.5 / D1 {
        let t = x - 2.25 / D1;
        N1 * t * t + 0.9375
    } else {
        let t = x - 2.625 / D1;
        N1 * t * t + 0.984375
    }
}

pub fn apply_easing(t: f32, speed_flags: i32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    // Check all 30 Robert Penner SPEED_EASE_* flags (0x0010_0000..=0x01E0_0000 in Script/script.h)
    let ease_id = ((speed_flags as u32) >> 20) & 0xFF;
    if ease_id != 0 {
        const PI: f32 = std::f32::consts::PI;
        const C1: f32 = 1.70158;
        const C2: f32 = C1 * 1.525;
        const C3: f32 = C1 + 1.0;
        const C4: f32 = (2.0 * PI) / 3.0;
        const C5: f32 = (2.0 * PI) / 4.5;
        return match ease_id {
            0x01 => 1.0 - ((t * PI) * 0.5).cos(), // InSine
            0x02 => ((t * PI) * 0.5).sin(),        // OutSine
            0x03 => -((PI * t).cos() - 1.0) * 0.5, // InOutSine
            0x04 => t * t,                         // InQuad
            0x05 => 1.0 - (1.0 - t) * (1.0 - t),   // OutQuad
            0x06 => if t < 0.5 { 2.0 * t * t } else { 1.0 - (-2.0 * t + 2.0).powi(2) * 0.5 }, // InOutQuad
            0x07 => t * t * t,                     // InCubic
            0x08 => 1.0 - (1.0 - t).powi(3),       // OutCubic
            0x09 => if t < 0.5 { 4.0 * t * t * t } else { 1.0 - (-2.0 * t + 2.0).powi(3) * 0.5 }, // InOutCubic
            0x0A => t.powi(4),                     // InQuart
            0x0B => 1.0 - (1.0 - t).powi(4),       // OutQuart
            0x0C => if t < 0.5 { 8.0 * t.powi(4) } else { 1.0 - (-2.0 * t + 2.0).powi(4) * 0.5 }, // InOutQuart
            0x0D => t.powi(5),                     // InQuint
            0x0E => 1.0 - (1.0 - t).powi(5),       // OutQuint
            0x0F => if t < 0.5 { 16.0 * t.powi(5) } else { 1.0 - (-2.0 * t + 2.0).powi(5) * 0.5 }, // InOutQuint
            0x10 => if t <= 0.0 { 0.0 } else { 2.0f32.powf(10.0 * t - 10.0) }, // InExpo
            0x11 => if t >= 1.0 { 1.0 } else { 1.0 - 2.0f32.powf(-10.0 * t) }, // OutExpo
            0x12 => if t <= 0.0 { 0.0 } else if t >= 1.0 { 1.0 } else if t < 0.5 {
                2.0f32.powf(20.0 * t - 10.0) * 0.5
            } else {
                (2.0 - 2.0f32.powf(-20.0 * t + 10.0)) * 0.5
            }, // InOutExpo
            0x13 => 1.0 - (1.0 - t * t).max(0.0).sqrt(), // InCirc
            0x14 => (1.0 - (t - 1.0).powi(2)).max(0.0).sqrt(), // OutCirc
            0x15 => if t < 0.5 {
                (1.0 - (1.0 - (2.0 * t).powi(2)).max(0.0).sqrt()) * 0.5
            } else {
                ((1.0 - (-2.0 * t + 2.0).powi(2)).max(0.0).sqrt() + 1.0) * 0.5
            }, // InOutCirc
            0x16 => C3 * t * t * t - C1 * t * t, // InBack
            0x17 => 1.0 + C3 * (t - 1.0).powi(3) + C1 * (t - 1.0).powi(2), // OutBack
            0x18 => if t < 0.5 {
                ((2.0 * t).powi(2) * ((C2 + 1.0) * 2.0 * t - C2)) * 0.5
            } else {
                ((2.0 * t - 2.0).powi(2) * ((C2 + 1.0) * (t * 2.0 - 2.0) + C2) + 2.0) * 0.5
            }, // InOutBack
            0x19 => if t <= 0.0 { 0.0 } else if t >= 1.0 { 1.0 } else {
                -2.0f32.powf(10.0 * t - 10.0) * ((t * 10.0 - 10.75) * C4).sin()
            }, // InElastic
            0x1A => if t <= 0.0 { 0.0 } else if t >= 1.0 { 1.0 } else {
                2.0f32.powf(-10.0 * t) * ((t * 10.0 - 0.75) * C4).sin() + 1.0
            }, // OutElastic
            0x1B => if t <= 0.0 { 0.0 } else if t >= 1.0 { 1.0 } else if t < 0.5 {
                -(2.0f32.powf(20.0 * t - 10.0) * ((20.0 * t - 11.125) * C5).sin()) * 0.5
            } else {
                (2.0f32.powf(-20.0 * t + 10.0) * ((20.0 * t - 11.125) * C5).sin()) * 0.5 + 1.0
            }, // InOutElastic
            0x1C => 1.0 - ease_out_bounce(1.0 - t), // InBounce
            0x1D => ease_out_bounce(t),             // OutBounce
            0x1E => if t < 0.5 {
                (1.0 - ease_out_bounce(1.0 - 2.0 * t)) * 0.5
            } else {
                (1.0 + ease_out_bounce(2.0 * t - 1.0)) * 0.5
            }, // InOutBounce
            _ => t,
        };
    }
    if (speed_flags & 0x0001_0000) != 0 {
        // SPEED_UP (ease in)
        t * t
    } else if (speed_flags & 0x0002_0000) != 0 {
        // SPEED_DOWN (ease out)
        1.0 - (1.0 - t) * (1.0 - t)
    } else if (speed_flags & 0x0004_0000) != 0 {
        // SPEED_UPDOWN (smoothstep)
        t * t * (3.0 - 2.0 * t)
    } else if (speed_flags & 0x0008_0000) != 0 {
        // SPEED_DOWNUP
        if t < 0.5 {
            0.5 * (1.0 - (1.0 - 2.0 * t).powi(2))
        } else {
            0.5 + 0.5 * (2.0 * t - 1.0).powi(2)
        }
    } else {
        t
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Tween {
    pub start: f32,
    pub end: f32,
    pub elapsed_ms: f32,
    pub duration_ms: f32,
    pub speed_flags: i32,
    #[serde(default)]
    pub queue: Vec<(f32, i32)>,
}

impl Tween {
    pub fn constant(v: f32) -> Self {
        Self {
            start: v,
            end: v,
            elapsed_ms: 0.0,
            duration_ms: 0.0,
            speed_flags: 0,
            queue: Vec::new(),
        }
    }

    pub fn final_target(&self) -> f32 {
        self.queue.last().map(|&(t, _)| t).unwrap_or(self.end)
    }

    pub fn start_to(&mut self, target: f32, raw_time: i32) {
        self.queue.clear();
        self.start_segment(target, raw_time);
    }

    /// Queue a sequential motion segment when `task != 0` (used by JUMP_STAND, BOW_STAND, LIME chat, etc.).
    /// A timed segment to the current target is a hold and must still be queued so later task
    /// segments start at the right moment (FeelIcon_汗 zoom hold, SetActionPyon landing).
    pub fn enqueue_to(&mut self, target: f32, raw_time: i32) {
        if (target - self.final_target()).abs() < 0.01 && decode_nexas_time(raw_time).0 <= 0.0 {
            return;
        }
        if self.is_active() {
            if self.queue.len() < 32 {
                self.queue.push((target, raw_time));
            }
        } else {
            self.start_segment(target, raw_time);
        }
    }

    fn start_segment(&mut self, target: f32, raw_time: i32) {
        let cur = self.value();
        let (dur, flags) = decode_nexas_time(raw_time);
        if dur <= 0.0 {
            self.start = target;
            self.end = target;
            self.elapsed_ms = 0.0;
            self.duration_ms = 0.0;
            self.speed_flags = 0;
        } else {
            self.start = cur;
            self.end = target;
            self.elapsed_ms = 0.0;
            self.duration_ms = dur;
            self.speed_flags = flags;
        }
    }

    pub fn value(&self) -> f32 {
        if self.duration_ms <= 0.0 || self.elapsed_ms >= self.duration_ms {
            self.end
        } else {
            let p = apply_easing(self.elapsed_ms / self.duration_ms, self.speed_flags);
            self.start + (self.end - self.start) * p
        }
    }

    pub fn is_active(&self) -> bool {
        (self.duration_ms > 0.0 && self.elapsed_ms < self.duration_ms) || !self.queue.is_empty()
    }

    pub fn remaining_ms(&self) -> f32 {
        let cur = if self.duration_ms > self.elapsed_ms {
            self.duration_ms - self.elapsed_ms
        } else {
            0.0
        };
        let queued: f32 = self
            .queue
            .iter()
            .map(|&(_, raw)| decode_nexas_time(raw).0)
            .sum();
        cur + queued
    }

    /// Hold at the final queued value for `hold_ms` (implements task-queued Wait*Object barriers.).
    pub fn enqueue_hold_ms(&mut self, hold_ms: f32) {
        if hold_ms <= 1.0 {
            return;
        }
        let ticks = ((hold_ms / 10.0).round() as i32).clamp(1, 0xFFFF);
        let final_val = self.final_target();
        if self.is_active() {
            if self.queue.len() < 32 {
                self.queue.push((final_val, ticks));
            }
        } else {
            self.start_segment(final_val, ticks);
        }
    }

    pub fn tick(&mut self, mut dt_ms: f32) {
        loop {
            if self.duration_ms > 0.0 && self.elapsed_ms < self.duration_ms {
                let rem = self.duration_ms - self.elapsed_ms;
                if dt_ms < rem {
                    self.elapsed_ms += dt_ms;
                    return;
                }
                self.elapsed_ms = self.duration_ms;
                dt_ms -= rem;
            }
            if !self.queue.is_empty() {
                let (next_target, next_time) = self.queue.remove(0);
                self.start_segment(next_target, next_time);
                if self.duration_ms <= 0.0 {
                    continue;
                }
                if dt_ms <= 0.0 {
                    return;
                }
            } else {
                return;
            }
        }
    }

    pub fn finish(&mut self) {
        if let Some(&(final_target, _)) = self.queue.last() {
            self.end = final_target;
        }
        self.queue.clear();
        self.elapsed_ms = self.duration_ms;
        self.start = self.end;
        self.duration_ms = 0.0;
    }
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
pub struct ShakeAnim {
    pub active: bool,
    pub mode: i32,
    pub amplitude: f32,
    pub cycle_ms: f32,
    pub duration_ms: f32, // 0 = infinite until stopped
    pub elapsed_ms: f32,
    pub offset_x: f32,
    pub offset_y: f32,
}

impl ShakeAnim {
    pub fn start(&mut self, raw_time: i32, mode: i32, amp: i32, cycle: i32) {
        let (dur, _) = decode_nexas_time(raw_time);
        if amp == 0 {
            self.stop();
            return;
        }
        self.active = true;
        self.mode = mode;
        self.amplitude = amp as f32;
        self.cycle_ms = (cycle.max(1) * 10) as f32;
        self.duration_ms = dur;
        self.elapsed_ms = 0.0;
        self.offset_x = 0.0;
        self.offset_y = 0.0;
    }

    pub fn stop(&mut self) {
        self.active = false;
        self.offset_x = 0.0;
        self.offset_y = 0.0;
    }

    pub fn tick(&mut self, dt_ms: f32) {
        if !self.active {
            return;
        }
        self.elapsed_ms += dt_ms;
        if self.duration_ms > 0.0 && self.elapsed_ms >= self.duration_ms {
            self.stop();
            return;
        }
        let phase = (self.elapsed_ms / self.cycle_ms.max(8.0)) * std::f32::consts::TAU;
        let decay = if self.duration_ms > 0.0 && (self.mode & 0x0002_0000) != 0 {
            // SPEED_DOWN: amplitude decays linearly to zero
            1.0 - (self.elapsed_ms / self.duration_ms)
        } else if self.duration_ms > 0.0 && (self.mode & 0x0001_0000) != 0 {
            // SPEED_UP: amplitude grows linearly
            self.elapsed_ms / self.duration_ms
        } else {
            1.0
        };
        let a = self.amplitude * decay;
        let s1 = phase.sin();
        let s2 = (phase * 1.618).cos();
        // Official Script/script.h SHAKE_* bitflags (combinable, e.g. SHAKE_UP|SHAKE_LEFT):
        // 0x001=RANDOM, 0x002=LEFT, 0x004=RIGHT, 0x008=UP, 0x010=DOWN,
        // 0x100=JUMPLEFT, 0x200=JUMPRIGHT, 0x400=JUMPUP, 0x800=JUMPDOWN
        let flags = self.mode & 0x0FFF;
        if flags == 0 || (flags & 0x001) != 0 {
            self.offset_x = s1 * a;
            self.offset_y = s2 * a;
            return;
        }
        let (mut ox, mut oy) = (0.0f32, 0.0f32);
        if (flags & 0x002) != 0 { ox -= s1; }
        if (flags & 0x004) != 0 { ox += s1; }
        if (flags & 0x008) != 0 { oy -= s1; }
        if (flags & 0x010) != 0 { oy += s1; }
        if (flags & 0x100) != 0 { ox -= s1.abs(); }
        if (flags & 0x200) != 0 { ox += s1.abs(); }
        if (flags & 0x400) != 0 { oy -= s1.abs(); }
        if (flags & 0x800) != 0 { oy += s1.abs(); }
        self.offset_x = ox * a;
        self.offset_y = oy * a;
    }
}

/// Oscillating ping-pong cycle (ZoomCycleStand/Object, RotateCycleStand/Object, TurnCycle).
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
pub struct CycleAnim {
    pub active: bool,
    pub start_val: f32,
    pub end_val: f32,
    pub period_ms: f32,
    pub elapsed_ms: f32,
}

impl CycleAnim {
    pub fn start(&mut self, raw_time: i32, start_val: f32, end_val: f32) {
        let (dur, _) = decode_nexas_time(raw_time);
        if dur <= 0.0 || (start_val - end_val).abs() < 0.001 {
            self.active = false;
            return;
        }
        self.active = true;
        self.start_val = start_val;
        self.end_val = end_val;
        self.period_ms = dur;
        self.elapsed_ms = 0.0;
    }

    pub fn stop(&mut self) {
        self.active = false;
    }

    pub fn tick(&mut self, dt_ms: f32) {
        if self.active {
            self.elapsed_ms += dt_ms;
        }
    }

    pub fn value(&self) -> f32 {
        if !self.active || self.period_ms <= 0.0 {
            return self.start_val;
        }
        let phase = (self.elapsed_ms / self.period_ms) * std::f32::consts::PI;
        let t = 0.5 - 0.5 * phase.cos();
        self.start_val + (self.end_val - self.start_val) * t
    }
}

/// Horizontal or vertical sinusoidal raster/wave deformation (RasterX/Y, WaveX/Y).
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
pub struct RasterAnim {
    pub active: bool,
    pub amp: f32,
    pub target_amp: f32,
    pub ramp_ms: f32,
    pub wavelength: f32,
    pub period_ms: f32,
    pub elapsed_ms: f32,
}

impl RasterAnim {
    pub fn start(&mut self, raw_time: i32, amp: i32, wavelength: i32, period: i32) {
        if amp == 0 {
            self.active = false;
            self.amp = 0.0;
            self.target_amp = 0.0;
            return;
        }
        let (ramp, _) = decode_nexas_time(raw_time);
        self.active = true;
        self.target_amp = amp as f32;
        self.ramp_ms = ramp;
        self.amp = if ramp <= 0.0 { self.target_amp } else { self.target_amp * 0.25 };
        self.wavelength = (wavelength.abs().max(4)) as f32;
        self.period_ms = (period.abs().max(1) as f32) * 80.0;
        self.elapsed_ms = 0.0;
    }

    pub fn stop(&mut self) {
        self.active = false;
        self.amp = 0.0;
        self.target_amp = 0.0;
    }

    pub fn tick(&mut self, dt_ms: f32) {
        if !self.active {
            return;
        }
        self.elapsed_ms += dt_ms;
        if self.ramp_ms > 0.0 {
            let p = (self.elapsed_ms / self.ramp_ms).clamp(0.0, 1.0);
            self.amp = self.target_amp * (0.25 + 0.75 * p);
        } else {
            self.amp = self.target_amp;
        }
    }

    pub fn current_amp(&self) -> f32 {
        if self.active { self.amp } else { 0.0 }
    }

    pub fn phase(&self) -> f32 {
        if self.period_ms <= 0.0 {
            0.0
        } else {
            (self.elapsed_ms / self.period_ms) * std::f32::consts::TAU
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlaneState {
    pub visible: bool,
    pub visual_no: i32,
    pub base_file: String,
    pub parts_file: String,
    pub parts_x: i32,
    pub parts_y: i32,
    pub filter: i32,
    pub filter_r: i32,
    pub filter_g: i32,
    pub filter_b: i32,
    pub visual_r: i32,
    pub visual_g: i32,
    pub visual_b: i32,
    pub move_rate_x: i32,
    pub move_rate_y: i32,
    #[serde(default)]
    pub visual_scroll_x: f32,
    #[serde(default)]
    pub visual_scroll_y: f32,
    pub move_x: Tween,
    pub move_y: Tween,
    pub plane_x: Tween,
    pub plane_y: Tween,
    /// Per-plane camera scroll (`Scroll`, `GetScrollX/Y`, `WaitScroll` act on the current plane).
    #[serde(default)]
    pub scroll_x: Tween,
    #[serde(default)]
    pub scroll_y: Tween,
    pub zoom_x: Tween,
    pub zoom_y: Tween,
    pub zoom_cx: f32,
    pub zoom_cy: f32,
    pub fade_param: Tween,
    pub fade_type: i32,
    #[serde(default)]
    pub captured_screen: bool,
    #[serde(default)]
    pub captured_black: bool,
    #[serde(default)]
    pub need_capture_screen: bool,
}

impl Default for PlaneState {
    fn default() -> Self {
        Self {
            visible: true,
            visual_no: -1,
            base_file: String::new(),
            parts_file: String::new(),
            parts_x: 0,
            parts_y: 0,
            filter: FILTER_NORMAL,
            filter_r: 100,
            filter_g: 100,
            filter_b: 100,
            visual_r: 255,
            visual_g: 255,
            visual_b: 255,
            move_rate_x: 100,
            move_rate_y: 100,
            visual_scroll_x: 0.0,
            visual_scroll_y: 0.0,
            move_x: Tween::constant(0.0),
            move_y: Tween::constant(0.0),
            plane_x: Tween::constant(0.0),
            plane_y: Tween::constant(0.0),
            scroll_x: Tween::constant(0.0),
            scroll_y: Tween::constant(0.0),
            zoom_x: Tween::constant(100.0),
            zoom_y: Tween::constant(100.0),
            zoom_cx: 960.0,
            zoom_cy: 540.0,
            fade_param: Tween::constant(100.0),
            fade_type: FADE_ALPHA,
            captured_screen: false,
            captured_black: false,
            need_capture_screen: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum AsyncTaskStep {
    Move {
        time: i32,
        x: i32,
        rel_x: bool,
        y: i32,
        rel_y: bool,
    },
    MoveAdd {
        time: i32,
        dx: i32,
        dy: i32,
    },
    Zoom {
        time: i32,
        zx: i32,
        rel_zx: bool,
        zy: i32,
        rel_zy: bool,
    },
    Rotate {
        time: i32,
        angle: i32,
    },
    Turn {
        time: i32,
        rx: i32,
        ry: i32,
    },
    Shake {
        time: i32,
        mode: i32,
        amp: i32,
        period: i32,
    },
    Fade {
        time: i32,
        ftype: i32,
        rel_ft: bool,
        fval: i32,
        rel_fv: bool,
    },
    Hide {
        hidden: bool,
    },
    Anime {
        time: i32,
        anim_no: i32,
        pat_no: i32,
    },
    SEPlay {
        file: String,
        wait_time: i32,
    },
    Sleep {
        time: i32,
    },
    SleepRandom {
        min_time: i32,
        max_time: i32,
    },
    Jump {
        target_idx: usize,
        max_loops: i32,
    },
    Stop,
    Delete,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AsyncTaskTrack {
    pub running: bool,
    pub finished: bool,
    pub pc: usize,
    pub timer_ms: f32,
    pub steps: Vec<AsyncTaskStep>,
    #[serde(default)]
    pub jump_counts: BTreeMap<usize, i32>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ProduceHudState {
    pub visible: bool,
    pub love: i32,
    pub follow: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StandState {
    pub slot: i32,
    #[serde(default)]
    pub plane_id: i32,
    pub stand_no: i32,
    pub char_no: i32,
    pub spm_file: String,
    pub anim_no: i32,
    pub pat_no: i32,
    pub base_x: f32,
    pub base_y: f32,
    pub move_x: Tween,
    pub move_y: Tween,
    pub add_x: Tween,
    pub add_y: Tween,
    pub zoom_x: Tween,
    pub zoom_y: Tween,
    pub rotate: Tween,
    #[serde(default)]
    pub rotate_speed: f32,
    #[serde(default)]
    pub zoom_cycle_x: CycleAnim,
    #[serde(default)]
    pub zoom_cycle_y: CycleAnim,
    #[serde(default)]
    pub rot_cycle: CycleAnim,
    #[serde(default)]
    pub turn_x: Tween,
    #[serde(default)]
    pub turn_y: Tween,
    #[serde(default)]
    pub raster_x: RasterAnim,
    #[serde(default)]
    pub raster_y: RasterAnim,
    pub fade_param: Tween,
    pub fade_type: i32,
    #[serde(default)]
    pub blink: CycleAnim,
    pub filter: i32,
    pub filter_r: i32,
    pub filter_g: i32,
    pub filter_b: i32,
    pub shake: ShakeAnim,
    pub elapsed_ms: f32,
    pub delete_on_fade_end: bool,
    #[serde(default)]
    pub async_tasks: BTreeMap<i32, AsyncTaskTrack>,
}

impl Default for StandState {
    fn default() -> Self {
        Self {
            slot: 0,
            plane_id: 0,
            stand_no: -1,
            char_no: -1,
            spm_file: String::new(),
            anim_no: 0,
            pat_no: -1,
            base_x: 0.0,
            base_y: 0.0,
            move_x: Tween::constant(0.0),
            move_y: Tween::constant(0.0),
            add_x: Tween::constant(0.0),
            add_y: Tween::constant(0.0),
            zoom_x: Tween::constant(100.0),
            zoom_y: Tween::constant(100.0),
            rotate: Tween::constant(0.0),
            rotate_speed: 0.0,
            zoom_cycle_x: CycleAnim::default(),
            zoom_cycle_y: CycleAnim::default(),
            rot_cycle: CycleAnim::default(),
            turn_x: Tween::constant(0.0),
            turn_y: Tween::constant(0.0),
            raster_x: RasterAnim::default(),
            raster_y: RasterAnim::default(),
            fade_param: Tween::constant(100.0),
            fade_type: FADE_ALPHA,
            blink: CycleAnim::default(),
            filter: FILTER_NORMAL,
            filter_r: 100,
            filter_g: 100,
            filter_b: 100,
            shake: ShakeAnim::default(),
            elapsed_ms: 0.0,
            delete_on_fade_end: false,
            async_tasks: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ObjectKind {
    Image { file: String },
    Anime {
        spm: String,
        anim_no: i32,
        pat_override: i32,
        elapsed_ms: f32,
        looping: bool,
        paused: bool,
    },
    FillRect {
        width: i32,
        height: i32,
        r: u8,
        g: u8,
        b: u8,
    },
    Text {
        text: String,
        font_size: i32,
        r: u8,
        g: u8,
        b: u8,
        #[serde(default)]
        bold: bool,
        #[serde(default)]
        outline: bool,
    },
    Visual { visual_no: i32 },
    Stand { stand_no: i32 },
    Movie {
        file: String,
        volume: i32,
        looping: bool,
        paused: bool,
    },
}

#[derive(Debug, Clone, Default)]
pub struct FullscreenMovieState {
    pub active: bool,
    pub file: String,
    pub can_skip: bool,
    pub volume: i32,
    pub bg_rgb: [u8; 3],
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SceneObject {
    pub id: i32,
    pub plane_id: i32,
    pub kind: ObjectKind,
    pub x: Tween,
    pub y: Tween,
    pub add_x: Tween,
    pub add_y: Tween,
    pub vel_x: f32,
    pub vel_y: f32,
    #[serde(default)]
    pub vel_timer_ms: Option<f32>,
    pub origin_x: f32,
    pub origin_y: f32,
    pub zoom_x: Tween,
    pub zoom_y: Tween,
    pub zoom_cx: f32,
    pub zoom_cy: f32,
    pub has_custom_zoom_center: bool,
    pub rotate: Tween,
    pub rotate_speed: f32,
    pub rotate_cx: f32,
    pub rotate_cy: f32,
    pub has_custom_rotate_center: bool,
    #[serde(default)]
    pub zoom_cycle_x: CycleAnim,
    #[serde(default)]
    pub zoom_cycle_y: CycleAnim,
    #[serde(default)]
    pub rot_cycle: CycleAnim,
    #[serde(default)]
    pub turn_x: Tween,
    #[serde(default)]
    pub turn_y: Tween,
    #[serde(default)]
    pub raster_x: RasterAnim,
    #[serde(default)]
    pub raster_y: RasterAnim,
    pub fade_type: i32,
    pub fade_param: Tween,
    #[serde(default)]
    pub blink: CycleAnim,
    pub filter: i32,
    pub filter_r: i32,
    pub filter_g: i32,
    pub filter_b: i32,
    pub attr: i32,
    pub hidden: bool,
    pub shake: ShakeAnim,
    pub mirror_x: bool,
    pub mirror_y: bool,
    pub tile_x: i32,
    pub tile_y: i32,
    #[serde(default)]
    pub clip_rect: Option<[f32; 4]>,
    #[serde(default)]
    pub clip_relative: bool,
    // Button state persists across repeated SelectButton calls and stays clickable at alpha 0.
    pub is_button: bool,
    pub button_selectable: bool,
    pub button_pixel_hit: bool,
    pub button_name: String,
    pub disable_se_mask: u32,
    #[serde(default)]
    pub async_tasks: BTreeMap<i32, AsyncTaskTrack>,
}

impl SceneObject {
    pub fn new(id: i32, plane_id: i32, kind: ObjectKind, x: f32, y: f32, attr: i32) -> Self {
        Self {
            id,
            plane_id,
            kind,
            x: Tween::constant(x),
            y: Tween::constant(y),
            add_x: Tween::constant(0.0),
            add_y: Tween::constant(0.0),
            vel_x: 0.0,
            vel_y: 0.0,
            vel_timer_ms: None,
            origin_x: 0.0,
            origin_y: 0.0,
            zoom_x: Tween::constant(100.0),
            zoom_y: Tween::constant(100.0),
            zoom_cx: 0.0,
            zoom_cy: 0.0,
            has_custom_zoom_center: false,
            rotate: Tween::constant(0.0),
            rotate_speed: 0.0,
            rotate_cx: 0.0,
            rotate_cy: 0.0,
            has_custom_rotate_center: false,
            zoom_cycle_x: CycleAnim::default(),
            zoom_cycle_y: CycleAnim::default(),
            rot_cycle: CycleAnim::default(),
            turn_x: Tween::constant(0.0),
            turn_y: Tween::constant(0.0),
            raster_x: RasterAnim::default(),
            raster_y: RasterAnim::default(),
            fade_type: FADE_ALPHA,
            fade_param: Tween::constant(100.0),
            blink: CycleAnim::default(),
            filter: FILTER_NORMAL,
            filter_r: 100,
            filter_g: 100,
            filter_b: 100,
            attr,
            hidden: false,
            shake: ShakeAnim::default(),
            mirror_x: false,
            mirror_y: false,
            tile_x: 0,
            tile_y: 0,
            clip_rect: None,
            clip_relative: false,
            is_button: false,
            button_selectable: true,
            button_pixel_hit: false,
            button_name: String::new(),
            disable_se_mask: 0,
            async_tasks: BTreeMap::new(),
        }
    }

    pub fn act_x(&self) -> f32 {
        self.x.value() + self.add_x.value() + self.shake.offset_x
    }

    pub fn act_y(&self) -> f32 {
        self.y.value() + self.add_y.value() + self.shake.offset_y
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ParticleItem {
    pub x: f32,
    pub y: f32,
    pub vx: f32,
    pub vy: f32,
    pub rot: f32,
    pub rot_speed: f32,
    pub zoom: f32,
    #[serde(default = "default_zoom_100")]
    pub zoom_y: f32,
    pub alpha: f32,
    #[serde(default)]
    pub anim_no: i32,
    #[serde(default)]
    pub elapsed_ms: f32,
    #[serde(default)]
    pub shake_phase: f32,
}

fn default_zoom_100() -> f32 {
    100.0
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ObjectGroup {
    pub id: i32,
    #[serde(default)]
    pub plane_id: i32,
    pub file: String,
    #[serde(default)]
    pub anim_min: i32,
    #[serde(default)]
    pub anim_max: i32,
    pub attr: i32,
    pub max_count: usize,
    pub min_interval_ms: f32,
    pub max_interval_ms: f32,
    pub spawn_timer_ms: f32,
    #[serde(default)]
    pub has_clip: bool,
    #[serde(default)]
    pub clip_rect: [f32; 4],
    pub min_x: f32,
    pub min_y: f32,
    pub max_x: f32,
    pub max_y: f32,
    #[serde(default)]
    pub use_vector: bool,
    pub vx_min: f32,
    pub vy_min: f32,
    pub vx_max: f32,
    pub vy_max: f32,
    #[serde(default)]
    pub speed_min: f32,
    #[serde(default)]
    pub speed_max: f32,
    #[serde(default)]
    pub angle_min: f32,
    #[serde(default)]
    pub angle_max: f32,
    pub zoom_min: f32,
    pub zoom_max: f32,
    #[serde(default)]
    pub zoom_y_locked: bool,
    #[serde(default = "default_zoom_100")]
    pub zoom_y_min: f32,
    #[serde(default = "default_zoom_100")]
    pub zoom_y_max: f32,
    #[serde(default)]
    pub rot_min: f32,
    #[serde(default)]
    pub rot_max: f32,
    pub rot_speed_min: f32,
    pub rot_speed_max: f32,
    #[serde(default)]
    pub rotate_link: bool,
    #[serde(default)]
    pub shake_amp: f32,
    #[serde(default)]
    pub shake_cycle_ms: f32,
    pub fade_param: Tween,
    pub fade_type: i32,
    pub particles: Vec<ParticleItem>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TransitionKind {
    None,
    FadeIn,
    FadeOut,
    FlashIn,
    FlashOut,
    AddIn,
    AddOut,
    CrossFade,
    RuleFadeIn,
    RuleFadeOut,
    RuleFlashIn,
    RuleFlashOut,
    RuleCrossFade,
    CurtainFadeIn,
    CurtainFadeOut,
    SideCurtainFadeIn,
    SideCurtainFadeOut,
    ZoomFadeIn,
    ZoomFadeOut,
    ZoomFlashIn,
    ZoomFlashOut,
    ZoomAddIn,
    ZoomAddOut,
    ZoomCrossFade,
    MosaicFadeIn,
    MosaicFadeOut,
    MosaicFlashIn,
    MosaicFlashOut,
    MosaicAddIn,
    MosaicAddOut,
    MosaicCrossFade,
    ScrollFadeIn,
    ScrollFadeOut,
    ScrollFlashIn,
    ScrollFlashOut,
    ScrollAddIn,
    ScrollAddOut,
    ScrollCrossFade,
    ScrollIn,
    ScrollOut,
    ScrollCross,
    WaveFadeIn,
    WaveFadeOut,
    WaveFlashIn,
    WaveFlashOut,
    WaveCrossFade,
    RotateFadeIn,
    RotateFadeOut,
    RotateFlashIn,
    RotateFlashOut,
    RotateAddIn,
    RotateAddOut,
    RotateCrossFade,
    TurnFadeIn,
    TurnFadeOut,
    TurnFlashIn,
    TurnFlashOut,
}

fn default_one_f32() -> f32 { 1.0 }
fn default_half_f32() -> f32 { 0.5 }
fn default_five_f32() -> f32 { 5.0 }
fn default_255_u8() -> u8 { 255 }

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScreenTransition {
    pub kind: TransitionKind,
    pub elapsed_ms: f32,
    pub duration_ms: f32,
    pub rule_no: i32,
    pub rule_flags: i32,
    pub need_capture_prev: bool,
    #[serde(default)]
    pub param: i32,
    #[serde(default)]
    pub speed_flags: i32,
    #[serde(default)]
    pub dir_in: i32,
    #[serde(default)]
    pub dir_out: i32,
    #[serde(default = "default_one_f32")]
    pub in_zx: f32,
    #[serde(default = "default_one_f32")]
    pub in_zy: f32,
    #[serde(default = "default_half_f32")]
    pub in_cx: f32,
    #[serde(default = "default_half_f32")]
    pub in_cy: f32,
    #[serde(default = "default_one_f32")]
    pub out_zx: f32,
    #[serde(default = "default_one_f32")]
    pub out_zy: f32,
    #[serde(default = "default_half_f32")]
    pub out_cx: f32,
    #[serde(default = "default_half_f32")]
    pub out_cy: f32,
    #[serde(default)]
    pub in_rot_rad: f32,
    #[serde(default)]
    pub out_rot_rad: f32,
    #[serde(default = "default_five_f32")]
    pub wave_strength: f32,
    #[serde(default = "default_five_f32")]
    pub wave_fineness: f32,
}

impl Default for ScreenTransition {
    fn default() -> Self {
        Self {
            kind: TransitionKind::None,
            elapsed_ms: 0.0,
            duration_ms: 0.0,
            rule_no: 0,
            rule_flags: 0,
            need_capture_prev: false,
            param: 0,
            speed_flags: 0,
            dir_in: 0,
            dir_out: 0,
            in_zx: 1.0,
            in_zy: 1.0,
            in_cx: 0.5,
            in_cy: 0.5,
            out_zx: 1.0,
            out_zy: 1.0,
            out_cx: 0.5,
            out_cy: 0.5,
            in_rot_rad: 0.0,
            out_rot_rad: 0.0,
            wave_strength: 5.0,
            wave_fineness: 5.0,
        }
    }
}

impl ScreenTransition {
    pub fn is_active(&self) -> bool {
        self.kind != TransitionKind::None && self.duration_ms > 0.0 && self.elapsed_ms < self.duration_ms
    }

    pub fn progress(&self) -> f32 {
        if self.duration_ms <= 0.0 {
            1.0
        } else {
            let raw = (self.elapsed_ms / self.duration_ms).clamp(0.0, 1.0);
            apply_easing(raw, self.speed_flags).clamp(0.0, 1.0)
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScreenEffects {
    /// 100 = full brightness (normal), 0 = full black (matches NeXAS Fade(t, level).)
    pub fade_level: Tween,
    /// 0 = normal, 100 = full white/colored flash (matches NeXAS Flash/FlashRGB.)
    pub flash_level: Tween,
    pub fade_r: u8,
    pub fade_g: u8,
    pub fade_b: u8,
    #[serde(default = "default_255_u8")]
    pub flash_r: u8,
    #[serde(default = "default_255_u8")]
    pub flash_g: u8,
    #[serde(default = "default_255_u8")]
    pub flash_b: u8,
    pub sepia: Tween,
    pub mono: bool,
    pub negative: bool,
    pub shake: ShakeAnim,
    pub zoom_x: Tween,
    pub zoom_y: Tween,
    pub zoom_cx: Tween,
    pub zoom_cy: Tween,
    pub rotate: Tween,
    pub mosaic: Tween,
    #[serde(default)]
    pub pinboke: Tween,
    pub bg_r: u8,
    pub bg_g: u8,
    pub bg_b: u8,
}

impl Default for ScreenEffects {
    fn default() -> Self {
        Self {
            fade_level: Tween::constant(100.0),
            flash_level: Tween::constant(0.0),
            fade_r: 255,
            fade_g: 255,
            fade_b: 255,
            flash_r: 255,
            flash_g: 255,
            flash_b: 255,
            sepia: Tween::constant(0.0),
            mono: false,
            negative: false,
            shake: ShakeAnim::default(),
            zoom_x: Tween::constant(100.0),
            zoom_y: Tween::constant(100.0),
            zoom_cx: Tween::constant(960.0),
            zoom_cy: Tween::constant(540.0),
            rotate: Tween::constant(0.0),
            mosaic: Tween::constant(0.0),
            pinboke: Tween::constant(0.0),
            bg_r: 0,
            bg_g: 0,
            bg_b: 0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChoiceItem {
    pub id: i32,
    pub text: String,
    pub disabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BackLogEntry {
    pub speaker: String,
    pub text: String,
    pub voice_id: String,
    pub face_file: String,
    pub char_no: i32,
    #[serde(skip)]
    pub snapshot: Option<Box<crate::save::SaveSlotData>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum InfoMsgKind {
    #[default]
    Normal,
    Special,
    Error,
    BgmTitle,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SaveToolMode {
    #[default]
    Normal,
    Move,
    Delete,
    EditComment,
}

#[derive(Debug, Clone, Default)]
pub struct MessageState {
    pub window_open: bool,
    pub windowless_active: bool,
    pub window_hidden_by_user: bool,
    pub window_type: i32,    // WINDOW_NORMAL=0, SIMPLE=1, NOVEL=2
    pub window_pattern: i32, // 0..3
    pub custom_pos: Option<(f32, f32, f32)>,
    pub char_no: i32,
    pub stand_no: i32,
    pub face_file: String,
    pub raw_speaker: String,
    pub raw_message: String,
    pub parsed: ParsedMessage,
    pub revealed_chars: f32,
    pub pause_timer_ms: f32,
    pub mid_wait_click: bool,
    pub mid_wait_is_page: bool,
    pub next_event_token_idx: usize,
    pub instant_reveal_active: bool,
    pub is_already_read: bool,
    pub wait_icon_timer_ms: f32,
    pub waiting_click: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckWindowAction {
    SaveSlot(usize),
    LoadSlot(usize),
    QuickSave,
    QuickLoad,
    DeleteSaveSlot(usize),
    SwapSaveSlot(usize, usize),
    QuickJump(usize),
    ConfirmPlayerName,
    ResetConfigPage(usize),
    ResetConfigAll,
    ReturnTitle,
    ExitGame,
    ScriptCheck(i32),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingTextEdit {
    pub field: usize,
    pub title: String,
    pub current: String,
    pub max_len: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OverlayState {
    None,
    SystemMenu,
    SaveMenu {
        page: usize,
        tool_mode: SaveToolMode,
        move_src: Option<usize>,
    },
    LoadMenu {
        page: usize,
        tool_mode: SaveToolMode,
        move_src: Option<usize>,
    },
    BackLog { scroll: usize },
    ConfigMenu { tab: usize },
    CheckWindow {
        anim_idx: i32,
        prompt: String,
        action: CheckWindowAction,
    },
    MessageBox { text: String },
    ExtraMode {
        mode: usize,
        char_tab: usize,
        cg_page: usize,
        consta_story: bool,
        hide_ui: bool,
        viewing_cg: Option<(usize, usize)>,
    },
    ConstagramMenu {
        post_idx: usize,
        story_mode: bool,
        from_extra: bool,
    },
    PlayerNameMenu { active_field: usize, seiza_open: bool },
    ProduceMenu {
        produce_id: usize,
        selected_item: usize,
        selected_touch: usize,
        picking_touch: bool,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SceneSnapshot {
    pub cur_plane: i32,
    pub planes: BTreeMap<i32, PlaneState>,
    pub stands: BTreeMap<SceneKey, StandState>,
    pub objects: BTreeMap<SceneKey, SceneObject>,
    pub object_groups: BTreeMap<SceneKey, ObjectGroup>,
    pub effects: ScreenEffects,
    pub screen_blank_black: bool,
    pub screen_blank_white: bool,
    pub window_open: bool,
    pub window_type: i32,
    pub window_pattern: i32,
    pub last_char_no: i32,
    pub last_stand_no: i32,
    pub last_face_file: String,
    pub last_raw_speaker: String,
    pub last_raw_message: String,
    pub face_visible: bool,
}

impl Default for SceneSnapshot {
    fn default() -> Self {
        let mut planes = BTreeMap::new();
        planes.insert(0, PlaneState::default());
        Self {
            cur_plane: 0,
            planes,
            stands: BTreeMap::new(),
            objects: BTreeMap::new(),
            object_groups: BTreeMap::new(),
            effects: ScreenEffects::default(),
            screen_blank_black: true, // NeXAS starts dark before first FadeIn!
            screen_blank_white: false,
            window_open: false,
            window_type: 0,
            window_pattern: 0,
            last_char_no: -1,
            last_stand_no: -1,
            last_face_file: String::new(),
            last_raw_speaker: String::new(),
            last_raw_message: String::new(),
            face_visible: true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_tween_final_target_and_noop_skip() {
        let mut t = Tween::constant(500.0);
        t.enqueue_to(400.0, 10); // 100ms move to 400
        assert_eq!(t.final_target(), 400.0);
        // No-op segment to same target must NOT extend queue
        t.enqueue_to(400.0, 0);
        assert!(t.queue.is_empty());
        // A timed segment to the same target is a hold and must be queued
        t.enqueue_to(400.0, 10);
        assert_eq!(t.queue.len(), 1);
        t.queue.clear();
        // Chained scroll to 300 must queue and immediately update final_target
        t.enqueue_to(300.0, 10);
        assert_eq!(t.queue.len(), 1);
        assert_eq!(t.final_target(), 300.0);
        // Explicit hold barrier must still be enqueued even though target == final_target
        t.enqueue_hold_ms(120.0);
        assert_eq!(t.queue.len(), 2);
        assert!(t.remaining_ms() >= 310.0);
    }

    #[test]
    fn test_cycle_and_raster_anims() {
        let mut cyc = CycleAnim::default();
        cyc.start(100, -10.0, 10.0); // 1000ms half-period
        assert!(cyc.active);
        assert!((cyc.value() - (-10.0)).abs() < 0.01);
        cyc.tick(1000.0);
        assert!((cyc.value() - 10.0).abs() < 0.05);
        cyc.tick(1000.0);
        assert!((cyc.value() - (-10.0)).abs() < 0.05);

        let mut ras = RasterAnim::default();
        ras.start(200, 4, 70, 8);
        assert!(ras.active);
        assert!(ras.current_amp() > 0.5 && ras.current_amp() < 4.0);
        ras.tick(2000.0);
        assert!((ras.current_amp() - 4.0).abs() < 0.01);
        assert!(ras.phase() > 0.0);
    }

    #[test]
    fn test_all_30_speed_easings_and_transition_defaults() {
        // Verify all 30 SPEED_EASE_* flags (0x0010_0000..=0x01E0_0000) have exact boundary values
        // and non-NaN midpoints.
        for id in 1..=30u32 {
            let flags = (id << 20) as i32;
            let p0 = apply_easing(0.0, flags);
            let p5 = apply_easing(0.5, flags);
            let p1 = apply_easing(1.0, flags);
            assert!(p0.abs() < 1e-4, "ease #{id} at 0.0 = {p0}");
            assert!(p5.is_finite(), "ease #{id} at 0.5 not finite");
            assert!((p1 - 1.0).abs() < 1e-4, "ease #{id} at 1.0 = {p1}");
        }
        // Verify ScreenTransition applies easing flags
        let mut tr = ScreenTransition {
            kind: TransitionKind::CrossFade,
            elapsed_ms: 250.0,
            duration_ms: 500.0,
            speed_flags: 0x0001_0000, // SPEED_UP (t^2 -> 0.25 at midpoint)
            ..Default::default()
        };
        assert!((tr.progress() - 0.25).abs() < 1e-4);
        tr.speed_flags = 0x0002_0000; // SPEED_DOWN (1 - (1-t)^2 -> 0.75 at midpoint)
        assert!((tr.progress() - 0.75).abs() < 1e-4);
        // Default effect_speed is 0.5 (1.0x PC transition timing).
        assert!((crate::save::UserConfig::default().effect_speed - 0.5).abs() < 1e-6);
    }

    #[test]
    fn test_shake_anim_cycle_unit_damping_and_bitflags() {
        // 1. SetActionPyon: time=30 (300ms), cycle=60 (600ms -> half-sine over 300ms),
        //    mode = SHAKE_UP (0x008) | SPEED_DOWN (0x20000), amp = 40.
        let mut sh = ShakeAnim::default();
        sh.start(30, 0x0002_0008, 40, 60);
        assert!((sh.cycle_ms - 600.0).abs() < 0.01);
        sh.tick(150.0); // midpoint: sin(pi/2)=1, SPEED_DOWN decay=0.5 -> oy = -20
        assert!(sh.active);
        assert!(sh.offset_x.abs() < 0.01);
        assert!((sh.offset_y - (-20.0)).abs() < 0.2, "got oy={}", sh.offset_y);
        sh.tick(150.0); // completes at 300ms
        assert!(!sh.active);

        // 2. FeelIcon_怒り: combined SHAKE_UP | SHAKE_LEFT (0x00A), infinite duration (time=0)
        sh.start(0, 0x00A, 10, 40);
        sh.tick(100.0); // quarter cycle (400ms / 4): sin(pi/2)=1 -> ox=-10, oy=-10
        assert!((sh.offset_x - (-10.0)).abs() < 0.1, "got ox={}", sh.offset_x);
        assert!((sh.offset_y - (-10.0)).abs() < 0.1, "got oy={}", sh.offset_y);
    }
}
