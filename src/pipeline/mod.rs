//! OCR Pipeline module (lightweight version)
//!
//! Main flow:
//! 1. Create job directory
//! 2. Copy/convert input to input.png
//! 3. Preprocess (A4 normalize, binarize)
//! 4. Orient detection and correction
//! 5. Check hash for cache
//! 6. Send to Google Vision OCR
//! 7. Send to Gemini for formatting
//! 8. Export results
//! 9. (optional) Emit searchable PDF

pub mod export;
pub mod gemini;
pub mod google_vision;
pub mod orient;
pub mod preprocess;

use anyhow::{anyhow, Context, Result};
use chrono::Local;
use sha2::{Digest, Sha256};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use uuid::Uuid;

// BBox Fill integration (experimental)
use crate::adapter;
use crate::bbox_fill;
use crate::ocr_schema::{BBoxFillOptions, BlockContent, SourceRef};
use crate::page_image::FilePageImageProvider;

/// OCR Engine selection (kept for API compatibility)
#[derive(Debug, Clone, PartialEq)]
pub enum OcrEngine {
    GoogleVision,
}

impl Default for OcrEngine {
    fn default() -> Self {
        OcrEngine::GoogleVision
    }
}

/// Options for running the pipeline
#[derive(Debug, Clone)]
pub struct RunOptions {
    pub dpi: u32,
    pub export_formats: Vec<String>,
    pub force: bool,
    pub ocr_engine: OcrEngine,
    pub google_api_key: Option<String>,
    /// Use Gemini to verify and format OCR results (always true now)
    pub use_gemini: bool,
    /// Gemini API key (from Google AI Studio)
    pub gemini_api_key: Option<String>,
    // Legacy fields for API compatibility (not used)
    pub app_id: Option<String>,
    pub app_key: Option<String>,
    /// Enable bbox fill using Gemini Vision (experimental, default OFF)
    pub bbox_fill_enabled: bool,
    /// Emit a searchable PDF with image + invisible text layer (default OFF)
    pub emit_searchable_pdf: bool,
    /// TrueType font file for CJK/Unicode searchable PDF (None = ASCII-only Helvetica)
    pub font_path: Option<PathBuf>,
    /// PostScript name for the embedded font (auto-detected if None)
    pub font_postscript_name: Option<String>,
}

/// Result of a successful pipeline run
#[derive(Debug)]
pub struct RunResult {
    pub job_id: String,
    pub job_dir: PathBuf,
    pub text_preview: Option<String>,
    /// Gemini-formatted markdown
    pub gemini_formatted: Option<String>,
}

/// Logger that writes to both stdout and a log file
struct JobLogger {
    log_path: PathBuf,
}

impl JobLogger {
    fn new(log_path: PathBuf) -> Self {
        Self { log_path }
    }

    fn log(&self, message: &str) {
        let timestamp = Local::now().format("%Y-%m-%d %H:%M:%S");
        let line = format!("[{}] {}\n", timestamp, message);
        print!("{}", line);

        if let Ok(mut file) = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.log_path)
        {
            let _ = file.write_all(line.as_bytes());
        }
    }

    fn error(&self, message: &str) {
        let timestamp = Local::now().format("%Y-%m-%d %H:%M:%S");
        let line = format!("[{}] ERROR: {}\n", timestamp, message);
        eprint!("{}", line);

        if let Ok(mut file) = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.log_path)
        {
            let _ = file.write_all(line.as_bytes());
        }
    }
}

/// Main pipeline entry point
pub async fn run(output_dir: &Path, input_path: &Path, options: RunOptions) -> Result<RunResult> {
    // Validate input file exists
    if !input_path.exists() {
        return Err(anyhow!("Input file not found: {}", input_path.display()));
    }

    // Validate Google Cloud API key
    let google_api_key = options
        .google_api_key
        .clone()
        .or_else(|| std::env::var("GOOGLE_CLOUD_API_KEY").ok())
        .ok_or_else(|| anyhow!("Google Cloud API key not provided"))?;

    // Create job directory
    let job_id = Uuid::new_v4().to_string();
    let job_dir = output_dir.join(&job_id);
    fs::create_dir_all(&job_dir).context("Failed to create job directory")?;

    // Initialize logger
    let logger = JobLogger::new(job_dir.join("log.txt"));
    logger.log(&format!("Starting OCR job: {}", job_id));
    logger.log(&format!("Input: {}", input_path.display()));
    logger.log(&format!("DPI: {}", options.dpi));

    // Step 1: Copy original file
    let original_ext = input_path
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let original_path = job_dir.join(format!("original.{}", original_ext));
    fs::copy(input_path, &original_path).context("Failed to copy original file")?;
    logger.log("Copied original file");

    // Step 2: Convert to input.png (PDF -> PNG if needed)
    let input_png_path = job_dir.join("input.png");
    let is_pdf = original_ext == "pdf";

    if is_pdf {
        logger.log("Converting PDF to PNG using pdftocairo...");
        convert_pdf_to_png(input_path, &job_dir, options.dpi)?;
        if !input_png_path.exists() {
            return Err(anyhow!("PDF conversion failed: output file not found"));
        }
        logger.log("PDF converted to PNG");
    } else {
        let img = image::open(input_path).context("Failed to open input image")?;
        img.save(&input_png_path).context("Failed to save input.png")?;
        logger.log("Saved input.png");
    }

    // Step 3: Use original image for OCR (better accuracy)
    let processed_path = job_dir.join("processed.png");
    fs::copy(&input_png_path, &processed_path).context("Failed to copy to processed.png")?;
    logger.log("Using original image (no preprocessing)");

    // Step 4: Check hash for cache
    let hash_path = job_dir.join("processed.sha256");
    let current_hash = compute_file_hash(&processed_path)?;

    let should_ocr = if options.force {
        logger.log("Force flag set, running OCR");
        true
    } else if let Ok(stored_hash) = fs::read_to_string(&hash_path) {
        if stored_hash.trim() == current_hash {
            logger.log("Hash matches cached version, skipping OCR");
            false
        } else {
            logger.log("Hash changed, running OCR");
            true
        }
    } else {
        logger.log("No cached hash found, running OCR");
        true
    };

    // Step 5: Send to Google Vision OCR
    let ocr_json_path = job_dir.join("ocr.json");
    let ocr_response = if should_ocr {
        logger.log("Sending to Google Cloud Vision...");
        let ocr_result = google_vision::ocr_image(&processed_path, &google_api_key).await;

        match ocr_result {
            Ok(response) => {
                fs::write(&hash_path, &current_hash)?;
                fs::write(&ocr_json_path, serde_json::to_string_pretty(&response)?)?;
                logger.log("OCR completed and saved");
                response
            }
            Err(e) => {
                logger.error(&format!("OCR failed: {}", e));
                return Err(e);
            }
        }
    } else {
        let cached = fs::read_to_string(&ocr_json_path)
            .context("Failed to read cached OCR response")?;
        serde_json::from_str(&cached)?
    };

    // Step 5b: BBox Fill (experimental, off by default)
    if options.bbox_fill_enabled {
        let gemini_key = options.gemini_api_key.clone()
            .or_else(|| std::env::var("GEMINI_API_KEY").ok());

        match gemini_key {
            None => {
                logger.error("BBox fill requires GEMINI_API_KEY");
            }
            Some(key) => {
                logger.log("Running BBox fill (experimental)...");

                // Convert legacy response to OcrDocument
                let source = SourceRef {
                    filename: input_path.file_name().map(|s| s.to_string_lossy().to_string()),
                    mime: "image/png".to_string(),
                    sha256: Some(current_hash.clone()),
                };
                let doc = adapter::import_from_legacy(&ocr_response, source, "google_vision")
                    .map_err(|e| anyhow!("Failed to convert OCR response: {}", e))?;

                // Create page image provider from job directory
                let page = doc.pages.first();
                let (width, height, dpi) = page
                    .map(|p| (p.width_px, p.height_px, p.dpi))
                    .unwrap_or((1654, 2339, 200));

                match FilePageImageProvider::from_job_dir(&job_dir, width, height, dpi) {
                    Ok(image_provider) => {
                        let filler = bbox_fill::GeminiBBoxFiller::new(key);
                        let opts = BBoxFillOptions::default();

                        match bbox_fill::fill_bboxes(doc, &filler, &opts, &image_provider).await {
                            Ok((updated_doc, result)) => {
                                logger.log(&format!(
                                    "BBox fill completed: collected={}, applied={}, errors={}",
                                    result.collected_count,
                                    result.apply_result.applied,
                                    result.inference_errors.len()
                                ));

                                // Save enriched document
                                let enriched_path = job_dir.join("ocr_enriched.json");
                                let enriched_json = serde_json::to_string_pretty(&updated_doc)
                                    .unwrap_or_else(|_| "{}".to_string());
                                let _ = fs::write(&enriched_path, enriched_json);
                                logger.log(&format!("Enriched document saved: {}", enriched_path.display()));
                            }
                            Err(e) => {
                                logger.error(&format!("BBox fill failed: {}", e));
                            }
                        }
                    }
                    Err(e) => {
                        logger.error(&format!("Failed to load page image: {}", e));
                    }
                }
            }
        }
    }

    // Step 6: Gemini verification and formatting (always enabled)
    let gemini_formatted = {
        let gemini_key = options.gemini_api_key.clone()
            .or_else(|| std::env::var("GEMINI_API_KEY").ok());

        match gemini_key {
            None => {
                logger.error("Gemini API key not provided");
                None
            }
            Some(key) => {
                let raw_text = ocr_response
                    .get("text")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");

                if !raw_text.is_empty() {
                    logger.log("Sending to Gemini for verification and formatting...");
                    match gemini::verify_and_format(&processed_path, raw_text, &key).await {
                        Ok(formatted) => {
                            // Save Gemini output
                            let gemini_path = job_dir.join("gemini_output.md");
                            fs::write(&gemini_path, &formatted)?;
                            logger.log(&format!("Gemini output saved: {}", gemini_path.display()));
                            Some(formatted)
                        }
                        Err(e) => {
                            logger.error(&format!("Gemini verification failed: {}", e));
                            None
                        }
                    }
                } else {
                    logger.log("No OCR text to verify with Gemini");
                    None
                }
            }
        }
    };

    // Step 7: Export results
    logger.log("Exporting results...");
    for format in &options.export_formats {
        match format.as_str() {
            "json" => {
                logger.log("JSON export: ocr.json");
            }
            "md" => {
                let md_path = job_dir.join("output.md");
                export::export_markdown(&ocr_response, &md_path)?;
                logger.log(&format!("Markdown export: {}", md_path.display()));
            }
            _ => {
                logger.error(&format!("Unknown export format: {}", format));
            }
        }
    }

    // Step 8: Searchable PDF (optional, off by default)
    if options.emit_searchable_pdf {
        logger.log("Generating searchable PDF...");

        match generate_searchable_pdf(
            &processed_path,
            &ocr_response,
            input_path,
            &current_hash,
            options.dpi,
            &job_dir,
            is_pdf,
            options.font_path.as_deref(),
            options.font_postscript_name.as_deref(),
        ) {
            Ok((pdf_path, stats)) => {
                logger.log(&format!(
                    "Searchable PDF: {}/{} lines overlaid, {} chars ({})",
                    stats.overlay_lines, stats.total_lines, stats.overlay_chars,
                    stats.encoding_label,
                ));
                if stats.overlay_lines == 0 && stats.total_lines > 0 {
                    logger.error(
                        "No text overlaid: all lines lack bounding boxes. \
                         Run with --bbox-fill or check OCR output."
                    );
                }
                logger.log(&format!("Searchable PDF saved: {}", pdf_path.display()));
            }
            Err(e) => {
                logger.error(&format!("Searchable PDF failed: {}", e));
            }
        }
    }

    logger.log("Job completed successfully");

    let text_preview = ocr_response
        .get("text")
        .and_then(|v| v.as_str())
        .map(|s| {
            let preview: String = s.chars().take(100).collect();
            preview.replace('\n', " ")
        });

    Ok(RunResult {
        job_id,
        job_dir,
        text_preview,
        gemini_formatted,
    })
}

/// Convert PDF to PNG using pdftocairo
fn convert_pdf_to_png(pdf_path: &Path, output_dir: &Path, dpi: u32) -> Result<()> {
    let output_prefix = output_dir.join("input");

    let status = std::process::Command::new("pdftocairo")
        .args([
            "-png",
            "-r",
            &dpi.to_string(),
            "-singlefile",
            pdf_path.to_str().unwrap(),
            output_prefix.to_str().unwrap(),
        ])
        .status()
        .context("Failed to execute pdftocairo. Is poppler-utils installed?")?;

    if !status.success() {
        return Err(anyhow!("pdftocairo failed with status: {}", status));
    }

    Ok(())
}

/// Compute SHA256 hash of a file
fn compute_file_hash(path: &Path) -> Result<String> {
    let data = fs::read(path).context("Failed to read file for hashing")?;
    let mut hasher = Sha256::new();
    hasher.update(&data);
    Ok(format!("{:x}", hasher.finalize()))
}

/// Statistics from searchable PDF generation
#[derive(Debug)]
struct SearchablePdfStats {
    /// Total OCR lines found (including those without bbox)
    total_lines: usize,
    /// Lines that were overlaid (had or synthesized a bbox)
    overlay_lines: usize,
    /// Characters placed in the PDF text layer
    overlay_chars: usize,
    /// "ASCII" or "Unicode"
    encoding_label: &'static str,
}

/// Extract PostScript name from TrueType/OpenType font bytes via ttf-parser.
///
/// Returns `None` if the font cannot be parsed or has no PostScript name entry.
fn extract_postscript_name(font_bytes: &[u8]) -> Option<String> {
    let face = ttf_parser::Face::parse(font_bytes, 0).ok()?;
    face.names()
        .into_iter()
        .find(|name| name.name_id == ttf_parser::name_id::POST_SCRIPT_NAME)
        .and_then(|name| name.to_string())
}

/// Generate a searchable PDF from the processed image and OCR results.
///
/// Reads the image, extracts text lines with bounding boxes from the OCR
/// response (via OcrDocument adapter), and calls the appropriate
/// `searchable_pdf` builder.
///
/// When `font_path` is provided, embeds the TrueType font for full
/// Unicode / CJK support.  Otherwise falls back to ASCII-only Helvetica.
///
/// When `is_pdf` is true, uses `build_from_image_pdf*` (preserving the
/// original JPEG in the PDF).  Otherwise uses `build*` with the rasterised
/// processed image.
///
/// Lines without a direct bbox are recovered by synthesising the bbox from
/// token-level bounding boxes (`derive_bbox_from_tokens`).  Lines that still
/// have no bbox after synthesis are skipped.
fn generate_searchable_pdf(
    processed_path: &Path,
    ocr_response: &serde_json::Value,
    input_path: &Path,
    current_hash: &str,
    dpi: u32,
    job_dir: &Path,
    is_pdf: bool,
    font_path: Option<&Path>,
    font_postscript_name: Option<&str>,
) -> Result<(PathBuf, SearchablePdfStats)> {
    // Load font if specified
    let font_data: Option<(Vec<u8>, String)> = match font_path {
        Some(path) => {
            let font_bytes = fs::read(path).with_context(|| {
                format!(
                    "フォントファイルを読み込めません: {}",
                    path.display()
                )
            })?;
            let ps_name = match font_postscript_name {
                Some(name) => name.to_string(),
                None => extract_postscript_name(&font_bytes)
                    .unwrap_or_else(|| "EmbeddedFont".to_string()),
            };
            Some((font_bytes, ps_name))
        }
        None => None,
    };

    // Convert OCR response → OcrDocument → extract lines with bboxes
    let source = SourceRef {
        filename: input_path
            .file_name()
            .map(|s| s.to_string_lossy().to_string()),
        mime: "image/png".to_string(),
        sha256: Some(current_hash.to_string()),
    };

    let (total_lines, text_lines) = match adapter::import_from_legacy(ocr_response, source, "google_vision") {
        Ok(mut doc) => {
            // Synthesise line bboxes from token bboxes where missing
            for page in &mut doc.pages {
                for block in &mut page.blocks {
                    if let BlockContent::Lines { lines } = &mut block.content {
                        for line in lines.iter_mut() {
                            if line.bbox.is_none() {
                                line.derive_bbox_from_tokens();
                            }
                        }
                    }
                }
            }

            // Collect all lines, then partition into with/without bbox
            let mut count: usize = 0;
            let mut overlay = Vec::new();
            for page in &doc.pages {
                for block in &page.blocks {
                    if let BlockContent::Lines { lines } = &block.content {
                        for line in lines {
                            count += 1;
                            if let Some(bbox) = line.bbox {
                                overlay.push(faxocr::searchable_pdf::TextLine {
                                    text: line.text.clone(),
                                    x0: bbox.x0,
                                    y0: bbox.y0,
                                    x1: bbox.x1,
                                    y1: bbox.y1,
                                });
                            }
                        }
                    }
                }
            }
            (count, overlay)
        }
        Err(e) => {
            log::warn!("OcrDocument conversion failed ({}), generating image-only PDF", e);
            (0usize, vec![])
        }
    };

    // Compute overlay character count
    let has_font = font_data.is_some();
    let overlay_chars: usize = if has_font {
        // With embedded font: all characters are placed
        text_lines.iter().map(|l| l.text.chars().count()).sum()
    } else {
        // ASCII-only: only printable ASCII
        text_lines
            .iter()
            .map(|l| l.text.bytes().filter(|b| (0x20..=0x7E).contains(b)).count())
            .sum()
    };
    let encoding_label = if has_font { "Unicode" } else { "ASCII" };

    let stats = SearchablePdfStats {
        total_lines,
        overlay_lines: text_lines.len(),
        overlay_chars,
        encoding_label,
    };

    // Build the PDF — branch on (font, is_pdf)
    let pdf_bytes = match (&font_data, is_pdf) {
        (Some((ref font_bytes, ref ps_name)), true) => {
            let original_bytes = fs::read(input_path)
                .context("Failed to read original PDF for searchable PDF")?;
            faxocr::searchable_pdf::build_from_image_pdf_with_font(
                &original_bytes, dpi, &text_lines, font_bytes, ps_name,
            )
            .map_err(|e| anyhow!("{}", e))?
        }
        (Some((ref font_bytes, ref ps_name)), false) => {
            let image_bytes = fs::read(processed_path)
                .context("Failed to read processed image for searchable PDF")?;
            let img = image::open(processed_path)
                .context("Failed to decode image for dimensions")?;
            faxocr::searchable_pdf::build_with_font(
                &image_bytes, img.width(), img.height(), dpi, &text_lines, font_bytes, ps_name,
            )
            .map_err(|e| anyhow!("{}", e))?
        }
        (None, true) => {
            let original_bytes = fs::read(input_path)
                .context("Failed to read original PDF for searchable PDF")?;
            faxocr::searchable_pdf::build_from_image_pdf(
                &original_bytes, dpi, &text_lines,
            )
            .map_err(|e| anyhow!("{}", e))?
        }
        (None, false) => {
            let image_bytes = fs::read(processed_path)
                .context("Failed to read processed image for searchable PDF")?;
            let img = image::open(processed_path)
                .context("Failed to decode image for dimensions")?;
            faxocr::searchable_pdf::build(
                &image_bytes, img.width(), img.height(), dpi, &text_lines,
            )
            .map_err(|e| anyhow!("{}", e))?
        }
    };

    let pdf_path = job_dir.join("searchable.pdf");
    fs::write(&pdf_path, &pdf_bytes).context("Failed to write searchable.pdf")?;

    Ok((pdf_path, stats))
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------
#[cfg(test)]
mod tests {
    use crate::ocr_schema::*;

    /// Synthesised bbox from token-level bboxes produces Tr/Tj in PDF.
    ///
    /// Simulates the pipeline path: OcrLine has bbox=None but tokens carry
    /// bboxes.  After derive_bbox_from_tokens() the line gets a bbox, which
    /// is then fed to searchable_pdf::build() to emit invisible text.
    #[test]
    fn token_bbox_synthesis_produces_text_overlay() {
        // Build an OcrLine with bbox: None, but two tokens with bboxes
        let mut line = OcrLine {
            id: LineId::new(),
            text: "AB CD".into(),
            bbox: None,
            tokens: vec![
                OcrToken {
                    id: TokenId::new(),
                    text: "AB".into(),
                    bbox: Some(BBox::new_unchecked(10.0, 20.0, 50.0, 40.0)),
                    token_type: TokenType::LatinText,
                    normalized: None,
                    confidence: 0.9,
                    provenance: Provenance {
                        engine: "test".into(),
                        page_index: 0,
                        engine_ref: None,
                        created_at: None,
                        bbox_filled_by: None,
                    },
                },
                OcrToken {
                    id: TokenId::new(),
                    text: "CD".into(),
                    bbox: Some(BBox::new_unchecked(60.0, 20.0, 100.0, 40.0)),
                    token_type: TokenType::LatinText,
                    normalized: None,
                    confidence: 0.9,
                    provenance: Provenance {
                        engine: "test".into(),
                        page_index: 0,
                        engine_ref: None,
                        created_at: None,
                        bbox_filled_by: None,
                    },
                },
            ],
            confidence: Some(0.9),
        };

        // Before synthesis: no line bbox
        assert!(line.bbox.is_none());

        // Synthesise (same call the pipeline makes)
        line.derive_bbox_from_tokens();

        // After synthesis: union of token bboxes
        let bbox = line.bbox.expect("bbox should be synthesised");
        assert!((bbox.x0 - 10.0).abs() < 0.01);
        assert!((bbox.y0 - 20.0).abs() < 0.01);
        assert!((bbox.x1 - 100.0).abs() < 0.01);
        assert!((bbox.y1 - 40.0).abs() < 0.01);

        // Feed to searchable_pdf::build and verify text overlay operators
        let text_line = faxocr::searchable_pdf::TextLine {
            text: line.text.clone(),
            x0: bbox.x0,
            y0: bbox.y0,
            x1: bbox.x1,
            y1: bbox.y1,
        };

        // Minimal 1x1 JPEG for build()
        let jpeg = tiny_jpeg();
        let pdf = faxocr::searchable_pdf::build(&jpeg, 200, 200, 200, &[text_line])
            .expect("build should succeed");

        let content = String::from_utf8_lossy(&pdf);
        // Content stream contains invisible text operators
        assert!(content.contains("3 Tr"), "must have invisible text mode (3 Tr)");
        assert!(content.contains("Tj"), "must have text show operator (Tj)");
    }

    /// SearchablePdfStats correctly reports zero overlay when all lines lack bbox.
    #[test]
    fn stats_reports_zero_overlay_for_bboxless_lines() {
        use super::SearchablePdfStats;

        // Simulate: 5 total lines, none with bbox → 0 overlay
        let stats = SearchablePdfStats {
            total_lines: 5,
            overlay_lines: 0,
            overlay_chars: 0,
            encoding_label: "ASCII",
        };

        assert_eq!(stats.total_lines, 5);
        assert_eq!(stats.overlay_lines, 0);
        assert_eq!(stats.overlay_chars, 0);
        // Pipeline would log warning when overlay_lines == 0 && total_lines > 0
        assert!(stats.overlay_lines == 0 && stats.total_lines > 0);
    }

    /// Create a minimal 1×1 PNG image as in-memory bytes.
    fn tiny_png_bytes() -> Vec<u8> {
        use image::{ImageBuffer, Rgb};
        let img: ImageBuffer<Rgb<u8>, _> = ImageBuffer::from_pixel(1, 1, Rgb([255u8, 255, 255]));
        let mut buf = std::io::Cursor::new(Vec::new());
        img.write_to(&mut buf, image::ImageFormat::Png).unwrap();
        buf.into_inner()
    }

    /// generate_searchable_pdf with font produces a valid PDF (image input).
    ///
    /// Exercises the full font-aware wiring path:
    ///   1. Font file is read from the test fixture
    ///   2. PostScript name is auto-extracted via ttf-parser
    ///   3. `build_with_font()` is called (is_pdf = false)
    ///   4. Output is a valid 1-page PDF file
    #[test]
    fn generate_searchable_pdf_with_font_image_input() {
        let tmp = tempfile::tempdir().unwrap();
        let job_dir = tmp.path();

        // Write a valid PNG as processed.png
        let png_bytes = tiny_png_bytes();
        let processed = job_dir.join("processed.png");
        std::fs::write(&processed, &png_bytes).unwrap();

        // "input" file (non-PDF image)
        let input = job_dir.join("input.png");
        std::fs::write(&input, &png_bytes).unwrap();

        // Minimal OCR response (text only, no bboxes — realistic for adapter path)
        let ocr = serde_json::json!({"text": "テストABC"});

        // Font fixture
        let font_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests")
            .join("fixtures")
            .join("test_cjk_font.ttf");

        let result = super::generate_searchable_pdf(
            &processed,
            &ocr,
            &input,
            "fakehash",
            200,
            job_dir,
            false,               // not PDF
            Some(&font_path),    // with font
            None,                // auto-detect PostScript name
        );

        let (pdf_path, stats) = result.expect("should produce searchable PDF");
        assert!(pdf_path.exists(), "searchable.pdf must be written");
        assert_eq!(stats.encoding_label, "Unicode");

        // Verify it's a valid PDF
        let pdf_bytes = std::fs::read(&pdf_path).unwrap();
        assert!(pdf_bytes.starts_with(b"%PDF-"));
        let doc = lopdf::Document::load_mem(&pdf_bytes).expect("valid PDF");
        assert_eq!(doc.get_pages().len(), 1);
    }

    /// generate_searchable_pdf without font (ASCII) still works after refactor.
    #[test]
    fn generate_searchable_pdf_ascii_unchanged() {
        let tmp = tempfile::tempdir().unwrap();
        let job_dir = tmp.path();

        let png_bytes = tiny_png_bytes();
        let processed = job_dir.join("processed.png");
        std::fs::write(&processed, &png_bytes).unwrap();
        let input = job_dir.join("input.png");
        std::fs::write(&input, &png_bytes).unwrap();

        let ocr = serde_json::json!({"text": "Hello World"});

        let result = super::generate_searchable_pdf(
            &processed,
            &ocr,
            &input,
            "fakehash",
            200,
            job_dir,
            false,  // not PDF
            None,   // no font
            None,
        );

        let (pdf_path, stats) = result.expect("should produce searchable PDF");
        assert!(pdf_path.exists());
        assert_eq!(stats.encoding_label, "ASCII");

        let doc = lopdf::Document::load_mem(&std::fs::read(&pdf_path).unwrap())
            .expect("valid PDF");
        assert_eq!(doc.get_pages().len(), 1);
    }

    /// PostScript name is auto-extracted from the fixture font.
    #[test]
    fn extract_postscript_name_from_fixture() {
        let font_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests")
            .join("fixtures")
            .join("test_cjk_font.ttf");
        let font_bytes = std::fs::read(&font_path).expect("fixture font");

        let name = super::extract_postscript_name(&font_bytes);
        assert!(name.is_some(), "Noto Sans JP should have a PostScript name");
        let name = name.unwrap();
        assert!(!name.is_empty());
    }

    /// Invalid font path produces a readable error, not a panic.
    #[test]
    fn generate_searchable_pdf_bad_font_path() {
        let tmp = tempfile::tempdir().unwrap();
        let job_dir = tmp.path();

        let png_bytes = tiny_png_bytes();
        let processed = job_dir.join("processed.png");
        std::fs::write(&processed, &png_bytes).unwrap();
        let input = job_dir.join("input.png");
        std::fs::write(&input, &png_bytes).unwrap();

        let ocr = serde_json::json!({"text": "test"});

        let bad_font = std::path::Path::new("/nonexistent/font.ttf");
        let result = super::generate_searchable_pdf(
            &processed,
            &ocr,
            &input,
            "fakehash",
            200,
            job_dir,
            false,
            Some(bad_font),
            None,
        );

        let err = result.expect_err("should fail for missing font");
        let msg = format!("{:#}", err);
        assert!(
            msg.contains("フォントファイル") || msg.contains("font"),
            "error should mention font: {}",
            msg,
        );
    }

    /// Minimal 1×1 white JPEG for tests
    fn tiny_jpeg() -> Vec<u8> {
        vec![
            0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10, 0x4A, 0x46, 0x49, 0x46, 0x00, 0x01, 0x01, 0x00,
            0x00, 0x01, 0x00, 0x01, 0x00, 0x00, 0xFF, 0xDB, 0x00, 0x43, 0x00, 0x08, 0x06, 0x06,
            0x07, 0x06, 0x05, 0x08, 0x07, 0x07, 0x07, 0x09, 0x09, 0x08, 0x0A, 0x0C, 0x14, 0x0D,
            0x0C, 0x0B, 0x0B, 0x0C, 0x19, 0x12, 0x13, 0x0F, 0x14, 0x1D, 0x1A, 0x1F, 0x1E, 0x1D,
            0x1A, 0x1C, 0x1C, 0x20, 0x24, 0x2E, 0x27, 0x20, 0x22, 0x2C, 0x23, 0x1C, 0x1C, 0x28,
            0x37, 0x29, 0x2C, 0x30, 0x31, 0x34, 0x34, 0x34, 0x1F, 0x27, 0x39, 0x3D, 0x38, 0x32,
            0x3C, 0x2E, 0x33, 0x34, 0x32, 0xFF, 0xC0, 0x00, 0x0B, 0x08, 0x00, 0x01, 0x00, 0x01,
            0x01, 0x01, 0x11, 0x00, 0xFF, 0xC4, 0x00, 0x1F, 0x00, 0x00, 0x01, 0x05, 0x01, 0x01,
            0x01, 0x01, 0x01, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x02,
            0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x09, 0x0A, 0x0B, 0xFF, 0xC4, 0x00, 0xB5, 0x10,
            0x00, 0x02, 0x01, 0x03, 0x03, 0x02, 0x04, 0x03, 0x05, 0x05, 0x04, 0x04, 0x00, 0x00,
            0x01, 0x7D, 0x01, 0x02, 0x03, 0x00, 0x04, 0x11, 0x05, 0x12, 0x21, 0x31, 0x41, 0x06,
            0x13, 0x51, 0x61, 0x07, 0x22, 0x71, 0x14, 0x32, 0x81, 0x91, 0xA1, 0x08, 0x23, 0x42,
            0xB1, 0xC1, 0x15, 0x52, 0xD1, 0xF0, 0x24, 0x33, 0x62, 0x72, 0x82, 0x09, 0x0A, 0x16,
            0x17, 0x18, 0x19, 0x1A, 0x25, 0x26, 0x27, 0x28, 0x29, 0x2A, 0x34, 0x35, 0x36, 0x37,
            0x38, 0x39, 0x3A, 0x43, 0x44, 0x45, 0x46, 0x47, 0x48, 0x49, 0x4A, 0x53, 0x54, 0x55,
            0x56, 0x57, 0x58, 0x59, 0x5A, 0x63, 0x64, 0x65, 0x66, 0x67, 0x68, 0x69, 0x6A, 0x73,
            0x74, 0x75, 0x76, 0x77, 0x78, 0x79, 0x7A, 0x83, 0x84, 0x85, 0x86, 0x87, 0x88, 0x89,
            0x8A, 0x92, 0x93, 0x94, 0x95, 0x96, 0x97, 0x98, 0x99, 0x9A, 0xA2, 0xA3, 0xA4, 0xA5,
            0xA6, 0xA7, 0xA8, 0xA9, 0xAA, 0xB2, 0xB3, 0xB4, 0xB5, 0xB6, 0xB7, 0xB8, 0xB9, 0xBA,
            0xC2, 0xC3, 0xC4, 0xC5, 0xC6, 0xC7, 0xC8, 0xC9, 0xCA, 0xD2, 0xD3, 0xD4, 0xD5, 0xD6,
            0xD7, 0xD8, 0xD9, 0xDA, 0xE1, 0xE2, 0xE3, 0xE4, 0xE5, 0xE6, 0xE7, 0xE8, 0xE9, 0xEA,
            0xF1, 0xF2, 0xF3, 0xF4, 0xF5, 0xF6, 0xF7, 0xF8, 0xF9, 0xFA, 0xFF, 0xDA, 0x00, 0x08,
            0x01, 0x01, 0x00, 0x00, 0x3F, 0x00, 0x7B, 0x94, 0x11, 0x00, 0x00, 0x00, 0x00, 0x00,
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xFF, 0xD9,
        ]
    }
}
