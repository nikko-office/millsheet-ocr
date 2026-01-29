//! 日本語 Markdown Adapter
//!
//! **Legacy Engine - ビルド可・実行不可（移行TODO）**
//!
//! このモジュールは旧スキーマを使用しており、ocr_schema.rs への移行が必要です。
//! 現在はスタブ実装で、実行時にエラーを返します。
//!
//! 仕様: spec/30_jpn_md_adapter.md

use anyhow::{bail, Result};

/// OCR結果を日本語Markdownに整形（スタブ - 未実装）
///
/// # Errors
///
/// 常に `Err` を返します。ocr_schema.rs への移行が必要です。
pub fn format_to_markdown(_ocr_text: &str) -> Result<String> {
    bail!("format_to_markdown は未移行です。ocr_schema.rs への移行が必要です。")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_format_returns_error() {
        let result = format_to_markdown("test");
        assert!(result.is_err());
    }
}
