//! Mathpix OCR API Adapter
//!
//! **Legacy Engine - ビルド可・実行不可（移行TODO）**
//!
//! このモジュールは旧スキーマを使用しており、ocr_schema.rs への移行が必要です。
//! 現在はスタブ実装で、実行時にエラーを返します。
//!
//! 仕様: spec/20_mathpix_adapter.md

use anyhow::{bail, Result};
use std::path::Path;

/// Mathpix API クライアント（スタブ）
pub struct MathpixClient {
    _app_id: String,
    _app_key: String,
}

impl MathpixClient {
    /// 新しいクライアントを作成
    pub fn new(app_id: String, app_key: String) -> Self {
        Self {
            _app_id: app_id,
            _app_key: app_key,
        }
    }

    /// 画像ファイルを OCR（スタブ - 未実装）
    ///
    /// # Errors
    ///
    /// 常に `Err` を返します。ocr_schema.rs への移行が必要です。
    pub async fn ocr_image(&self, _image_path: &Path) -> Result<()> {
        bail!("MathpixClient は未移行です。ocr_schema.rs への移行が必要です。")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_client_creation() {
        let client = MathpixClient::new("test_id".to_string(), "test_key".to_string());
        // スタブなのでフィールドへの直接アクセスはできない
        assert!(std::mem::size_of_val(&client) > 0);
    }
}
