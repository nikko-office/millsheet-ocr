//! OCR Engines モジュール
//!
//! 各OCRエンジンのアダプター実装
//!
//! ## Legacy Engines
//!
//! `mathpix` と `jpn_markdown` は旧スキーマを使用しており、
//! `ocr_schema.rs` への移行が必要。
//!
//! **状態: ビルド可・実行不可（移行TODO）**
//!
//! - 有効化: `cargo build --features legacy_engines`
//! - 実行時は `Err` を返すスタブ実装
//! - 移行完了後に本実装へ置換予定

#[cfg(feature = "legacy_engines")]
pub mod mathpix;
#[cfg(feature = "legacy_engines")]
pub mod jpn_markdown;
