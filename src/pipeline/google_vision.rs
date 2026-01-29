//! Google Cloud Vision OCR API module
//!
//! Handles communication with Google Cloud Vision API for document OCR

use anyhow::{Context, Result};
use base64::{engine::general_purpose::STANDARD as BASE64, Engine};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs;
use std::path::Path;

/// Google Cloud Vision API endpoint
const VISION_API_URL: &str = "https://vision.googleapis.com/v1/images:annotate";

#[derive(Serialize)]
struct VisionRequest {
    requests: Vec<AnnotateImageRequest>,
}

#[derive(Serialize)]
struct AnnotateImageRequest {
    image: Image,
    features: Vec<Feature>,
    #[serde(rename = "imageContext")]
    image_context: ImageContext,
}

#[derive(Serialize)]
struct Image {
    content: String,
}

#[derive(Serialize)]
struct Feature {
    #[serde(rename = "type")]
    feature_type: String,
}

#[derive(Serialize)]
struct ImageContext {
    #[serde(rename = "languageHints")]
    language_hints: Vec<String>,
}

#[derive(Deserialize, Debug)]
struct VisionResponse {
    responses: Vec<AnnotateImageResponse>,
}

#[derive(Deserialize, Debug)]
struct AnnotateImageResponse {
    #[serde(rename = "fullTextAnnotation")]
    full_text_annotation: Option<FullTextAnnotation>,
    #[serde(rename = "textAnnotations")]
    text_annotations: Option<Vec<TextAnnotation>>,
    error: Option<VisionError>,
}

#[derive(Deserialize, Debug)]
struct FullTextAnnotation {
    text: String,
    pages: Option<Vec<Page>>,
}

#[derive(Deserialize, Debug)]
struct Page {
    blocks: Option<Vec<Block>>,
}

#[derive(Deserialize, Debug)]
struct Block {
    paragraphs: Option<Vec<Paragraph>>,
    #[serde(rename = "blockType")]
    block_type: Option<String>,
}

#[derive(Deserialize, Debug)]
struct Paragraph {
    words: Option<Vec<Word>>,
}

#[derive(Deserialize, Debug)]
struct Word {
    symbols: Option<Vec<Symbol>>,
}

#[derive(Deserialize, Debug)]
struct Symbol {
    text: String,
}

#[derive(Deserialize, Debug)]
struct TextAnnotation {
    description: String,
    locale: Option<String>,
}

#[derive(Deserialize, Debug)]
struct VisionError {
    code: i32,
    message: String,
}

/// OCR an image file using Google Cloud Vision API
///
/// Requires a valid API key
pub async fn ocr_image(image_path: &Path, api_key: &str) -> Result<Value> {
    // Read and encode image
    let image_data = fs::read(image_path).context("Failed to read image file")?;
    let base64_data = BASE64.encode(&image_data);

    // Build request body
    let request_body = VisionRequest {
        requests: vec![AnnotateImageRequest {
            image: Image {
                content: base64_data,
            },
            features: vec![
                Feature {
                    feature_type: "DOCUMENT_TEXT_DETECTION".to_string(),
                },
            ],
            image_context: ImageContext {
                language_hints: vec!["ja".to_string(), "en".to_string()],
            },
        }],
    };

    // Send request
    let client = Client::new();
    let url = format!("{}?key={}", VISION_API_URL, api_key);

    let response = client
        .post(&url)
        .header("Content-Type", "application/json")
        .json(&request_body)
        .send()
        .await
        .context("Failed to send request to Google Vision API")?;

    // Check response status
    let status = response.status();
    if !status.is_success() {
        let error_text = response.text().await.unwrap_or_default();
        anyhow::bail!(
            "Google Vision API returned error status {}: {}",
            status,
            error_text
        );
    }

    // Parse response
    let response_json: VisionResponse = response
        .json()
        .await
        .context("Failed to parse Google Vision API response")?;

    // Check for API-level errors
    if let Some(first_response) = response_json.responses.first() {
        if let Some(error) = &first_response.error {
            anyhow::bail!(
                "Google Vision API error {}: {}",
                error.code,
                error.message
            );
        }
    }

    // Convert to our standard format
    let result = convert_to_standard_format(&response_json);

    Ok(result)
}

/// Convert Google Vision response to standard format (similar to Mathpix)
fn convert_to_standard_format(response: &VisionResponse) -> Value {
    let mut text = String::new();
    let mut confidence = 0.0;

    if let Some(first_response) = response.responses.first() {
        if let Some(full_text) = &first_response.full_text_annotation {
            text = full_text.text.clone();
        } else if let Some(annotations) = &first_response.text_annotations {
            if let Some(first) = annotations.first() {
                text = first.description.clone();
            }
        }

        // Google Vision doesn't return overall confidence, estimate from presence of text
        confidence = if text.is_empty() { 0.0 } else { 0.9 };
    }

    // Build HTML from text (simple conversion)
    let html = text
        .lines()
        .map(|line| {
            if line.trim().is_empty() {
                "<br>".to_string()
            } else {
                format!("<p>{}</p>", line.replace('<', "&lt;").replace('>', "&gt;"))
            }
        })
        .collect::<Vec<_>>()
        .join("\n");

    serde_json::json!({
        "text": text,
        "html": html,
        "confidence": confidence,
        "ocr_engine": "google_vision"
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_convert_to_standard_format() {
        let response = VisionResponse {
            responses: vec![AnnotateImageResponse {
                full_text_annotation: Some(FullTextAnnotation {
                    text: "Hello World".to_string(),
                    pages: None,
                }),
                text_annotations: None,
                error: None,
            }],
        };

        let result = convert_to_standard_format(&response);
        assert_eq!(result["text"], "Hello World");
        assert!(result["html"].as_str().unwrap().contains("<p>Hello World</p>"));
    }
}
