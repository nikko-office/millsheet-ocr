//! Mathpix OCR API module
//!
//! Handles communication with Mathpix v3/text API

use anyhow::{Context, Result};
use base64::{engine::general_purpose::STANDARD as BASE64, Engine};
use reqwest::Client;
use serde_json::Value;
use std::fs;
use std::path::Path;

/// Mathpix API endpoint
const MATHPIX_API_URL: &str = "https://api.mathpix.com/v3/text";

/// OCR an image file using Mathpix API
///
/// Sends the image as base64-encoded data URI to Mathpix and returns the JSON response.
pub async fn ocr_image(image_path: &Path, app_id: &str, app_key: &str) -> Result<Value> {
    // Read and encode image
    let image_data = fs::read(image_path).context("Failed to read image file")?;
    let base64_data = BASE64.encode(&image_data);

    // Determine MIME type from extension
    let mime_type = match image_path
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .as_deref()
    {
        Some("png") => "image/png",
        Some("jpg") | Some("jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        _ => "image/png", // Default to PNG
    };

    let data_uri = format!("data:{};base64,{}", mime_type, base64_data);

    // Build request body
    let request_body = serde_json::json!({
        "src": data_uri,
        "formats": ["text", "data", "html"],
        "data_options": {
            "include_asciimath": true,
            "include_latex": true
        },
        "include_line_data": true
    });

    // Send request
    let client = Client::new();
    let response = client
        .post(MATHPIX_API_URL)
        .header("app_id", app_id)
        .header("app_key", app_key)
        .header("Content-Type", "application/json")
        .json(&request_body)
        .send()
        .await
        .context("Failed to send request to Mathpix API")?;

    // Check response status
    let status = response.status();
    if !status.is_success() {
        let error_text = response.text().await.unwrap_or_default();
        anyhow::bail!(
            "Mathpix API returned error status {}: {}",
            status,
            error_text
        );
    }

    // Parse response
    let response_json: Value = response
        .json()
        .await
        .context("Failed to parse Mathpix API response")?;

    // Check for API-level errors
    if let Some(error) = response_json.get("error") {
        anyhow::bail!("Mathpix API error: {}", error);
    }

    Ok(response_json)
}

/// OCR an image file using Mathpix API (blocking version)
///
/// Useful for synchronous contexts
pub fn ocr_image_blocking(image_path: &Path, app_id: &str, app_key: &str) -> Result<Value> {
    // Read and encode image
    let image_data = fs::read(image_path).context("Failed to read image file")?;
    let base64_data = BASE64.encode(&image_data);

    // Determine MIME type from extension
    let mime_type = match image_path
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .as_deref()
    {
        Some("png") => "image/png",
        Some("jpg") | Some("jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        _ => "image/png",
    };

    let data_uri = format!("data:{};base64,{}", mime_type, base64_data);

    // Build request body
    let request_body = serde_json::json!({
        "src": data_uri,
        "formats": ["text", "data", "html"],
        "data_options": {
            "include_asciimath": true,
            "include_latex": true
        },
        "include_line_data": true
    });

    // Send request using blocking client
    let client = reqwest::blocking::Client::new();
    let response = client
        .post(MATHPIX_API_URL)
        .header("app_id", app_id)
        .header("app_key", app_key)
        .header("Content-Type", "application/json")
        .json(&request_body)
        .send()
        .context("Failed to send request to Mathpix API")?;

    // Check response status
    let status = response.status();
    if !status.is_success() {
        let error_text = response.text().unwrap_or_default();
        anyhow::bail!(
            "Mathpix API returned error status {}: {}",
            status,
            error_text
        );
    }

    // Parse response
    let response_json: Value = response
        .json()
        .context("Failed to parse Mathpix API response")?;

    // Check for API-level errors
    if let Some(error) = response_json.get("error") {
        anyhow::bail!("Mathpix API error: {}", error);
    }

    Ok(response_json)
}

/// Extract plain text from Mathpix response
pub fn extract_text(response: &Value) -> Option<String> {
    response.get("text").and_then(|v| v.as_str()).map(String::from)
}

/// Extract confidence score from Mathpix response
pub fn extract_confidence(response: &Value) -> Option<f64> {
    response.get("confidence").and_then(|v| v.as_f64())
}

/// Extract LaTeX from Mathpix response
pub fn extract_latex(response: &Value) -> Option<String> {
    response.get("latex_styled").and_then(|v| v.as_str()).map(String::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_extract_text() {
        let response = serde_json::json!({
            "text": "Hello World",
            "confidence": 0.95
        });

        assert_eq!(extract_text(&response), Some("Hello World".to_string()));
        assert_eq!(extract_confidence(&response), Some(0.95));
    }

    #[test]
    fn test_extract_text_missing() {
        let response = serde_json::json!({});

        assert_eq!(extract_text(&response), None);
        assert_eq!(extract_confidence(&response), None);
    }
}
