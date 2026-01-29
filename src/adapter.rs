//! Adapter Layer - 旧スキーマと新スキーマの変換
//!
//! 既存の pipeline/ と新しい ocr_schema を繋ぐアダプター。
//! 段階的移行のために使用。
//!
//! ## 使い方
//!
//! ```rust
//! // 旧形式から新形式へ
//! let old_response: serde_json::Value = pipeline_result;
//! let new_doc = adapter::import_from_legacy(&old_response, &source_info)?;
//!
//! // 新形式から旧形式へ（既存GUIとの互換用）
//! let legacy = adapter::export_to_legacy(&new_doc)?;
//! ```

use crate::ocr_schema::*;
use serde_json::Value;

// ============================================================================
// Import Adapter (Legacy → New Schema)
// ============================================================================

/// 旧形式（pipeline の出力）から新スキーマに変換
pub fn import_from_legacy(
    legacy_response: &Value,
    source: SourceRef,
    engine_name: &str,
) -> Result<OcrDocument, AdapterError> {
    let text = legacy_response
        .get("text")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();

    let confidence = legacy_response
        .get("confidence")
        .and_then(|v| v.as_f64())
        .unwrap_or(0.0) as f32;

    // エンジン情報を構築
    let engine = EngineInfo {
        name: engine_name.to_string(),
        model: None,
        requested: OcrRequestOptions::default(),
        raw_response_kept: true,
    };

    // ドキュメントを作成
    let mut doc = OcrDocument::new(source, engine);

    // テキストを行に分割してトークン化
    let lines: Vec<OcrLine> = text
        .lines()
        .map(|line_text| {
            let tokens = tokenize_line(line_text, engine_name);
            OcrLine {
                id: LineId::new(),
                text: line_text.to_string(),
                bbox: None, // 旧形式では bbox なし
                tokens,
                confidence: Some(confidence),
            }
        })
        .collect();

    // 単一ブロックとしてページに追加
    if !lines.is_empty() {
        let block = OcrBlock {
            id: BlockId::new(),
            block_type: BlockType::Paragraph,
            bbox: None,
            content: BlockContent::Lines { lines },
            confidence: Some(confidence),
        };

        let page = OcrPage {
            page_index: 0,
            width_px: 1654, // A4 @ 200dpi
            height_px: 2339,
            dpi: 200,
            blocks: vec![block],
        };

        doc.pages.push(page);
    }

    // Artifacts にオリジナルを保存
    doc.artifacts.markdown = Some(text.clone());
    if let Some(html) = legacy_response.get("html").and_then(|v| v.as_str()) {
        doc.artifacts.html = Some(html.to_string());
    }

    Ok(doc)
}

/// テキスト行をトークンに分割
fn tokenize_line(text: &str, engine: &str) -> Vec<OcrToken> {
    // 簡易的な空白区切りトークン化
    // 実際にはより洗練されたトークナイザが必要
    text.split_whitespace()
        .map(|word| {
            let (token_type, normalized) = classify_token(word);
            OcrToken {
                id: TokenId::new(),
                text: word.to_string(),
                bbox: None,
                token_type,
                normalized,
                confidence: 0.9, // デフォルト値
                provenance: Provenance {
                    engine: engine.to_string(),
                    page_index: 0,
                    engine_ref: None,
                    created_at: Some(chrono::Utc::now().to_rfc3339()),
                    bbox_filled_by: None,
                },
            }
        })
        .collect()
}

// ============================================================================
// Export Adapter (New Schema → Legacy)
// ============================================================================

/// 新スキーマから旧形式（pipeline 互換）に変換
pub fn export_to_legacy(doc: &OcrDocument) -> Result<Value, AdapterError> {
    // 全ページのテキストを結合
    let mut all_text = String::new();
    let mut total_confidence = 0.0f32;
    let mut confidence_count = 0;

    for page in &doc.pages {
        for block in &page.blocks {
            match &block.content {
                BlockContent::Lines { lines } => {
                    for line in lines {
                        if !all_text.is_empty() {
                            all_text.push('\n');
                        }
                        all_text.push_str(&line.text);
                        if let Some(conf) = line.confidence {
                            total_confidence += conf;
                            confidence_count += 1;
                        }
                    }
                }
                BlockContent::Table { table } => {
                    // 表をテキストとして展開
                    for row in &table.rows {
                        let row_text: Vec<&str> = row.cells.iter().map(|c| c.text.as_str()).collect();
                        if !all_text.is_empty() {
                            all_text.push('\n');
                        }
                        all_text.push_str(&row_text.join(" | "));
                    }
                }
            }
        }
    }

    let avg_confidence = if confidence_count > 0 {
        total_confidence / confidence_count as f32
    } else {
        0.0
    };

    Ok(serde_json::json!({
        "text": all_text,
        "confidence": avg_confidence,
        "ocr_engine": doc.engine.name,
        "html": doc.artifacts.html,
    }))
}

/// 新スキーマから Markdown を生成
pub fn export_to_markdown(doc: &OcrDocument) -> String {
    let mut md = String::new();

    for page in &doc.pages {
        for block in &page.blocks {
            match &block.content {
                BlockContent::Lines { lines } => {
                    for line in lines {
                        md.push_str(&line.text);
                        md.push('\n');
                    }
                    md.push('\n');
                }
                BlockContent::Table { table } => {
                    // Markdown テーブルとして出力
                    if let Some(headers) = &table.headers {
                        md.push_str("| ");
                        md.push_str(&headers.join(" | "));
                        md.push_str(" |\n");
                        md.push_str("|");
                        for _ in headers {
                            md.push_str("------|");
                        }
                        md.push('\n');
                    }

                    for row in &table.rows {
                        md.push_str("| ");
                        let cells: Vec<&str> = row.cells.iter().map(|c| c.text.as_str()).collect();
                        md.push_str(&cells.join(" | "));
                        md.push_str(" |\n");
                    }
                    md.push('\n');
                }
            }
        }
    }

    md
}

// ============================================================================
// Error Types
// ============================================================================

/// アダプターエラー
#[derive(Debug)]
pub enum AdapterError {
    MissingField(String),
    InvalidFormat(String),
    ConversionFailed(String),
}

impl std::fmt::Display for AdapterError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AdapterError::MissingField(field) => write!(f, "Missing field: {}", field),
            AdapterError::InvalidFormat(msg) => write!(f, "Invalid format: {}", msg),
            AdapterError::ConversionFailed(msg) => write!(f, "Conversion failed: {}", msg),
        }
    }
}

impl std::error::Error for AdapterError {}

// ============================================================================
// Tests
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_import_from_legacy() {
        let legacy = serde_json::json!({
            "text": "Hello World\nLine 2",
            "confidence": 0.95
        });

        let source = SourceRef {
            filename: Some("test.pdf".to_string()),
            mime: "application/pdf".to_string(),
            sha256: None,
        };

        let doc = import_from_legacy(&legacy, source, "test_engine").unwrap();

        assert_eq!(doc.pages.len(), 1);
        assert!(doc.artifacts.markdown.is_some());
    }

    #[test]
    fn test_export_to_legacy() {
        let source = SourceRef::default();
        let engine = EngineInfo {
            name: "test".to_string(),
            model: None,
            requested: OcrRequestOptions::default(),
            raw_response_kept: false,
        };

        let mut doc = OcrDocument::new(source, engine);

        let line = OcrLine {
            id: LineId::new(),
            text: "Test line".to_string(),
            bbox: None,
            tokens: vec![],
            confidence: Some(0.9),
        };

        let block = OcrBlock {
            id: BlockId::new(),
            block_type: BlockType::Paragraph,
            bbox: None,
            content: BlockContent::Lines { lines: vec![line] },
            confidence: Some(0.9),
        };

        doc.pages.push(OcrPage {
            page_index: 0,
            width_px: 1000,
            height_px: 1000,
            dpi: 200,
            blocks: vec![block],
        });

        let legacy = export_to_legacy(&doc).unwrap();

        assert_eq!(legacy["text"], "Test line");
        assert_eq!(legacy["ocr_engine"], "test");
    }

    #[test]
    fn test_roundtrip() {
        let original = serde_json::json!({
            "text": "φ12 R5 M6",
            "confidence": 0.88
        });

        let source = SourceRef::default();
        let doc = import_from_legacy(&original, source, "mathpix").unwrap();
        let exported = export_to_legacy(&doc).unwrap();

        // テキストが保持されていることを確認
        assert!(exported["text"].as_str().unwrap().contains("φ12"));
    }
}
