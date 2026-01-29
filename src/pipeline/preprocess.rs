//! Image preprocessing module (lightweight version using image crate)
//!
//! Handles:
//! - A4 aspect ratio normalization (portrait/landscape)
//! - Grayscale conversion
//! - Simple binarization

use anyhow::{Context, Result};
use image::{DynamicImage, GrayImage, ImageBuffer, Luma, Rgb, RgbImage};
use std::path::Path;

/// A4 aspect ratio (height / width for portrait)
const A4_RATIO_PORTRAIT: f64 = 297.0 / 210.0; // ~1.414

/// Preprocess an image file
///
/// Steps:
/// 1. Load image
/// 2. Normalize to A4 aspect ratio
/// 3. Convert to grayscale
/// 4. Apply binarization
pub fn preprocess_image(input_path: &Path, dpi: u32) -> Result<DynamicImage> {
    // Load image
    let img = image::open(input_path).context("Failed to load image")?;

    // Step 1: Normalize to A4 aspect ratio
    let normalized = normalize_to_a4(&img, dpi);

    // Step 2: Convert to grayscale
    let gray = normalized.to_luma8();

    // Step 3: Binarize (adaptive-like threshold using local mean)
    let binarized = binarize_adaptive(&gray);

    // Convert back to RGB for consistent output
    Ok(DynamicImage::ImageRgb8(gray_to_rgb(&binarized)))
}

/// Preprocess and return as grayscale (for orientation detection)
pub fn preprocess_to_gray(input_path: &Path, dpi: u32) -> Result<GrayImage> {
    let img = image::open(input_path).context("Failed to load image")?;
    let normalized = normalize_to_a4(&img, dpi);
    Ok(normalized.to_luma8())
}

/// Normalize image to A4 aspect ratio
fn normalize_to_a4(img: &DynamicImage, dpi: u32) -> DynamicImage {
    let (width, height) = (img.width(), img.height());

    if height == 0 || width == 0 {
        return img.clone();
    }

    let current_ratio = height as f64 / width as f64;

    // Determine target dimensions based on orientation
    let (target_width, target_height) = if current_ratio >= 1.0 {
        // Portrait orientation
        let w = (210.0 * dpi as f64 / 25.4) as u32;
        let h = (297.0 * dpi as f64 / 25.4) as u32;
        (w, h)
    } else {
        // Landscape orientation
        let w = (297.0 * dpi as f64 / 25.4) as u32;
        let h = (210.0 * dpi as f64 / 25.4) as u32;
        (w, h)
    };

    // Resize to fit within target while maintaining aspect ratio
    let scale_x = target_width as f64 / width as f64;
    let scale_y = target_height as f64 / height as f64;
    let scale = scale_x.min(scale_y);

    let new_width = (width as f64 * scale) as u32;
    let new_height = (height as f64 * scale) as u32;

    let resized = img.resize_exact(
        new_width,
        new_height,
        image::imageops::FilterType::Lanczos3,
    );

    // Create white canvas and paste resized image centered
    let mut canvas = RgbImage::from_pixel(target_width, target_height, Rgb([255, 255, 255]));

    let offset_x = (target_width - new_width) / 2;
    let offset_y = (target_height - new_height) / 2;

    let resized_rgb = resized.to_rgb8();
    for y in 0..new_height {
        for x in 0..new_width {
            let pixel = resized_rgb.get_pixel(x, y);
            canvas.put_pixel(x + offset_x, y + offset_y, *pixel);
        }
    }

    DynamicImage::ImageRgb8(canvas)
}

/// Adaptive binarization using local mean
fn binarize_adaptive(gray: &GrayImage) -> GrayImage {
    let (width, height) = gray.dimensions();
    let mut output = GrayImage::new(width, height);

    // Block size for local threshold
    let block_size: i32 = 15;
    let half_block = block_size / 2;
    let c: i32 = 10; // Constant subtracted from mean

    for y in 0..height {
        for x in 0..width {
            // Calculate local mean
            let mut sum: u32 = 0;
            let mut count: u32 = 0;

            for dy in -half_block..=half_block {
                for dx in -half_block..=half_block {
                    let nx = x as i32 + dx;
                    let ny = y as i32 + dy;

                    if nx >= 0 && nx < width as i32 && ny >= 0 && ny < height as i32 {
                        sum += gray.get_pixel(nx as u32, ny as u32).0[0] as u32;
                        count += 1;
                    }
                }
            }

            let mean = (sum / count) as i32;
            let threshold = (mean - c).max(0) as u8;
            let pixel_val = gray.get_pixel(x, y).0[0];

            let output_val = if pixel_val > threshold { 255 } else { 0 };
            output.put_pixel(x, y, Luma([output_val]));
        }
    }

    output
}

/// Convert grayscale to RGB
fn gray_to_rgb(gray: &GrayImage) -> RgbImage {
    let (width, height) = gray.dimensions();
    let mut rgb = RgbImage::new(width, height);

    for y in 0..height {
        for x in 0..width {
            let val = gray.get_pixel(x, y).0[0];
            rgb.put_pixel(x, y, Rgb([val, val, val]));
        }
    }

    rgb
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_a4_ratio() {
        assert!((A4_RATIO_PORTRAIT - 1.414).abs() < 0.01);
    }
}
