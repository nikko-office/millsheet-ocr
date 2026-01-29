//! GUI module for PDF/Markdown comparison view

use eframe::egui;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use crate::pipeline;

/// Autosave file path
const AUTOSAVE_PATH: &str = "./autosave.md";

/// View mode for the editor
#[derive(PartialEq, Clone, Copy)]
enum ViewMode {
    /// Image + Result (original layout)
    ImageResult,
    /// Editor + Preview side by side (StackEdit style)
    EditorPreview,
    /// All three: Image + Editor + Preview
    ThreeColumn,
}

/// Column order for 3-column mode
#[derive(PartialEq, Clone, Copy)]
enum ColumnOrder {
    ImageEditorPreview,
    EditorImagePreview,
    EditorPreviewImage,
}

/// Extracted document information for file naming
struct DocumentInfo {
    date: Option<String>,
    doc_type: Option<String>,
    recipient: Option<String>,
}

/// Application state
pub struct FaxOcrApp {
    /// File queue for processing
    file_queue: Vec<PathBuf>,
    /// Current file index in queue
    current_file_index: usize,
    /// Current job directory
    job_dir: Option<PathBuf>,
    /// Text cursor/selection range for formatting
    cursor_range: Option<egui::text_selection::CursorRange>,
    /// Processed image texture
    image_texture: Option<egui::TextureHandle>,
    /// Image size
    image_size: Option<egui::Vec2>,
    /// Image zoom level (1.0 = 100%)
    image_zoom: f32,
    /// Gemini formatted text (editable)
    gemini_text: String,
    /// Previous text state for change detection
    prev_text: String,
    /// Undo history stack
    undo_stack: Vec<String>,
    /// Redo history stack
    redo_stack: Vec<String>,
    /// Status message
    status: String,
    /// Is OCR running?
    is_processing: Arc<Mutex<bool>>,
    /// OCR result receiver
    result_receiver: Option<std::sync::mpsc::Receiver<OcrResult>>,
    /// Google Cloud API Key
    google_api_key: String,
    /// Gemini API Key (from Google AI Studio)
    gemini_api_key: String,
    /// Show API key alert
    show_api_key_alert: bool,
    /// Dropped files pending
    dropped_files: Vec<PathBuf>,
    /// Current view mode
    view_mode: ViewMode,
    /// Column order for 3-column mode
    column_order: ColumnOrder,
}

struct OcrResult {
    message: String,
    job_dir: Option<PathBuf>,
    gemini_text: Option<String>,
    image_path: Option<PathBuf>,
}

impl Default for FaxOcrApp {
    fn default() -> Self {
        // Load saved markdown if exists
        let saved_text = std::fs::read_to_string(AUTOSAVE_PATH).unwrap_or_default();
        let status = if saved_text.is_empty() {
            "ファイルをドラッグ＆ドロップまたは選択してください".to_string()
        } else {
            "前回のデータを復元しました".to_string()
        };

        Self {
            file_queue: Vec::new(),
            current_file_index: 0,
            job_dir: None,
            cursor_range: None,
            image_texture: None,
            image_size: None,
            image_zoom: 1.0,
            gemini_text: saved_text.clone(),
            prev_text: saved_text,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            status,
            is_processing: Arc::new(Mutex::new(false)),
            result_receiver: None,
            google_api_key: "AIzaSyBBtph5q4sbTvMA6P16cv-EWvB2RHowaRk".to_string(),
            gemini_api_key: "AIzaSyDKvODrgmQIefA9Yhky4qCJxLBCQFheHaA".to_string(),
            show_api_key_alert: false,
            dropped_files: Vec::new(),
            view_mode: ViewMode::ImageResult,
            column_order: ColumnOrder::ImageEditorPreview,
        }
    }
}

/// Render markdown preview in egui
fn render_markdown_preview(ui: &mut egui::Ui, markdown: &str, width: f32) {
    ui.set_min_width(width);

    let mut in_table = false;
    let mut table_rows: Vec<Vec<String>> = Vec::new();

    for line in markdown.lines() {
        let trimmed = line.trim();

        if trimmed.is_empty() {
            // Flush table if we were in one
            if in_table && !table_rows.is_empty() {
                render_table(ui, &table_rows);
                table_rows.clear();
                in_table = false;
            }
            ui.add_space(8.0);
            continue;
        }

        // Markdown table row
        if trimmed.starts_with('|') && trimmed.ends_with('|') {
            // Skip separator row
            if trimmed.contains("---") {
                continue;
            }

            in_table = true;
            let cells: Vec<String> = trimmed[1..trimmed.len()-1]
                .split('|')
                .map(|s| s.trim().to_string())
                .collect();
            table_rows.push(cells);
            continue;
        }

        // Flush table if we hit non-table content
        if in_table && !table_rows.is_empty() {
            render_table(ui, &table_rows);
            table_rows.clear();
            in_table = false;
        }

        // Headings
        if trimmed.starts_with("### ") {
            ui.add_space(8.0);
            ui.label(egui::RichText::new(&trimmed[4..]).size(16.0).strong());
        } else if trimmed.starts_with("## ") {
            ui.add_space(10.0);
            ui.label(egui::RichText::new(&trimmed[3..]).size(20.0).strong());
        } else if trimmed.starts_with("# ") {
            ui.add_space(12.0);
            ui.label(egui::RichText::new(&trimmed[2..]).size(24.0).strong());
        } else if trimmed.starts_with("- ") {
            ui.horizontal(|ui| {
                ui.label("  •");
                ui.label(&trimmed[2..]);
            });
        } else {
            ui.label(trimmed);
        }
    }

    // Flush remaining table
    if !table_rows.is_empty() {
        render_table(ui, &table_rows);
    }
}

/// Render a table in egui
fn render_table(ui: &mut egui::Ui, rows: &[Vec<String>]) {
    if rows.is_empty() {
        return;
    }

    let num_cols = rows.iter().map(|r| r.len()).max().unwrap_or(0);

    egui::Grid::new(ui.next_auto_id())
        .striped(true)
        .min_col_width(50.0)
        .show(ui, |ui| {
            for (row_idx, row) in rows.iter().enumerate() {
                for col_idx in 0..num_cols {
                    let cell = row.get(col_idx).map(|s| s.as_str()).unwrap_or("");
                    if row_idx == 0 {
                        // Header row
                        ui.label(egui::RichText::new(cell).strong());
                    } else {
                        ui.label(cell);
                    }
                }
                ui.end_row();
            }
        });

    ui.add_space(8.0);
}

/// Convert markdown to print-optimized HTML with auto-print dialog
fn markdown_to_pdf_html(markdown: &str) -> String {
    let mut html = String::from(r#"<!DOCTYPE html>
<html>
<head>
<meta charset="UTF-8">
<title>Print</title>
<style>
@media print {
    body { margin: 0; padding: 15px; }
    table { page-break-inside: avoid; }
}
@page { margin: 10mm; }
body {
    font-family: "Yu Gothic", "Meiryo", sans-serif;
    max-width: 100%;
    margin: 0;
    padding: 15px;
    line-height: 1.3;
    font-size: 10pt;
}
table {
    border-collapse: collapse;
    margin: 10px 0;
    width: 100%;
}
td, th {
    border: 1px solid #000;
    padding: 4px 8px;
    text-align: left;
}
th {
    background-color: #e8e8e8;
    font-weight: bold;
}
h1 { font-size: 16pt; margin: 10px 0 8px 0; }
h2 { font-size: 13pt; margin: 8px 0 6px 0; }
h3 { font-size: 11pt; margin: 6px 0 4px 0; }
p { margin: 4px 0; }
.text-left { text-align: left; }
.text-center { text-align: center; }
.text-right { text-align: right; }
.text-small { font-size: 9pt; }
.text-large { font-size: 12pt; }
.text-xlarge { font-size: 14pt; }
</style>
</head>
<body>
<script>window.onload = function() { window.print(); }</script>
"#);

    let mut in_table = false;
    let mut is_header_row = true;

    for line in markdown.lines() {
        let trimmed = line.trim();

        if trimmed.is_empty() {
            if in_table {
                html.push_str("</table>\n");
                in_table = false;
                is_header_row = true;
            }
            continue;
        }

        // Markdown table row
        if trimmed.starts_with('|') && trimmed.ends_with('|') {
            if trimmed.contains("---") {
                continue;
            }

            if !in_table {
                html.push_str("<table>\n");
                in_table = true;
                is_header_row = true;
            }

            let cells: Vec<&str> = trimmed[1..trimmed.len()-1]
                .split('|')
                .map(|s| s.trim())
                .collect();

            html.push_str("<tr>\n");
            for cell in cells {
                let tag = if is_header_row { "th" } else { "td" };
                let content = if cell.is_empty() { "&nbsp;" } else { cell };
                html.push_str(&format!("  <{}>{}</{}>\n", tag, content, tag));
            }
            html.push_str("</tr>\n");
            is_header_row = false;
            continue;
        }

        if in_table {
            html.push_str("</table>\n");
            in_table = false;
            is_header_row = true;
        }

        // Pass through raw HTML tags
        if trimmed.starts_with('<') {
            html.push_str(trimmed);
            html.push('\n');
            continue;
        }

        if trimmed.starts_with("# ") {
            html.push_str(&format!("<h1>{}</h1>\n", &trimmed[2..]));
        } else if trimmed.starts_with("## ") {
            html.push_str(&format!("<h2>{}</h2>\n", &trimmed[3..]));
        } else if trimmed.starts_with("### ") {
            html.push_str(&format!("<h3>{}</h3>\n", &trimmed[4..]));
        } else if trimmed.starts_with("> ") {
            html.push_str(&format!("<blockquote>{}</blockquote>\n", &trimmed[2..]));
        } else if trimmed.starts_with("- ") {
            html.push_str(&format!("<li>{}</li>\n", &trimmed[2..]));
        } else if trimmed.starts_with("---") {
            html.push_str("<hr>\n");
        } else {
            html.push_str(&format!("<p>{}</p>\n", trimmed));
        }
    }

    if in_table {
        html.push_str("</table>\n");
    }

    html.push_str("</body>\n</html>");
    html
}

/// Convert markdown to HTML for export (clean, no header/footer)
fn markdown_to_html(markdown: &str) -> String {
    let mut html = String::from(r#"<!DOCTYPE html>
<html>
<head>
<meta charset="UTF-8">
<title>Document</title>
<style>
body {
    font-family: "Yu Gothic", "Meiryo", sans-serif;
    max-width: 900px;
    margin: 0 auto;
    padding: 20px;
    line-height: 1.5;
}
table {
    border-collapse: collapse;
    margin: 15px 0;
    width: 100%;
}
td, th {
    border: 1px solid #333;
    padding: 6px 10px;
    text-align: left;
}
th {
    background-color: #f0f0f0;
    font-weight: bold;
}
tr:nth-child(even) {
    background-color: #f9f9f9;
}
h1, h2, h3 {
    margin-top: 1em;
    margin-bottom: 0.5em;
}
p { margin: 0.5em 0; }
hr {
    border: none;
    border-top: 1px solid #ccc;
    margin: 15px 0;
}
.text-left { text-align: left; }
.text-center { text-align: center; }
.text-right { text-align: right; }
.text-small { font-size: 0.85em; }
.text-large { font-size: 1.2em; }
.text-xlarge { font-size: 1.5em; }
code {
    background: #f4f4f4;
    padding: 2px 6px;
    border-radius: 3px;
    font-family: monospace;
}
pre {
    background: #f4f4f4;
    padding: 10px;
    border-radius: 5px;
    overflow-x: auto;
}
blockquote {
    border-left: 3px solid #ccc;
    margin: 10px 0;
    padding-left: 15px;
    color: #555;
}
</style>
</head>
<body>
"#);

    let mut in_table = false;
    let mut is_header_row = true;

    for line in markdown.lines() {
        let trimmed = line.trim();

        if trimmed.is_empty() {
            if in_table {
                html.push_str("</table>\n");
                in_table = false;
                is_header_row = true;
            }
            continue;
        }

        // Markdown table row
        if trimmed.starts_with('|') && trimmed.ends_with('|') {
            // Skip separator row
            if trimmed.contains("---") {
                continue;
            }

            if !in_table {
                html.push_str("<table>\n");
                in_table = true;
                is_header_row = true;
            }

            let cells: Vec<&str> = trimmed[1..trimmed.len()-1]
                .split('|')
                .map(|s| s.trim())
                .collect();

            html.push_str("<tr>\n");
            for cell in cells {
                let tag = if is_header_row { "th" } else { "td" };
                let content = if cell.is_empty() { "&nbsp;" } else { cell };
                html.push_str(&format!("  <{}>{}</{}>\n", tag, content, tag));
            }
            html.push_str("</tr>\n");

            is_header_row = false;
            continue;
        }

        // Close table if we hit non-table content
        if in_table {
            html.push_str("</table>\n");
            in_table = false;
            is_header_row = true;
        }

        // Pass through raw HTML tags
        if trimmed.starts_with('<') {
            html.push_str(trimmed);
            html.push('\n');
            continue;
        }

        // Headers
        if trimmed.starts_with("# ") {
            html.push_str(&format!("<h1>{}</h1>\n", &trimmed[2..]));
        } else if trimmed.starts_with("## ") {
            html.push_str(&format!("<h2>{}</h2>\n", &trimmed[3..]));
        } else if trimmed.starts_with("### ") {
            html.push_str(&format!("<h3>{}</h3>\n", &trimmed[4..]));
        } else if trimmed.starts_with("> ") {
            html.push_str(&format!("<blockquote>{}</blockquote>\n", &trimmed[2..]));
        } else if trimmed.starts_with("- ") {
            html.push_str(&format!("<li>{}</li>\n", &trimmed[2..]));
        } else if trimmed.starts_with("---") {
            html.push_str("<hr>\n");
        } else {
            html.push_str(&format!("<p>{}</p>\n", trimmed));
        }
    }

    if in_table {
        html.push_str("</table>\n");
    }

    html.push_str("</body>\n</html>");
    html
}

impl FaxOcrApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        // Configure fonts with Japanese support
        let mut fonts = egui::FontDefinitions::default();

        // Add Japanese font (Yu Gothic on Windows)
        let font_paths = [
            "C:\\Windows\\Fonts\\YuGothM.ttc",
            "C:\\Windows\\Fonts\\yugothic.ttf",
            "C:\\Windows\\Fonts\\meiryo.ttc",
            "C:\\Windows\\Fonts\\msgothic.ttc",
        ];

        for font_path in font_paths {
            if let Ok(font_data) = std::fs::read(font_path) {
                fonts.font_data.insert(
                    "japanese".to_owned(),
                    egui::FontData::from_owned(font_data).into(),
                );

                // Add Japanese font to all font families
                fonts.families
                    .entry(egui::FontFamily::Proportional)
                    .or_default()
                    .insert(0, "japanese".to_owned());

                fonts.families
                    .entry(egui::FontFamily::Monospace)
                    .or_default()
                    .insert(0, "japanese".to_owned());

                break;
            }
        }

        cc.egui_ctx.set_fonts(fonts);

        Self::default()
    }

    fn select_files(&mut self) {
        if let Some(paths) = rfd::FileDialog::new()
            .add_filter("PDF/Image", &["pdf", "png", "jpg", "jpeg"])
            .pick_files()
        {
            self.add_files_to_queue(paths);
        }
    }

    fn add_files_to_queue(&mut self, paths: Vec<PathBuf>) {
        if paths.is_empty() {
            return;
        }

        // Filter to valid file types
        let valid_extensions = ["pdf", "png", "jpg", "jpeg"];
        let valid_files: Vec<PathBuf> = paths
            .into_iter()
            .filter(|p| {
                p.extension()
                    .and_then(|e| e.to_str())
                    .map(|e| valid_extensions.contains(&e.to_lowercase().as_str()))
                    .unwrap_or(false)
            })
            .collect();

        if valid_files.is_empty() {
            self.status = "対応形式: PDF, PNG, JPG".to_string();
            return;
        }

        self.file_queue.extend(valid_files);
        self.current_file_index = 0;
        self.update_status_for_queue();

        // Clear previous results
        self.gemini_text.clear();
        self.image_texture = None;
        self.image_size = None;
        self.job_dir = None;
    }

    fn update_status_for_queue(&mut self) {
        if self.file_queue.is_empty() {
            self.status = "ファイルをドラッグ＆ドロップまたは選択してください".to_string();
        } else {
            let current = self.current_file_index + 1;
            let total = self.file_queue.len();
            let current_file = &self.file_queue[self.current_file_index];
            let filename = current_file.file_name().unwrap_or_default().to_string_lossy();
            self.status = format!("ファイル {}/{}: {}", current, total, filename);
        }
    }

    fn current_file(&self) -> Option<&PathBuf> {
        self.file_queue.get(self.current_file_index)
    }

    fn has_next_file(&self) -> bool {
        self.current_file_index + 1 < self.file_queue.len()
    }

    fn process_next_file(&mut self) {
        if self.has_next_file() {
            self.current_file_index += 1;
            self.gemini_text.clear();
            self.image_texture = None;
            self.image_size = None;
            self.job_dir = None;
            self.update_status_for_queue();
        }
    }

    fn clear_queue(&mut self) {
        self.file_queue.clear();
        self.current_file_index = 0;
        self.gemini_text.clear();
        self.image_texture = None;
        self.image_size = None;
        self.job_dir = None;
        self.update_status_for_queue();
    }

    /// Clear current result and prepare for new file
    fn clear_current(&mut self) {
        self.gemini_text.clear();
        self.image_texture = None;
        self.image_size = None;
        self.job_dir = None;
        self.status = "新規 - ファイルを選択またはドロップしてください".to_string();
    }

    /// Copy content to clipboard
    fn copy_to_clipboard(&self, ctx: &egui::Context) {
        ctx.copy_text(self.gemini_text.clone());
    }

    /// Insert newline if text doesn't end with one
    fn insert_newline_if_needed(&mut self) {
        if !self.gemini_text.is_empty() && !self.gemini_text.ends_with('\n') {
            self.gemini_text.push('\n');
        }
    }

    /// Convert character index to byte index (for UTF-8 safety)
    fn char_to_byte_index(text: &str, char_index: usize) -> usize {
        text.char_indices()
            .nth(char_index)
            .map(|(i, _)| i)
            .unwrap_or(text.len())
    }

    /// Wrap selected text with prefix and suffix, or insert at end if no selection
    fn wrap_selection(&mut self, prefix: &str, suffix: &str, default_text: &str) {
        if let Some(range) = &self.cursor_range {
            let char_start = range.primary.ccursor.index.min(range.secondary.ccursor.index);
            let char_end = range.primary.ccursor.index.max(range.secondary.ccursor.index);

            // Convert to byte indices
            let start = Self::char_to_byte_index(&self.gemini_text, char_start);
            let end = Self::char_to_byte_index(&self.gemini_text, char_end);

            if start != end && end <= self.gemini_text.len() {
                // Has selection - wrap it
                let selected = self.gemini_text[start..end].to_string();
                let wrapped = format!("{}{}{}", prefix, selected, suffix);
                self.gemini_text.replace_range(start..end, &wrapped);
            } else {
                // No selection - insert default at cursor or end
                let wrapped = format!("{}{}{}", prefix, default_text, suffix);
                self.gemini_text.insert_str(start, &wrapped);
            }
        } else {
            // No cursor info - append at end
            self.gemini_text.push_str(&format!("{}{}{}", prefix, default_text, suffix));
        }
    }

    /// Insert text at cursor position with optional newline before
    fn insert_at_cursor(&mut self, text: &str, need_newline: bool) {
        if need_newline {
            self.insert_newline_if_needed();
        }

        if let Some(range) = &self.cursor_range {
            let char_start = range.primary.ccursor.index.min(range.secondary.ccursor.index);
            let char_end = range.primary.ccursor.index.max(range.secondary.ccursor.index);

            // Convert to byte indices
            let start = Self::char_to_byte_index(&self.gemini_text, char_start);
            let end = Self::char_to_byte_index(&self.gemini_text, char_end);

            if start != end && end <= self.gemini_text.len() {
                self.gemini_text.replace_range(start..end, text);
            } else {
                self.gemini_text.insert_str(start, text);
            }
        } else {
            self.gemini_text.push_str(text);
        }
    }

    /// Wrap current line with prefix and suffix (for alignment)
    fn wrap_current_line(&mut self, prefix: &str, suffix: &str) {
        if let Some(range) = &self.cursor_range {
            let char_pos = range.primary.ccursor.index;
            let cursor_byte = Self::char_to_byte_index(&self.gemini_text, char_pos);

            // Find line start and end (these are already byte indices from rfind/find)
            let line_start = self.gemini_text[..cursor_byte]
                .rfind('\n')
                .map(|i| i + 1)
                .unwrap_or(0);

            let line_end = self.gemini_text[cursor_byte..]
                .find('\n')
                .map(|i| cursor_byte + i)
                .unwrap_or(self.gemini_text.len());

            if line_start <= line_end && line_end <= self.gemini_text.len() {
                let line_content = self.gemini_text[line_start..line_end].to_string();
                let wrapped = format!("{}{}{}", prefix, line_content, suffix);
                self.gemini_text.replace_range(line_start..line_end, &wrapped);
            }
        } else if !self.gemini_text.is_empty() {
            // No cursor - wrap the last line
            let line_start = self.gemini_text.rfind('\n').map(|i| i + 1).unwrap_or(0);
            let line_content = self.gemini_text[line_start..].to_string();
            let wrapped = format!("{}{}{}", prefix, line_content, suffix);
            self.gemini_text.replace_range(line_start.., &wrapped);
        }
    }

    /// Wrap selection or current line with HTML alignment
    fn apply_alignment(&mut self, class_name: &str) {
        if let Some(range) = &self.cursor_range {
            let char_start = range.primary.ccursor.index.min(range.secondary.ccursor.index);
            let char_end = range.primary.ccursor.index.max(range.secondary.ccursor.index);

            // Convert to byte indices
            let start = Self::char_to_byte_index(&self.gemini_text, char_start);
            let end = Self::char_to_byte_index(&self.gemini_text, char_end);

            if start != end && end <= self.gemini_text.len() {
                // Has selection - wrap it
                let selected = self.gemini_text[start..end].to_string();
                let wrapped = format!("<div class=\"{}\">{}</div>", class_name, selected);
                self.gemini_text.replace_range(start..end, &wrapped);
            } else {
                // No selection - wrap current line
                self.wrap_current_line(
                    &format!("<div class=\"{}\">", class_name),
                    "</div>"
                );
            }
        } else {
            self.gemini_text.push_str(&format!("<div class=\"{}\">テキスト</div>", class_name));
        }
    }

    /// Apply font size to selection or insert template
    fn apply_font_size(&mut self, class_name: &str) {
        if let Some(range) = &self.cursor_range {
            let char_start = range.primary.ccursor.index.min(range.secondary.ccursor.index);
            let char_end = range.primary.ccursor.index.max(range.secondary.ccursor.index);

            // Convert to byte indices
            let start = Self::char_to_byte_index(&self.gemini_text, char_start);
            let end = Self::char_to_byte_index(&self.gemini_text, char_end);

            if start != end && end <= self.gemini_text.len() {
                // Has selection - wrap it
                let selected = self.gemini_text[start..end].to_string();
                let wrapped = format!("<span class=\"{}\">{}</span>", class_name, selected);
                self.gemini_text.replace_range(start..end, &wrapped);
            } else {
                // No selection - insert template at cursor
                let template = format!("<span class=\"{}\">テキスト</span>", class_name);
                self.gemini_text.insert_str(start, &template);
            }
        } else {
            self.gemini_text.push_str(&format!("<span class=\"{}\">テキスト</span>", class_name));
        }
    }

    /// Preview HTML in browser
    fn preview_html(&self) {
        if self.gemini_text.is_empty() {
            return;
        }

        let html = markdown_to_html(&self.gemini_text);

        // Save to temp file and open
        let preview_path = if let Some(ref job_dir) = self.job_dir {
            job_dir.join("preview.html")
        } else {
            PathBuf::from("./preview.html")
        };

        if std::fs::write(&preview_path, &html).is_ok() {
            let _ = webbrowser::open(&preview_path.to_string_lossy());
        }
    }

    /// Autosave markdown text if changed, also push to undo stack
    fn autosave(&mut self) {
        if self.gemini_text != self.prev_text {
            // Push previous state to undo stack (limit to 50 entries)
            if !self.prev_text.is_empty() {
                self.undo_stack.push(self.prev_text.clone());
                if self.undo_stack.len() > 50 {
                    self.undo_stack.remove(0);
                }
                // Clear redo stack when new change is made
                self.redo_stack.clear();
            }
            let _ = std::fs::write(AUTOSAVE_PATH, &self.gemini_text);
            self.prev_text = self.gemini_text.clone();
        }
    }

    /// Undo last change
    fn undo(&mut self) {
        if let Some(prev_state) = self.undo_stack.pop() {
            self.redo_stack.push(self.gemini_text.clone());
            self.gemini_text = prev_state;
            self.prev_text = self.gemini_text.clone();
            let _ = std::fs::write(AUTOSAVE_PATH, &self.gemini_text);
        }
    }

    /// Redo last undone change
    fn redo(&mut self) {
        if let Some(next_state) = self.redo_stack.pop() {
            self.undo_stack.push(self.gemini_text.clone());
            self.gemini_text = next_state;
            self.prev_text = self.gemini_text.clone();
            let _ = std::fs::write(AUTOSAVE_PATH, &self.gemini_text);
        }
    }

    /// Try to paste image from clipboard
    fn paste_image_from_clipboard(&mut self) -> bool {
        use arboard::Clipboard;

        let Ok(mut clipboard) = Clipboard::new() else {
            return false;
        };

        // Try to get image from clipboard
        let img_result: Result<arboard::ImageData, _> = clipboard.get_image();
        if let Ok(img) = img_result {
            // Save image to job directory or temp
            let image_dir = if let Some(ref job_dir) = self.job_dir {
                job_dir.clone()
            } else {
                PathBuf::from("./jobs/clipboard")
            };

            // Create directory if needed
            let _ = std::fs::create_dir_all(&image_dir);

            // Generate unique filename
            let timestamp = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis();
            let image_path = image_dir.join(format!("paste_{}.png", timestamp));

            // Convert clipboard image to DynamicImage and save
            let rgba: image::RgbaImage = image::ImageBuffer::from_raw(
                img.width as u32,
                img.height as u32,
                img.bytes.into_owned(),
            ).unwrap_or_else(|| image::RgbaImage::new(1, 1));

            if rgba.save(&image_path).is_ok() {
                // Insert markdown image reference
                let image_ref = format!("![画像]({})\n", image_path.to_string_lossy().replace('\\', "/"));
                self.insert_at_cursor(&image_ref, true);
                return true;
            }
        }
        false
    }

    fn validate_api_keys(&self) -> bool {
        if self.google_api_key.is_empty() {
            return false;
        }
        if self.gemini_api_key.is_empty() {
            return false;
        }
        true
    }

    fn start_ocr(&mut self) {
        let Some(input_path) = self.current_file().cloned() else {
            self.status = "ファイルを選択してください".to_string();
            return;
        };

        // Check if already processing
        {
            let is_processing = self.is_processing.lock().unwrap();
            if *is_processing {
                return;
            }
        }

        // Validate API keys
        if !self.validate_api_keys() {
            self.show_api_key_alert = true;
            return;
        }

        // Set processing flag
        {
            let mut is_processing = self.is_processing.lock().unwrap();
            *is_processing = true;
        }

        self.status = "OCR処理中...".to_string();

        let (tx, rx) = std::sync::mpsc::channel();
        self.result_receiver = Some(rx);

        let is_processing = self.is_processing.clone();
        let google_api_key = self.google_api_key.clone();
        let gemini_api_key = self.gemini_api_key.clone();

        // Spawn OCR task
        std::thread::spawn(move || {
            let rt = tokio::runtime::Runtime::new().unwrap();
            let result = rt.block_on(async {
                let options = pipeline::RunOptions {
                    dpi: 200,
                    export_formats: vec!["json".to_string(), "md".to_string()],
                    ocr_engine: pipeline::OcrEngine::GoogleVision,
                    google_api_key: Some(google_api_key),
                    force: false,
                    app_id: None,
                    app_key: None,
                    use_gemini: true,
                    gemini_api_key: Some(gemini_api_key),
                    bbox_fill_enabled: false, // GUI does not use bbox_fill
                    emit_searchable_pdf: false, // GUI uses its own PDF export
                    font_path: None,
                    font_postscript_name: None,
                };

                let output_dir = PathBuf::from("./jobs");
                pipeline::run(&output_dir, &input_path, options).await
            });

            let ocr_result = match result {
                Ok(run_result) => {
                    let image_path = Some(run_result.job_dir.join("processed.png"));
                    let gemini_text = run_result.gemini_formatted;

                    OcrResult {
                        message: "OCR完了".to_string(),
                        job_dir: Some(run_result.job_dir),
                        gemini_text,
                        image_path,
                    }
                }
                Err(e) => OcrResult {
                    message: format!("エラー: {}", e),
                    job_dir: None,
                    gemini_text: None,
                    image_path: None,
                },
            };

            let _ = tx.send(ocr_result);

            let mut is_processing = is_processing.lock().unwrap();
            *is_processing = false;
        });
    }

    fn load_image(&mut self, ctx: &egui::Context, path: &PathBuf) {
        if let Ok(image_data) = std::fs::read(path) {
            if let Ok(image) = image::load_from_memory(&image_data) {
                let width = image.width();
                let height = image.height();
                let size = [width as _, height as _];
                let image_buffer = image.to_rgba8();
                let pixels = image_buffer.as_flat_samples();
                let color_image = egui::ColorImage::from_rgba_unmultiplied(size, pixels.as_slice());

                self.image_size = Some(egui::vec2(width as f32, height as f32));
                self.image_texture = Some(ctx.load_texture(
                    "processed_image",
                    color_image,
                    egui::TextureOptions::LINEAR,
                ));
            }
        }
    }

    fn export_html(&self) {
        if self.gemini_text.is_empty() {
            return;
        }

        let html = markdown_to_html(&self.gemini_text);

        // Save to job directory or temp
        let html_path = if let Some(ref job_dir) = self.job_dir {
            job_dir.join("output.html")
        } else {
            PathBuf::from("./output.html")
        };

        if std::fs::write(&html_path, &html).is_ok() {
            // Open in default browser
            let _ = webbrowser::open(&html_path.to_string_lossy());
        }
    }

    fn export_pdf(&self) {
        if self.gemini_text.is_empty() {
            return;
        }

        // Create print-optimized HTML
        let html = markdown_to_pdf_html(&self.gemini_text);

        // Save to job directory or temp
        let html_path = if let Some(ref job_dir) = self.job_dir {
            job_dir.join("print.html")
        } else {
            PathBuf::from("./print.html")
        };

        if std::fs::write(&html_path, &html).is_ok() {
            // Open in browser - user can print to PDF (Ctrl+P)
            let _ = webbrowser::open(&html_path.to_string_lossy());
        }
    }

    /// Export searchable PDF with image and transparent text layer
    fn export_searchable_pdf(&self) -> Result<PathBuf, String> {
        use printpdf::*;

        // Get image path
        let image_path = if let Some(ref job_dir) = self.job_dir {
            job_dir.join("processed.png")
        } else {
            return Err("画像がありません".to_string());
        };

        if !image_path.exists() {
            return Err("画像ファイルが見つかりません".to_string());
        }

        // Load image using image crate
        let img_data = std::fs::read(&image_path)
            .map_err(|e| format!("画像読み込みエラー: {}", e))?;

        let dyn_img = ::image::load_from_memory(&img_data)
            .map_err(|e| format!("画像デコードエラー: {}", e))?;

        let img_width_px = dyn_img.width() as f32;
        let img_height_px = dyn_img.height() as f32;

        // Convert to mm (assuming 200 DPI)
        let dpi = 200.0;
        let width_mm = Mm(img_width_px / dpi * 25.4);
        let height_mm = Mm(img_height_px / dpi * 25.4);

        // Create PDF document
        let (doc, page1, layer1) = PdfDocument::new(
            "Searchable OCR Document",
            width_mm,
            height_mm,
            "Image Layer"
        );

        let current_layer = doc.get_page(page1).get_layer(layer1);

        // Convert image to RGB and add to PDF
        let rgb_img = dyn_img.to_rgb8();
        let img_x = ImageXObject {
            width: Px(rgb_img.width() as usize),
            height: Px(rgb_img.height() as usize),
            color_space: ColorSpace::Rgb,
            bits_per_component: ColorBits::Bit8,
            interpolate: true,
            image_data: rgb_img.into_raw(),
            image_filter: None,
            smask: None,
            clipping_bbox: None,
        };

        let pdf_image = Image::from(img_x);
        // Use dpi field to correctly scale the image to physical size
        pdf_image.add_to_layer(
            current_layer.clone(),
            ImageTransform {
                translate_x: Some(Mm(0.0)),
                translate_y: Some(Mm(0.0)),
                dpi: Some(dpi),
                ..Default::default()
            }
        );

        // Add text layer (transparent/invisible text for search)
        let text_layer = doc.get_page(page1).add_layer("Text Layer");

        // Load font for text
        let font = doc.add_builtin_font(BuiltinFont::Helvetica)
            .map_err(|e| format!("フォント読み込みエラー: {}", e))?;

        // Extract plain text from markdown
        let plain_text = self.markdown_to_plain_text();

        // Add text as invisible layer (very small, transparent color effect)
        // Text is placed at bottom of page but is searchable/selectable
        let font_size = 1.0; // Very small font
        let mut y_pos = height_mm.0 - 5.0;

        for line in plain_text.lines() {
            if line.trim().is_empty() {
                continue;
            }

            text_layer.use_text(
                line,
                font_size,
                Mm(2.0),
                Mm(y_pos),
                &font
            );

            y_pos -= 2.0;
            if y_pos < 5.0 {
                break; // Don't overflow page
            }
        }

        // Save PDF
        let pdf_path = if let Some(ref job_dir) = self.job_dir {
            job_dir.join("searchable.pdf")
        } else {
            PathBuf::from("./searchable.pdf")
        };

        let file = std::fs::File::create(&pdf_path)
            .map_err(|e| format!("ファイル作成エラー: {}", e))?;

        doc.save(&mut std::io::BufWriter::new(file))
            .map_err(|e| format!("PDF保存エラー: {}", e))?;

        Ok(pdf_path)
    }

    /// Extract document info for file renaming
    fn extract_document_info(&self) -> DocumentInfo {
        let text = &self.gemini_text;

        // Extract date (various formats)
        let date = self.extract_date(text);

        // Extract document type
        let doc_type = self.extract_document_type(text);

        // Extract recipient (送り先/宛先)
        let recipient = self.extract_recipient(text);

        DocumentInfo { date, doc_type, recipient }
    }

    /// Extract date from text
    fn extract_date(&self, text: &str) -> Option<String> {
        // Pattern: YYYY/MM/DD, YYYY-MM-DD, YYYY年MM月DD日
        for line in text.lines() {
            let line = line.trim();

            // Look for date patterns
            // 2025/12/24 format
            if let Some(date) = self.find_date_pattern(line, r"(\d{4})/(\d{1,2})/(\d{1,2})") {
                return Some(date);
            }
            // 2025-12-24 format
            if let Some(date) = self.find_date_pattern(line, r"(\d{4})-(\d{1,2})-(\d{1,2})") {
                return Some(date);
            }
            // 2025年12月24日 format
            if let Some(date) = self.find_date_jp_pattern(line) {
                return Some(date);
            }
            // R7.1.24 format (令和)
            if let Some(date) = self.find_reiwa_date(line) {
                return Some(date);
            }
        }
        None
    }

    fn find_date_pattern(&self, text: &str, _pattern: &str) -> Option<String> {
        // Simple pattern matching without regex
        for word in text.split_whitespace() {
            let word = word.trim_matches(|c: char| !c.is_ascii_digit() && c != '/' && c != '-');
            let parts: Vec<&str> = if word.contains('/') {
                word.split('/').collect()
            } else if word.contains('-') {
                word.split('-').collect()
            } else {
                continue;
            };

            if parts.len() == 3 {
                if let (Ok(y), Ok(m), Ok(d)) = (
                    parts[0].parse::<u32>(),
                    parts[1].parse::<u32>(),
                    parts[2].parse::<u32>()
                ) {
                    if y >= 2000 && y <= 2100 && m >= 1 && m <= 12 && d >= 1 && d <= 31 {
                        return Some(format!("{:04}-{:02}-{:02}", y, m, d));
                    }
                }
            }
        }
        None
    }

    fn find_date_jp_pattern(&self, text: &str) -> Option<String> {
        // Look for 年月日 pattern
        if let Some(year_pos) = text.find('年') {
            if let Some(month_pos) = text.find('月') {
                if let Some(day_pos) = text.find('日') {
                    if year_pos < month_pos && month_pos < day_pos {
                        // Extract numbers
                        let year_str: String = text[..year_pos].chars().rev()
                            .take_while(|c| c.is_ascii_digit())
                            .collect::<String>().chars().rev().collect();
                        let month_str: String = text[year_pos+3..month_pos].chars()
                            .filter(|c| c.is_ascii_digit())
                            .collect();
                        let day_str: String = text[month_pos+3..day_pos].chars()
                            .filter(|c| c.is_ascii_digit())
                            .collect();

                        if let (Ok(y), Ok(m), Ok(d)) = (
                            year_str.parse::<u32>(),
                            month_str.parse::<u32>(),
                            day_str.parse::<u32>()
                        ) {
                            if y >= 2000 && y <= 2100 && m >= 1 && m <= 12 && d >= 1 && d <= 31 {
                                return Some(format!("{:04}-{:02}-{:02}", y, m, d));
                            }
                        }
                    }
                }
            }
        }
        None
    }

    fn find_reiwa_date(&self, text: &str) -> Option<String> {
        // R7.1.24 or 令和7年1月24日
        if text.starts_with('R') || text.contains("令和") {
            // Simple extraction
            let nums: Vec<u32> = text.split(|c: char| !c.is_ascii_digit())
                .filter_map(|s| s.parse().ok())
                .collect();
            if nums.len() >= 3 {
                let reiwa_year = nums[0];
                let month = nums[1];
                let day = nums[2];
                if reiwa_year >= 1 && reiwa_year <= 20 && month >= 1 && month <= 12 && day >= 1 && day <= 31 {
                    let year = 2018 + reiwa_year; // 令和1年 = 2019年
                    return Some(format!("{:04}-{:02}-{:02}", year, month, day));
                }
            }
        }
        None
    }

    /// Extract document type from text
    fn extract_document_type(&self, text: &str) -> Option<String> {
        let doc_types = [
            "納品書", "請求書", "見積書", "注文書", "発注書",
            "領収書", "契約書", "報告書", "仕様書", "明細書",
            "通知書", "確認書", "送付状", "FAX", "ファックス",
        ];

        for line in text.lines() {
            for doc_type in &doc_types {
                if line.contains(doc_type) {
                    return Some(doc_type.to_string());
                }
            }
        }
        None
    }

    /// Extract recipient from text
    fn extract_recipient(&self, text: &str) -> Option<String> {
        for line in text.lines() {
            let line = line.trim();

            // Look for patterns like "〇〇株式会社 御中" or "〇〇様"
            if line.contains("御中") {
                let recipient = line.replace("御中", "").trim().to_string();
                if !recipient.is_empty() {
                    return Some(self.clean_company_name(&recipient));
                }
            }
            if line.contains("様") && !line.contains("〒") {
                let recipient = line.split("様").next().unwrap_or("").trim().to_string();
                if !recipient.is_empty() && recipient.len() > 2 {
                    return Some(self.clean_company_name(&recipient));
                }
            }
            // Look for company names (株式会社, 有限会社, etc.)
            if (line.contains("株式会社") || line.contains("有限会社"))
                && !line.contains("TEL") && !line.contains("〒") {
                return Some(self.clean_company_name(line));
            }
        }
        None
    }

    fn clean_company_name(&self, name: &str) -> String {
        name.chars()
            .filter(|c| !matches!(c, '　' | '\t'))
            .take(30) // Limit length
            .collect::<String>()
            .trim()
            .to_string()
    }

    /// Generate suggested filename from document info
    fn generate_filename(&self) -> String {
        let info = self.extract_document_info();

        let mut parts = Vec::new();

        if let Some(date) = info.date {
            parts.push(date);
        }

        if let Some(doc_type) = info.doc_type {
            parts.push(doc_type);
        }

        if let Some(recipient) = info.recipient {
            // Clean up recipient name for filename
            let clean: String = recipient.chars()
                .filter(|c| !matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|'))
                .collect();
            parts.push(clean);
        }

        if parts.is_empty() {
            "document".to_string()
        } else {
            parts.join("_")
        }
    }

    /// Export searchable PDF with auto-rename based on content
    fn export_and_rename_pdf(&mut self) -> Result<PathBuf, String> {
        // First export searchable PDF
        let pdf_path = self.export_searchable_pdf()?;

        // Generate new filename
        let new_name = self.generate_filename();

        // Get parent directory
        let parent = pdf_path.parent().unwrap_or(std::path::Path::new("."));
        let new_path = parent.join(format!("{}.pdf", new_name));

        // Rename file (handle existing file)
        if new_path.exists() {
            // Add timestamp to avoid overwrite
            let timestamp = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs();
            let new_path_with_ts = parent.join(format!("{}_{}.pdf", new_name, timestamp));
            std::fs::rename(&pdf_path, &new_path_with_ts)
                .map_err(|e| format!("リネームエラー: {}", e))?;
            Ok(new_path_with_ts)
        } else {
            std::fs::rename(&pdf_path, &new_path)
                .map_err(|e| format!("リネームエラー: {}", e))?;
            Ok(new_path)
        }
    }

    /// Rename original source file based on OCR content
    fn rename_original_file(&mut self) -> Result<PathBuf, String> {
        let original_path = self.current_file()
            .cloned()
            .ok_or("元ファイルがありません")?;

        if !original_path.exists() {
            return Err("元ファイルが見つかりません".to_string());
        }

        // Generate new filename
        let new_name = self.generate_filename();

        // Keep original extension
        let ext = original_path.extension()
            .and_then(|e| e.to_str())
            .unwrap_or("pdf");

        // Get parent directory
        let parent = original_path.parent().unwrap_or(std::path::Path::new("."));
        let new_path = parent.join(format!("{}.{}", new_name, ext));

        // Avoid overwriting
        if new_path.exists() && new_path != original_path {
            let timestamp = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs();
            let new_path_with_ts = parent.join(format!("{}_{}.{}", new_name, timestamp, ext));
            std::fs::rename(&original_path, &new_path_with_ts)
                .map_err(|e| format!("リネームエラー: {}", e))?;

            // Update queue
            if let Some(idx) = self.file_queue.iter().position(|p| p == &original_path) {
                self.file_queue[idx] = new_path_with_ts.clone();
            }
            Ok(new_path_with_ts)
        } else {
            std::fs::rename(&original_path, &new_path)
                .map_err(|e| format!("リネームエラー: {}", e))?;

            // Update queue
            if let Some(idx) = self.file_queue.iter().position(|p| p == &original_path) {
                self.file_queue[idx] = new_path.clone();
            }
            Ok(new_path)
        }
    }

    /// Get suggested filename preview
    fn get_suggested_filename(&self) -> String {
        self.generate_filename()
    }

    /// Convert markdown to plain text (strip formatting)
    fn markdown_to_plain_text(&self) -> String {
        let mut result = String::new();

        for line in self.gemini_text.lines() {
            let trimmed = line.trim();

            // Skip empty lines
            if trimmed.is_empty() {
                result.push('\n');
                continue;
            }

            // Strip markdown headers
            let line = if trimmed.starts_with("### ") {
                &trimmed[4..]
            } else if trimmed.starts_with("## ") {
                &trimmed[3..]
            } else if trimmed.starts_with("# ") {
                &trimmed[2..]
            } else if trimmed.starts_with("> ") {
                &trimmed[2..]
            } else if trimmed.starts_with("- ") {
                &trimmed[2..]
            } else {
                trimmed
            };

            // Strip markdown table formatting
            let line = if line.starts_with('|') && line.ends_with('|') {
                if line.contains("---") {
                    continue; // Skip separator row
                }
                line[1..line.len()-1]
                    .split('|')
                    .map(|s| s.trim())
                    .collect::<Vec<_>>()
                    .join(" ")
            } else {
                line.to_string()
            };

            // Strip bold/italic markers
            let line = line
                .replace("**", "")
                .replace("*", "");

            // Strip HTML tags (simple approach)
            let mut clean = String::new();
            let mut in_tag = false;
            for c in line.chars() {
                if c == '<' {
                    in_tag = true;
                } else if c == '>' {
                    in_tag = false;
                } else if !in_tag {
                    clean.push(c);
                }
            }

            result.push_str(&clean);
            result.push('\n');
        }

        result
    }

    fn save_markdown(&self) {
        if self.gemini_text.is_empty() {
            return;
        }

        if let Some(path) = rfd::FileDialog::new()
            .add_filter("Markdown", &["md"])
            .set_file_name("output.md")
            .save_file()
        {
            let _ = std::fs::write(&path, &self.gemini_text);
        }
    }

    fn handle_dropped_files(&mut self, ctx: &egui::Context) {
        // Collect dropped files
        ctx.input(|i| {
            if !i.raw.dropped_files.is_empty() {
                for file in &i.raw.dropped_files {
                    if let Some(path) = &file.path {
                        self.dropped_files.push(path.clone());
                    }
                }
            }
        });

        // Process dropped files
        if !self.dropped_files.is_empty() {
            let files = std::mem::take(&mut self.dropped_files);
            self.add_files_to_queue(files);
        }
    }
}

impl eframe::App for FaxOcrApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // Handle dropped files
        self.handle_dropped_files(ctx);

        // Autosave on change
        self.autosave();

        // Check for OCR results
        if let Some(ref rx) = self.result_receiver {
            if let Ok(result) = rx.try_recv() {
                self.status = result.message;
                self.job_dir = result.job_dir;
                if let Some(gemini_text) = result.gemini_text {
                    self.gemini_text = gemini_text;
                }
                if let Some(image_path) = result.image_path {
                    self.load_image(ctx, &image_path);
                }
                self.result_receiver = None;

                // Update status with queue position
                if !self.file_queue.is_empty() {
                    let current = self.current_file_index + 1;
                    let total = self.file_queue.len();
                    if self.has_next_file() {
                        self.status = format!("完了 {}/{} - 「次へ」で次のファイル", current, total);
                    } else {
                        self.status = format!("完了 {}/{}", current, total);
                    }
                }
            }
        }

        // Request repaint while processing
        {
            let is_processing = self.is_processing.lock().unwrap();
            if *is_processing {
                ctx.request_repaint();
            }
        }

        // API Key Alert Window
        if self.show_api_key_alert {
            egui::Window::new("APIキーが必要です")
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ctx, |ui| {
                    ui.label("Google Vision API KeyとGemini API Keyを入力してください。");
                    ui.add_space(10.0);

                    if self.google_api_key.is_empty() {
                        ui.colored_label(egui::Color32::RED, "- Google Vision API Key が未入力");
                    }
                    if self.gemini_api_key.is_empty() {
                        ui.colored_label(egui::Color32::RED, "- Gemini API Key が未入力");
                    }

                    ui.add_space(10.0);
                    if ui.button("OK").clicked() {
                        self.show_api_key_alert = false;
                    }
                });
        }

        // Top panel with controls
        egui::TopBottomPanel::top("top_panel").show(ctx, |ui| {
            ui.horizontal(|ui| {
                if ui.button("ファイル選択").clicked() {
                    self.select_files();
                }

                let is_processing = *self.is_processing.lock().unwrap();
                let has_file = self.current_file().is_some();

                ui.add_enabled_ui(!is_processing && has_file, |ui| {
                    if ui.button("OCR実行").clicked() {
                        self.start_ocr();
                    }
                });

                // Next file button
                if !is_processing && self.has_next_file() {
                    if ui.button("次へ >>").clicked() {
                        self.process_next_file();
                    }
                }

                // Queue info and controls
                if !self.file_queue.is_empty() {
                    ui.separator();
                    ui.label(format!("キュー: {}/{}",
                        self.current_file_index + 1,
                        self.file_queue.len()
                    ));

                    if ui.button("クリア").clicked() {
                        self.clear_queue();
                    }
                }

                // New button - clear current and prepare for new
                if !self.gemini_text.is_empty() {
                    ui.separator();
                    if ui.button("新規").clicked() {
                        self.clear_current();
                        self.file_queue.clear();
                        self.current_file_index = 0;
                    }
                }

                if is_processing {
                    ui.spinner();
                }

                ui.separator();
                ui.label(&self.status);
            });

            ui.horizontal(|ui| {
                ui.label("Google Vision API Key:");
                ui.add(egui::TextEdit::singleline(&mut self.google_api_key)
                    .desired_width(250.0)
                    .password(true)
                    .hint_text("Google Cloud API Key"));

                ui.separator();

                ui.label("Gemini API Key:");
                ui.add(egui::TextEdit::singleline(&mut self.gemini_api_key)
                    .desired_width(250.0)
                    .password(true)
                    .hint_text("Google AI Studio API Key"));

                ui.separator();

                // View mode toggle
                ui.label("表示:");
                if ui.selectable_label(self.view_mode == ViewMode::ImageResult, "画像+結果").clicked() {
                    self.view_mode = ViewMode::ImageResult;
                }
                if ui.selectable_label(self.view_mode == ViewMode::EditorPreview, "編集+プレビュー").clicked() {
                    self.view_mode = ViewMode::EditorPreview;
                }
                if ui.selectable_label(self.view_mode == ViewMode::ThreeColumn, "3カラム").clicked() {
                    self.view_mode = ViewMode::ThreeColumn;
                }
            });
        });

        // Main content - split view
        egui::CentralPanel::default().show(ctx, |ui| {
            let available_width = ui.available_width();
            let available_height = ui.available_height();
            let panel_width = match self.view_mode {
                ViewMode::ThreeColumn => (available_width - 30.0) / 3.0,
                _ => (available_width - 20.0) / 2.0,
            };

            // Show drop zone hint when no files
            if self.file_queue.is_empty() {
                let rect = ui.available_rect_before_wrap();

                // Check if hovering with files
                let is_hovering = ctx.input(|i| !i.raw.hovered_files.is_empty());

                let bg_color = if is_hovering {
                    egui::Color32::from_rgba_unmultiplied(100, 149, 237, 50)
                } else {
                    egui::Color32::from_rgba_unmultiplied(128, 128, 128, 30)
                };

                ui.painter().rect_filled(rect, 10.0, bg_color);

                ui.centered_and_justified(|ui| {
                    ui.vertical_centered(|ui| {
                        ui.add_space(available_height / 3.0);
                        ui.heading("ファイルをドラッグ＆ドロップ");
                        ui.add_space(10.0);
                        ui.label("または「ファイル選択」ボタンをクリック");
                        ui.add_space(10.0);
                        ui.label("対応形式: PDF, PNG, JPG");
                    });
                });
                return;
            }

            match self.view_mode {
                ViewMode::ImageResult => {
                    // Original layout: Image | Result
                    ui.horizontal_top(|ui| {
                        // Left panel - Image
                        ui.vertical(|ui| {
                            ui.set_width(panel_width);
                            ui.set_height(available_height);
                            ui.heading("Original Image");
                            ui.separator();

                            egui::ScrollArea::both()
                                .id_salt("image_scroll")
                                .max_height(available_height - 50.0)
                                .show(ui, |ui| {
                                    if let (Some(ref texture), Some(orig_size)) = (&self.image_texture, self.image_size) {
                                        let scale = (panel_width - 30.0) / orig_size.x;
                                        let display_size = egui::vec2(
                                            orig_size.x * scale,
                                            orig_size.y * scale
                                        );
                                        ui.image((texture.id(), display_size));
                                    } else {
                                        ui.label("OCR実行後に画像が表示されます");
                                    }
                                });
                        });

                        ui.separator();

                        // Right panel - OCR Result (Editable)
                        ui.vertical(|ui| {
                            ui.set_width(panel_width);
                            ui.set_height(available_height);

                            ui.horizontal(|ui| {
                                ui.heading("Gemini出力");

                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    if !self.gemini_text.is_empty() {
                                        // Show suggested filename
                                        let suggested = self.get_suggested_filename();
                                        if ui.button("📁リネーム保存").on_hover_text(format!("保存先: {}.pdf", suggested)).clicked() {
                                            match self.export_and_rename_pdf() {
                                                Ok(path) => {
                                                    self.status = format!("保存: {}", path.display());
                                                    let _ = webbrowser::open(&path.to_string_lossy());
                                                }
                                                Err(e) => { self.status = e; }
                                            }
                                        }
                                        if ui.button("PDF").clicked() {
                                            self.export_pdf();
                                        }
                                        if ui.button("HTML").clicked() {
                                            self.export_html();
                                        }
                                        if ui.button("コピー").clicked() {
                                            self.copy_to_clipboard(ctx);
                                            self.status = "クリップボードにコピーしました".to_string();
                                        }
                                    }
                                });
                            });

                            // Show extracted info
                            if !self.gemini_text.is_empty() {
                                let info = self.extract_document_info();
                                ui.horizontal(|ui| {
                                    ui.label("抽出:");
                                    if let Some(d) = &info.date { ui.label(format!("📅{}", d)); }
                                    if let Some(t) = &info.doc_type { ui.label(format!("📄{}", t)); }
                                    if let Some(r) = &info.recipient { ui.label(format!("🏢{}", r)); }
                                });
                            }

                            ui.separator();

                            egui::ScrollArea::both()
                                .id_salt("result_scroll")
                                .max_height(available_height - 80.0)
                                .show(ui, |ui| {
                                    if self.gemini_text.is_empty() {
                                        ui.label("OCR実行後に結果が表示されます");
                                        ui.label("結果は編集可能です");
                                    } else {
                                        let response = ui.add(
                                            egui::TextEdit::multiline(&mut self.gemini_text)
                                                .font(egui::TextStyle::Monospace)
                                                .desired_width(panel_width - 30.0)
                                                .desired_rows(50)
                                        );

                                        response.context_menu(|ui| {
                                            if ui.button("コピー (Ctrl+C)").clicked() {
                                                ui.ctx().copy_text(self.gemini_text.clone());
                                                ui.close_menu();
                                            }
                                            if ui.button("画像を貼り付け").clicked() {
                                                if self.paste_image_from_clipboard() {
                                                    self.status = "画像を貼り付けました".to_string();
                                                } else {
                                                    self.status = "クリップボードに画像がありません".to_string();
                                                }
                                                ui.close_menu();
                                            }
                                            ui.separator();
                                            if ui.button("クリア").clicked() {
                                                self.gemini_text.clear();
                                                ui.close_menu();
                                            }
                                        });
                                    }
                                });
                        });
                    });
                }

                ViewMode::EditorPreview => {
                    // StackEdit-style layout: Editor | Preview (side by side)
                    ui.horizontal_top(|ui| {
                        // Left panel - Markdown Editor
                        ui.vertical(|ui| {
                            ui.set_width(panel_width);
                            ui.set_height(available_height);

                            ui.horizontal(|ui| {
                                ui.heading("📝 マークダウン編集");

                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    if !self.gemini_text.is_empty() {
                                        let suggested = self.get_suggested_filename();
                                        if ui.button("📁リネーム保存").on_hover_text(format!("{}.pdf", suggested)).clicked() {
                                            match self.export_and_rename_pdf() {
                                                Ok(path) => {
                                                    self.status = format!("保存: {}", path.display());
                                                    let _ = webbrowser::open(&path.to_string_lossy());
                                                }
                                                Err(e) => { self.status = e; }
                                            }
                                        }
                                        if ui.button("PDF").clicked() {
                                            self.export_pdf();
                                        }
                                        if ui.button("HTML").clicked() {
                                            self.export_html();
                                        }
                                        if ui.button("コピー").clicked() {
                                            self.copy_to_clipboard(ctx);
                                            self.status = "クリップボードにコピーしました".to_string();
                                        }
                                    }
                                });
                            });

                            // Show extracted info
                            if !self.gemini_text.is_empty() {
                                let info = self.extract_document_info();
                                ui.horizontal(|ui| {
                                    ui.label("抽出:");
                                    if let Some(d) = &info.date { ui.label(format!("📅{}", d)); }
                                    if let Some(t) = &info.doc_type { ui.label(format!("📄{}", t)); }
                                    if let Some(r) = &info.recipient { ui.label(format!("🏢{}", r)); }
                                });
                            }

                            // Markdown formatting toolbar - Row 1
                            ui.horizontal(|ui| {
                                ui.style_mut().spacing.button_padding = egui::vec2(5.0, 2.0);

                                if ui.button("B").on_hover_text("太字 (選択テキストを太字に)").clicked() {
                                    self.wrap_selection("**", "**", "太字");
                                }
                                if ui.button("I").on_hover_text("斜体 (選択テキストを斜体に)").clicked() {
                                    self.wrap_selection("*", "*", "斜体");
                                }
                                ui.separator();

                                if ui.button("H1").on_hover_text("見出し1").clicked() {
                                    self.insert_newline_if_needed();
                                    self.wrap_selection("# ", "\n", "見出し1");
                                }
                                if ui.button("H2").on_hover_text("見出し2").clicked() {
                                    self.insert_newline_if_needed();
                                    self.wrap_selection("## ", "\n", "見出し2");
                                }
                                if ui.button("H3").on_hover_text("見出し3").clicked() {
                                    self.insert_newline_if_needed();
                                    self.wrap_selection("### ", "\n", "見出し3");
                                }
                                ui.separator();

                                if ui.button(">").on_hover_text("引用").clicked() {
                                    self.insert_newline_if_needed();
                                    self.wrap_selection("> ", "\n", "引用文");
                                }
                                if ui.button("•").on_hover_text("箇条書き").clicked() {
                                    self.insert_newline_if_needed();
                                    self.wrap_selection("- ", "\n", "項目");
                                }
                                if ui.button("1.").on_hover_text("番号リスト").clicked() {
                                    self.insert_newline_if_needed();
                                    self.wrap_selection("1. ", "\n", "項目");
                                }
                                ui.separator();

                                if ui.button("表").on_hover_text("テーブル挿入").clicked() {
                                    self.insert_at_cursor("| 列1 | 列2 | 列3 |\n|------|------|------|\n| データ | データ | データ |\n", true);
                                }
                                if ui.button("―").on_hover_text("水平線").clicked() {
                                    self.insert_at_cursor("\n---\n\n", true);
                                }
                            });

                            // Toolbar Row 2 - Alignment & Size
                            ui.horizontal(|ui| {
                                ui.style_mut().spacing.button_padding = egui::vec2(5.0, 2.0);

                                ui.label("配置:");
                                if ui.button("◀").on_hover_text("左寄せ (行または選択)").clicked() {
                                    self.apply_alignment("text-left");
                                }
                                if ui.button("◆").on_hover_text("中央 (行または選択)").clicked() {
                                    self.apply_alignment("text-center");
                                }
                                if ui.button("▶").on_hover_text("右寄せ (行または選択)").clicked() {
                                    self.apply_alignment("text-right");
                                }
                                ui.separator();

                                ui.label("サイズ:");
                                if ui.button("小").on_hover_text("小さい文字 (選択テキスト)").clicked() {
                                    self.apply_font_size("text-small");
                                }
                                if ui.button("大").on_hover_text("大きい文字 (選択テキスト)").clicked() {
                                    self.apply_font_size("text-large");
                                }
                                if ui.button("特大").on_hover_text("特大文字 (選択テキスト)").clicked() {
                                    self.apply_font_size("text-xlarge");
                                }
                                ui.separator();

                                // HTML Preview button
                                if ui.button("🌐 HTMLプレビュー").on_hover_text("ブラウザでプレビュー").clicked() {
                                    self.preview_html();
                                }
                            });

                            ui.separator();

                            egui::ScrollArea::both()
                                .id_salt("editor_scroll")
                                .max_height(available_height - 120.0)
                                .show(ui, |ui| {
                                    let output = egui::TextEdit::multiline(&mut self.gemini_text)
                                        .font(egui::TextStyle::Monospace)
                                        .desired_width(panel_width - 30.0)
                                        .desired_rows(45)
                                        .hint_text("# タイトル\n\n本文を入力...")
                                        .show(ui);

                                    // Store cursor range for formatting buttons
                                    if let Some(cursor_range) = output.cursor_range {
                                        self.cursor_range = Some(cursor_range);
                                    }

                                    output.response.context_menu(|ui| {
                                        if ui.button("コピー (Ctrl+C)").clicked() {
                                            ui.ctx().copy_text(self.gemini_text.clone());
                                            ui.close_menu();
                                        }
                                        if ui.button("ペースト (Ctrl+V)").clicked() {
                                            ui.close_menu();
                                        }
                                        if ui.button("画像を貼り付け").clicked() {
                                            if self.paste_image_from_clipboard() {
                                                self.status = "画像を貼り付けました".to_string();
                                            } else {
                                                self.status = "クリップボードに画像がありません".to_string();
                                            }
                                            ui.close_menu();
                                        }
                                        ui.separator();
                                        if ui.button("クリア").clicked() {
                                            self.gemini_text.clear();
                                            ui.close_menu();
                                        }
                                    });
                                });
                        });

                        ui.separator();

                        // Right panel - Live Preview
                        ui.vertical(|ui| {
                            ui.set_width(panel_width);
                            ui.set_height(available_height);

                            ui.heading("👁 プレビュー");
                            ui.separator();

                            egui::ScrollArea::both()
                                .id_salt("preview_scroll")
                                .max_height(available_height - 50.0)
                                .show(ui, |ui| {
                                    if self.gemini_text.is_empty() {
                                        ui.label("左側で編集すると、ここにリアルタイムプレビューが表示されます");
                                    } else {
                                        render_markdown_preview(ui, &self.gemini_text, panel_width - 30.0);
                                    }
                                });
                        });
                    });
                }

                ViewMode::ThreeColumn => {
                    // Three column layout with configurable order
                    ui.horizontal_top(|ui| {
                        // Determine column order
                        let columns: [(char, &str); 3] = match self.column_order {
                            ColumnOrder::ImageEditorPreview => [('I', "image"), ('E', "editor"), ('P', "preview")],
                            ColumnOrder::EditorImagePreview => [('E', "editor"), ('I', "image"), ('P', "preview")],
                            ColumnOrder::EditorPreviewImage => [('E', "editor"), ('P', "preview"), ('I', "image")],
                        };

                        for (idx, (col_type, id_suffix)) in columns.iter().enumerate() {
                            if idx > 0 {
                                ui.separator();
                            }

                            match col_type {
                                'I' => {
                                    // Image panel
                                    ui.vertical(|ui| {
                                        ui.set_width(panel_width);
                                        ui.set_height(available_height);

                                        ui.horizontal(|ui| {
                                            ui.heading("📷 画像");
                                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                                // Zoom controls
                                                if ui.button("➕").on_hover_text("拡大").clicked() {
                                                    self.image_zoom = (self.image_zoom + 0.25).min(4.0);
                                                }
                                                ui.label(format!("{:.0}%", self.image_zoom * 100.0));
                                                if ui.button("➖").on_hover_text("縮小").clicked() {
                                                    self.image_zoom = (self.image_zoom - 0.25).max(0.25);
                                                }
                                                if ui.button("🔄").on_hover_text("リセット").clicked() {
                                                    self.image_zoom = 1.0;
                                                }
                                            });
                                        });
                                        ui.separator();

                                        egui::ScrollArea::both()
                                            .id_salt(format!("image_scroll_{}", id_suffix))
                                            .max_height(available_height - 50.0)
                                            .show(ui, |ui| {
                                                if let (Some(ref texture), Some(orig_size)) = (&self.image_texture, self.image_size) {
                                                    let base_scale = (panel_width - 20.0) / orig_size.x;
                                                    let scale = base_scale * self.image_zoom;
                                                    let display_size = egui::vec2(
                                                        orig_size.x * scale,
                                                        orig_size.y * scale
                                                    );
                                                    ui.image((texture.id(), display_size));
                                                } else {
                                                    ui.label("OCR実行後に画像が表示されます");
                                                }
                                            });
                                    });
                                }
                                'E' => {
                                    // Editor panel
                                    ui.vertical(|ui| {
                                        ui.set_width(panel_width);
                                        ui.set_height(available_height);

                                        ui.horizontal(|ui| {
                                            ui.heading("📝 編集");
                                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                                if !self.gemini_text.is_empty() {
                                                    let suggested = self.get_suggested_filename();
                                                    if ui.button("📁保存").on_hover_text(format!("{}.pdf", suggested)).clicked() {
                                                        match self.export_and_rename_pdf() {
                                                            Ok(path) => {
                                                                self.status = format!("保存: {}", path.display());
                                                                let _ = webbrowser::open(&path.to_string_lossy());
                                                            }
                                                            Err(e) => { self.status = e; }
                                                        }
                                                    }
                                                    if ui.button("PDF").clicked() { self.export_pdf(); }
                                                }
                                            });
                                        });

                                        // Toolbar with undo/redo
                                        ui.horizontal(|ui| {
                                            ui.style_mut().spacing.button_padding = egui::vec2(3.0, 1.0);

                                            // Undo/Redo
                                            let can_undo = !self.undo_stack.is_empty();
                                            let can_redo = !self.redo_stack.is_empty();
                                            if ui.add_enabled(can_undo, egui::Button::new("↩")).on_hover_text("元に戻す").clicked() {
                                                self.undo();
                                            }
                                            if ui.add_enabled(can_redo, egui::Button::new("↪")).on_hover_text("やり直し").clicked() {
                                                self.redo();
                                            }
                                            ui.separator();

                                            if ui.button("B").clicked() { self.wrap_selection("**", "**", "太字"); }
                                            if ui.button("I").clicked() { self.wrap_selection("*", "*", "斜体"); }
                                            if ui.button("H1").clicked() { self.insert_newline_if_needed(); self.wrap_selection("# ", "\n", "見出し"); }
                                            if ui.button("H2").clicked() { self.insert_newline_if_needed(); self.wrap_selection("## ", "\n", "見出し"); }
                                            ui.separator();
                                            if ui.button("◀").clicked() { self.apply_alignment("text-left"); }
                                            if ui.button("◆").clicked() { self.apply_alignment("text-center"); }
                                            if ui.button("▶").clicked() { self.apply_alignment("text-right"); }
                                        });

                                        // Column order toggle
                                        ui.horizontal(|ui| {
                                            ui.style_mut().spacing.button_padding = egui::vec2(2.0, 1.0);
                                            ui.label("順序:");
                                            if ui.selectable_label(self.column_order == ColumnOrder::ImageEditorPreview, "画編プ").clicked() {
                                                self.column_order = ColumnOrder::ImageEditorPreview;
                                            }
                                            if ui.selectable_label(self.column_order == ColumnOrder::EditorImagePreview, "編画プ").clicked() {
                                                self.column_order = ColumnOrder::EditorImagePreview;
                                            }
                                            if ui.selectable_label(self.column_order == ColumnOrder::EditorPreviewImage, "編プ画").clicked() {
                                                self.column_order = ColumnOrder::EditorPreviewImage;
                                            }
                                        });

                                        ui.separator();

                                        egui::ScrollArea::both()
                                            .id_salt(format!("editor_scroll_{}", id_suffix))
                                            .max_height(available_height - 100.0)
                                            .show(ui, |ui| {
                                                let output = egui::TextEdit::multiline(&mut self.gemini_text)
                                                    .font(egui::TextStyle::Monospace)
                                                    .desired_width(panel_width - 20.0)
                                                    .desired_rows(35)
                                                    .show(ui);

                                                if let Some(cursor_range) = output.cursor_range {
                                                    self.cursor_range = Some(cursor_range);
                                                }

                                                output.response.context_menu(|ui| {
                                                    if ui.button("コピー").clicked() {
                                                        ui.ctx().copy_text(self.gemini_text.clone());
                                                        ui.close_menu();
                                                    }
                                                    if ui.button("画像を貼り付け").clicked() {
                                                        if self.paste_image_from_clipboard() {
                                                            self.status = "画像を貼り付けました".to_string();
                                                        }
                                                        ui.close_menu();
                                                    }
                                                });
                                            });
                                    });
                                }
                                'P' => {
                                    // Preview panel
                                    ui.vertical(|ui| {
                                        ui.set_width(panel_width);
                                        ui.set_height(available_height);

                                        ui.heading("👁 プレビュー");
                                        ui.separator();

                                        egui::ScrollArea::both()
                                            .id_salt(format!("preview_scroll_{}", id_suffix))
                                            .max_height(available_height - 50.0)
                                            .show(ui, |ui| {
                                                if self.gemini_text.is_empty() {
                                                    ui.label("編集するとプレビュー表示");
                                                } else {
                                                    render_markdown_preview(ui, &self.gemini_text, panel_width - 20.0);
                                                }
                                            });
                                    });
                                }
                                _ => {}
                            }
                        }
                    });
                }
            }
        });
    }
}

/// Run the GUI application
pub fn run_gui() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1600.0, 900.0])
            .with_title("FaxOCR - Gemini整形 + Markdown Editor")
            .with_drag_and_drop(true),
        ..Default::default()
    };

    eframe::run_native(
        "FaxOCR",
        options,
        Box::new(|cc| Ok(Box::new(FaxOcrApp::new(cc)))),
    )
}
