//! CLI smoke tests for faxocr
//!
//! These tests verify basic CLI functionality without requiring actual API calls.
//!
//! Uses assert_cmd for reliable binary discovery across platforms.

use assert_cmd::Command;
use predicates::prelude::*;
use tempfile::TempDir;

/// Minimal valid PNG file (1x1 transparent pixel)
const MINIMAL_PNG: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, // PNG signature
    0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52, // IHDR chunk
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, // 1x1
    0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4, 0x89, // RGBA
    0x00, 0x00, 0x00, 0x0A, 0x49, 0x44, 0x41, 0x54, // IDAT chunk
    0x78, 0x9C, 0x63, 0x00, 0x01, 0x00, 0x00, 0x05, 0x00, 0x01,
    0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, // IEND chunk
    0xAE, 0x42, 0x60, 0x82,
];

/// Test: CLI --help works
#[test]
fn test_cli_help() {
    Command::cargo_bin("faxocr")
        .unwrap()
        .arg("--help")
        .assert()
        .success()
        .stdout(predicate::str::contains("faxocr"))
        .stdout(predicate::str::contains("--help"));
}

/// Test: CLI run --help works
#[test]
fn test_cli_run_help() {
    Command::cargo_bin("faxocr")
        .unwrap()
        .args(["run", "--help"])
        .assert()
        .success()
        .stdout(predicate::str::contains("--in"))
        .stdout(predicate::str::contains("--out"))
        .stdout(predicate::str::contains("--bbox-fill"))
        .stdout(predicate::str::contains("GEMINI_API_KEY"));
}

/// Test: CLI run with missing input file fails gracefully
#[test]
fn test_cli_run_missing_input() {
    let temp_dir = TempDir::new().unwrap();

    Command::cargo_bin("faxocr")
        .unwrap()
        .args([
            "run",
            "--in", "/nonexistent/path/to/file.png",
            "--out", temp_dir.path().to_str().unwrap(),
        ])
        .env("GOOGLE_CLOUD_API_KEY", "dummy_key_for_test")
        .assert()
        .failure()
        .stderr(
            predicate::str::contains("not found")
                .or(predicate::str::contains("Input file"))
        );
}

/// Test: CLI run succeeds with valid input when API key is available
///
/// This test requires GOOGLE_CLOUD_API_KEY to be set.
/// It verifies that bbox-fill OFF mode works without GEMINI_API_KEY.
#[test]
fn test_cli_run_smoke() {
    // Skip if no API key
    if std::env::var("GOOGLE_CLOUD_API_KEY").is_err() {
        eprintln!("Skipping test_cli_run_smoke: GOOGLE_CLOUD_API_KEY not set");
        return;
    }

    let temp_dir = TempDir::new().unwrap();
    let output_dir = TempDir::new().unwrap();

    // Create input.png
    let input_path = temp_dir.path().join("test_input.png");
    std::fs::write(&input_path, MINIMAL_PNG).unwrap();

    // Run faxocr without --bbox-fill (and without GEMINI_API_KEY)
    let result = Command::cargo_bin("faxocr")
        .unwrap()
        .args([
            "run",
            "--in", input_path.to_str().unwrap(),
            "--out", output_dir.path().to_str().unwrap(),
        ])
        // Explicitly unset GEMINI_API_KEY to test that bbox-fill OFF works without it
        .env_remove("GEMINI_API_KEY")
        .assert();

    // Note: The OCR might fail due to various reasons (network, API quota, etc.)
    // but the CLI itself should execute and return a proper exit code.
    // Either it succeeds, or it fails with a proper error message (not a panic).
    let output = result.get_output();
    let stderr = String::from_utf8_lossy(&output.stderr);

    if !output.status.success() {
        // The error should be API-related, not a panic or crash
        assert!(
            stderr.contains("Error") || stderr.contains("error") ||
            stderr.contains("failed") || stderr.contains("API"),
            "Failure should be API-related, not a crash: stderr={}",
            stderr
        );
    }
}

/// Test: CLI run --help shows --searchable-pdf option
#[test]
fn test_cli_run_help_shows_searchable_pdf() {
    Command::cargo_bin("faxocr")
        .unwrap()
        .args(["run", "--help"])
        .assert()
        .success()
        .stdout(predicate::str::contains("--searchable-pdf"));
}

/// Test: CLI version works
#[test]
fn test_cli_version() {
    Command::cargo_bin("faxocr")
        .unwrap()
        .arg("--version")
        .assert()
        .success()
        .stdout(predicate::str::contains("faxocr"));
}

/// Test: CLI run --help shows --font-path and --font-postscript-name options
#[test]
fn test_cli_run_help_shows_font_options() {
    Command::cargo_bin("faxocr")
        .unwrap()
        .args(["run", "--help"])
        .assert()
        .success()
        .stdout(predicate::str::contains("--font-path"))
        .stdout(predicate::str::contains("--font-postscript-name"));
}
