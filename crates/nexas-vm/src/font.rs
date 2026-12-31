use std::collections::HashMap;
use std::fs;
use std::path::Path;

use ab_glyph::{Font, FontVec, PxScale, ScaleFont};
use nexas_assets::{GameDatabase, NexasVfs};

pub const ATLAS_SIZE: u32 = 2048;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct GlyphKey {
    ch: char,
    px_w: u16,
    px_h: u16,
}

#[derive(Debug, Clone, Copy)]
pub struct CachedGlyph {
    pub u0: f32,
    pub v0: f32,
    pub u1: f32,
    pub v1: f32,
    pub width: f32,
    pub height: f32,
    pub bearing_x: f32,
    pub bearing_y: f32,
    pub advance: f32,
}

pub struct FontSystem {
    fonts: Vec<FontVec>,
    font_names: Vec<String>,
    pub active_font_idx: usize,
    glyphs: HashMap<GlyphKey, CachedGlyph>,
    pub atlas_pixels: Vec<u8>,
    pub atlas_dirty: bool,
    pub dirty_min_y: u32,
    pub dirty_max_y: u32,
    pen_x: u32,
    pen_y: u32,
    row_h: u32,
}

impl FontSystem {
    pub fn load(vfs: &NexasVfs, db: &GameDatabase) -> Self {
        let mut fonts = Vec::new();
        let mut font_names = Vec::new();
        let mut loaded_files = Vec::new();

        let display_name_for = |fname: &str| -> String {
            for (rf, fam) in &db.ui.font_resources {
                if rf.eq_ignore_ascii_case(fname) && !fam.is_empty() {
                    return fam.clone();
                }
            }
            nexas_assets::strip_extension(nexas_assets::strip_path(fname)).to_owned()
        };

        // 1. Primary game font first (matched to system.dat default_font_family.)
        if !db.ui.primary_font_file.is_empty() {
            if let Some(nb) = vfs.read_exact(&db.ui.primary_font_file) {
                if let Ok(fv) = FontVec::try_from_vec_and_index(nb.data, 0) {
                    log::info!("Loaded primary game font: {}", db.ui.primary_font_file);
                    let label = if !db.ui.default_font_family.is_empty() {
                        db.ui.default_font_family.clone()
                    } else {
                        display_name_for(&db.ui.primary_font_file)
                    };
                    fonts.push(fv);
                    font_names.push(label);
                    loaded_files.push(db.ui.primary_font_file.clone());
                }
            }
        }

        // 2. Remaining bundled game fonts as selectable & fallback fonts
        for fname in &db.ui.bundled_fonts {
            if loaded_files.contains(fname) {
                continue;
            }
            if let Some(nb) = vfs.read_exact(fname) {
                if let Ok(fv) = FontVec::try_from_vec_and_index(nb.data, 0) {
                    fonts.push(fv);
                    font_names.push(display_name_for(fname));
                    loaded_files.push(fname.clone());
                }
            }
        }

        // 3. OS fallback & selectable fonts (for missing CJK / Latin glyphs and Config font switching)
        let os_candidates: &[(&str, &str)] = if cfg!(windows) {
            &[
                (r"C:\Windows\Fonts\meiryo.ttc", "Meiryo"),
                (r"C:\Windows\Fonts\YuGothM.ttc", "Yu Gothic"),
                (r"C:\Windows\Fonts\msgothic.ttc", "MS Gothic"),
                (r"C:\Windows\Fonts\msmincho.ttc", "MS Mincho"),
                (r"C:\Windows\Fonts\segoeui.ttf", "Segoe UI"),
                (r"C:\Windows\Fonts\arial.ttf", "Arial"),
            ]
        } else {
            &[
                ("/system/fonts/NotoSansCJK-Regular.ttc", "Noto Sans CJK"),
                ("/system/fonts/NotoSerifCJK-Regular.ttc", "Noto Serif CJK"),
                ("/system/fonts/DroidSansFallback.ttf", "Droid Sans"),
                ("/system/fonts/Roboto-Regular.ttf", "Roboto"),
                ("/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc", "Noto Sans CJK"),
            ]
        };

        for &(p, label) in os_candidates {
            if Path::new(p).exists() {
                if let Ok(data) = fs::read(p) {
                    if let Ok(fv) = FontVec::try_from_vec_and_index(data, 0) {
                        fonts.push(fv);
                        font_names.push(label.to_owned());
                        if fonts.len() >= 8 {
                            break;
                        }
                    }
                }
            }
        }

        Self {
            fonts,
            font_names,
            active_font_idx: 0,
            glyphs: HashMap::new(),
            atlas_pixels: vec![0u8; (ATLAS_SIZE * ATLAS_SIZE) as usize],
            atlas_dirty: true,
            dirty_min_y: 0,
            dirty_max_y: ATLAS_SIZE,
            pen_x: 1,
            pen_y: 1,
            row_h: 0,
        }
    }

    pub fn font_count(&self) -> usize {
        self.fonts.len()
    }

    pub fn active_font_name(&self) -> &str {
        self.font_names
            .get(self.active_font_idx)
            .map(String::as_str)
            .unwrap_or("Default")
    }

    pub fn set_active_font(&mut self, idx: usize) {
        if self.fonts.is_empty() {
            return;
        }
        let clamped = idx % self.fonts.len();
        if clamped != self.active_font_idx {
            self.active_font_idx = clamped;
            self.clear_atlas();
        }
    }

    fn clear_atlas(&mut self) {
        self.glyphs.clear();
        self.atlas_pixels.fill(0);
        self.pen_x = 1;
        self.pen_y = 1;
        self.row_h = 0;
        self.atlas_dirty = true;
        self.dirty_min_y = 0;
        self.dirty_max_y = ATLAS_SIZE;
    }

    pub fn get_glyph(&mut self, ch: char, px_f: f32) -> CachedGlyph {
        self.get_glyph_wh(ch, px_f, px_f)
    }

    /// Windows GDI-accurate `CreateFont(height, width)` glyph rasterizer:
    /// `px_h` maps 1:1 to cell height (`ascent - descent`), and `px_w` controls exact horizontal
    /// glyph proportion from `system.dat` / `Update*.pac` `FontSpec { width, height }`.
    pub fn get_glyph_wh(&mut self, ch: char, px_w_f: f32, px_h_f: f32) -> CachedGlyph {
        let px_h = px_h_f.round().clamp(8.0, 140.0) as u16;
        let px_w = if px_w_f > 0.5 {
            px_w_f.round().clamp(6.0, 140.0) as u16
        } else {
            px_h
        };
        let key = GlyphKey { ch, px_w, px_h };
        if let Some(&g) = self.glyphs.get(&key) {
            return g;
        }

        let mut chosen_idx = None;
        if !self.fonts.is_empty() {
            let n = self.fonts.len();
            for offset in 0..n {
                let i = (self.active_font_idx + offset) % n;
                if self.fonts[i].glyph_id(ch).0 != 0 {
                    chosen_idx = Some(i);
                    break;
                }
            }
        }
        let Some(fi) = chosen_idx.or_else(|| if self.fonts.is_empty() { None } else { Some(self.active_font_idx.min(self.fonts.len() - 1)) }) else {
            return CachedGlyph {
                u0: 0.0,
                v0: 0.0,
                u1: 0.0,
                v1: 0.0,
                width: 0.0,
                height: 0.0,
                bearing_x: 0.0,
                bearing_y: 0.0,
                advance: px_w as f32 * 0.5,
            };
        };

        let font = &self.fonts[fi];
        // Normalize vertical scale so (ascent - descent) == px_h (exact GDI CreateFont(+height) cell height),
        // and apply FontSpec width/height aspect ratio horizontally.
        let probe = font.as_scaled(PxScale::from(100.0));
        let cell_at_100 = (probe.ascent() - probe.descent()).clamp(75.0, 150.0);
        let scale_y = (px_h as f32) * (100.0 / cell_at_100);
        let aspect = (px_w as f32 / px_h.max(1) as f32).clamp(0.55, 1.35);
        let scale = PxScale {
            x: scale_y * aspect,
            y: scale_y,
        };
        let scaled = font.as_scaled(scale);
        let gid = font.glyph_id(ch);
        let advance = scaled.h_advance(gid);
        let ascent = scaled.ascent();

        let glyph = gid.with_scale_and_position(scale, ab_glyph::point(0.0, ascent));
        let Some(outlined) = font.outline_glyph(glyph) else {
            let empty = CachedGlyph {
                u0: 0.0,
                v0: 0.0,
                u1: 0.0,
                v1: 0.0,
                width: 0.0,
                height: 0.0,
                bearing_x: 0.0,
                bearing_y: 0.0,
                advance: if advance > 0.5 {
                    advance
                } else {
                    px_w as f32 * if ch == '　' { 1.0 } else { 0.5 }
                },
            };
            self.glyphs.insert(key, empty);
            return empty;
        };

        let bounds = outlined.px_bounds();
        let gw = (bounds.max.x - bounds.min.x).ceil().max(0.0) as u32;
        let gh = (bounds.max.y - bounds.min.y).ceil().max(0.0) as u32;

        if gw == 0 || gh == 0 || gw >= ATLAS_SIZE - 2 || gh >= ATLAS_SIZE - 2 {
            let empty = CachedGlyph {
                u0: 0.0,
                v0: 0.0,
                u1: 0.0,
                v1: 0.0,
                width: 0.0,
                height: 0.0,
                bearing_x: 0.0,
                bearing_y: 0.0,
                advance,
            };
            self.glyphs.insert(key, empty);
            return empty;
        }

        if self.pen_x + gw + 2 >= ATLAS_SIZE {
            self.pen_x = 1;
            self.pen_y += self.row_h + 2;
            self.row_h = 0;
        }
        if self.pen_y + gh + 2 >= ATLAS_SIZE {
            self.clear_atlas();
        }

        let ox = self.pen_x;
        let oy = self.pen_y;
        self.pen_x += gw + 2;
        self.row_h = self.row_h.max(gh);

        outlined.draw(|x, y, c| {
            let ax = ox + x;
            let ay = oy + y;
            if ax < ATLAS_SIZE && ay < ATLAS_SIZE {
                let idx = (ay * ATLAS_SIZE + ax) as usize;
                self.atlas_pixels[idx] = (c.clamp(0.0, 1.0) * 255.0).round() as u8;
            }
        });
        let y0 = oy.min(ATLAS_SIZE - 1);
        let y1 = (oy + gh + 1).min(ATLAS_SIZE);
        if self.atlas_dirty {
            self.dirty_min_y = self.dirty_min_y.min(y0);
            self.dirty_max_y = self.dirty_max_y.max(y1);
        } else {
            self.atlas_dirty = true;
            self.dirty_min_y = y0;
            self.dirty_max_y = y1;
        }

        let inv = 1.0 / ATLAS_SIZE as f32;
        let cached = CachedGlyph {
            u0: ox as f32 * inv,
            v0: oy as f32 * inv,
            u1: (ox + gw) as f32 * inv,
            v1: (oy + gh) as f32 * inv,
            width: gw as f32,
            height: gh as f32,
            bearing_x: bounds.min.x,
            bearing_y: bounds.min.y,
            advance,
        };
        self.glyphs.insert(key, cached);
        cached
    }

    pub fn measure_char(&mut self, ch: char, px: f32) -> f32 {
        self.get_glyph(ch, px).advance
    }

    pub fn measure_char_wh(&mut self, ch: char, px_w: f32, px_h: f32) -> f32 {
        self.get_glyph_wh(ch, px_w, px_h).advance
    }

    pub fn measure_text(&mut self, s: &str, px: f32, char_spacing: f32) -> f32 {
        self.measure_text_wh(s, px, px, char_spacing)
    }

    pub fn measure_text_wh(&mut self, s: &str, px_w: f32, px_h: f32, char_spacing: f32) -> f32 {
        let mut w = 0.0f32;
        let mut count = 0usize;
        for ch in s.chars() {
            if count > 0 {
                w += char_spacing;
            }
            w += self.measure_char_wh(ch, px_w, px_h);
            count += 1;
        }
        w
    }
}
