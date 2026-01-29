//! BBox Filler モジュール
//!
//! 仕様: spec/40_bbox_filler_api.md
//!
//! OCR で bbox が取得できなかった要素に対して、
//! 原本PDF/画像と照合し bbox を後付けで埋める。
//!
//! ## 処理フロー
//!
//! ```text
//! 1. collect
//!    - OcrDocument から bbox == None の要素を収集
//!    - ElementId で一意に識別
//!    ↓
//! 2. inference（ページ単位）
//!    - 各ページについて BBoxFillRequest を構築
//!    - 推論エンジンへ送信
//!    ↓
//! 3. apply
//!    - レスポンスの bbox をバリデーション
//!    - reject / clamp / skip を判定
//!    - valid な bbox を OcrDocument に適用
//! ```
//!
//! ## 使用例
//!
//! ```rust,ignore
//! use bbox_fill::{fill_bboxes, BBoxFillOptions};
//! use bbox_fill::inference_client::GeminiBBoxFiller;
//!
//! let filler = GeminiBBoxFiller::new(api_key);
//! let opts = BBoxFillOptions::default();
//! let (updated_doc, result) = fill_bboxes(doc, &filler, &opts, &page_images).await?;
//! ```

pub mod apply;
pub mod collect;
pub mod inference_client;

#[cfg(test)]
pub mod test_factory;

use crate::ocr_schema::{BBoxApplyResult, BBoxFillOptions, BBoxFillRequest, BBoxFillResponse, OcrDocument};
use crate::page_image::{PageImageError, PageImageProvider};
use inference_client::{BBoxFiller, FillClientError};
use std::sync::Arc;
use tokio::sync::Semaphore;

/// BBox 補完の全体結果
#[derive(Debug, Default)]
pub struct FillResult {
    /// 適用統計
    pub apply_result: BBoxApplyResult,
    /// 収集された欠損要素数
    pub collected_count: usize,
    /// 推論リクエスト数
    pub request_count: usize,
    /// 推論エラー
    pub inference_errors: Vec<String>,
}

/// ドキュメントの bbox 欠損を補完
///
/// # Arguments
/// - `doc`: 補完対象のドキュメント
/// - `filler`: 推論クライアント
/// - `opts`: 補完オプション
/// - `image_provider`: ページ画像プロバイダー
///
/// # Returns
/// - 補完後のドキュメント
/// - 補完結果の統計
pub async fn fill_bboxes(
    mut doc: OcrDocument,
    filler: &dyn BBoxFiller,
    opts: &BBoxFillOptions,
    image_provider: &dyn PageImageProvider,
) -> Result<(OcrDocument, FillResult), FillClientError> {
    let mut result = FillResult::default();

    // 1. collect: bbox 欠損要素を収集
    let missing = collect::collect_missing_bboxes(&doc, opts);
    result.collected_count = missing.len();

    if missing.is_empty() {
        log::info!("No missing bboxes found");
        return Ok((doc, result));
    }

    log::info!("Found {} elements with missing bbox", missing.len());

    // 2. build requests: ページ単位でリクエストを構築
    let requests = collect::build_requests(&doc, missing);
    result.request_count = requests.len();

    // 3. ページ並列処理用の Semaphore
    let semaphore = Arc::new(Semaphore::new(opts.max_concurrent_pages));

    // 4. 各ページを並列処理
    let page_futures: Vec<_> = requests
        .into_iter()
        .map(|request| {
            let sem = Arc::clone(&semaphore);
            async move {
                let _permit = sem.acquire().await.expect("semaphore closed");
                process_page_request(request, filler, opts, image_provider).await
            }
        })
        .collect();

    // 全ページの結果を収集
    let page_results = futures::future::join_all(page_futures).await;

    // 5. 結果をマージ
    for page_result in page_results {
        match page_result {
            PageResult::Success(responses) => {
                for response in responses {
                    let apply_result = apply::apply_response(&mut doc, &response, opts);
                    result.apply_result.merge(&apply_result);
                }
            }
            PageResult::PartialSuccess { responses, errors } => {
                // 部分成功: 成功したレスポンスを適用
                for response in responses {
                    let apply_result = apply::apply_response(&mut doc, &response, opts);
                    result.apply_result.merge(&apply_result);
                }
                // エラーはログ記録（全失敗ではないので inference_errors には追加しない）
                for err in errors {
                    log::warn!("Partial failure: {}", err);
                }
            }
            PageResult::AllFailed { page_index, errors } => {
                // 全失敗: inference_errors に記録
                let error_msg = format!(
                    "Page {}: all {} requests failed: {}",
                    page_index,
                    errors.len(),
                    errors.join(", ")
                );
                log::error!("{}", error_msg);
                result.inference_errors.push(error_msg);
            }
            PageResult::ImageError { page_index, error } => {
                result.inference_errors.push(format!("Page {}: image error: {}", page_index, error));
            }
            PageResult::Skipped { page_index } => {
                log::warn!("Page {} skipped (no image)", page_index);
            }
        }
    }

    // 6. derive_line_from_tokens: オプションで Line bbox を Token から算出
    if opts.derive_line_from_tokens {
        derive_line_bboxes(&mut doc);
    }

    Ok((doc, result))
}

/// ページ処理結果
enum PageResult {
    /// 全リクエスト成功
    Success(Vec<BBoxFillResponse>),
    /// 部分成功（一部リクエストは失敗）
    PartialSuccess {
        responses: Vec<BBoxFillResponse>,
        errors: Vec<String>,
    },
    /// 全リクエスト失敗
    AllFailed {
        page_index: u32,
        errors: Vec<String>,
    },
    /// 画像取得エラー
    ImageError {
        page_index: u32,
        error: String,
    },
    /// スキップ（画像なし）
    Skipped {
        page_index: u32,
    },
}

/// 1ページ分のリクエストを処理（自動分割対応）
async fn process_page_request(
    mut request: BBoxFillRequest,
    filler: &dyn BBoxFiller,
    opts: &BBoxFillOptions,
    image_provider: &dyn PageImageProvider,
) -> PageResult {
    let page_index = request.page_index;

    // 画像を取得
    match image_provider.get_page_image(page_index).await {
        Ok(page_image) => {
            log::debug!(
                "Page {}: image dpi={}, page dimensions={}x{}",
                page_index,
                page_image.dpi,
                request.page_width_px,
                request.page_height_px
            );
            request.page_image_base64 = Some(page_image.to_base64());
        }
        Err(PageImageError::PageNotFound(idx)) => {
            return PageResult::Skipped { page_index: idx };
        }
        Err(e) => {
            return PageResult::ImageError {
                page_index,
                error: e.to_string(),
            };
        }
    }

    // ターゲット数が max_targets_per_request を超える場合は分割
    let targets = std::mem::take(&mut request.targets);
    let chunks: Vec<_> = targets
        .chunks(opts.max_targets_per_request)
        .map(|chunk| chunk.to_vec())
        .collect();

    let total_chunks = chunks.len();
    if total_chunks > 1 {
        log::info!(
            "Page {}: splitting {} targets into {} requests (max {} per request)",
            page_index,
            targets.len(),
            total_chunks,
            opts.max_targets_per_request
        );
    }

    // 各チャンクを推論
    let mut responses = Vec::new();
    let mut errors = Vec::new();

    for (chunk_idx, chunk_targets) in chunks.into_iter().enumerate() {
        let mut chunk_request = request.clone();
        chunk_request.targets = chunk_targets;

        match filler.fill(chunk_request).await {
            Ok(response) => {
                log::debug!(
                    "Page {} chunk {}/{}: {} hints, {} errors",
                    page_index,
                    chunk_idx + 1,
                    total_chunks,
                    response.hints.len(),
                    response.errors.len()
                );
                responses.push(response);
            }
            Err(e) => {
                let err_msg = format!("chunk {}/{}: {}", chunk_idx + 1, total_chunks, e);
                log::warn!("Page {} {}", page_index, err_msg);
                errors.push(err_msg);
            }
        }
    }

    // 結果判定
    if responses.is_empty() {
        PageResult::AllFailed {
            page_index,
            errors,
        }
    } else if errors.is_empty() {
        PageResult::Success(responses)
    } else {
        PageResult::PartialSuccess { responses, errors }
    }
}

/// Token の bbox から Line の bbox を算出
fn derive_line_bboxes(doc: &mut OcrDocument) {
    use crate::ocr_schema::BlockContent;

    for page in &mut doc.pages {
        for block in &mut page.blocks {
            if let BlockContent::Lines { lines } = &mut block.content {
                for line in lines {
                    if line.bbox.is_none() {
                        line.derive_bbox_from_tokens();
                    }
                }
            }
        }
    }
}

// ============================================================================
// Re-exports
// ============================================================================

pub use apply::apply_response;
pub use collect::{build_requests, collect_missing_bboxes};
pub use inference_client::GeminiBBoxFiller;

// ============================================================================
// Tests
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ocr_schema::*;
    use crate::page_image::MockPageImageProvider;
    use test_factory::*;

    #[tokio::test]
    async fn test_fill_bboxes_integration() {
        use inference_client::MockBBoxFiller;

        // ドキュメント準備: 1ページ、1トークン（bbox なし）
        let token_id = tok("target");
        let doc = DocBuilder::new()
            .page(
                PageBuilder::new().line(
                    LineBuilder::new(ln("1")).token_with_id(token_id.clone(), "φ12", None),
                ),
            )
            .build();

        // モックフィラー: token_id に対するレスポンスを設定
        let mut filler = MockBBoxFiller::new();
        filler.add_response(
            &token_id.0,
            BBoxHint {
                id: ElementId::Token(token_id.clone()),
                bbox: bbox(100.0, 200.0, 150.0, 220.0),
                confidence: 0.9,
                evidence: None,
            },
        );

        // ページ画像準備
        let mut image_provider = MockPageImageProvider::new();
        image_provider.add_dummy_page(0, 1654, 2339, 200);

        // 実行（Line は収集しない）
        let opts = BBoxFillOptions {
            fill_lines: false,
            ..Default::default()
        };
        let (updated_doc, result) = fill_bboxes(doc, &filler, &opts, &image_provider)
            .await
            .unwrap();

        // 検証
        assert_eq!(result.collected_count, 1); // Token のみ
        assert_eq!(result.apply_result.applied, 1);
        assert!(result.inference_errors.is_empty());

        // bbox が適用されている
        if let BlockContent::Lines { lines } = &updated_doc.pages[0].blocks[0].content {
            let applied_bbox = lines[0].tokens[0].bbox.unwrap();
            assert_eq!(applied_bbox.x0, 100.0);
            assert_eq!(applied_bbox.y0, 200.0);
        } else {
            panic!("Expected Lines content");
        }
    }

    #[tokio::test]
    async fn test_fill_bboxes_no_missing() {
        use inference_client::MockBBoxFiller;

        // 全て bbox ありのドキュメント
        let doc = DocBuilder::new()
            .page(
                PageBuilder::new().line(
                    LineBuilder::auto()
                        .bbox(bbox(0.0, 0.0, 100.0, 20.0))
                        .token("test", Some(bbox(0.0, 0.0, 100.0, 20.0))),
                ),
            )
            .build();

        let filler = MockBBoxFiller::new();
        let image_provider = MockPageImageProvider::new();
        let opts = BBoxFillOptions::default();

        let (_, result) = fill_bboxes(doc, &filler, &opts, &image_provider)
            .await
            .unwrap();

        assert_eq!(result.collected_count, 0);
        assert_eq!(result.request_count, 0);
    }

    #[tokio::test]
    async fn test_fill_bboxes_partial_failure() {
        use inference_client::MockBBoxFiller;

        // 2つの Token（両方 bbox なし）、1つだけレスポンスを設定
        let token1_id = tok("found");
        let token2_id = tok("not_found");
        let doc = DocBuilder::new()
            .page(
                PageBuilder::new().line(
                    LineBuilder::new(ln("1"))
                        .token_with_id(token1_id.clone(), "A", None)
                        .token_with_id(token2_id.clone(), "B", None),
                ),
            )
            .build();

        // token1 のみレスポンスを設定
        let mut filler = MockBBoxFiller::new();
        filler.add_response(
            &token1_id.0,
            BBoxHint {
                id: ElementId::Token(token1_id.clone()),
                bbox: bbox(10.0, 20.0, 50.0, 40.0),
                confidence: 0.9,
                evidence: None,
            },
        );

        let mut image_provider = MockPageImageProvider::new();
        image_provider.add_dummy_page(0, 1654, 2339, 200);

        let opts = BBoxFillOptions {
            fill_lines: false,
            ..Default::default()
        };
        let (updated_doc, result) = fill_bboxes(doc, &filler, &opts, &image_provider)
            .await
            .unwrap();

        // 2 tokens collected, 1 hint returned (and applied), 1 error (not a hint)
        // Note: rejected_no_match counts hints that don't match doc elements,
        // not targets the filler couldn't find (those go to response.errors)
        assert_eq!(result.collected_count, 2);
        assert_eq!(result.apply_result.applied, 1);
        assert_eq!(result.apply_result.rejected_no_match, 0);

        // token1 のみ bbox あり
        if let BlockContent::Lines { lines } = &updated_doc.pages[0].blocks[0].content {
            assert!(lines[0].tokens[0].bbox.is_some());
            assert!(lines[0].tokens[1].bbox.is_none());
        }
    }

    #[test]
    fn test_derive_line_bboxes() {
        // 2 tokens with bbox, line without bbox
        let mut doc = DocBuilder::new()
            .page(
                PageBuilder::new().line(
                    LineBuilder::auto()
                        .token("A", Some(bbox(0.0, 0.0, 50.0, 20.0)))
                        .token("B", Some(bbox(50.0, 5.0, 100.0, 25.0))),
                ),
            )
            .build();

        derive_line_bboxes(&mut doc);

        // Line の bbox が Token から算出されている
        if let BlockContent::Lines { lines } = &doc.pages[0].blocks[0].content {
            let line_bbox = lines[0].bbox.unwrap();
            assert_eq!(line_bbox.x0, 0.0);
            assert_eq!(line_bbox.y0, 0.0);
            assert_eq!(line_bbox.x1, 100.0);
            assert_eq!(line_bbox.y1, 25.0);
        }
    }

    /// max_targets_per_request を超えると自動分割される
    #[tokio::test]
    async fn test_fill_bboxes_auto_split() {
        use inference_client::MockBBoxFiller;

        // 60個のトークン（bbox なし）を作成
        let mut line_builder = LineBuilder::new(ln("1"));
        let mut filler = MockBBoxFiller::new();

        for i in 0..60 {
            let token_id = tok(&format!("t{}", i));
            line_builder = line_builder.token_with_id(token_id.clone(), &format!("T{}", i), None);

            // レスポンス設定
            filler.add_response(
                &token_id.0,
                BBoxHint {
                    id: ElementId::Token(token_id.clone()),
                    bbox: bbox(i as f32 * 10.0, 0.0, (i + 1) as f32 * 10.0, 20.0),
                    confidence: 0.9,
                    evidence: None,
                },
            );
        }

        let doc = DocBuilder::new().page(PageBuilder::new().line(line_builder)).build();

        let mut image_provider = MockPageImageProvider::new();
        image_provider.add_dummy_page(0, 1654, 2339, 200);

        // max_targets_per_request=30 で 60 targets -> 2回呼び出し
        let opts = BBoxFillOptions {
            fill_lines: false,
            max_targets_per_request: 30,
            ..Default::default()
        };

        let (_, result) = fill_bboxes(doc, &filler, &opts, &image_provider)
            .await
            .unwrap();

        // 検証: 60 collected, 2回 filler 呼び出し
        assert_eq!(result.collected_count, 60);
        assert_eq!(filler.get_call_count(), 2);
        assert_eq!(result.apply_result.applied, 60);
        assert!(result.inference_errors.is_empty());
    }

    /// max_concurrent_pages=1 で順次処理される
    #[tokio::test]
    async fn test_fill_bboxes_concurrency_limit() {
        use inference_client::MockBBoxFiller;

        // 3ページ、各1トークン
        let mut doc_builder = DocBuilder::new();
        let mut filler = MockBBoxFiller::new();

        for page_idx in 0..3 {
            let token_id = tok(&format!("p{}", page_idx));
            doc_builder = doc_builder.page(
                PageBuilder::new()
                    .line(LineBuilder::new(ln(&format!("p{}", page_idx)))
                        .token_with_id(token_id.clone(), &format!("P{}", page_idx), None)),
            );
            filler.add_response(
                &token_id.0,
                BBoxHint {
                    id: ElementId::Token(token_id.clone()),
                    bbox: bbox(0.0, 0.0, 100.0, 20.0),
                    confidence: 0.9,
                    evidence: None,
                },
            );
        }

        let doc = doc_builder.build();

        let mut image_provider = MockPageImageProvider::new();
        for i in 0..3 {
            image_provider.add_dummy_page(i, 1654, 2339, 200);
        }

        // max_concurrent_pages=1
        let opts = BBoxFillOptions {
            fill_lines: false,
            max_concurrent_pages: 1,
            ..Default::default()
        };

        let (_, result) = fill_bboxes(doc, &filler, &opts, &image_provider)
            .await
            .unwrap();

        // 3ページ分処理完了
        assert_eq!(result.collected_count, 3);
        assert_eq!(result.request_count, 3);
        assert_eq!(filler.get_call_count(), 3);
        assert_eq!(result.apply_result.applied, 3);
    }

    /// 分割リクエストの部分失敗: 成功した分は適用される
    #[tokio::test]
    async fn test_fill_bboxes_split_partial_failure() {
        use inference_client::MockBBoxFiller;

        // 60個のトークン -> 2分割 (30 + 30)
        let mut line_builder = LineBuilder::new(ln("1"));
        let mut filler = MockBBoxFiller::new();

        for i in 0..60 {
            let token_id = tok(&format!("t{}", i));
            line_builder = line_builder.token_with_id(token_id.clone(), &format!("T{}", i), None);

            filler.add_response(
                &token_id.0,
                BBoxHint {
                    id: ElementId::Token(token_id.clone()),
                    bbox: bbox(i as f32 * 10.0, 0.0, (i + 1) as f32 * 10.0, 20.0),
                    confidence: 0.9,
                    evidence: None,
                },
            );
        }

        // 2回目の呼び出しで失敗させる
        filler.fail_on_calls = vec![2];

        let doc = DocBuilder::new().page(PageBuilder::new().line(line_builder)).build();

        let mut image_provider = MockPageImageProvider::new();
        image_provider.add_dummy_page(0, 1654, 2339, 200);

        let opts = BBoxFillOptions {
            fill_lines: false,
            max_targets_per_request: 30,
            ..Default::default()
        };

        let (_, result) = fill_bboxes(doc, &filler, &opts, &image_provider)
            .await
            .unwrap();

        // 2回呼び出し、1回目成功(30適用)、2回目失敗
        assert_eq!(filler.get_call_count(), 2);
        assert_eq!(result.apply_result.applied, 30);
        // 部分失敗なので inference_errors には記録されない
        assert!(result.inference_errors.is_empty());
    }

    /// 全分割が失敗した場合は inference_errors に記録
    #[tokio::test]
    async fn test_fill_bboxes_split_all_failed() {
        use inference_client::MockBBoxFiller;

        // 60個のトークン -> 2分割
        let mut line_builder = LineBuilder::new(ln("1"));
        let mut filler = MockBBoxFiller::new();

        for i in 0..60 {
            let token_id = tok(&format!("t{}", i));
            line_builder = line_builder.token_with_id(token_id.clone(), &format!("T{}", i), None);
            // レスポンスは設定するが、両方失敗させる
            filler.add_response(
                &token_id.0,
                BBoxHint {
                    id: ElementId::Token(token_id.clone()),
                    bbox: bbox(0.0, 0.0, 10.0, 10.0),
                    confidence: 0.9,
                    evidence: None,
                },
            );
        }

        // 両方の呼び出しで失敗
        filler.fail_on_calls = vec![1, 2];

        let doc = DocBuilder::new().page(PageBuilder::new().line(line_builder)).build();

        let mut image_provider = MockPageImageProvider::new();
        image_provider.add_dummy_page(0, 1654, 2339, 200);

        let opts = BBoxFillOptions {
            fill_lines: false,
            max_targets_per_request: 30,
            ..Default::default()
        };

        let (_, result) = fill_bboxes(doc, &filler, &opts, &image_provider)
            .await
            .unwrap();

        // 2回呼び出し、両方失敗
        assert_eq!(filler.get_call_count(), 2);
        assert_eq!(result.apply_result.applied, 0);
        // 全失敗なので inference_errors に記録
        assert_eq!(result.inference_errors.len(), 1);
        assert!(result.inference_errors[0].contains("all 2 requests failed"));
    }

    /// Pipeline integration smoke test: adapter + bbox_fill
    #[tokio::test]
    async fn test_pipeline_integration_smoke() {
        use crate::adapter;
        use crate::ocr_schema::SourceRef;
        use inference_client::MockBBoxFiller;

        // Simulate legacy OCR response from Google Vision
        let legacy_response = serde_json::json!({
            "text": "φ12 R5\nM6 x 20",
            "confidence": 0.95
        });

        // Convert to OcrDocument
        let source = SourceRef {
            filename: Some("test.png".to_string()),
            mime: "image/png".to_string(),
            sha256: None,
        };
        let doc = adapter::import_from_legacy(&legacy_response, source, "google_vision").unwrap();

        // Verify adapter created proper structure
        assert_eq!(doc.pages.len(), 1);
        let page = &doc.pages[0];
        assert_eq!(page.page_index, 0);
        assert!(page.blocks.len() > 0);

        // Count tokens without bbox
        let mut token_count = 0;
        for block in &page.blocks {
            if let BlockContent::Lines { lines } = &block.content {
                for line in lines {
                    for token in &line.tokens {
                        if token.bbox.is_none() {
                            token_count += 1;
                        }
                    }
                }
            }
        }
        assert!(token_count > 0, "Should have tokens without bbox");

        // Setup mock filler - return bbox for first token only
        let mut filler = MockBBoxFiller::new();
        // Don't set any responses - all will be "not found" which is fine for smoke test

        // Setup mock image provider
        let mut image_provider = MockPageImageProvider::new();
        image_provider.add_dummy_page(0, 1654, 2339, 200);

        // Run bbox_fill
        let opts = BBoxFillOptions::default();
        let (updated_doc, result) = fill_bboxes(doc, &filler, &opts, &image_provider)
            .await
            .unwrap();

        // Verify result structure
        assert_eq!(result.request_count, 1); // 1 page
        assert!(filler.get_call_count() > 0); // filler was called
        assert_eq!(updated_doc.pages.len(), 1); // document structure preserved
    }
}
