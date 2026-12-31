use crate::encoding::{decode_bytes, detect_table_encoding, strip_path, to_lower_ascii, TextEncoding};
use crate::error::{AssetError, Result};

#[derive(Debug, Clone, Copy, Default)]
pub struct SpmLayer {
    pub img_idx: i32,
    pub dst_left: i32,
    pub dst_top: i32,
    pub dst_right: i32,
    pub dst_bottom: i32,
    pub dst_w: i32,
    pub dst_h: i32,
    pub src_left: i32,
    pub src_top: i32,
    pub src_right: i32,
    pub src_bottom: i32,
    pub flags: u8,
    pub alpha: u8,
    pub additive: bool,
}

#[derive(Debug, Clone, Default)]
pub struct SpmPattern {
    pub width: i32,
    pub height: i32,
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
    pub layers: Vec<SpmLayer>,
}

#[derive(Debug, Clone, Default)]
pub struct SpmAnimFrame {
    pub wait: i32,
    pub pat_nos: Vec<i32>,
}

#[derive(Debug, Clone, Default)]
pub struct SpmAnim {
    pub name: String,
    pub frames: Vec<SpmAnimFrame>,
    pub total_duration_ticks: i64,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct SpmBounds {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl SpmBounds {
    pub fn width(self) -> i32 {
        (self.right - self.left).max(0)
    }

    pub fn height(self) -> i32 {
        (self.bottom - self.top).max(0)
    }
}

#[derive(Debug, Clone, Default)]
pub struct SpmModel {
    pub version: String,
    pub patterns: Vec<SpmPattern>,
    pub images: Vec<String>,
    pub anims: Vec<SpmAnim>,
    pub num_pat_pages: i32,
}

fn read_i32_le(p: &[u8]) -> i32 {
    i32::from_le_bytes([p[0], p[1], p[2], p[3]])
}

impl SpmModel {
    pub fn parse(data: &[u8], requested: TextEncoding) -> Result<Self> {
        if data.len() < 16 {
            return Err(AssetError::InvalidFormat(
                "SPM".into(),
                "file < 16 bytes".into(),
            ));
        }
        let z = data.iter().position(|&b| b == 0).ok_or_else(|| {
            AssetError::InvalidFormat("SPM".into(), "unterminated header string".into())
        })?;
        let version = String::from_utf8_lossy(&data[..z]).into_owned();
        if !version.starts_with("SPM VER-") {
            return Err(AssetError::InvalidFormat(
                "SPM".into(),
                format!("unexpected magic {version}"),
            ));
        }

        let is202 = version == "SPM VER-2.02";
        let pat_hdr_size = if is202 { 41usize } else { 40usize };
        let layer_size = if is202 { 57usize } else { 56usize };

        let mut pos = z + 1;
        if data.len() - pos < 4 {
            return Err(AssetError::InvalidFormat("SPM".into(), "missing npat".into()));
        }
        let npat = read_i32_le(&data[pos..pos + 4]);
        pos += 4;
        if !(0..=100_000).contains(&npat) {
            return Err(AssetError::InvalidFormat(
                "SPM".into(),
                format!("invalid pattern count {npat}"),
            ));
        }

        let mut patterns = Vec::with_capacity(npat as usize);
        for _ in 0..npat {
            if data.len() - pos < 4 + pat_hdr_size {
                break;
            }
            let nl = read_i32_le(&data[pos..pos + 4]);
            pos += 4;
            let p_start = pos;
            let mut pat = SpmPattern {
                width: read_i32_le(&data[p_start..p_start + 4]),
                height: read_i32_le(&data[p_start + 4..p_start + 8]),
                left: read_i32_le(&data[p_start + 8..p_start + 12]),
                top: read_i32_le(&data[p_start + 12..p_start + 16]),
                right: read_i32_le(&data[p_start + 16..p_start + 20]),
                bottom: read_i32_le(&data[p_start + 20..p_start + 24]),
                layers: Vec::new(),
            };
            pos = p_start + pat_hdr_size;

            if nl > 0 && nl < 4096 {
                pat.layers.reserve(nl as usize);
                for _ in 0..nl {
                    if data.len() - pos < layer_size {
                        break;
                    }
                    let ls = pos;
                    let alpha_off = if is202 { ls + 49 } else { ls + 48 };
                    let raw_alpha16 =
                        u16::from_le_bytes([data[alpha_off], data[alpha_off + 1]]);
                    let alpha = if raw_alpha16 == 0 || raw_alpha16 >= 256 {
                        255u8
                    } else {
                        ((raw_alpha16 as u32 * 255) / 256).min(255) as u8
                    };
                    let additive = (raw_alpha16 & 0xFF00) >= 0x0200;
                    pat.layers.push(SpmLayer {
                        img_idx: read_i32_le(&data[ls..ls + 4]),
                        dst_left: read_i32_le(&data[ls + 4..ls + 8]),
                        dst_top: read_i32_le(&data[ls + 8..ls + 12]),
                        dst_right: read_i32_le(&data[ls + 12..ls + 16]),
                        dst_bottom: read_i32_le(&data[ls + 16..ls + 20]),
                        dst_w: read_i32_le(&data[ls + 20..ls + 24]),
                        dst_h: read_i32_le(&data[ls + 24..ls + 28]),
                        src_left: read_i32_le(&data[ls + 28..ls + 32]),
                        src_top: read_i32_le(&data[ls + 32..ls + 36]),
                        src_right: read_i32_le(&data[ls + 36..ls + 40]),
                        src_bottom: read_i32_le(&data[ls + 40..ls + 44]),
                        flags: data[ls + 44],
                        alpha,
                        additive,
                    });
                    pos = ls + layer_size;
                }
            }
            patterns.push(pat);
        }

        let nimg = if data.len() - pos >= 4 {
            let v = read_i32_le(&data[pos..pos + 4]);
            pos += 4;
            v
        } else {
            0
        };
        let mut raw_images: Vec<&[u8]> = Vec::new();
        let mut all_raw_names: Vec<&[u8]> = Vec::new();
        if nimg > 0 && nimg < 100_000 {
            raw_images.reserve(nimg as usize);
            for _ in 0..nimg {
                if pos >= data.len() {
                    break;
                }
                let s = pos;
                while pos < data.len() && data[pos] != 0 {
                    pos += 1;
                }
                let sl = &data[s..pos];
                raw_images.push(sl);
                if !sl.is_empty() {
                    all_raw_names.push(sl);
                }
                if pos < data.len() {
                    pos += 1;
                }
            }
        }

        let num_pat_pages = if data.len() - pos >= 4 {
            let v = read_i32_le(&data[pos..pos + 4]);
            pos += 4;
            v
        } else {
            1
        };
        let nanim = if data.len() - pos >= 4 {
            let v = read_i32_le(&data[pos..pos + 4]);
            pos += 4;
            v
        } else {
            0
        };

        let mut raw_anim_names: Vec<&[u8]> = Vec::new();
        let mut raw_anim_frames: Vec<Vec<SpmAnimFrame>> = Vec::new();
        if nanim > 0 && nanim < 100_000 && (0..=64).contains(&num_pat_pages) {
            raw_anim_names.reserve(nanim as usize);
            raw_anim_frames.reserve(nanim as usize);
            for _ in 0..nanim {
                if pos >= data.len() {
                    break;
                }
                let s = pos;
                while pos < data.len() && data[pos] != 0 {
                    pos += 1;
                }
                let sl = &data[s..pos];
                if pos < data.len() {
                    pos += 1;
                }
                if data.len() - pos < 12 {
                    break;
                }
                let nframes = read_i32_le(&data[pos..pos + 4]);
                pos += 12; // nframes, unk1, unk2

                raw_anim_names.push(sl);
                if !sl.is_empty() {
                    all_raw_names.push(sl);
                }

                let mut frames = Vec::new();
                let frame_stride = (1 + num_pat_pages as usize) * 4;
                if nframes > 0 && nframes < 10_000 {
                    frames.reserve(nframes as usize);
                    for _ in 0..nframes {
                        if data.len() - pos < frame_stride {
                            break;
                        }
                        let wait = read_i32_le(&data[pos..pos + 4]);
                        pos += 4;
                        let mut pat_nos = Vec::with_capacity(num_pat_pages as usize);
                        for _ in 0..num_pat_pages {
                            pat_nos.push(read_i32_le(&data[pos..pos + 4]));
                            pos += 4;
                        }
                        frames.push(SpmAnimFrame { wait, pat_nos });
                    }
                }
                raw_anim_frames.push(frames);
            }
        }

        let strict_override = requested != TextEncoding::Auto;
        let enc = detect_table_encoding(&all_raw_names, requested, false);

        let images = raw_images
            .into_iter()
            .map(|sl| decode_bytes(sl, enc, strict_override))
            .collect();

        let anims = raw_anim_frames
            .into_iter()
            .enumerate()
            .map(|(i, frames)| {
                let total_duration_ticks: i64 =
                    frames.iter().map(|f| f.wait.max(1) as i64).sum();
                SpmAnim {
                    name: decode_bytes(raw_anim_names[i], enc, strict_override),
                    frames,
                    total_duration_ticks,
                }
            })
            .collect();

        Ok(Self {
            version,
            patterns,
            images,
            anims,
            num_pat_pages,
        })
    }

    pub fn resolve_patterns_at_time(
        &self,
        anim_no: i32,
        pat_override: i32,
        elapsed_ms: i64,
        looping: bool,
    ) -> Vec<&SpmPattern> {
        let mut out = Vec::new();
        // Only treat `pat_override` as a raw `self.patterns[pat_override]` index when `anim_no < 0`
        // (e.g. legacy sprite lookup without an anim). When `anim_no >= 0`, `stand.dat` stores
        // `pat_no = 0` to mean frame 0 inside `anims[anim_no]`, NEVER global `patterns[0]`!
        if anim_no < 0 && pat_override >= 0 && (pat_override as usize) < self.patterns.len() {
            out.push(&self.patterns[pat_override as usize]);
            return out;
        }
        if anim_no >= 0 && (anim_no as usize) < self.anims.len() {
            let a = &self.anims[anim_no as usize];
            if !a.frames.is_empty() {
                let all_zero_wait = a.frames.iter().all(|f| f.wait <= 0);
                let mut chosen = &a.frames[0];
                if pat_override > 0 && (pat_override as usize) < a.frames.len() {
                    chosen = &a.frames[pat_override as usize];
                } else if a.frames.len() > 1 && elapsed_ms > 0 {
                    if all_zero_wait {
                        // NeXAS SPM VER-2.02 stand eye-blink animations store wait=0 on all frames:
                        // f[0] = resting open eyes, f[1..] = half/closed/half blink sequence.
                        // Drive a natural periodic eye-blink cycle instead of 60Hz flickering.
                        const OPEN_MS: i64 = 3800;
                        const BLINK_STEP_MS: i64 = 65;
                        let blink_frames = (a.frames.len() - 1) as i64;
                        let cycle_ms = OPEN_MS + blink_frames * BLINK_STEP_MS;
                        let phase = elapsed_ms % cycle_ms;
                        if phase >= OPEN_MS {
                            let step = ((phase - OPEN_MS) / BLINK_STEP_MS) as usize;
                            let fi = (1 + step).min(a.frames.len() - 1);
                            chosen = &a.frames[fi];
                        }
                    } else if a.total_duration_ticks > 0 {
                        let tick = elapsed_ms / 16;
                        let target = if looping {
                            tick % a.total_duration_ticks
                        } else {
                            tick.min(a.total_duration_ticks - 1)
                        };
                        let mut acc = 0i64;
                        for fr in &a.frames {
                            acc += fr.wait.max(1) as i64;
                            if target < acc {
                                chosen = fr;
                                break;
                            }
                        }
                    }
                }
                for &pno in &chosen.pat_nos {
                    if pno >= 0 && (pno as usize) < self.patterns.len() {
                        out.push(&self.patterns[pno as usize]);
                    }
                }
                return out;
            }
        }
        if pat_override >= 0 && (pat_override as usize) < self.patterns.len() {
            out.push(&self.patterns[pat_override as usize]);
        } else if anim_no >= 0 && (anim_no as usize) < self.patterns.len() {
            out.push(&self.patterns[anim_no as usize]);
        } else if anim_no >= self.anims.len() as i32 && !self.anims.is_empty() {
            // Clamp high out-of-range anim indices (e.g. translated LIME chat lines >25 chars
            // on ChatFrame*.spm which has 24-26 width anims) to the last/widest anim instead of anim[0].
            if let Some(last_a) = self.anims.last() {
                if let Some(fr) = last_a.frames.first() {
                    for &pno in &fr.pat_nos {
                        if pno >= 0 && (pno as usize) < self.patterns.len() {
                            out.push(&self.patterns[pno as usize]);
                        }
                    }
                }
            }
            if out.is_empty() {
                if let Some(last_p) = self.patterns.last() {
                    out.push(last_p);
                }
            }
        } else if let Some(first) = self.patterns.first() {
            out.push(first);
        }
        out
    }

    pub fn is_animation_finished(&self, anim_no: i32, elapsed_ms: i64) -> bool {
        if anim_no < 0 || (anim_no as usize) >= self.anims.len() {
            return true;
        }
        let a = &self.anims[anim_no as usize];
        if a.frames.len() <= 1 || a.total_duration_ticks <= 0 {
            return true;
        }
        (elapsed_ms / 16) >= a.total_duration_ticks
    }

    pub fn get_bounds(&self, anim_no: i32, pat_override: i32) -> SpmBounds {
        let pats = self.resolve_patterns_at_time(anim_no, pat_override, 0, true);
        if pats.is_empty() {
            return SpmBounds::default();
        }
        let mut min_l = i32::MAX;
        let mut min_t = i32::MAX;
        let mut max_r = i32::MIN;
        let mut max_b = i32::MIN;
        for p in pats {
            if p.width > 0 && p.height > 0 {
                min_l = min_l.min(p.left);
                min_t = min_t.min(p.top);
                max_r = max_r.max(p.right);
                max_b = max_b.max(p.bottom);
            }
            for ly in &p.layers {
                min_l = min_l.min(ly.dst_left);
                min_t = min_t.min(ly.dst_top);
                max_r = max_r.max(ly.dst_right);
                max_b = max_b.max(ly.dst_bottom);
            }
        }
        if min_l == i32::MAX {
            SpmBounds::default()
        } else {
            SpmBounds {
                left: min_l,
                top: min_t,
                right: max_r,
                bottom: max_b,
            }
        }
    }

    pub fn get_layer_rects(&self, anim_no: i32, pat_override: i32) -> Vec<SpmBounds> {
        let pats = self.resolve_patterns_at_time(anim_no, pat_override, 0, true);
        let mut rects = Vec::new();
        for p in pats {
            for ly in &p.layers {
                if ly.dst_right > ly.dst_left && ly.dst_bottom > ly.dst_top {
                    rects.push(SpmBounds {
                        left: ly.dst_left,
                        top: ly.dst_top,
                        right: ly.dst_right,
                        bottom: ly.dst_bottom,
                    });
                }
            }
            if rects.is_empty() && p.width > 0 && p.height > 0 {
                rects.push(SpmBounds {
                    left: p.left,
                    top: p.top,
                    right: p.right,
                    bottom: p.bottom,
                });
            }
        }
        rects
    }

    pub fn find_anim_using_image(&self, image_name: &str) -> Option<i32> {
        let target = to_lower_ascii(strip_path(image_name));
        let target_img_idx = self
            .images
            .iter()
            .position(|img| to_lower_ascii(strip_path(img)) == target)? as i32;
        for (ai, a) in self.anims.iter().enumerate() {
            let Some(fr) = a.frames.first() else {
                continue;
            };
            for &pno in &fr.pat_nos {
                if pno >= 0 && (pno as usize) < self.patterns.len() {
                    if self.patterns[pno as usize]
                        .layers
                        .iter()
                        .any(|ly| ly.img_idx == target_img_idx)
                    {
                        return Some(ai as i32);
                    }
                }
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_stand_spm() -> SpmModel {
        let make_pat = |w: i32| SpmPattern {
            width: w,
            height: 100,
            left: 0,
            top: 0,
            right: w,
            bottom: 100,
            layers: Vec::new(),
        };
        SpmModel {
            version: "SPM VER-2.02".into(),
            patterns: vec![make_pat(10), make_pat(20), make_pat(30), make_pat(40), make_pat(50)],
            images: Vec::new(),
            num_pat_pages: 3,
            anims: vec![
                SpmAnim {
                    name: "smile".into(),
                    frames: vec![
                        SpmAnimFrame { wait: 0, pat_nos: vec![0, -2, -2] },
                        SpmAnimFrame { wait: 0, pat_nos: vec![1, -2, -2] },
                        SpmAnimFrame { wait: 0, pat_nos: vec![2, -2, -2] },
                    ],
                    total_duration_ticks: 3,
                },
                SpmAnim {
                    name: "angry".into(),
                    frames: vec![
                        SpmAnimFrame { wait: 0, pat_nos: vec![3, -2, -2] },
                        SpmAnimFrame { wait: 0, pat_nos: vec![4, -2, -2] },
                    ],
                    total_duration_ticks: 2,
                },
            ],
        }
    }

    #[test]
    fn stand_anim_respects_anim_no_when_pat_is_zero() {
        let m = sample_stand_spm();
        // stand.datu8 stores anim_no=1, pat_no=0 -> MUST resolve anim[1] (width=40), NOT patterns[0] (width=10).
        let pats = m.resolve_patterns_at_time(1, 0, 500, true);
        assert_eq!(pats.len(), 1);
        assert_eq!(pats[0].width, 40);
    }

    #[test]
    fn stand_zero_wait_blink_stays_eyes_open_at_rest() {
        let m = sample_stand_spm();
        // At 1000ms (during open-eyes phase), wait==0 blink anim stays on frame 0 (width=10)
        assert_eq!(m.resolve_patterns_at_time(0, 0, 1000, true)[0].width, 10);
        // At 3820ms (mid-blink), advances to frame 1 (width=20)
        assert_eq!(m.resolve_patterns_at_time(0, 0, 3820, true)[0].width, 20);
        // At 3890ms (eyes closed), advances to frame 2 (width=30)
        assert_eq!(m.resolve_patterns_at_time(0, 0, 3890, true)[0].width, 30);
    }
}
