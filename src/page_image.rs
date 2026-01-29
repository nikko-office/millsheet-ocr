//! Page Image Provider
//!
//! 仕様: spec/40_bbox_filler_api.md (PageImageProvider セクション)
//!
//! BBox Fill 処理に必要なページ画像を取得する抽象レイヤー。
//! 画像の取得元（PDF、ファイル、メモリ等）を隠蔽し、
//! テスト容易性と拡張性を確保する。

use async_trait::async_trait;
use base64::{engine::general_purpose::STANDARD, Engine};
use std::collections::HashMap;
use thiserror::Error;

// ============================================================================
// Image Format
// ============================================================================

/// 画像フォーマット
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageFormat {
    Png,
    Jpeg,
}

impl ImageFormat {
    /// MIME type を返す
    pub fn mime_type(&self) -> &'static str {
        match self {
            ImageFormat::Png => "image/png",
            ImageFormat::Jpeg => "image/jpeg",
        }
    }
}

// ============================================================================
// Page Image
// ============================================================================

/// ページ画像データ
///
/// `data` フィールドは PNG または JPEG の **エンコード済みバイト列** を保持する。
/// 生のピクセルデータではなく、そのまま base64 エンコードして API に送信可能な形式。
#[derive(Debug, Clone)]
pub struct PageImage {
    /// ページインデックス（0-based）
    pub page_index: u32,
    /// 画像幅（ピクセル）
    pub width_px: u32,
    /// 画像高さ（ピクセル）
    pub height_px: u32,
    /// DPI（dots per inch）
    pub dpi: u32,
    /// 画像フォーマット
    pub format: ImageFormat,
    /// 画像データ（PNG/JPEG エンコード済みバイト列）
    pub data: Vec<u8>,
}

impl PageImage {
    /// Base64 エンコード（API 送信用）
    pub fn to_base64(&self) -> String {
        STANDARD.encode(&self.data)
    }

    /// data URI 形式で返す（デバッグ用）
    pub fn to_data_uri(&self) -> String {
        format!(
            "data:{};base64,{}",
            self.format.mime_type(),
            self.to_base64()
        )
    }
}

// ============================================================================
// Errors
// ============================================================================

/// ページ画像取得エラー
#[derive(Debug, Error)]
pub enum PageImageError {
    /// 指定ページが存在しない
    #[error("Page not found: {0}")]
    PageNotFound(u32),

    /// 入力画像ファイルが見つからない（input.png/jpg/jpeg のいずれも存在しない）
    #[error("Input image not found in job directory: {0}")]
    InputImageNotFound(String),

    /// 画像抽出に失敗
    #[error("Image extraction failed: {0}")]
    ExtractionFailed(String),

    /// IO エラー
    #[error("IO error: {0}")]
    IoError(#[from] std::io::Error),

    /// その他
    #[error("{0}")]
    Other(String),
}

// ============================================================================
// PageImageProvider Trait
// ============================================================================

/// ページ画像プロバイダー
///
/// BBox Fill 処理に必要なページ画像を提供する抽象インターフェース。
/// 実装例:
/// - `MockPageImageProvider`: テスト用
/// - `InMemoryPageImageProvider`: GUI 用（読み込み済み画像）
/// - `PdfPageImageProvider`: PDF からの抽出
#[async_trait]
pub trait PageImageProvider: Send + Sync {
    /// 指定ページの画像を取得
    ///
    /// # Arguments
    /// - `page_index`: 0-based ページインデックス
    ///
    /// # Returns
    /// - `Ok(PageImage)`: 画像データ
    /// - `Err(PageImageError::PageNotFound)`: ページが存在しない
    /// - `Err(...)`: その他のエラー
    async fn get_page_image(&self, page_index: u32) -> Result<PageImage, PageImageError>;

    /// 利用可能なページ数を返す
    fn page_count(&self) -> u32;
}

// ============================================================================
// Mock Implementation
// ============================================================================

/// テスト用モック実装
///
/// 事前に設定した画像データを返す。
pub struct MockPageImageProvider {
    images: HashMap<u32, PageImage>,
}

impl MockPageImageProvider {
    /// 空のプロバイダーを作成
    pub fn new() -> Self {
        Self {
            images: HashMap::new(),
        }
    }

    /// ページ画像を追加
    pub fn add_page(&mut self, page: PageImage) {
        self.images.insert(page.page_index, page);
    }

    /// ダミー画像を追加（テスト用）
    ///
    /// 指定サイズの最小限の PNG データを生成
    pub fn add_dummy_page(&mut self, page_index: u32, width: u32, height: u32, dpi: u32) {
        // 最小限の PNG ヘッダー（1x1 透明ピクセル）
        // 実際のテストでは画像内容は重要ではない
        let dummy_png: Vec<u8> = vec![
            0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, // PNG signature
            0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52, // IHDR chunk
            0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, // 1x1
            0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4, 0x89, // RGBA
            0x00, 0x00, 0x00, 0x0A, 0x49, 0x44, 0x41, 0x54, // IDAT chunk
            0x78, 0x9C, 0x63, 0x00, 0x01, 0x00, 0x00, 0x05, 0x00, 0x01,
            0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, // IEND chunk
            0xAE, 0x42, 0x60, 0x82,
        ];

        self.images.insert(
            page_index,
            PageImage {
                page_index,
                width_px: width,
                height_px: height,
                dpi,
                format: ImageFormat::Png,
                data: dummy_png,
            },
        );
    }
}

impl Default for MockPageImageProvider {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl PageImageProvider for MockPageImageProvider {
    async fn get_page_image(&self, page_index: u32) -> Result<PageImage, PageImageError> {
        self.images
            .get(&page_index)
            .cloned()
            .ok_or(PageImageError::PageNotFound(page_index))
    }

    fn page_count(&self) -> u32 {
        self.images.len() as u32
    }
}

// ============================================================================
// InMemory Implementation
// ============================================================================

/// メモリ上の画像リストから提供（GUI 用）
pub struct InMemoryPageImageProvider {
    images: Vec<PageImage>,
}

impl InMemoryPageImageProvider {
    pub fn new(images: Vec<PageImage>) -> Self {
        Self { images }
    }
}

#[async_trait]
impl PageImageProvider for InMemoryPageImageProvider {
    async fn get_page_image(&self, page_index: u32) -> Result<PageImage, PageImageError> {
        self.images
            .iter()
            .find(|p| p.page_index == page_index)
            .cloned()
            .ok_or(PageImageError::PageNotFound(page_index))
    }

    fn page_count(&self) -> u32 {
        self.images.len() as u32
    }
}

// ============================================================================
// File-based Implementation (for CLI pipeline)
// ============================================================================

/// ファイルベースのページ画像プロバイダー
///
/// job ディレクトリ内の画像ファイルから提供。
/// 単一ページ（input.png/jpg/jpeg）のみサポート。
pub struct FilePageImageProvider {
    images: Vec<PageImage>,
}

impl FilePageImageProvider {
    /// job ディレクトリから作成
    ///
    /// input.png, input.jpg, input.jpeg のいずれかを探索して読み込む。
    /// 見つからない場合は InputImageNotFound を返す。
    pub fn from_job_dir(
        job_dir: &std::path::Path,
        width_px: u32,
        height_px: u32,
        dpi: u32,
    ) -> Result<Self, PageImageError> {
        // 候補ファイルを優先順で探索
        let candidates = [
            ("input.png", ImageFormat::Png),
            ("input.jpg", ImageFormat::Jpeg),
            ("input.jpeg", ImageFormat::Jpeg),
        ];

        for (filename, format) in candidates {
            let path = job_dir.join(filename);
            if path.exists() {
                let data = std::fs::read(&path)?;
                let images = vec![PageImage {
                    page_index: 0,
                    width_px,
                    height_px,
                    dpi,
                    format,
                    data,
                }];
                return Ok(Self { images });
            }
        }

        // どれも見つからない場合
        Err(PageImageError::InputImageNotFound(job_dir.display().to_string()))
    }
}

#[async_trait]
impl PageImageProvider for FilePageImageProvider {
    async fn get_page_image(&self, page_index: u32) -> Result<PageImage, PageImageError> {
        self.images
            .iter()
            .find(|p| p.page_index == page_index)
            .cloned()
            .ok_or(PageImageError::PageNotFound(page_index))
    }

    fn page_count(&self) -> u32 {
        self.images.len() as u32
    }
}

// ============================================================================
// Tests
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_page_image_to_base64() {
        let page = PageImage {
            page_index: 0,
            width_px: 100,
            height_px: 100,
            dpi: 200,
            format: ImageFormat::Png,
            data: vec![0x89, 0x50, 0x4E, 0x47], // PNG signature start
        };

        let base64 = page.to_base64();
        assert!(!base64.is_empty());

        // Decode and verify
        let decoded = STANDARD.decode(&base64).unwrap();
        assert_eq!(decoded, vec![0x89, 0x50, 0x4E, 0x47]);
    }

    #[test]
    fn test_image_format_mime_type() {
        assert_eq!(ImageFormat::Png.mime_type(), "image/png");
        assert_eq!(ImageFormat::Jpeg.mime_type(), "image/jpeg");
    }

    #[tokio::test]
    async fn test_mock_provider_get_page() {
        let mut provider = MockPageImageProvider::new();
        provider.add_dummy_page(0, 1654, 2339, 200);

        let page = provider.get_page_image(0).await.unwrap();
        assert_eq!(page.page_index, 0);
        assert_eq!(page.width_px, 1654);
        assert_eq!(page.dpi, 200);
    }

    #[tokio::test]
    async fn test_mock_provider_page_not_found() {
        let provider = MockPageImageProvider::new();

        let result = provider.get_page_image(0).await;
        assert!(matches!(result, Err(PageImageError::PageNotFound(0))));
    }

    #[tokio::test]
    async fn test_in_memory_provider() {
        let images = vec![
            PageImage {
                page_index: 0,
                width_px: 100,
                height_px: 100,
                dpi: 200,
                format: ImageFormat::Png,
                data: vec![],
            },
            PageImage {
                page_index: 1,
                width_px: 200,
                height_px: 200,
                dpi: 200,
                format: ImageFormat::Png,
                data: vec![],
            },
        ];

        let provider = InMemoryPageImageProvider::new(images);

        assert_eq!(provider.page_count(), 2);

        let page0 = provider.get_page_image(0).await.unwrap();
        assert_eq!(page0.width_px, 100);

        let page1 = provider.get_page_image(1).await.unwrap();
        assert_eq!(page1.width_px, 200);

        assert!(provider.get_page_image(2).await.is_err());
    }
}
