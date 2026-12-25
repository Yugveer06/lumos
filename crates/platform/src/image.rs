//! RGBA images and the encodings the clipboard uses for them.

use std::io::Cursor;

const DIB_HEADER_SIZE: usize = 40;
const BI_RGB: u32 = 0;
const BI_BITFIELDS: u32 = 3;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RgbaImage {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

impl RgbaImage {
    pub fn from_png(png: &[u8]) -> Option<Self> {
        let mut decoder = png::Decoder::new(Cursor::new(png));
        decoder.set_transformations(
            png::Transformations::normalize_to_color8() | png::Transformations::ALPHA,
        );
        let mut reader = decoder.read_info().ok()?;
        let mut data = vec![0; reader.output_buffer_size()?];
        let frame = reader.next_frame(&mut data).ok()?;
        data.truncate(frame.buffer_size());
        let pixels = match frame.color_type {
            png::ColorType::Rgba => data,
            png::ColorType::GrayscaleAlpha => data
                .chunks_exact(2)
                .flat_map(|pixel| [pixel[0], pixel[0], pixel[0], pixel[1]])
                .collect(),
            _ => return None,
        };
        Some(Self {
            width: frame.width,
            height: frame.height,
            pixels,
        })
    }

    pub fn to_png(&self) -> Option<Vec<u8>> {
        let mut png = Vec::new();
        let mut encoder = png::Encoder::new(&mut png, self.width, self.height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_compression(png::Compression::Fast);
        let mut writer = encoder.write_header().ok()?;
        writer.write_image_data(&self.pixels).ok()?;
        writer.finish().ok()?;
        Some(png)
    }

    /// Reads an uncompressed 24 or 32 bit device-independent bitmap.
    pub fn from_dib(dib: &[u8]) -> Option<Self> {
        let u32_at = |offset: usize| -> Option<u32> {
            Some(u32::from_le_bytes(
                dib.get(offset..offset + 4)?.try_into().ok()?,
            ))
        };
        let header_size = u32_at(0)? as usize;
        let width = u32_at(4)?;
        let signed_height = u32_at(8)?.cast_signed();
        let height = signed_height.unsigned_abs();
        let bits_per_pixel = u32_at(12)? >> 16;
        let compression = u32_at(16)?;
        let palette_entries = u32_at(32)? as usize;
        if header_size < DIB_HEADER_SIZE || width == 0 || height == 0 {
            return None;
        }
        let masks_size = match (compression, bits_per_pixel) {
            (BI_RGB, 24 | 32) => 0,
            (BI_BITFIELDS, 32) => {
                let masks = (u32_at(40)?, u32_at(44)?, u32_at(48)?);
                if masks != (0x00FF_0000, 0x0000_FF00, 0x0000_00FF) {
                    return None;
                }
                // Longer headers contain the masks instead of being followed by them.
                if header_size == DIB_HEADER_SIZE {
                    12
                } else {
                    0
                }
            }
            _ => return None,
        };
        let bytes_per_pixel = bits_per_pixel as usize / 8;
        let columns = width as usize;
        let stride = (columns.checked_mul(bytes_per_pixel)?).next_multiple_of(4);
        let start = header_size + masks_size + palette_entries * 4;
        let rows = dib.get(start..start.checked_add(stride.checked_mul(height as usize)?)?)?;

        let mut pixels = Vec::with_capacity(columns * height as usize * 4);
        for row in 0..height as usize {
            let stored_row = if signed_height > 0 {
                height as usize - 1 - row
            } else {
                row
            };
            let line = &rows[stored_row * stride..][..columns * bytes_per_pixel];
            for pixel in line.chunks_exact(bytes_per_pixel) {
                let alpha = pixel.get(3).copied().unwrap_or(255);
                pixels.extend_from_slice(&[pixel[2], pixel[1], pixel[0], alpha]);
            }
        }
        // Most programs leave the fourth byte unset instead of storing opacity.
        if has_no_opacity(&pixels) {
            for pixel in pixels.chunks_exact_mut(4) {
                pixel[3] = 255;
            }
        }
        Some(Self {
            width,
            height,
            pixels,
        })
    }

    pub fn to_dib(&self) -> Vec<u8> {
        let mut dib = Vec::with_capacity(DIB_HEADER_SIZE + self.pixels.len());
        dib.extend_from_slice(&(DIB_HEADER_SIZE as u32).to_le_bytes());
        dib.extend_from_slice(&self.width.to_le_bytes());
        dib.extend_from_slice(&self.height.to_le_bytes());
        dib.extend_from_slice(&1u16.to_le_bytes());
        dib.extend_from_slice(&32u16.to_le_bytes());
        dib.resize(DIB_HEADER_SIZE, 0);
        for row in self.pixels.chunks_exact(self.width as usize * 4).rev() {
            for pixel in row.chunks_exact(4) {
                dib.extend_from_slice(&[pixel[2], pixel[1], pixel[0], pixel[3]]);
            }
        }
        dib
    }

    /// Shrinks to fit the bounds by averaging; never enlarges.
    #[must_use]
    pub fn fitted(&self, max_width: u32, max_height: u32) -> Self {
        let scale = (f64::from(max_width) / f64::from(self.width))
            .min(f64::from(max_height) / f64::from(self.height));
        if scale >= 1.0 {
            return self.clone();
        }
        let width = ((f64::from(self.width) * scale) as u32).max(1);
        let height = ((f64::from(self.height) * scale) as u32).max(1);
        let source_range = |position: u32, target: u32, source: u32| {
            let start = u64::from(position) * u64::from(source) / u64::from(target);
            let end = u64::from(position + 1) * u64::from(source) / u64::from(target);
            start as usize..(end.max(start + 1)) as usize
        };
        let mut pixels = Vec::with_capacity(width as usize * height as usize * 4);
        for y in 0..height {
            for x in 0..width {
                let mut sums = [0u64; 4];
                let mut count = 0u64;
                for source_y in source_range(y, height, self.height) {
                    for source_x in source_range(x, width, self.width) {
                        let offset = (source_y * self.width as usize + source_x) * 4;
                        for (sum, channel) in sums.iter_mut().zip(&self.pixels[offset..offset + 4])
                        {
                            *sum += u64::from(*channel);
                        }
                        count += 1;
                    }
                }
                pixels.extend(sums.map(|sum| (sum / count) as u8));
            }
        }
        Self {
            width,
            height,
            pixels,
        }
    }
}

/// Whether the fourth byte of every pixel was left unset.
pub(crate) fn has_no_opacity(pixels: &[u8]) -> bool {
    pixels.chunks_exact(4).all(|pixel| pixel[3] == 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> RgbaImage {
        RgbaImage {
            width: 3,
            height: 2,
            pixels: (0..6u8).flat_map(|i| [i, 100 + i, 200 + i, 255]).collect(),
        }
    }

    #[test]
    fn survives_png_and_dib_round_trips() {
        let image = sample();
        assert_eq!(
            RgbaImage::from_png(&image.to_png().unwrap()).unwrap(),
            image
        );
        assert_eq!(RgbaImage::from_dib(&image.to_dib()).unwrap(), image);
    }

    #[test]
    fn reads_padded_24_bit_and_top_down_bitmaps() {
        let mut dib = sample().to_dib()[..DIB_HEADER_SIZE].to_vec();
        dib[4..8].copy_from_slice(&1u32.to_le_bytes());
        dib[8..12].copy_from_slice(&(-2i32).to_le_bytes());
        dib[14..16].copy_from_slice(&24u16.to_le_bytes());
        dib.extend_from_slice(&[3, 2, 1, 0, 6, 5, 4, 0]);
        let image = RgbaImage::from_dib(&dib).unwrap();
        assert_eq!(image.pixels, [1, 2, 3, 255, 4, 5, 6, 255]);
    }

    #[test]
    fn treats_unset_opacity_as_opaque() {
        let mut image = sample();
        for pixel in image.pixels.chunks_exact_mut(4) {
            pixel[3] = 0;
        }
        assert_eq!(RgbaImage::from_dib(&image.to_dib()).unwrap(), sample());
    }

    #[test]
    fn rejects_truncated_and_oversized_bitmaps() {
        let dib = sample().to_dib();
        assert!(RgbaImage::from_dib(&dib[..dib.len() - 1]).is_none());
        assert!(RgbaImage::from_dib(&dib[..20]).is_none());
        let mut huge = dib;
        huge[4..12].copy_from_slice(&[0xFF, 0xFF, 0xFF, 0x7F, 0xFF, 0xFF, 0xFF, 0x7F]);
        assert!(RgbaImage::from_dib(&huge).is_none());
    }

    #[test]
    fn fits_by_averaging_and_keeps_proportions() {
        let image = RgbaImage {
            width: 4,
            height: 2,
            pixels: [[0, 0, 0, 255], [100, 100, 100, 255]].concat().repeat(4),
        };
        let small = image.fitted(2, 10);
        assert_eq!((small.width, small.height), (2, 1));
        assert_eq!(small.pixels, [50, 50, 50, 255].repeat(2));
        assert_eq!(image.fitted(100, 100), image);
    }
}
