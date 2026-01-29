//! Export module
//!
//! Handles exporting OCR results to various formats

use anyhow::{Context, Result};
use serde_json::Value;
use std::fs;
use std::path::Path;

/// Export OCR result as Markdown
pub fn export_markdown(response: &Value, output_path: &Path) -> Result<()> {
    let text = response
        .get("text")
        .and_then(|v| v.as_str())
        .unwrap_or("");

    // Build markdown content
    let mut md_content = String::new();

    // Add metadata as YAML front matter (optional)
    md_content.push_str("---\n");
    if let Some(confidence) = response.get("confidence").and_then(|v| v.as_f64()) {
        md_content.push_str(&format!("confidence: {:.4}\n", confidence));
    }
    md_content.push_str("---\n\n");

    // Add main text content
    md_content.push_str(text);
    md_content.push('\n');

    // Write to file
    fs::write(output_path, md_content).context("Failed to write markdown file")?;

    Ok(())
}

/// Export OCR result as JSON (already saved by pipeline, this is for completeness)
pub fn export_json(response: &Value, output_path: &Path) -> Result<()> {
    let json_str = serde_json::to_string_pretty(response)?;
    fs::write(output_path, json_str).context("Failed to write JSON file")?;
    Ok(())
}

/// Export OCR result as plain text
pub fn export_text(response: &Value, output_path: &Path) -> Result<()> {
    let text = response
        .get("text")
        .and_then(|v| v.as_str())
        .unwrap_or("");

    fs::write(output_path, text).context("Failed to write text file")?;

    Ok(())
}

/// Export OCR result as HTML
pub fn export_html(response: &Value, output_path: &Path) -> Result<()> {
    let html = response
        .get("html")
        .and_then(|v| v.as_str())
        .unwrap_or("");

    // Wrap in basic HTML structure
    let full_html = format!(
        r#"<!DOCTYPE html>
<html lang="ja">
<head>
    <meta charset="UTF-8">
    <meta name="viewport" content="width=device-width, initial-scale=1.0">
    <title>OCR Result</title>
    <style>
        body {{
            font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, "Helvetica Neue", Arial, sans-serif;
            max-width: 800px;
            margin: 2rem auto;
            padding: 0 1rem;
            line-height: 1.6;
        }}
    </style>
</head>
<body>
{}
</body>
</html>"#,
        if html.is_empty() {
            // Fall back to text if HTML is not available
            response
                .get("text")
                .and_then(|v| v.as_str())
                .map(|t| format!("<pre>{}</pre>", html_escape(t)))
                .unwrap_or_default()
        } else {
            html.to_string()
        }
    );

    fs::write(output_path, full_html).context("Failed to write HTML file")?;

    Ok(())
}

/// Escape HTML special characters
fn html_escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_html_escape() {
        assert_eq!(html_escape("<script>"), "&lt;script&gt;");
        assert_eq!(html_escape("a & b"), "a &amp; b");
    }

    #[test]
    fn test_export_markdown_format() {
        let response = serde_json::json!({
            "text": "Hello World",
            "confidence": 0.95
        });

        let temp_dir = std::env::temp_dir();
        let output_path = temp_dir.join("test_export.md");

        export_markdown(&response, &output_path).unwrap();

        let content = fs::read_to_string(&output_path).unwrap();
        assert!(content.contains("confidence: 0.9500"));
        assert!(content.contains("Hello World"));

        fs::remove_file(&output_path).ok();
    }
}
