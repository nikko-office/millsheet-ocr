//! Rename suggestion from OCR results.
//!
//! Pure-function module: analyses an [`OcrDocument`] and proposes a filename
//! stem based on date, document type, and counterpart name extracted from the
//! OCR text.  No filesystem operations are performed.
//!
//! # Usage
//!
//! ```rust,ignore
//! use faxocr::rename_suggest::{suggest_filename_from_ocr, RenameOptions};
//!
//! let suggestion = suggest_filename_from_ocr(&ocr_doc, &RenameOptions::default());
//! println!("{} (confidence: {})", suggestion.filename_stem, suggestion.confidence);
//! ```

use crate::ocr_schema::{BlockContent, OcrDocument};

// ---------------------------------------------------------------------------
// Public types
// ---------------------------------------------------------------------------

/// Suggested filename derived from OCR content.
#[derive(Debug, Clone)]
pub struct RenameSuggestion {
    /// Proposed filename stem (no extension).  Always non-empty — falls back
    /// to `"untitled"` when no signal is found.
    pub filename_stem: String,
    /// Confidence 0.0–1.0 reflecting how many signals (date, type, name) were
    /// found.
    pub confidence: f32,
    /// Human-readable reasons explaining what was detected.
    pub reasons: Vec<String>,
}

/// Options controlling the suggestion algorithm.
#[derive(Debug, Clone)]
pub struct RenameOptions {
    /// Maximum length of the filename stem (bytes, not chars) after
    /// sanitisation.  Default: 80.
    pub max_len: usize,
    /// When `true` (default), lines in the top 20 % of the page (by bbox
    /// `y1`) are examined first.  Falls back to the first 10 lines when no
    /// bbox information is available.
    pub prefer_top_region: bool,
}

impl Default for RenameOptions {
    fn default() -> Self {
        Self {
            max_len: 80,
            prefer_top_region: true,
        }
    }
}

// ---------------------------------------------------------------------------
// Public API
// ---------------------------------------------------------------------------

/// Analyse `doc` and return a filename suggestion.
///
/// The heuristic extracts three signals:
///
/// | Signal | Pattern | Example |
/// |---|---|---|
/// | Date | `YYYY-MM-DD`, `YYYY/MM/DD`, `YYYYMMDD` | `2024-03-15` |
/// | Document type | 請求書, 領収書, 見積書, 納品書, 注文書, 契約書, 報告書 | `請求書` |
/// | Counterpart | Line ending with `御中` or `様` | `株式会社テスト御中` |
///
/// The filename is assembled as `[date]_[type]_[counterpart]`, omitting any
/// missing component.  Windows-unsafe characters are stripped and whitespace
/// is collapsed to `_`.
pub fn suggest_filename_from_ocr(
    doc: &OcrDocument,
    opts: &RenameOptions,
) -> RenameSuggestion {
    let lines = collect_lines(doc, opts.prefer_top_region);
    if lines.is_empty() {
        return RenameSuggestion {
            filename_stem: "untitled".to_string(),
            confidence: 0.0,
            reasons: vec!["no OCR text found".to_string()],
        };
    }

    let mut parts: Vec<String> = Vec::new();
    let mut reasons: Vec<String> = Vec::new();
    let mut signals = 0u32;

    // 1. Date
    if let Some(date) = extract_date(&lines) {
        parts.push(date.clone());
        reasons.push(format!("date: {}", date));
        signals += 1;
    }

    // 2. Document type
    if let Some(doc_type) = extract_doc_type(&lines) {
        parts.push(doc_type.clone());
        reasons.push(format!("type: {}", doc_type));
        signals += 1;
    }

    // 3. Counterpart name
    if let Some(name) = extract_counterpart(&lines) {
        parts.push(name.clone());
        reasons.push(format!("counterpart: {}", name));
        signals += 1;
    }

    if parts.is_empty() {
        return RenameSuggestion {
            filename_stem: "untitled".to_string(),
            confidence: 0.0,
            reasons: vec!["no recognisable signals in OCR text".to_string()],
        };
    }

    let raw = parts.join("_");
    let stem = sanitize_filename(&raw, opts.max_len);

    let confidence = match signals {
        3 => 0.9,
        2 => 0.7,
        1 => 0.4,
        _ => 0.0,
    };

    RenameSuggestion {
        filename_stem: stem,
        confidence,
        reasons,
    }
}

// ---------------------------------------------------------------------------
// Line collection
// ---------------------------------------------------------------------------

/// Collect text lines from the document, optionally prioritising the top
/// region of each page.
///
/// When `prefer_top` is true and bbox data is present, lines whose `y1` is
/// within the top 20 % of the page height come first, followed by the rest.
/// When no bbox data is available the first 10 lines of each page are used.
fn collect_lines(doc: &OcrDocument, prefer_top: bool) -> Vec<String> {
    let mut top_lines: Vec<String> = Vec::new();
    let mut rest_lines: Vec<String> = Vec::new();

    for page in &doc.pages {
        let threshold_y = page.height_px as f32 * 0.2;

        for block in &page.blocks {
            let block_lines = match &block.content {
                BlockContent::Lines { lines } => lines.clone(),
                BlockContent::Table { .. } => continue,
            };

            for line in &block_lines {
                let text = line.text.trim().to_string();
                if text.is_empty() {
                    continue;
                }

                if prefer_top {
                    if let Some(bbox) = &line.bbox {
                        if bbox.y1 <= threshold_y {
                            top_lines.push(text);
                        } else {
                            rest_lines.push(text);
                        }
                    } else {
                        // No bbox — treat as "rest" (will be used as fallback)
                        rest_lines.push(text);
                    }
                } else {
                    rest_lines.push(text);
                }
            }
        }
    }

    // If prefer_top but no lines ended up in top region, fall back to
    // first 10 lines regardless of position.
    if prefer_top && top_lines.is_empty() {
        let mut all = top_lines;
        all.extend(rest_lines);
        all.truncate(10);
        return all;
    }

    // Top lines first, then the rest
    let mut result = top_lines;
    result.extend(rest_lines);
    result
}

// ---------------------------------------------------------------------------
// Date extraction
// ---------------------------------------------------------------------------

/// Extract the first date found in the lines.
///
/// Recognised formats (returns normalised `YYYY-MM-DD`):
///   - `YYYY-MM-DD`
///   - `YYYY/MM/DD`
///   - `YYYYMMDD` (standalone 8-digit number starting with 19 or 20)
///   - `YYYY年MM月DD日`
fn extract_date(lines: &[String]) -> Option<String> {
    // Regex-free approach for simplicity (no regex crate dependency)
    for line in lines {
        // Try YYYY-MM-DD or YYYY/MM/DD
        if let Some(d) = find_date_sep(line, '-') {
            return Some(d);
        }
        if let Some(d) = find_date_sep(line, '/') {
            return Some(d);
        }
        // Try YYYY年MM月DD日
        if let Some(d) = find_date_kanji(line) {
            return Some(d);
        }
        // Try YYYYMMDD
        if let Some(d) = find_date_compact(line) {
            return Some(d);
        }
    }
    None
}

/// Find `YYYY{sep}MM{sep}DD` in `text`.
fn find_date_sep(text: &str, sep: char) -> Option<String> {
    let chars: Vec<char> = text.chars().collect();
    // Need at least 10 characters: YYYY{sep}MM{sep}DD
    if chars.len() < 10 {
        return None;
    }
    for i in 0..=chars.len().saturating_sub(10) {
        if chars[i + 4] == sep && chars[i + 7] == sep {
            let yyyy: String = chars[i..i + 4].iter().collect();
            let mm: String = chars[i + 5..i + 7].iter().collect();
            let dd: String = chars[i + 8..i + 10].iter().collect();

            if let (Ok(y), Ok(m), Ok(d)) = (
                yyyy.parse::<u32>(),
                mm.parse::<u32>(),
                dd.parse::<u32>(),
            ) {
                if (1900..=2099).contains(&y) && (1..=12).contains(&m) && (1..=31).contains(&d) {
                    return Some(format!("{:04}-{:02}-{:02}", y, m, d));
                }
            }
        }
    }
    None
}

/// Find `YYYY年MM月DD日` in `text`.
fn find_date_kanji(text: &str) -> Option<String> {
    let chars: Vec<char> = text.chars().collect();
    // Minimum: YYYY年M月D日 = 8 chars
    if chars.len() < 8 {
        return None;
    }
    for i in 0..chars.len() {
        // Look for a 4-digit year followed by 年
        if i + 4 >= chars.len() {
            break;
        }
        let yyyy: String = chars[i..i + 4].iter().collect();
        let y = match yyyy.parse::<u32>() {
            Ok(v) if (1900..=2099).contains(&v) => v,
            _ => continue,
        };
        if i + 4 >= chars.len() || chars[i + 4] != '年' {
            continue;
        }
        // Find 月 after 年
        let after_nen = i + 5;
        if let Some(tsuki_pos) = chars[after_nen..].iter().position(|&c| c == '月') {
            let tsuki_abs = after_nen + tsuki_pos;
            let mm_str: String = chars[after_nen..tsuki_abs].iter().collect();
            let m = match mm_str.trim().parse::<u32>() {
                Ok(v) if (1..=12).contains(&v) => v,
                _ => continue,
            };
            // Find 日 after 月
            let after_tsuki = tsuki_abs + 1;
            if let Some(nichi_pos) = chars[after_tsuki..].iter().position(|&c| c == '日') {
                let nichi_abs = after_tsuki + nichi_pos;
                let dd_str: String = chars[after_tsuki..nichi_abs].iter().collect();
                let d = match dd_str.trim().parse::<u32>() {
                    Ok(v) if (1..=31).contains(&v) => v,
                    _ => continue,
                };
                return Some(format!("{:04}-{:02}-{:02}", y, m, d));
            }
        }
    }
    None
}

/// Find standalone `YYYYMMDD` in `text`.
fn find_date_compact(text: &str) -> Option<String> {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() < 8 {
        return None;
    }
    for i in 0..=chars.len().saturating_sub(8) {
        // Must be bounded by non-digit (or start/end of string)
        if i > 0 && chars[i - 1].is_ascii_digit() {
            continue;
        }
        if i + 8 < chars.len() && chars[i + 8].is_ascii_digit() {
            continue;
        }

        let candidate: String = chars[i..i + 8].iter().collect();
        if !candidate.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }

        let y: u32 = candidate[0..4].parse().unwrap_or(0);
        let m: u32 = candidate[4..6].parse().unwrap_or(0);
        let d: u32 = candidate[6..8].parse().unwrap_or(0);

        if (1900..=2099).contains(&y) && (1..=12).contains(&m) && (1..=31).contains(&d) {
            return Some(format!("{:04}-{:02}-{:02}", y, m, d));
        }
    }
    None
}

// ---------------------------------------------------------------------------
// Document type extraction
// ---------------------------------------------------------------------------

const DOC_TYPES: &[&str] = &[
    "請求書", "領収書", "見積書", "納品書", "注文書", "契約書", "報告書",
];

/// Extract the first matching document type keyword.
fn extract_doc_type(lines: &[String]) -> Option<String> {
    for line in lines {
        for &dt in DOC_TYPES {
            if line.contains(dt) {
                return Some(dt.to_string());
            }
        }
    }
    None
}

// ---------------------------------------------------------------------------
// Counterpart name extraction
// ---------------------------------------------------------------------------

/// Extract a counterpart (company/person) name.
///
/// Priority:
///   1. Line ending with `御中` or `様` — take text before the suffix.
///   2. (fallback not implemented in MVP)
fn extract_counterpart(lines: &[String]) -> Option<String> {
    for line in lines {
        let trimmed = line.trim();
        for suffix in &["御中", "様"] {
            if trimmed.ends_with(suffix) {
                let name = trimmed.trim_end_matches(suffix).trim();
                if !name.is_empty() {
                    return Some(name.to_string());
                }
            }
        }
    }
    None
}

// ---------------------------------------------------------------------------
// Filename sanitisation
// ---------------------------------------------------------------------------

/// Sanitise a raw string into a safe filename stem.
///
/// - Removes Windows-forbidden characters: `\ / : * ? " < > |`
/// - Replaces whitespace with `_`
/// - Collapses consecutive `_` into one
/// - Trims leading/trailing `_`
/// - Truncates to `max_len` bytes (at a char boundary)
/// - Falls back to `"untitled"` if empty after sanitisation
pub fn sanitize_filename(raw: &str, max_len: usize) -> String {
    let mut buf = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => {}
            c if c.is_whitespace() => buf.push('_'),
            c => buf.push(c),
        }
    }

    // Collapse consecutive underscores
    let mut collapsed = String::with_capacity(buf.len());
    let mut prev_underscore = false;
    for ch in buf.chars() {
        if ch == '_' {
            if !prev_underscore {
                collapsed.push('_');
            }
            prev_underscore = true;
        } else {
            collapsed.push(ch);
            prev_underscore = false;
        }
    }

    let trimmed = collapsed.trim_matches('_');
    if trimmed.is_empty() {
        return "untitled".to_string();
    }

    // Truncate to max_len at a char boundary
    let truncated = truncate_at_char_boundary(trimmed, max_len);
    truncated.trim_end_matches('_').to_string()
}

/// Truncate `s` to at most `max_bytes` bytes, cutting at a char boundary.
fn truncate_at_char_boundary(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes {
        return s;
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ocr_schema::*;

    /// Helper: build an OcrDocument with the given lines (no bbox).
    fn doc_from_lines(texts: &[&str]) -> OcrDocument {
        let lines: Vec<OcrLine> = texts
            .iter()
            .map(|t| OcrLine {
                id: LineId::new(),
                text: t.to_string(),
                bbox: None,
                tokens: vec![],
                confidence: Some(0.9),
            })
            .collect();

        let block = OcrBlock {
            id: BlockId::new(),
            block_type: BlockType::Paragraph,
            bbox: None,
            content: BlockContent::Lines { lines },
            confidence: None,
        };

        let page = OcrPage {
            page_index: 0,
            width_px: 1654,
            height_px: 2339,
            dpi: 200,
            blocks: vec![block],
        };

        let mut doc = OcrDocument::new(
            SourceRef::default(),
            EngineInfo {
                name: "test".into(),
                model: None,
                requested: OcrRequestOptions::default(),
                raw_response_kept: false,
            },
        );
        doc.pages.push(page);
        doc
    }

    /// Helper: build an OcrDocument with lines that have bbox positions.
    fn doc_from_lines_with_bbox(entries: &[(&str, f32, f32)]) -> OcrDocument {
        let lines: Vec<OcrLine> = entries
            .iter()
            .map(|(text, y0, y1)| OcrLine {
                id: LineId::new(),
                text: text.to_string(),
                bbox: Some(BBox::new_unchecked(0.0, *y0, 100.0, *y1)),
                tokens: vec![],
                confidence: Some(0.9),
            })
            .collect();

        let block = OcrBlock {
            id: BlockId::new(),
            block_type: BlockType::Paragraph,
            bbox: None,
            content: BlockContent::Lines { lines },
            confidence: None,
        };

        let page = OcrPage {
            page_index: 0,
            width_px: 1654,
            height_px: 2339, // top 20% = y < 467.8
            dpi: 200,
            blocks: vec![block],
        };

        let mut doc = OcrDocument::new(
            SourceRef::default(),
            EngineInfo {
                name: "test".into(),
                model: None,
                requested: OcrRequestOptions::default(),
                raw_response_kept: false,
            },
        );
        doc.pages.push(page);
        doc
    }

    // ---- Test: date only ----

    #[test]
    fn date_only() {
        let doc = doc_from_lines(&[
            "No. 12345",
            "2024/03/15",
            "何かのテキスト",
        ]);
        let s = suggest_filename_from_ocr(&doc, &RenameOptions::default());
        assert_eq!(s.filename_stem, "2024-03-15");
        assert!(s.confidence > 0.0);
        assert!(s.reasons.iter().any(|r| r.contains("date")));
    }

    // ---- Test: date + type + counterpart ----

    #[test]
    fn full_signal() {
        let doc = doc_from_lines(&[
            "請求書",
            "2024年3月15日",
            "株式会社サンプル御中",
            "合計金額: ¥100,000",
        ]);
        let s = suggest_filename_from_ocr(&doc, &RenameOptions::default());
        assert_eq!(s.filename_stem, "2024-03-15_請求書_株式会社サンプル");
        assert!((s.confidence - 0.9).abs() < 0.01);
        assert_eq!(s.reasons.len(), 3);
    }

    // ---- Test: forbidden characters are stripped ----

    #[test]
    fn forbidden_chars_sanitized() {
        let doc = doc_from_lines(&[
            "2024/01/01",
            "請求書",
            "A<B>C:D*E?F\"G|H御中",
        ]);
        let s = suggest_filename_from_ocr(&doc, &RenameOptions::default());
        // The counterpart should have forbidden chars removed
        assert!(!s.filename_stem.contains('<'));
        assert!(!s.filename_stem.contains('>'));
        assert!(!s.filename_stem.contains(':'));
        assert!(!s.filename_stem.contains('*'));
        assert!(!s.filename_stem.contains('?'));
        assert!(!s.filename_stem.contains('"'));
        assert!(!s.filename_stem.contains('|'));
        assert!(s.filename_stem.contains("ABCDEFGH"));
    }

    // ---- Test: no bbox falls back to first N lines ----

    #[test]
    fn no_bbox_fallback() {
        // All lines lack bbox → should still detect date from first 10 lines
        let doc = doc_from_lines(&[
            "ヘッダー行",
            "2025-06-01",
            "見積書",
            "テスト商事様",
            "line 5",
            "line 6",
            "line 7",
            "line 8",
            "line 9",
            "line 10",
            "line 11 with date 2099-12-31", // outside first 10
        ]);
        let s = suggest_filename_from_ocr(&doc, &RenameOptions::default());
        assert!(s.filename_stem.contains("2025-06-01"));
        assert!(s.filename_stem.contains("見積書"));
        assert!(s.filename_stem.contains("テスト商事"));
    }

    // ---- Test: top-region priority with bbox ----

    #[test]
    fn top_region_priority() {
        // Page height 2339 → top 20% = y < 467.8
        // Put the "correct" date in the top region, a different date further down
        let doc = doc_from_lines_with_bbox(&[
            ("2024-01-01", 100.0, 130.0),   // top region
            ("請求書", 200.0, 230.0),        // top region
            ("テスト株式会社御中", 300.0, 330.0), // top region
            ("2099-12-31", 1500.0, 1530.0),  // bottom region
            ("領収書", 1600.0, 1630.0),      // bottom region
        ]);
        let s = suggest_filename_from_ocr(&doc, &RenameOptions::default());
        // Should pick the top-region date (2024-01-01), not the bottom one
        assert!(s.filename_stem.starts_with("2024-01-01"));
        assert!(s.filename_stem.contains("請求書"));
    }

    // ---- Test: compact date YYYYMMDD ----

    #[test]
    fn compact_date_yyyymmdd() {
        let doc = doc_from_lines(&["No. 20240315-001"]);
        let s = suggest_filename_from_ocr(&doc, &RenameOptions::default());
        assert_eq!(s.filename_stem, "2024-03-15");
    }

    // ---- Test: empty document ----

    #[test]
    fn empty_document() {
        let doc = OcrDocument::new(
            SourceRef::default(),
            EngineInfo {
                name: "test".into(),
                model: None,
                requested: OcrRequestOptions::default(),
                raw_response_kept: false,
            },
        );
        let s = suggest_filename_from_ocr(&doc, &RenameOptions::default());
        assert_eq!(s.filename_stem, "untitled");
        assert_eq!(s.confidence, 0.0);
    }

    // ---- Test: sanitize_filename unit tests ----

    #[test]
    fn sanitize_strips_forbidden() {
        assert_eq!(sanitize_filename("a\\b/c:d*e", 80), "abcde");
    }

    #[test]
    fn sanitize_collapses_whitespace() {
        assert_eq!(sanitize_filename("hello   world", 80), "hello_world");
    }

    #[test]
    fn sanitize_truncates() {
        assert_eq!(sanitize_filename("abcdefghij", 5), "abcde");
    }

    #[test]
    fn sanitize_truncates_at_char_boundary() {
        // "あ" is 3 bytes UTF-8.  max_len=4 should keep only the first "あ".
        assert_eq!(sanitize_filename("ああ", 4), "あ");
    }

    #[test]
    fn sanitize_empty_becomes_untitled() {
        assert_eq!(sanitize_filename(":::***", 80), "untitled");
    }

    // ---- Test: kanji date ----

    #[test]
    fn kanji_date_format() {
        let doc = doc_from_lines(&["令和6年 2024年3月15日 発行"]);
        let s = suggest_filename_from_ocr(&doc, &RenameOptions::default());
        assert!(s.filename_stem.contains("2024-03-15"));
    }

    // ---- Test: 様 suffix ----

    #[test]
    fn counterpart_with_sama() {
        let doc = doc_from_lines(&["山田太郎様"]);
        let s = suggest_filename_from_ocr(&doc, &RenameOptions::default());
        assert!(s.filename_stem.contains("山田太郎"));
    }

    // ---- Test: deterministic output ----

    #[test]
    fn deterministic_output_for_same_input() {
        let make_doc = || {
            doc_from_lines(&[
                "2024-06-01",
                "請求書",
                "テスト商事御中",
            ])
        };
        let opts = RenameOptions::default();
        let a = suggest_filename_from_ocr(&make_doc(), &opts);
        let b = suggest_filename_from_ocr(&make_doc(), &opts);
        assert_eq!(a.filename_stem, b.filename_stem);
        assert_eq!(a.confidence, b.confidence);
        assert_eq!(a.reasons, b.reasons);
    }

    // ---- Test: safe fallback for empty/noise input ----

    #[test]
    fn empty_or_noise_input_returns_safe_fallback() {
        // Completely empty document (no pages)
        let empty = OcrDocument::new(
            SourceRef::default(),
            EngineInfo {
                name: "test".into(),
                model: None,
                requested: OcrRequestOptions::default(),
                raw_response_kept: false,
            },
        );
        let s = suggest_filename_from_ocr(&empty, &RenameOptions::default());
        assert!(!s.filename_stem.is_empty(), "stem must not be empty");
        assert!(s.confidence <= 0.2, "confidence should be low: {}", s.confidence);

        // Document with empty-string lines (noise)
        let noise = doc_from_lines(&["", "   ", ""]);
        let s2 = suggest_filename_from_ocr(&noise, &RenameOptions::default());
        assert!(!s2.filename_stem.is_empty(), "stem must not be empty for noise input");
        assert!(s2.confidence <= 0.2, "confidence should be low for noise: {}", s2.confidence);
    }
}
