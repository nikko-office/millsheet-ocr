//! Text orientation detection and correction module (lightweight version)
//!
//! Detects if text is rotated 0°, 90°, 180°, or 270° and corrects it.
//! Uses projection profile analysis.

use anyhow::Result;
use image::{DynamicImage, GrayImage, Luma};

/// Confidence threshold for orientation detection
const CONFIDENCE_THRESHOLD: f64 = 0.3;

/// Rotation angles to test
const ROTATIONS: [i32; 4] = [0, 90, 180, 270];

/// Detect and correct text orientation
///
/// Returns the corrected image and the rotation angle applied
pub fn detect_and_correct_orientation(img: &DynamicImage) -> Result<(DynamicImage, i32)> {
    let gray = img.to_luma8();

    // Invert for analysis (text becomes white on black)
    let inverted = invert_image(&gray);

    // Try each rotation and score using projection profile
    let mut best_rotation = 0;
    let mut best_score = f64::MIN;
    let mut scores = Vec::new();

    for &rotation in &ROTATIONS {
        let rotated = rotate_gray(&inverted, rotation);
        let score = compute_text_orientation_score(&rotated);
        scores.push((rotation, score));

        if score > best_score {
            best_score = score;
            best_rotation = rotation;
        }
    }

    // Check confidence
    scores.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    let confidence = if scores.len() >= 2 && scores[0].1 > 0.0 {
        (scores[0].1 - scores[1].1) / scores[0].1
    } else {
        1.0
    };

    log::debug!(
        "Orientation scores: {:?}, best: {}°, confidence: {:.2}",
        scores,
        best_rotation,
        confidence
    );

    // If confidence is low, use additional heuristics
    if confidence < CONFIDENCE_THRESHOLD {
        log::info!("Low confidence ({:.2}), using edge heuristics", confidence);
        best_rotation = detect_orientation_by_edge_density(&inverted);
    }

    // Apply the best rotation
    let corrected = if best_rotation != 0 {
        rotate_image(img, best_rotation)
    } else {
        img.clone()
    };

    Ok((corrected, best_rotation))
}

/// Invert grayscale image
fn invert_image(gray: &GrayImage) -> GrayImage {
    let (width, height) = gray.dimensions();
    let mut inverted = GrayImage::new(width, height);

    for y in 0..height {
        for x in 0..width {
            let val = gray.get_pixel(x, y).0[0];
            inverted.put_pixel(x, y, Luma([255 - val]));
        }
    }

    inverted
}

/// Rotate grayscale image by 0, 90, 180, or 270 degrees
fn rotate_gray(img: &GrayImage, angle: i32) -> GrayImage {
    match angle {
        0 => img.clone(),
        90 => image::imageops::rotate90(img),
        180 => image::imageops::rotate180(img),
        270 => image::imageops::rotate270(img),
        _ => img.clone(),
    }
}

/// Rotate DynamicImage by 0, 90, 180, or 270 degrees
fn rotate_image(img: &DynamicImage, angle: i32) -> DynamicImage {
    match angle {
        0 => img.clone(),
        90 => img.rotate90(),
        180 => img.rotate180(),
        270 => img.rotate270(),
        _ => img.clone(),
    }
}

/// Compute text orientation score using horizontal projection profile
fn compute_text_orientation_score(img: &GrayImage) -> f64 {
    let (width, height) = img.dimensions();

    if height == 0 || width == 0 {
        return 0.0;
    }

    // Compute horizontal projection (sum of each row)
    let mut h_proj = vec![0.0_f64; height as usize];

    for y in 0..height {
        let mut sum = 0.0;
        for x in 0..width {
            let pixel = img.get_pixel(x, y).0[0];
            sum += pixel as f64;
        }
        h_proj[y as usize] = sum;
    }

    // Compute statistics
    let mean: f64 = h_proj.iter().sum::<f64>() / h_proj.len() as f64;
    let variance: f64 = h_proj.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / h_proj.len() as f64;

    // Count peaks (transitions from low to high)
    let threshold = mean * 0.5;
    let mut peaks = 0;
    let mut in_peak = false;

    for &val in &h_proj {
        if val > threshold && !in_peak {
            peaks += 1;
            in_peak = true;
        } else if val <= threshold {
            in_peak = false;
        }
    }

    // Combined score: high variance + reasonable number of peaks
    let peak_score = if peaks >= 5 && peaks <= 100 {
        1.0
    } else if peaks > 0 {
        0.5
    } else {
        0.0
    };

    variance.sqrt() * peak_score
}

/// Detect orientation using edge density in quadrants
fn detect_orientation_by_edge_density(img: &GrayImage) -> i32 {
    let (width, height) = img.dimensions();
    let mid_x = width / 2;
    let mid_y = height / 2;

    // Calculate density in each quadrant
    let mut top_left = 0u64;
    let mut top_right = 0u64;
    let mut bottom_left = 0u64;
    let mut bottom_right = 0u64;

    for y in 0..height {
        for x in 0..width {
            let val = img.get_pixel(x, y).0[0] as u64;
            if x < mid_x && y < mid_y {
                top_left += val;
            } else if x >= mid_x && y < mid_y {
                top_right += val;
            } else if x < mid_x && y >= mid_y {
                bottom_left += val;
            } else {
                bottom_right += val;
            }
        }
    }

    let top = top_left + top_right;
    let bottom = bottom_left + bottom_right;
    let left = top_left + bottom_left;
    let right = top_right + bottom_right;

    // Determine dominant direction
    let horizontal_diff = (top as i64 - bottom as i64).abs();
    let vertical_diff = (left as i64 - right as i64).abs();

    if vertical_diff > horizontal_diff * 2 {
        // Text likely rotated 90 or 270
        if left > right { 270 } else { 90 }
    } else {
        // Low confidence case: don't rotate (safer default)
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_rotations() {
        assert_eq!(ROTATIONS, [0, 90, 180, 270]);
    }
}
