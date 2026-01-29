//! Document Merge モジュール
//!
//! 仕様: spec/50_merge_rules.md
//!
//! 複数の OcrDocument をマージして最終結果を得る。
//!
//! ## マージルール（spec/50 に基づく + 未定義部分は TODO）
//!
//! ### Token マージ
//! - **text 衝突**: confidence が高い方を採用
//! - **bbox 衝突**: 片方 None → Some を採用、両方 Some → confidence 高い方
//! - **confidence**: 採用された Token の値をそのまま使用
//!
//! ### Table マージ
//! - **Cell**: (row_index, col_index) でマッチング
//! - **Cell 衝突**: confidence が高い方を採用
//! - **reading_order**: A のオーダーを基本、B にのみ存在するセルは末尾に追加
//!
//! ## TODO（spec 未定義）
//! - [ ] Block のマッチング戦略（現在は ID 一致のみ）
//! - [ ] 両方異なる text の場合の詳細な判定ロジック
//! - [ ] マージ後の confidence 算出方法

use crate::ocr_schema::{
    BlockContent, OcrBlock, OcrDocument, OcrLine, OcrPage, OcrToken, TableBlock, TableCell,
    TableRow,
};
use std::collections::{HashMap, HashSet};

// ============================================================================
// MergeReport - マージ結果の統計
// ============================================================================

/// マージ結果のレポート
#[derive(Debug, Clone, Default)]
pub struct MergeReport {
    /// 採用された要素数（A から）
    pub adopted_from_a: usize,
    /// 採用された要素数（B から）
    pub adopted_from_b: usize,
    /// 衝突が発生した要素数
    pub conflicts: usize,
    /// A のみに存在した要素数
    pub only_in_a: usize,
    /// B のみに存在した要素数
    pub only_in_b: usize,
    /// 詳細な決定ログ
    pub decisions: Vec<MergeDecision>,
}

impl MergeReport {
    pub fn merge(&mut self, other: &MergeReport) {
        self.adopted_from_a += other.adopted_from_a;
        self.adopted_from_b += other.adopted_from_b;
        self.conflicts += other.conflicts;
        self.only_in_a += other.only_in_a;
        self.only_in_b += other.only_in_b;
        self.decisions.extend(other.decisions.iter().cloned());
    }
}

/// 個別のマージ決定
#[derive(Debug, Clone)]
pub struct MergeDecision {
    /// 対象要素の識別子
    pub element_id: String,
    /// 決定の種類
    pub kind: DecisionKind,
    /// 決定理由
    pub reason: String,
}

/// 決定の種類
#[derive(Debug, Clone, PartialEq)]
pub enum DecisionKind {
    /// A を採用
    AdoptA,
    /// B を採用
    AdoptB,
    /// A にのみ存在
    OnlyInA,
    /// B にのみ存在
    OnlyInB,
    /// 衝突（A を採用）
    ConflictAdoptA,
    /// 衝突（B を採用）
    ConflictAdoptB,
}

// ============================================================================
// Merge Options
// ============================================================================

/// マージオプション
#[derive(Debug, Clone)]
pub struct MergeOptions {
    /// 衝突時に confidence だけでなく text 長も考慮する
    pub prefer_longer_text: bool,
    /// bbox が None の要素を優先的に埋める
    pub fill_missing_bbox: bool,
}

impl Default for MergeOptions {
    fn default() -> Self {
        Self {
            prefer_longer_text: false,
            fill_missing_bbox: true,
        }
    }
}

// ============================================================================
// Main Merge Function
// ============================================================================

/// 2つの OcrDocument をマージ
///
/// # Arguments
/// - `doc_a`: ベースドキュメント（マージの基準）
/// - `doc_b`: マージ元ドキュメント
/// - `opts`: マージオプション
///
/// # Returns
/// - マージ後のドキュメント
/// - マージレポート（統計情報）
pub fn merge_documents(
    doc_a: &OcrDocument,
    doc_b: &OcrDocument,
    opts: &MergeOptions,
) -> (OcrDocument, MergeReport) {
    let mut report = MergeReport::default();

    // A をベースにクローン
    let mut merged = doc_a.clone();

    // ページをマージ
    let pages_b: HashMap<u32, &OcrPage> = doc_b.pages.iter().map(|p| (p.page_index, p)).collect();

    for page in &mut merged.pages {
        if let Some(page_b) = pages_b.get(&page.page_index) {
            let page_report = merge_page(page, page_b, opts);
            report.merge(&page_report);
        }
    }

    // B にのみ存在するページを追加
    let pages_a_indices: HashSet<u32> = merged.pages.iter().map(|p| p.page_index).collect();
    for page_b in &doc_b.pages {
        if !pages_a_indices.contains(&page_b.page_index) {
            merged.pages.push(page_b.clone());
            report.only_in_b += 1;
            report.decisions.push(MergeDecision {
                element_id: format!("page_{}", page_b.page_index),
                kind: DecisionKind::OnlyInB,
                reason: "Page only exists in B".to_string(),
            });
        }
    }

    // ページをインデックス順にソート
    merged.pages.sort_by_key(|p| p.page_index);

    (merged, report)
}

/// ページをマージ
fn merge_page(page_a: &mut OcrPage, page_b: &OcrPage, opts: &MergeOptions) -> MergeReport {
    let mut report = MergeReport::default();

    // Block を ID でマッチング
    let blocks_b: HashMap<&str, &OcrBlock> =
        page_b.blocks.iter().map(|b| (b.id.0.as_str(), b)).collect();

    for block_a in &mut page_a.blocks {
        if let Some(block_b) = blocks_b.get(block_a.id.0.as_str()) {
            let block_report = merge_block(block_a, block_b, opts);
            report.merge(&block_report);
        } else {
            report.only_in_a += 1;
            report.decisions.push(MergeDecision {
                element_id: block_a.id.0.clone(),
                kind: DecisionKind::OnlyInA,
                reason: "Block only exists in A".to_string(),
            });
        }
    }

    // B にのみ存在する Block を追加
    let blocks_a_ids: HashSet<String> = page_a.blocks.iter().map(|b| b.id.0.clone()).collect();
    let blocks_to_add: Vec<_> = page_b
        .blocks
        .iter()
        .filter(|b| !blocks_a_ids.contains(&b.id.0))
        .cloned()
        .collect();
    for block_b in blocks_to_add {
        report.only_in_b += 1;
        report.decisions.push(MergeDecision {
            element_id: block_b.id.0.clone(),
            kind: DecisionKind::OnlyInB,
            reason: "Block only exists in B".to_string(),
        });
        page_a.blocks.push(block_b);
    }

    report
}

/// ブロックをマージ
fn merge_block(block_a: &mut OcrBlock, block_b: &OcrBlock, opts: &MergeOptions) -> MergeReport {
    let mut report = MergeReport::default();

    // bbox マージ
    if opts.fill_missing_bbox && block_a.bbox.is_none() && block_b.bbox.is_some() {
        block_a.bbox = block_b.bbox;
    }

    // confidence マージ（高い方を採用）
    match (block_a.confidence, block_b.confidence) {
        (Some(a), Some(b)) if b > a => {
            block_a.confidence = Some(b);
        }
        (None, Some(b)) => {
            block_a.confidence = Some(b);
        }
        _ => {}
    }

    // content をマージ
    match (&mut block_a.content, &block_b.content) {
        (BlockContent::Lines { lines: lines_a }, BlockContent::Lines { lines: lines_b }) => {
            let lines_report = merge_lines(lines_a, lines_b, opts);
            report.merge(&lines_report);
        }
        (BlockContent::Table { table: table_a }, BlockContent::Table { table: table_b }) => {
            let table_report = merge_table(table_a, table_b, opts);
            report.merge(&table_report);
        }
        _ => {
            // 異なる BlockContent タイプ - A を維持
            report.conflicts += 1;
            report.decisions.push(MergeDecision {
                element_id: block_a.id.0.clone(),
                kind: DecisionKind::ConflictAdoptA,
                reason: "Different block content types".to_string(),
            });
        }
    }

    report
}

/// 行リストをマージ
fn merge_lines(
    lines_a: &mut Vec<OcrLine>,
    lines_b: &[OcrLine],
    opts: &MergeOptions,
) -> MergeReport {
    let mut report = MergeReport::default();

    // Line を ID でマッチング
    let lines_b_map: HashMap<&str, &OcrLine> =
        lines_b.iter().map(|l| (l.id.0.as_str(), l)).collect();

    for line_a in lines_a.iter_mut() {
        if let Some(line_b) = lines_b_map.get(line_a.id.0.as_str()) {
            let line_report = merge_line(line_a, line_b, opts);
            report.merge(&line_report);
        } else {
            report.only_in_a += 1;
        }
    }

    // B にのみ存在する Line を追加
    let lines_a_ids: HashSet<String> = lines_a.iter().map(|l| l.id.0.clone()).collect();
    let lines_to_add: Vec<_> = lines_b
        .iter()
        .filter(|l| !lines_a_ids.contains(&l.id.0))
        .cloned()
        .collect();
    for line_b in lines_to_add {
        report.only_in_b += 1;
        report.decisions.push(MergeDecision {
            element_id: line_b.id.0.clone(),
            kind: DecisionKind::OnlyInB,
            reason: "Line only exists in B".to_string(),
        });
        lines_a.push(line_b);
    }

    report
}

/// 行をマージ
fn merge_line(line_a: &mut OcrLine, line_b: &OcrLine, opts: &MergeOptions) -> MergeReport {
    let mut report = MergeReport::default();

    // bbox マージ（A が None なら B を採用）
    if opts.fill_missing_bbox && line_a.bbox.is_none() && line_b.bbox.is_some() {
        line_a.bbox = line_b.bbox;
    }

    // confidence マージ
    match (line_a.confidence, line_b.confidence) {
        (Some(a), Some(b)) if b > a => {
            line_a.confidence = Some(b);
        }
        (None, Some(b)) => {
            line_a.confidence = Some(b);
        }
        _ => {}
    }

    // Token をマージ
    let tokens_report = merge_tokens(&mut line_a.tokens, &line_b.tokens, opts);
    report.merge(&tokens_report);

    // line.text は tokens から派生するため、token マージ後に再構築
    // NOTE: line-level の text conflict カウントは token-level でカバーされるため二重カウントを避ける
    // 必要に応じて tokens から text を再構築可能だが、ここでは元の text を維持

    report
}

/// トークンリストをマージ
fn merge_tokens(
    tokens_a: &mut Vec<OcrToken>,
    tokens_b: &[OcrToken],
    opts: &MergeOptions,
) -> MergeReport {
    let mut report = MergeReport::default();

    // Token を ID でマッチング
    let tokens_b_map: HashMap<&str, &OcrToken> =
        tokens_b.iter().map(|t| (t.id.0.as_str(), t)).collect();

    for token_a in tokens_a.iter_mut() {
        if let Some(token_b) = tokens_b_map.get(token_a.id.0.as_str()) {
            let token_report = merge_token(token_a, token_b, opts);
            report.merge(&token_report);
        } else {
            report.only_in_a += 1;
        }
    }

    // B にのみ存在する Token を追加
    let tokens_a_ids: HashSet<String> = tokens_a.iter().map(|t| t.id.0.clone()).collect();
    let tokens_to_add: Vec<_> = tokens_b
        .iter()
        .filter(|t| !tokens_a_ids.contains(&t.id.0))
        .cloned()
        .collect();
    for token_b in tokens_to_add {
        report.only_in_b += 1;
        report.decisions.push(MergeDecision {
            element_id: token_b.id.0.clone(),
            kind: DecisionKind::OnlyInB,
            reason: "Token only exists in B".to_string(),
        });
        tokens_a.push(token_b);
    }

    report
}

/// トークンをマージ（最も詳細なマージ処理）
///
/// ## マージルール
/// 1. **text 衝突**: confidence が高い方を採用
/// 2. **bbox**: 片方 None → Some を採用、両方 Some → confidence 高い方
/// 3. **confidence**: 採用された値を使用
fn merge_token(token_a: &mut OcrToken, token_b: &OcrToken, opts: &MergeOptions) -> MergeReport {
    let mut report = MergeReport::default();

    // 1. text 衝突チェック
    if token_a.text != token_b.text {
        report.conflicts += 1;

        // confidence で判定（spec: "confidence が最も高い結果を採用"）
        let prefer_b = if opts.prefer_longer_text && token_a.text.len() != token_b.text.len() {
            // オプション: 長い text を優先
            token_b.text.len() > token_a.text.len()
        } else {
            // デフォルト: confidence で判定
            token_b.confidence > token_a.confidence
        };

        if prefer_b {
            // B を採用
            token_a.text = token_b.text.clone();
            token_a.confidence = token_b.confidence;
            token_a.token_type = token_b.token_type.clone();
            token_a.normalized = token_b.normalized.clone();
            token_a.provenance = token_b.provenance.clone();
            report.adopted_from_b += 1;
            report.decisions.push(MergeDecision {
                element_id: token_a.id.0.clone(),
                kind: DecisionKind::ConflictAdoptB,
                reason: format!(
                    "Text conflict '{}' vs '{}': B confidence ({}) > A ({})",
                    token_a.text, token_b.text, token_b.confidence, token_a.confidence
                ),
            });
        } else {
            // A を維持
            report.adopted_from_a += 1;
            report.decisions.push(MergeDecision {
                element_id: token_a.id.0.clone(),
                kind: DecisionKind::ConflictAdoptA,
                reason: format!(
                    "Text conflict '{}' vs '{}': A confidence ({}) >= B ({})",
                    token_a.text, token_b.text, token_a.confidence, token_b.confidence
                ),
            });
        }
    } else {
        // text 一致 - A を維持、必要に応じて属性をマージ
        report.adopted_from_a += 1;
    }

    // 2. bbox マージ
    match (&token_a.bbox, &token_b.bbox) {
        (None, Some(bbox_b)) if opts.fill_missing_bbox => {
            // A が None、B が Some → B を採用
            token_a.bbox = Some(*bbox_b);
            report.decisions.push(MergeDecision {
                element_id: token_a.id.0.clone(),
                kind: DecisionKind::AdoptB,
                reason: "BBox: A is None, adopting B".to_string(),
            });
        }
        (Some(_), Some(bbox_b)) => {
            // 両方 Some → confidence 高い方（text 衝突と同じ判定）
            if token_b.confidence > token_a.confidence {
                token_a.bbox = Some(*bbox_b);
                report.decisions.push(MergeDecision {
                    element_id: token_a.id.0.clone(),
                    kind: DecisionKind::ConflictAdoptB,
                    reason: format!(
                        "BBox conflict: B confidence ({}) > A ({})",
                        token_b.confidence, token_a.confidence
                    ),
                });
            }
        }
        _ => {
            // A が Some で B が None、または両方 None → A を維持
        }
    }

    report
}

// ============================================================================
// Table Merge
// ============================================================================

/// テーブルをマージ
fn merge_table(table_a: &mut TableBlock, table_b: &TableBlock, opts: &MergeOptions) -> MergeReport {
    let mut report = MergeReport::default();

    // Cell を (row_index, col_index) でマッチング
    let cells_b: HashMap<(u32, u32), &TableCell> = table_b
        .rows
        .iter()
        .flat_map(|r| r.cells.iter())
        .map(|c| ((c.row_index, c.col_index), c))
        .collect();

    for row in &mut table_a.rows {
        for cell in &mut row.cells {
            let key = (cell.row_index, cell.col_index);
            if let Some(cell_b) = cells_b.get(&key) {
                let cell_report = merge_cell(cell, cell_b, opts);
                report.merge(&cell_report);
            } else {
                report.only_in_a += 1;
            }
        }
    }

    // B にのみ存在する Cell を追加
    let cells_a_keys: HashSet<(u32, u32)> = table_a
        .rows
        .iter()
        .flat_map(|r| r.cells.iter())
        .map(|c| (c.row_index, c.col_index))
        .collect();

    for row_b in &table_b.rows {
        for cell_b in &row_b.cells {
            let key = (cell_b.row_index, cell_b.col_index);
            if !cells_a_keys.contains(&key) {
                // 新しい行を追加するか、既存の行に追加
                if let Some(row_a) = table_a
                    .rows
                    .iter_mut()
                    .find(|r| r.cells.first().map(|c| c.row_index) == Some(cell_b.row_index))
                {
                    row_a.cells.push(cell_b.clone());
                } else {
                    table_a.rows.push(TableRow {
                        cells: vec![cell_b.clone()],
                    });
                }
                report.only_in_b += 1;
                report.decisions.push(MergeDecision {
                    element_id: cell_b.id.0.clone(),
                    kind: DecisionKind::OnlyInB,
                    reason: format!("Cell at ({}, {}) only exists in B", key.0, key.1),
                });
            }
        }
    }

    // reading_order マージ
    // A のオーダーを基本、B にのみ存在するセルは末尾に追加
    let order_a_set: HashSet<String> = table_a.reading_order.iter().map(|id| id.0.clone()).collect();
    let order_to_add: Vec<_> = table_b
        .reading_order
        .iter()
        .filter(|id| !order_a_set.contains(&id.0))
        .cloned()
        .collect();
    for cell_id in order_to_add {
        report.decisions.push(MergeDecision {
            element_id: cell_id.0.clone(),
            kind: DecisionKind::OnlyInB,
            reason: "CellId added to reading_order from B".to_string(),
        });
        table_a.reading_order.push(cell_id);
    }

    // headers マージ
    if table_a.headers.is_none() && table_b.headers.is_some() {
        table_a.headers = table_b.headers.clone();
    }

    report
}

/// セルをマージ
fn merge_cell(cell_a: &mut TableCell, cell_b: &TableCell, opts: &MergeOptions) -> MergeReport {
    let mut report = MergeReport::default();

    // text 衝突チェック
    if cell_a.text != cell_b.text {
        report.conflicts += 1;

        // confidence で判定
        if cell_b.confidence > cell_a.confidence {
            cell_a.text = cell_b.text.clone();
            cell_a.confidence = cell_b.confidence;
            cell_a.tokens = cell_b.tokens.clone();
            report.adopted_from_b += 1;
            report.decisions.push(MergeDecision {
                element_id: cell_a.id.0.clone(),
                kind: DecisionKind::ConflictAdoptB,
                reason: format!(
                    "Cell text conflict: B confidence ({}) > A ({})",
                    cell_b.confidence, cell_a.confidence
                ),
            });
        } else {
            report.adopted_from_a += 1;
            report.decisions.push(MergeDecision {
                element_id: cell_a.id.0.clone(),
                kind: DecisionKind::ConflictAdoptA,
                reason: format!(
                    "Cell text conflict: A confidence ({}) >= B ({})",
                    cell_a.confidence, cell_b.confidence
                ),
            });
        }
    } else {
        report.adopted_from_a += 1;
    }

    // bbox マージ
    match (&cell_a.bbox, &cell_b.bbox) {
        (None, Some(bbox_b)) if opts.fill_missing_bbox => {
            cell_a.bbox = Some(*bbox_b);
        }
        (Some(_), Some(bbox_b)) if cell_b.confidence > cell_a.confidence => {
            cell_a.bbox = Some(*bbox_b);
        }
        _ => {}
    }

    report
}

// ============================================================================
// Tests
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bbox_fill::test_factory::*;
    use crate::ocr_schema::*;

    // -------------------------------------------------------------------------
    // Test 1: Text 衝突 - confidence で判定
    // -------------------------------------------------------------------------
    #[test]
    fn test_merge_token_text_conflict_higher_confidence_wins() {
        // A: "abc" confidence 0.7
        // B: "ABC" confidence 0.9
        // Expected: B wins ("ABC")
        let token_id = tok("1");

        let doc_a = DocBuilder::new()
            .page(
                PageBuilder::new().line(
                    LineBuilder::new(ln("1")).add_token(
                        TokenBuilder::new(token_id.clone())
                            .text("abc")
                            .confidence(0.7),
                    ),
                ),
            )
            .build();

        let doc_b = DocBuilder::new()
            .page(
                PageBuilder::new().line(
                    LineBuilder::new(ln("1")).add_token(
                        TokenBuilder::new(token_id.clone())
                            .text("ABC")
                            .confidence(0.9),
                    ),
                ),
            )
            .build();

        let opts = MergeOptions::default();
        let (merged, report) = merge_documents(&doc_a, &doc_b, &opts);

        // Token の text が B の値になっている
        if let BlockContent::Lines { lines } = &merged.pages[0].blocks[0].content {
            assert_eq!(lines[0].tokens[0].text, "ABC");
            assert_eq!(lines[0].tokens[0].confidence, 0.9);
        } else {
            panic!("Expected Lines content");
        }

        assert_eq!(report.conflicts, 1);
        assert_eq!(report.adopted_from_b, 1);
    }

    // -------------------------------------------------------------------------
    // Test 2: BBox 衝突 - 片方 None → Some を採用
    // -------------------------------------------------------------------------
    #[test]
    fn test_merge_token_bbox_none_vs_some() {
        // A: bbox = None
        // B: bbox = Some(10, 20, 100, 40)
        // Expected: B's bbox adopted
        let token_id = tok("1");

        let doc_a = DocBuilder::new()
            .page(
                PageBuilder::new().line(
                    LineBuilder::new(ln("1")).add_token(
                        TokenBuilder::new(token_id.clone())
                            .text("test")
                            .confidence(0.9), // No bbox
                    ),
                ),
            )
            .build();

        let doc_b = DocBuilder::new()
            .page(
                PageBuilder::new().line(
                    LineBuilder::new(ln("1")).add_token(
                        TokenBuilder::new(token_id.clone())
                            .text("test")
                            .confidence(0.8)
                            .bbox(bbox(10.0, 20.0, 100.0, 40.0)),
                    ),
                ),
            )
            .build();

        let opts = MergeOptions::default();
        let (merged, report) = merge_documents(&doc_a, &doc_b, &opts);

        if let BlockContent::Lines { lines } = &merged.pages[0].blocks[0].content {
            let token_bbox = lines[0].tokens[0].bbox.unwrap();
            assert_eq!(token_bbox.x0, 10.0);
            assert_eq!(token_bbox.y0, 20.0);
        } else {
            panic!("Expected Lines content");
        }

        // text は一致なので conflict ではない、bbox は補完
        assert!(report
            .decisions
            .iter()
            .any(|d| d.reason.contains("BBox: A is None")));
    }

    // -------------------------------------------------------------------------
    // Test 3: BBox 衝突 - 両方 Some → confidence 高い方
    // -------------------------------------------------------------------------
    #[test]
    fn test_merge_token_bbox_both_some_higher_confidence_wins() {
        // A: bbox = (0, 0, 50, 20), confidence 0.7
        // B: bbox = (10, 20, 100, 40), confidence 0.9
        // Expected: B's bbox adopted (higher confidence)
        let token_id = tok("1");

        let doc_a = DocBuilder::new()
            .page(
                PageBuilder::new().line(
                    LineBuilder::new(ln("1")).add_token(
                        TokenBuilder::new(token_id.clone())
                            .text("test")
                            .confidence(0.7)
                            .bbox(bbox(0.0, 0.0, 50.0, 20.0)),
                    ),
                ),
            )
            .build();

        let doc_b = DocBuilder::new()
            .page(
                PageBuilder::new().line(
                    LineBuilder::new(ln("1")).add_token(
                        TokenBuilder::new(token_id.clone())
                            .text("test")
                            .confidence(0.9)
                            .bbox(bbox(10.0, 20.0, 100.0, 40.0)),
                    ),
                ),
            )
            .build();

        let opts = MergeOptions::default();
        let (merged, _report) = merge_documents(&doc_a, &doc_b, &opts);

        if let BlockContent::Lines { lines } = &merged.pages[0].blocks[0].content {
            let token_bbox = lines[0].tokens[0].bbox.unwrap();
            // B's bbox should be adopted
            assert_eq!(token_bbox.x0, 10.0);
            assert_eq!(token_bbox.y1, 40.0);
        } else {
            panic!("Expected Lines content");
        }
    }

    // -------------------------------------------------------------------------
    // Test 4: Confidence 衝突 - A >= B なら A を維持
    // -------------------------------------------------------------------------
    #[test]
    fn test_merge_token_confidence_a_wins_when_equal() {
        // A: confidence 0.8
        // B: confidence 0.8
        // Expected: A wins (A >= B)
        let token_id = tok("1");

        let doc_a = DocBuilder::new()
            .page(
                PageBuilder::new().line(
                    LineBuilder::new(ln("1")).add_token(
                        TokenBuilder::new(token_id.clone())
                            .text("from_a")
                            .confidence(0.8),
                    ),
                ),
            )
            .build();

        let doc_b = DocBuilder::new()
            .page(
                PageBuilder::new().line(
                    LineBuilder::new(ln("1")).add_token(
                        TokenBuilder::new(token_id.clone())
                            .text("from_b")
                            .confidence(0.8),
                    ),
                ),
            )
            .build();

        let opts = MergeOptions::default();
        let (merged, report) = merge_documents(&doc_a, &doc_b, &opts);

        if let BlockContent::Lines { lines } = &merged.pages[0].blocks[0].content {
            assert_eq!(lines[0].tokens[0].text, "from_a");
        } else {
            panic!("Expected Lines content");
        }

        assert_eq!(report.adopted_from_a, 1);
    }

    // -------------------------------------------------------------------------
    // Test 5: Table Cell 衝突 - confidence で判定
    // -------------------------------------------------------------------------
    #[test]
    fn test_merge_table_cell_conflict() {
        // A: Cell(0,0) = "100", confidence 0.7
        // B: Cell(0,0) = "1OO", confidence 0.6 (OCR error)
        // Expected: A wins
        let cell_id = cel("1");

        let doc_a = DocBuilder::new()
            .page(
                PageBuilder::new().table(
                    TableBuilder::new()
                        .row(vec![CellBuilder::new(cell_id.clone()).text("100")]),
                ),
            )
            .build();

        // Manually set confidence for cell in doc_a
        let mut doc_a = doc_a;
        if let BlockContent::Table { table } = &mut doc_a.pages[0].blocks[0].content {
            table.rows[0].cells[0].confidence = 0.7;
        }

        let doc_b = DocBuilder::new()
            .page(
                PageBuilder::new().table(
                    TableBuilder::new()
                        .row(vec![CellBuilder::new(cell_id.clone()).text("1OO")]),
                ),
            )
            .build();

        // Manually set confidence for cell in doc_b
        let mut doc_b = doc_b;
        if let BlockContent::Table { table } = &mut doc_b.pages[0].blocks[0].content {
            table.rows[0].cells[0].confidence = 0.6;
        }

        let opts = MergeOptions::default();
        let (merged, report) = merge_documents(&doc_a, &doc_b, &opts);

        if let BlockContent::Table { table } = &merged.pages[0].blocks[0].content {
            assert_eq!(table.rows[0].cells[0].text, "100"); // A wins
        } else {
            panic!("Expected Table content");
        }

        assert_eq!(report.conflicts, 1);
        assert_eq!(report.adopted_from_a, 1);
    }

    // -------------------------------------------------------------------------
    // Test 6: Reading Order 衝突 - A 基本、B 追加
    // -------------------------------------------------------------------------
    #[test]
    fn test_merge_table_reading_order() {
        // A: reading_order = [cel_1, cel_2]
        // B: reading_order = [cel_1, cel_3]
        // Expected: [cel_1, cel_2, cel_3]
        let cell_1 = cel("1");
        let cell_2 = cel("2");
        let cell_3 = cel("3");

        let mut doc_a = DocBuilder::new()
            .page(
                PageBuilder::new().table(
                    TableBuilder::new()
                        .row(vec![
                            CellBuilder::new(cell_1.clone()).text("A1"),
                            CellBuilder::new(cell_2.clone()).text("A2"),
                        ]),
                ),
            )
            .build();

        // A の reading_order を設定
        if let BlockContent::Table { table } = &mut doc_a.pages[0].blocks[0].content {
            table.reading_order = vec![cell_1.clone(), cell_2.clone()];
        }

        let mut doc_b = DocBuilder::new()
            .page(
                PageBuilder::new().table(
                    TableBuilder::new()
                        .row(vec![
                            CellBuilder::new(cell_1.clone()).text("A1"),
                            CellBuilder::new(cell_3.clone()).text("A3"),
                        ]),
                ),
            )
            .build();

        // B の reading_order を設定
        if let BlockContent::Table { table } = &mut doc_b.pages[0].blocks[0].content {
            table.reading_order = vec![cell_1.clone(), cell_3.clone()];
        }

        let opts = MergeOptions::default();
        let (merged, _report) = merge_documents(&doc_a, &doc_b, &opts);

        if let BlockContent::Table { table } = &merged.pages[0].blocks[0].content {
            // reading_order は A をベースに B の追加分
            assert!(table.reading_order.contains(&cell_1));
            assert!(table.reading_order.contains(&cell_2));
            assert!(table.reading_order.contains(&cell_3));
            assert_eq!(table.reading_order.len(), 3);
        } else {
            panic!("Expected Table content");
        }
    }

    // -------------------------------------------------------------------------
    // Test 7: B にのみ存在する Token
    // -------------------------------------------------------------------------
    #[test]
    fn test_merge_token_only_in_b() {
        // A: 1 token
        // B: 2 tokens (one new)
        // Expected: merged has 2 tokens
        let token_1 = tok("1");
        let token_2 = tok("2");

        let doc_a = DocBuilder::new()
            .page(
                PageBuilder::new().line(
                    LineBuilder::new(ln("1"))
                        .add_token(TokenBuilder::new(token_1.clone()).text("A")),
                ),
            )
            .build();

        let doc_b = DocBuilder::new()
            .page(
                PageBuilder::new().line(
                    LineBuilder::new(ln("1"))
                        .add_token(TokenBuilder::new(token_1.clone()).text("A"))
                        .add_token(TokenBuilder::new(token_2.clone()).text("B")),
                ),
            )
            .build();

        let opts = MergeOptions::default();
        let (merged, report) = merge_documents(&doc_a, &doc_b, &opts);

        if let BlockContent::Lines { lines } = &merged.pages[0].blocks[0].content {
            assert_eq!(lines[0].tokens.len(), 2);
            assert!(lines[0].tokens.iter().any(|t| t.text == "A"));
            assert!(lines[0].tokens.iter().any(|t| t.text == "B"));
        } else {
            panic!("Expected Lines content");
        }

        assert_eq!(report.only_in_b, 1);
    }
}
