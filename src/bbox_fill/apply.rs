//! BBox 推論結果の適用
//!
//! 仕様: spec/40_bbox_filler_api.md
//!
//! 推論レスポンス (BBoxFillResponse) を OcrDocument に適用する。
//! - reject: 無効な bbox / ID不一致
//! - clamp: ページ外座標の切り詰め
//! - skip: 低信頼度
//!
//! **重要**: text は絶対に変更しない

use crate::ocr_schema::{
    BBox, BBoxApplyResult, BBoxFillInfo, BBoxFillOptions, BBoxFillResponse, BBoxHint,
    BlockContent, ElementId, ElementKind, OcrDocument,
};

/// 推論結果を OcrDocument に適用
///
/// # Arguments
/// - `doc`: 適用対象のドキュメント（mutに変更される）
/// - `response`: 推論APIからのレスポンス
/// - `opts`: 適用オプション
///
/// # Returns
/// - `BBoxApplyResult`: 適用結果の統計
pub fn apply_response(
    doc: &mut OcrDocument,
    response: &BBoxFillResponse,
    opts: &BBoxFillOptions,
) -> BBoxApplyResult {
    let mut result = BBoxApplyResult::default();

    // ページ情報を取得
    let page = match doc.pages.iter().find(|p| p.page_index == response.page_index) {
        Some(p) => p,
        None => return result, // ページが見つからない
    };
    let page_width = page.width_px as f32;
    let page_height = page.height_px as f32;

    // dry run の場合は適用せずに検証のみ
    if opts.dry_run {
        for hint in &response.hints {
            let validation = validate_hint(hint, page_width, page_height, opts.min_confidence);
            match validation {
                HintValidation::Valid => result.applied += 1,
                HintValidation::NeedClamp => result.clamped += 1,
                HintValidation::Reject(_) => result.rejected_invalid += 1,
                HintValidation::SkipLowConf => result.skipped_low_conf += 1,
            }
        }
        return result;
    }

    // 各 hint を適用
    for hint in &response.hints {
        let apply_result = apply_single_hint(doc, hint, page_width, page_height, opts);
        result.merge(&apply_result);
    }

    result
}

/// 1つの hint を適用
fn apply_single_hint(
    doc: &mut OcrDocument,
    hint: &BBoxHint,
    page_width: f32,
    page_height: f32,
    opts: &BBoxFillOptions,
) -> BBoxApplyResult {
    let mut result = BBoxApplyResult::default();

    // 1. バリデーション
    let validation = validate_hint(hint, page_width, page_height, opts.min_confidence);

    let final_bbox = match validation {
        HintValidation::Valid => hint.bbox,
        HintValidation::NeedClamp => {
            result.clamped += 1;
            hint.bbox.clamp_to_page(page_width, page_height)
        }
        HintValidation::Reject(reason) => {
            log::debug!("Rejected hint {}: {:?}", hint.id.as_str(), reason);
            result.rejected_invalid += 1;
            return result;
        }
        HintValidation::SkipLowConf => {
            log::debug!(
                "Skipped hint {} (confidence {} < {})",
                hint.id.as_str(),
                hint.confidence,
                opts.min_confidence
            );
            result.skipped_low_conf += 1;
            return result;
        }
    };

    // 2. ID でドキュメント内の要素を検索して適用
    let applied = apply_bbox_to_element(doc, &hint.id, final_bbox, hint.confidence);

    if applied {
        result.applied += 1;
    } else {
        log::debug!("No match for hint {}", hint.id.as_str());
        result.rejected_no_match += 1;
    }

    result
}

/// Hint のバリデーション結果
enum HintValidation {
    Valid,
    NeedClamp,
    Reject(RejectReason),
    SkipLowConf,
}

#[derive(Debug)]
enum RejectReason {
    InvalidXRange,
    InvalidYRange,
    NegativeCoordinate,
}

/// Hint をバリデーション
fn validate_hint(
    hint: &BBoxHint,
    page_width: f32,
    page_height: f32,
    min_confidence: f32,
) -> HintValidation {
    let bbox = &hint.bbox;

    // 信頼度チェック
    if hint.confidence < min_confidence {
        return HintValidation::SkipLowConf;
    }

    // 座標の基本バリデーション
    if bbox.x0 < 0.0 || bbox.y0 < 0.0 {
        return HintValidation::Reject(RejectReason::NegativeCoordinate);
    }

    if bbox.x0 >= bbox.x1 {
        return HintValidation::Reject(RejectReason::InvalidXRange);
    }

    if bbox.y0 >= bbox.y1 {
        return HintValidation::Reject(RejectReason::InvalidYRange);
    }

    // ページ境界チェック（clamp で対応可能）
    if bbox.x1 > page_width || bbox.y1 > page_height {
        return HintValidation::NeedClamp;
    }

    HintValidation::Valid
}

/// ドキュメント内の要素に bbox を適用
///
/// **重要**: text は変更しない
fn apply_bbox_to_element(
    doc: &mut OcrDocument,
    id: &ElementId,
    bbox: BBox,
    confidence: f32,
) -> bool {
    let fill_info = BBoxFillInfo {
        engine: "gemini-vision".to_string(), // TODO: 実際のエンジン名を渡す
        filled_at: chrono::Utc::now().to_rfc3339(),
        original_confidence: confidence,
    };

    match id {
        ElementId::Token(token_id) => {
            apply_bbox_to_token(doc, token_id, bbox, fill_info)
        }
        ElementId::Line(line_id) => {
            apply_bbox_to_line(doc, line_id, bbox)
        }
        ElementId::Cell(cell_id) => {
            apply_bbox_to_cell(doc, cell_id, bbox)
        }
    }
}

/// Token に bbox を適用
fn apply_bbox_to_token(
    doc: &mut OcrDocument,
    token_id: &crate::ocr_schema::TokenId,
    bbox: BBox,
    fill_info: BBoxFillInfo,
) -> bool {
    for page in &mut doc.pages {
        for block in &mut page.blocks {
            if let BlockContent::Lines { lines } = &mut block.content {
                for line in lines {
                    for token in &mut line.tokens {
                        if &token.id == token_id {
                            // bbox を更新
                            token.bbox = Some(bbox);
                            // provenance に fill 情報を追加
                            token.provenance.bbox_filled_by = Some(fill_info);
                            // NOTE: token.text は変更しない
                            return true;
                        }
                    }
                }
            }
            // Table 内の Token もチェック
            if let BlockContent::Table { table } = &mut block.content {
                for row in &mut table.rows {
                    for cell in &mut row.cells {
                        for token in &mut cell.tokens {
                            if &token.id == token_id {
                                token.bbox = Some(bbox);
                                token.provenance.bbox_filled_by = Some(fill_info);
                                return true;
                            }
                        }
                    }
                }
            }
        }
    }
    false
}

/// Line に bbox を適用
fn apply_bbox_to_line(
    doc: &mut OcrDocument,
    line_id: &crate::ocr_schema::LineId,
    bbox: BBox,
) -> bool {
    for page in &mut doc.pages {
        for block in &mut page.blocks {
            if let BlockContent::Lines { lines } = &mut block.content {
                for line in lines {
                    if &line.id == line_id {
                        line.bbox = Some(bbox);
                        // NOTE: line.text は変更しない
                        return true;
                    }
                }
            }
        }
    }
    false
}

/// Cell に bbox を適用
fn apply_bbox_to_cell(
    doc: &mut OcrDocument,
    cell_id: &crate::ocr_schema::CellId,
    bbox: BBox,
) -> bool {
    for page in &mut doc.pages {
        for block in &mut page.blocks {
            if let BlockContent::Table { table } = &mut block.content {
                for row in &mut table.rows {
                    for cell in &mut row.cells {
                        if &cell.id == cell_id {
                            cell.bbox = Some(bbox);
                            // NOTE: cell.text は変更しない
                            return true;
                        }
                    }
                }
            }
        }
    }
    false
}

// ============================================================================
// Tests
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bbox_fill::test_factory::*;
    use crate::ocr_schema::*;

    /// テスト用: 1トークンのドキュメントと ResponseBuilder を返す
    fn setup_single_token(token_id: TokenId, text: &str) -> (OcrDocument, String) {
        let doc = DocBuilder::new()
            .page(
                PageBuilder::new()
                    .line(LineBuilder::new(ln("1")).token_with_id(token_id, text, None)),
            )
            .build();
        let doc_id = doc.doc_id.clone();
        (doc, doc_id)
    }

    #[test]
    fn test_apply_valid_bbox() {
        let token_id = tok("target");
        let (mut doc, doc_id) = setup_single_token(token_id.clone(), "test");

        let response = ResponseBuilder::new(&doc_id, 0)
            .token_hint(token_id.clone(), bbox(10.0, 20.0, 100.0, 40.0), 0.9)
            .build();

        let opts = BBoxFillOptions::default();
        let result = apply_response(&mut doc, &response, &opts);

        assert_eq!(result.applied, 1);
        assert_eq!(result.rejected_invalid, 0);

        // bbox が適用されていることを確認
        if let BlockContent::Lines { lines } = &doc.pages[0].blocks[0].content {
            let applied_bbox = lines[0].tokens[0].bbox.unwrap();
            assert_eq!(applied_bbox.x0, 10.0);
            // text は変更されていない
            assert_eq!(lines[0].tokens[0].text, "test");
        } else {
            panic!("Expected Lines content");
        }
    }

    #[test]
    fn test_apply_reject_invalid_x_range() {
        let token_id = tok("target");
        let (mut doc, doc_id) = setup_single_token(token_id.clone(), "test");

        // x0 > x1 (invalid)
        let response = ResponseBuilder::new(&doc_id, 0)
            .token_hint(token_id, bbox(100.0, 20.0, 50.0, 40.0), 0.9)
            .build();

        let opts = BBoxFillOptions::default();
        let result = apply_response(&mut doc, &response, &opts);

        assert_eq!(result.applied, 0);
        assert_eq!(result.rejected_invalid, 1);
    }

    #[test]
    fn test_apply_reject_negative() {
        let token_id = tok("target");
        let (mut doc, doc_id) = setup_single_token(token_id.clone(), "test");

        // negative x0
        let response = ResponseBuilder::new(&doc_id, 0)
            .token_hint(token_id, bbox(-10.0, 20.0, 100.0, 40.0), 0.9)
            .build();

        let opts = BBoxFillOptions::default();
        let result = apply_response(&mut doc, &response, &opts);

        assert_eq!(result.applied, 0);
        assert_eq!(result.rejected_invalid, 1);
    }

    #[test]
    fn test_apply_clamp_overflow() {
        let token_id = tok("target");
        let (mut doc, doc_id) = setup_single_token(token_id.clone(), "test");

        // x1 > page_width (1654)
        let response = ResponseBuilder::new(&doc_id, 0)
            .token_hint(token_id, bbox(10.0, 20.0, 2000.0, 40.0), 0.9)
            .build();

        let opts = BBoxFillOptions::default();
        let result = apply_response(&mut doc, &response, &opts);

        assert_eq!(result.applied, 1);
        assert_eq!(result.clamped, 1);

        // clamp された bbox を確認
        if let BlockContent::Lines { lines } = &doc.pages[0].blocks[0].content {
            let applied_bbox = lines[0].tokens[0].bbox.unwrap();
            assert_eq!(applied_bbox.x1, 1654.0); // clamped to page_width
        }
    }

    #[test]
    fn test_apply_skip_low_confidence() {
        let token_id = tok("target");
        let (mut doc, doc_id) = setup_single_token(token_id.clone(), "test");

        // confidence 0.3 < min_confidence (0.65)
        let response = ResponseBuilder::new(&doc_id, 0)
            .token_hint(token_id, bbox(10.0, 20.0, 100.0, 40.0), 0.3)
            .build();

        let opts = BBoxFillOptions::default();
        let result = apply_response(&mut doc, &response, &opts);

        assert_eq!(result.applied, 0);
        assert_eq!(result.skipped_low_conf, 1);
    }

    #[test]
    fn test_apply_reject_unknown_id() {
        let token_id = tok("in_doc");
        let unknown_id = tok("not_in_doc");
        let (mut doc, doc_id) = setup_single_token(token_id, "test");

        // 存在しない ID を含む response
        let response = ResponseBuilder::new(&doc_id, 0)
            .token_hint(unknown_id, bbox(10.0, 20.0, 100.0, 40.0), 0.9)
            .build();

        let opts = BBoxFillOptions::default();
        let result = apply_response(&mut doc, &response, &opts);

        assert_eq!(result.applied, 0);
        assert_eq!(result.rejected_no_match, 1);
    }

    #[test]
    fn test_apply_does_not_change_text() {
        let token_id = tok("target");
        let original_text = "original_text";
        let (mut doc, doc_id) = setup_single_token(token_id.clone(), original_text);

        let response = ResponseBuilder::new(&doc_id, 0)
            .token_hint(token_id, bbox(10.0, 20.0, 100.0, 40.0), 0.9)
            .build();

        let opts = BBoxFillOptions::default();
        apply_response(&mut doc, &response, &opts);

        // text が変更されていないことを確認
        if let BlockContent::Lines { lines } = &doc.pages[0].blocks[0].content {
            assert_eq!(lines[0].tokens[0].text, original_text);
        }
    }

    #[test]
    fn test_apply_updates_provenance() {
        let token_id = tok("target");
        let (mut doc, doc_id) = setup_single_token(token_id.clone(), "test");

        let response = ResponseBuilder::new(&doc_id, 0)
            .token_hint(token_id, bbox(10.0, 20.0, 100.0, 40.0), 0.85)
            .build();

        let opts = BBoxFillOptions::default();
        apply_response(&mut doc, &response, &opts);

        // provenance が更新されていることを確認
        if let BlockContent::Lines { lines } = &doc.pages[0].blocks[0].content {
            let fill_info = lines[0].tokens[0].provenance.bbox_filled_by.as_ref().unwrap();
            assert_eq!(fill_info.original_confidence, 0.85);
        }
    }

    #[test]
    fn test_dry_run() {
        let token_id = tok("target");
        let (mut doc, doc_id) = setup_single_token(token_id.clone(), "test");

        let response = ResponseBuilder::new(&doc_id, 0)
            .token_hint(token_id, bbox(10.0, 20.0, 100.0, 40.0), 0.9)
            .build();

        let opts = BBoxFillOptions {
            dry_run: true,
            ..Default::default()
        };
        let result = apply_response(&mut doc, &response, &opts);

        // dry_run なので applied カウントは上がるが...
        assert_eq!(result.applied, 1);

        // ...実際には bbox は適用されていない
        if let BlockContent::Lines { lines } = &doc.pages[0].blocks[0].content {
            assert!(lines[0].tokens[0].bbox.is_none());
        }
    }
}
