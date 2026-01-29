//! FaxOCR - Local OCR tool with GUI and Google Vision + Gemini

mod adapter;
mod bbox_fill;
mod engines;
mod gui;
mod merge;
// Re-export from lib crate so that binary submodules (pipeline, adapter,
// bbox_fill) can keep using `crate::ocr_schema::…`.
// `use` (without `pub`) only imports into this file's scope — child modules
// would lose access.  `pub use` (or `pub(crate) use`) is the minimum required.
pub use faxocr::ocr_schema;
mod page_image;
mod pipeline;

use anyhow::Result;
use clap::{Parser, Subcommand};
use std::path::PathBuf;

#[derive(Parser)]
#[command(name = "faxocr")]
#[command(about = "Local OCR tool with GUI and Google Vision + Gemini formatting")]
#[command(version)]
struct Cli {
    #[command(subcommand)]
    command: Option<Commands>,
}

#[derive(Subcommand)]
enum Commands {
    /// Run OCR on an image or PDF file
    Run {
        /// Input file path (PNG, JPG, or PDF)
        #[arg(long = "in", short = 'i')]
        input: PathBuf,

        /// Output directory for job results
        #[arg(long = "out", short = 'o', default_value = "./jobs")]
        output: PathBuf,

        /// DPI for PDF to image conversion (default: 200)
        #[arg(long, default_value = "200")]
        dpi: u32,

        /// Export formats (comma-separated: json,md)
        #[arg(long, default_value = "json,md")]
        export: String,

        /// Force re-OCR even if processed.png hash matches
        #[arg(long)]
        force: bool,

        /// Google Cloud Vision API Key (env: GOOGLE_CLOUD_API_KEY)
        #[arg(long, env = "GOOGLE_CLOUD_API_KEY")]
        google_api_key: Option<String>,

        /// Gemini API Key for formatting and bbox-fill (env: GEMINI_API_KEY)
        #[arg(long, env = "GEMINI_API_KEY")]
        gemini_api_key: Option<String>,

        /// Enable bbox fill (experimental, requires GEMINI_API_KEY)
        #[arg(long)]
        bbox_fill: bool,

        /// Emit a searchable PDF (image + invisible text layer)
        #[arg(long)]
        searchable_pdf: bool,

        /// TrueType font file for CJK/Unicode searchable PDF
        #[arg(long)]
        font_path: Option<PathBuf>,

        /// PostScript name for the embedded font (auto-detected from font file if omitted)
        #[arg(long)]
        font_postscript_name: Option<String>,
    },
}

fn main() -> Result<()> {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();

    let cli = Cli::parse();

    match cli.command {
        // No command = launch GUI
        None => {
            gui::run_gui().map_err(|e| anyhow::anyhow!("GUI error: {}", e))?;
        }
        // CLI mode
        Some(Commands::Run {
            input,
            output,
            dpi,
            export,
            force,
            google_api_key,
            gemini_api_key,
            bbox_fill,
            searchable_pdf,
            font_path,
            font_postscript_name,
        }) => {
            // Early validation: --bbox-fill requires GEMINI_API_KEY
            if bbox_fill && gemini_api_key.is_none() && std::env::var("GEMINI_API_KEY").is_err() {
                eprintln!("Error: --bbox-fill requires GEMINI_API_KEY");
                eprintln!("  Set the environment variable: export GEMINI_API_KEY=\"your_key\"");
                eprintln!("  Or pass it via: --gemini-api-key <KEY>");
                std::process::exit(1);
            }

            let rt = tokio::runtime::Runtime::new()?;
            rt.block_on(async {
                let export_formats: Vec<String> = export
                    .split(',')
                    .map(|s| s.trim().to_lowercase())
                    .filter(|s| !s.is_empty())
                    .collect();

                let options = pipeline::RunOptions {
                    dpi,
                    export_formats,
                    force,
                    ocr_engine: pipeline::OcrEngine::GoogleVision,
                    google_api_key,
                    use_gemini: true,
                    gemini_api_key,
                    app_id: None,
                    app_key: None,
                    bbox_fill_enabled: bbox_fill,
                    emit_searchable_pdf: searchable_pdf,
                    font_path,
                    font_postscript_name,
                };

                match pipeline::run(&output, &input, options).await {
                    Ok(result) => {
                        println!("OK: OCR completed successfully");
                        println!("  Job ID: {}", result.job_id);
                        println!("  Job dir: {}", result.job_dir.display());
                        if let Some(text_preview) = result.text_preview {
                            println!("  Preview: {}...", text_preview);
                        }
                        if result.gemini_formatted.is_some() {
                            println!("  Gemini formatting: OK");
                        }
                    }
                    Err(e) => {
                        eprintln!("Error: OCR failed: {}", e);
                        std::process::exit(1);
                    }
                }
            });
        }
    }

    Ok(())
}
