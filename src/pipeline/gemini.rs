//! Gemini API module for OCR verification and formatting
//!
//! Uses Gemini 1.5 Flash to compare original image with OCR text
//! and output properly formatted markdown tables.

use anyhow::{Context, Result};
use base64::{engine::general_purpose::STANDARD as BASE64, Engine};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::Path;

/// Gemini API endpoint
const GEMINI_API_URL: &str = "https://generativelanguage.googleapis.com/v1beta/models/gemini-2.5-flash:generateContent";

#[derive(Serialize)]
struct GeminiRequest {
    contents: Vec<Content>,
    #[serde(rename = "generationConfig")]
    generation_config: GenerationConfig,
}

#[derive(Serialize)]
struct Content {
    parts: Vec<Part>,
}

#[derive(Serialize)]
#[serde(untagged)]
enum Part {
    Text { text: String },
    Image { inline_data: InlineData },
}

#[derive(Serialize)]
struct InlineData {
    mime_type: String,
    data: String,
}

#[derive(Serialize)]
struct GenerationConfig {
    temperature: f32,
    #[serde(rename = "maxOutputTokens")]
    max_output_tokens: i32,
}

#[derive(Deserialize, Debug)]
struct GeminiResponse {
    candidates: Option<Vec<Candidate>>,
    error: Option<GeminiError>,
}

#[derive(Deserialize, Debug)]
struct Candidate {
    content: Option<CandidateContent>,
}

#[derive(Deserialize, Debug)]
struct CandidateContent {
    parts: Option<Vec<ResponsePart>>,
}

#[derive(Deserialize, Debug)]
struct ResponsePart {
    text: Option<String>,
}

#[derive(Deserialize, Debug)]
struct GeminiError {
    code: i32,
    message: String,
}

/// Verify and format OCR text using Gemini 1.5 Flash
///
/// Takes the original image and raw OCR text, returns formatted markdown
pub async fn verify_and_format(
    image_path: &Path,
    raw_ocr_text: &str,
    api_key: &str,
) -> Result<String> {
    // Read and encode image
    let image_data = fs::read(image_path).context("Failed to read image file")?;
    let base64_data = BASE64.encode(&image_data);

    // Determine mime type
    let mime_type = match image_path.extension().and_then(|e| e.to_str()) {
        Some("png") => "image/png",
        Some("jpg") | Some("jpeg") => "image/jpeg",
        _ => "image/png",
    };

    // Build prompt
    let prompt = format!(
        r#"あなたはOCR結果を検証・整形するアシスタントです。

## 文書の種類
これは建設資材（鋼材・角パイプなど）のFAX注文書です。

## 文書の構造
- 1行目のFAXヘッダー（日時、送信元名、電話番号）は無視してください
- 宛先（○○様）と発注元（株式会社○○）は別の会社です
- 注文表には：品名、注文数、切断寸法（L xxxx）、特記、備考（板厚tX.X）があります

## 入力
以下は画像からOCRで読み取ったテキストです：

```
{}
```

## タスク
1. 画像を見て、OCR結果が正しいか確認してください
2. FAXヘッダー行は出力から除外してください
3. 表形式のデータをMarkdownテーブルに整形してください
4. OCRの誤認識を修正：£→t、桂→柱、線→稀など

## 出力形式
- 表データは以下の形式で出力：
| 品名 | 注文数 | 切断寸法 | 特記 | 備考 |
|------|--------|----------|------|------|
| ... | ... | ... | | ... |

- 「L」と数値は結合（例：L 2300）
- 空欄は空のまま
- 以下余白、空の表行は出力しない
- 表以外のテキスト（会社名、日付、納期など）はそのまま出力

整形済みのMarkdownのみを出力してください。説明は不要です。"#,
        raw_ocr_text
    );

    // Build request
    let request = GeminiRequest {
        contents: vec![Content {
            parts: vec![
                Part::Image {
                    inline_data: InlineData {
                        mime_type: mime_type.to_string(),
                        data: base64_data,
                    },
                },
                Part::Text { text: prompt },
            ],
        }],
        generation_config: GenerationConfig {
            temperature: 0.1, // Low temperature for accuracy
            max_output_tokens: 8192, // Increased for longer tables
        },
    };

    // Send request
    let client = Client::new();
    let url = format!("{}?key={}", GEMINI_API_URL, api_key);

    let response = client
        .post(&url)
        .header("Content-Type", "application/json")
        .json(&request)
        .send()
        .await
        .context("Failed to send request to Gemini API")?;

    // Check response status
    let status = response.status();
    if !status.is_success() {
        let error_text = response.text().await.unwrap_or_default();
        anyhow::bail!("Gemini API returned error status {}: {}", status, error_text);
    }

    // Parse response
    let response_json: GeminiResponse = response
        .json()
        .await
        .context("Failed to parse Gemini API response")?;

    // Check for API-level errors
    if let Some(error) = response_json.error {
        anyhow::bail!("Gemini API error {}: {}", error.code, error.message);
    }

    // Extract text from response
    let formatted_text = response_json
        .candidates
        .and_then(|c| c.into_iter().next())
        .and_then(|c| c.content)
        .and_then(|c| c.parts)
        .and_then(|p| p.into_iter().next())
        .and_then(|p| p.text)
        .unwrap_or_else(|| raw_ocr_text.to_string());

    Ok(formatted_text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_mime_type_detection() {
        let png_path = Path::new("test.png");
        let jpg_path = Path::new("test.jpg");

        assert!(png_path.extension().and_then(|e| e.to_str()) == Some("png"));
        assert!(jpg_path.extension().and_then(|e| e.to_str()) == Some("jpg"));
    }
}
