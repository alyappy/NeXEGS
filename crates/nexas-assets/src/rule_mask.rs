use crate::error::{AssetError, Result};

#[derive(Debug, Clone)]
pub struct RuleMask {
    pub width: u32,
    pub height: u32,
    /// Grayscale threshold map (0..=255), 1 byte per pixel.
    pub pixels: Vec<u8>,
}

impl RuleMask {
    pub fn parse(data: &[u8]) -> Result<Self> {
        // 1. Standard NeXAS raw `.fil` format: u32_le width, u32_le height, followed by w*h grayscale bytes
        if data.len() >= 8 {
            let w = u32::from_le_bytes([data[0], data[1], data[2], data[3]]);
            let h = u32::from_le_bytes([data[4], data[5], data[6], data[7]]);
            if w > 0 && h > 0 && w <= 4096 && h <= 4096 {
                let expected = (w as usize) * (h as usize);
                if data.len() - 8 >= expected {
                    return Ok(Self {
                        width: w,
                        height: h,
                        pixels: data[8..8 + expected].to_vec(),
                    });
                }
            }
        }
        // 2. Fallback for `.png` / `.bmp` rule masks
        if let Ok(img) = image::load_from_memory(data) {
            let luma = img.to_luma8();
            let (w, h) = luma.dimensions();
            if w > 0 && h > 0 {
                return Ok(Self {
                    width: w,
                    height: h,
                    pixels: luma.into_raw(),
                });
            }
        }
        Err(AssetError::InvalidFormat(
            "RuleMask".into(),
            "unsupported or truncated rule mask".into(),
        ))
    }
}
