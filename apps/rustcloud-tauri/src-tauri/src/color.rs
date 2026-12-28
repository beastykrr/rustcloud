//! Dominant artwork colour extraction for the Material You palette.
//!
//! The heavy lifting (network fetch) lives in the Tauri command; everything in this module is
//! pure computation over decoded pixels so it can be unit-tested without a display or network.

/// Pick the most expressive / live dominant colour from a list of RGB pixels.
///
/// Near-black, near-white and desaturated grey pixels are discarded. Candidates are grouped into
/// coarse 3-bit RGB buckets; each bucket is scored by pixel frequency × vibrance so a vivid region
/// beats a larger muddy one. When the whole image is monochrome (or every bucket is discarded) a
/// balanced neutral accent derived from the average luminance is returned instead.
pub fn pick_dominant_color(pixels: &[[u8; 3]]) -> [u8; 3] {
    if pixels.is_empty() {
        return [229, 229, 229];
    }

    #[derive(Clone, Copy, Default)]
    struct Bucket {
        count: u32,
        r: u64,
        g: u64,
        b: u64,
        weight: f64,
    }

    let mut buckets: [Bucket; 512] = [Bucket::default(); 512];
    let mut any = false;

    for &[r8, g8, b8] in pixels {
        let r = r8 as f64 / 255.0;
        let g = g8 as f64 / 255.0;
        let b = b8 as f64 / 255.0;
        let max = r.max(g).max(b);
        let min = r.min(g).min(b);
        let sat = if max > 0.0 { (max - min) / max } else { 0.0 };
        let lum = 0.2126 * r + 0.7152 * g + 0.0722 * b;

        // Discard almost black, almost white and bland grey pixels.
        if max < 0.16 || sat < 0.16 || lum > 0.95 || lum < 0.04 {
            continue;
        }
        // Vividness weight: saturated colours near mid luminance win, dark/bright ones are damped.
        let weight = sat * (1.0 - (lum - 0.5).abs() * 0.9).max(0.15);
        let idx = ((r * 7.0).round() as usize).min(7) * 64
            + ((g * 7.0).round() as usize).min(7) * 8
            + ((b * 7.0).round() as usize).min(7);
        let bucket = &mut buckets[idx];
        bucket.count += 1;
        bucket.r += r8 as u64;
        bucket.g += g8 as u64;
        bucket.b += b8 as u64;
        bucket.weight += weight;
        any = true;
    }

    if any {
        let mut best: Option<(f64, [u8; 3])> = None;
        for bucket in buckets.iter().filter(|b| b.count > 0) {
            let score = bucket.weight * (bucket.count as f64).powf(0.6);
            if best.map(|(s, _)| score > s).unwrap_or(true) {
                let n = bucket.count as f64;
                let rgb = [
                    (bucket.r as f64 / n).round().clamp(0.0, 255.0) as u8,
                    (bucket.g as f64 / n).round().clamp(0.0, 255.0) as u8,
                    (bucket.b as f64 / n).round().clamp(0.0, 255.0) as u8,
                ];
                best = Some((score, rgb));
            }
        }
        if let Some((_, rgb)) = best {
            return rgb;
        }
    }

    // Monochrome / pastel fallback: balanced neutral accent from average luminance.
    let mut sum_lum = 0.0f64;
    for &[r, g, b] in pixels {
        sum_lum += 0.2126 * r as f64 + 0.7152 * g as f64 + 0.0722 * b as f64;
    }
    let avg = (sum_lum / pixels.len() as f64).round();
    let neutral = (avg.clamp(110.0, 210.0)) as u8;
    [neutral, neutral, neutral]
}

/// Fetch and decode with the same network and image boundaries used by the Tauri command.
pub fn fetch_artwork_color(client: &rc_net::SoundCloudClient, url: &str) -> Result<[u8; 3], String> {
    let bytes = client.get_artwork_bytes(url).map_err(|e| e.to_string())?;
    dominant_color_from_image(&bytes)
}

/// Decode JPEG/PNG bytes, downscale to 24×24 and pick the dominant colour.
pub fn dominant_color_from_image(bytes: &[u8]) -> Result<[u8; 3], String> {
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format().map_err(|e| e.to_string())?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(4096);
    limits.max_alloc = Some(32 << 20);
    reader.limits(limits);
    let img = reader.decode().map_err(|e| format!("Не удалось декодировать обложку: {e}"))?;
    let small = img.resize_exact(24, 24, image::imageops::FilterType::Triangle).to_rgb8();
    let pixels: Vec<[u8; 3]> = small.pixels().map(|p| p.0).collect();
    Ok(pick_dominant_color(&pixels))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vivid_orange_beats_dark_and_grey_pixels() {
        let mut pixels = vec![[10, 10, 12]; 400];
        pixels.extend(vec![[128, 128, 128]; 100]);
        pixels.extend(vec![[255, 120, 20]; 80]);
        pixels.extend(vec![[250, 250, 250]; 40]);
        let c = pick_dominant_color(&pixels);
        assert!(c[0] > 180, "expected red-dominant orange, got {c:?}");
        assert!(c[1] > 60 && c[1] < 180, "green channel unexpected: {c:?}");
        assert!(c[2] < 90, "blue channel unexpected: {c:?}");
    }

    #[test]
    fn monochrome_image_yields_balanced_neutral() {
        let grey = vec![[128, 128, 128]; 200];
        let c = pick_dominant_color(&grey);
        assert_eq!(c[0], c[1]);
        assert_eq!(c[1], c[2]);
        assert!((110..=210).contains(&c[0]));
        let dark = vec![[4, 4, 6]; 100];
        let c2 = pick_dominant_color(&dark);
        assert_eq!(c2[0], c2[1]);
        assert_eq!(c2[1], c2[2]);
        assert!(c2[0] >= 110);
        assert_eq!(pick_dominant_color(&[]), [229, 229, 229]);
    }

    #[test]
    fn png_decode_path_returns_vivid_block_colour() {
        let mut img = image::RgbImage::from_pixel(48, 48, image::Rgb([16, 16, 16]));
        for y in 16..32 {
            for x in 16..32 {
                img.put_pixel(x, y, image::Rgb([40, 200, 120]));
            }
        }
        let mut buf = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgb8(img)
            .write_to(&mut buf, image::ImageFormat::Png)
            .unwrap();
        let c = dominant_color_from_image(buf.get_ref()).unwrap();
        assert!(c[1] > c[0] && c[1] > c[2], "expected green dominant, got {c:?}");
        assert!(c[1] > 120);
        assert!(dominant_color_from_image(b"not an image").is_err());
    }
}

#[cfg(test)]
mod limit_tests {
    #[test]
    fn rejects_images_wider_than_4096() {
        let mut bytes = std::io::Cursor::new(Vec::new());
        image::DynamicImage::new_rgb8(4097, 1).write_to(&mut bytes, image::ImageFormat::Png).unwrap();
        assert!(super::dominant_color_from_image(bytes.get_ref()).is_err());
    }
}
