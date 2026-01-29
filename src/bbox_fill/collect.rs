//! BBox 欠損要素の収集
//!
//! 仕様: spec/40_bbox_filler_api.md
//!
//! OcrDocument から bbox == None の要素を収集し、
//! 推論APIへのリクエスト (BBoxFillRequest) を生成する。

use crate::ocr_schema::{
    BBox, BBoxFillOptions, BBoxFillRequest, BBoxTarget, BlockContent, ElementId, ElementKind,
    MissingBBox, OcrDocument, OcrPage,
};

/// ドキュメント全体から bbox 欠損要素を収集
pub fn collect_missing_bboxes(
    doc: &OcrDocument,
    opts: &BBoxFillOptions,
) -> Vec<MissingBBox> {
    let mut results = Vec::new();

    for page in &doc.pages {
        // max_pages 制限
        if let Some(max) = opts.max_pages {
            if page.page_index >= max {
                continue;
            }
        }

        collect_from_page(page, opts, &mut results);
    }

    results
}

/// 1ページから bbox 欠損要素を収集
fn collect_from_page(
    page: &OcrPage,
    opts: &BBoxFillOptions,
    results: &mut Vec<MissingBBox>,
) {
    for block in &page.blocks {
        match &block.content {
            BlockContent::Lines { lines } => {
                for line in lines {
                    // Line 自体の bbox チェック
                    if opts.fill_lines && line.bbox.is_none() && !line.text.trim().is_empty() {
                        // 周辺 Token から hint_region を算出
                        let hint = derive_hint_from_tokens(&line.tokens);

                        results.push(MissingBBox {
                            id: ElementId::Line(line.id.clone()),
                            kind: ElementKind::Line,
                            text: line.text.clone(),
                            page_index: page.page_index,
                            hint_region: hint,
                        });
                    }

                    // Token の bbox チェック
                    if opts.fill_tokens {
                        for token in &line.tokens {
                            if token.bbox.is_none() && !token.text.trim().is_empty() {
                                // 同一行の他 Token から hint を推定
                                let hint = derive_hint_from_siblings(&line.tokens, &token.id);

                                results.push(MissingBBox {
                                    id: ElementId::Token(token.id.clone()),
                                    kind: ElementKind::Token,
                                    text: token.text.clone(),
                                    page_index: page.page_index,
                                    hint_region: hint,
                                });
                            }
                        }
                    }
                }
            }
            BlockContent::Table { table } => {
                if opts.fill_cells {
                    for row in &table.rows {
                        for cell in &row.cells {
                            if cell.bbox.is_none() && !cell.text.trim().is_empty() {
                                // 同一行の他セルから hint を推定
                                let hint = derive_hint_from_row_cells(&row.cells, &cell.id);

                                results.push(MissingBBox {
                                    id: ElementId::Cell(cell.id.clone()),
                                    kind: ElementKind::Cell,
                                    text: cell.text.clone(),
                                    page_index: page.page_index,
                                    hint_region: hint,
                                });
                            }
                        }
                    }
                }
            }
        }
    }
}

/// Token 列から hint_region を算出（bbox が存在するもののみ）
fn derive_hint_from_tokens(tokens: &[crate::ocr_schema::OcrToken]) -> Option<BBox> {
    let bboxes: Vec<&BBox> = tokens.iter().filter_map(|t| t.bbox.as_ref()).collect();
    merge_bboxes(&bboxes)
}

/// 同一行の他 Token から hint を推定
fn derive_hint_from_siblings(
    tokens: &[crate::ocr_schema::OcrToken],
    exclude_id: &crate::ocr_schema::TokenId,
) -> Option<BBox> {
    let bboxes: Vec<&BBox> = tokens
        .iter()
        .filter(|t| &t.id != exclude_id)
        .filter_map(|t| t.bbox.as_ref())
        .collect();
    merge_bboxes(&bboxes)
}

/// 同一行の他セルから hint を推定
fn derive_hint_from_row_cells(
    cells: &[crate::ocr_schema::TableCell],
    exclude_id: &crate::ocr_schema::CellId,
) -> Option<BBox> {
    let bboxes: Vec<&BBox> = cells
        .iter()
        .filter(|c| &c.id != exclude_id)
        .filter_map(|c| c.bbox.as_ref())
        .collect();
    merge_bboxes(&bboxes)
}

/// 複数の bbox をマージして包含矩形を算出
fn merge_bboxes(bboxes: &[&BBox]) -> Option<BBox> {
    if bboxes.is_empty() {
        return None;
    }

    let x0 = bboxes.iter().map(|b| b.x0).fold(f32::INFINITY, f32::min);
    let y0 = bboxes.iter().map(|b| b.y0).fold(f32::INFINITY, f32::min);
    let x1 = bboxes.iter().map(|b| b.x1).fold(f32::NEG_INFINITY, f32::max);
    let y1 = bboxes.iter().map(|b| b.y1).fold(f32::NEG_INFINITY, f32::max);

    Some(BBox::new_unchecked(x0, y0, x1, y1))
}

// ============================================================================
// Request Builder
// ============================================================================

/// 収集結果をページ単位の BBoxFillRequest に変換
pub fn build_requests(
    doc: &OcrDocument,
    missing: Vec<MissingBBox>,
) -> Vec<BBoxFillRequest> {
    use std::collections::HashMap;

    // ページごとにグループ化
    let mut by_page: HashMap<u32, Vec<MissingBBox>> = HashMap::new();
    for m in missing {
        by_page.entry(m.page_index).or_default().push(m);
    }

    let mut requests = Vec::new();

    for (page_index, items) in by_page {
        // ページ情報を取得
        let page = match doc.pages.iter().find(|p| p.page_index == page_index) {
            Some(p) => p,
            None => continue,
        };

        let targets: Vec<BBoxTarget> = items.into_iter().map(|m| m.into()).collect();

        if !targets.is_empty() {
            requests.push(BBoxFillRequest {
                doc_id: doc.doc_id.clone(),
                page_index,
                page_width_px: page.width_px,
                page_height_px: page.height_px,
                page_image_base64: None, // 呼び出し側で設定
                targets,
            });
        }
    }

    // ページ順でソート
    requests.sort_by_key(|r| r.page_index);
    requests
}

// ============================================================================
// Tests
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bbox_fill::test_factory::*;
    use crate::ocr_schema::*;

    #[test]
    fn test_collect_empty_document() {
        let doc = DocBuilder::new().build();
        let opts = BBoxFillOptions::default();
        let result = collect_missing_bboxes(&doc, &opts);
        assert!(result.is_empty());
    }

    #[test]
    fn test_collect_no_missing() {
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

        let opts = BBoxFillOptions::default();
        let result = collect_missing_bboxes(&doc, &opts);
        assert!(result.is_empty());
    }

    #[test]
    fn test_collect_token_missing() {
        // Token の bbox が None
        let doc = DocBuilder::new()
            .page(
                PageBuilder::new().line(
                    LineBuilder::auto()
                        .bbox(bbox(0.0, 0.0, 100.0, 20.0))
                        .token("φ12", None), // bbox missing
                ),
            )
            .build();

        let opts = BBoxFillOptions::default();
        let result = collect_missing_bboxes(&doc, &opts);

        assert_eq!(result.len(), 1);
        assert_eq!(result[0].kind, ElementKind::Token);
        assert_eq!(result[0].text, "φ12");
    }

    #[test]
    fn test_collect_ignores_empty_text() {
        // 空テキストの Token（収集されない）
        let doc = DocBuilder::new()
            .page(PageBuilder::new().line(LineBuilder::auto().token("   ", None)))
            .build();

        let opts = BBoxFillOptions::default();
        let result = collect_missing_bboxes(&doc, &opts);

        // 空テキストは収集されない
        assert!(result.is_empty());
    }

    #[test]
    fn test_collect_with_hint_region() {
        // 1つ目は bbox あり、2つ目は bbox なし → hint が生成される
        let doc = DocBuilder::new()
            .page(
                PageBuilder::new().line(
                    LineBuilder::auto()
                        .token("A", Some(bbox(0.0, 0.0, 50.0, 20.0)))
                        .token("B", None),
                ),
            )
            .build();

        let opts = BBoxFillOptions {
            fill_lines: false, // Line は収集しない
            ..Default::default()
        };
        let result = collect_missing_bboxes(&doc, &opts);

        assert_eq!(result.len(), 1);
        assert_eq!(result[0].text, "B");
        // token "A" の bbox から hint が生成されている
        assert!(result[0].hint_region.is_some());
        let hint = result[0].hint_region.unwrap();
        assert_eq!(hint.x0, 0.0);
        assert_eq!(hint.x1, 50.0);
    }

    #[test]
    fn test_build_requests() {
        let doc = DocBuilder::new()
            .page(PageBuilder::new().line(LineBuilder::auto().token("test", None)))
            .build();

        let opts = BBoxFillOptions::default();
        let missing = collect_missing_bboxes(&doc, &opts);
        let requests = build_requests(&doc, missing);

        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].page_index, 0);
        assert_eq!(requests[0].page_width_px, 1654);
        assert!(!requests[0].targets.is_empty());
    }
}
