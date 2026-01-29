//! テスト用ファクトリ
//!
//! bbox_fill テストで OcrDocument / Page / Token / Line / Cell を
//! 読みやすい API で生成するためのヘルパー。
//!
//! ## 使用例
//!
//! ```rust,ignore
//! use crate::bbox_fill::test_factory::*;
//!
//! // 1ページ、1トークン（bbox なし）のドキュメント
//! let doc = DocBuilder::new()
//!     .page(PageBuilder::new()
//!         .line(LineBuilder::new("test").token("φ12", None)))
//!     .build();
//!
//! // ElementId 生成
//! let token_id = tok("1");  // TokenId("tok_1")
//! let line_id = ln("2");    // LineId("ln_2")
//! ```

use crate::ocr_schema::*;

// ============================================================================
// ElementId Helpers
// ============================================================================

/// Token ID を生成: `tok("1")` → `TokenId("tok_1")`
pub fn tok(suffix: &str) -> TokenId {
    TokenId(format!("tok_{}", suffix))
}

/// Line ID を生成: `ln("1")` → `LineId("ln_1")`
pub fn ln(suffix: &str) -> LineId {
    LineId(format!("ln_{}", suffix))
}

/// Cell ID を生成: `cel("1")` → `CellId("cel_1")`
pub fn cel(suffix: &str) -> CellId {
    CellId(format!("cel_{}", suffix))
}

/// Block ID を生成: `blk("1")` → `BlockId("blk_1")`
pub fn blk(suffix: &str) -> BlockId {
    BlockId(format!("blk_{}", suffix))
}

// ============================================================================
// BBox Helpers
// ============================================================================

/// テスト用 BBox を簡潔に生成
pub fn bbox(x0: f32, y0: f32, x1: f32, y1: f32) -> BBox {
    BBox::new_unchecked(x0, y0, x1, y1)
}

// ============================================================================
// Document Builder
// ============================================================================

/// OcrDocument ビルダー
pub struct DocBuilder {
    pages: Vec<OcrPage>,
    engine_name: String,
}

impl DocBuilder {
    pub fn new() -> Self {
        Self {
            pages: Vec::new(),
            engine_name: "test".to_string(),
        }
    }

    /// ページを追加
    pub fn page(mut self, page: PageBuilder) -> Self {
        let page_index = self.pages.len() as u32;
        self.pages.push(page.build(page_index));
        self
    }

    /// 空のドキュメントを構築
    pub fn build(self) -> OcrDocument {
        let source = SourceRef::default();
        let engine = EngineInfo {
            name: self.engine_name,
            model: None,
            requested: OcrRequestOptions::default(),
            raw_response_kept: false,
        };
        let mut doc = OcrDocument::new(source, engine);
        doc.pages = self.pages;
        doc
    }
}

impl Default for DocBuilder {
    fn default() -> Self {
        Self::new()
    }
}

// ============================================================================
// Page Builder
// ============================================================================

/// OcrPage ビルダー
pub struct PageBuilder {
    width_px: u32,
    height_px: u32,
    dpi: u32,
    blocks: Vec<OcrBlock>,
    block_counter: usize,
}

impl PageBuilder {
    pub fn new() -> Self {
        Self {
            width_px: 1654,   // A4 at 200 dpi
            height_px: 2339,
            dpi: 200,
            blocks: Vec::new(),
            block_counter: 0,
        }
    }

    /// ページサイズを設定
    pub fn size(mut self, width: u32, height: u32, dpi: u32) -> Self {
        self.width_px = width;
        self.height_px = height;
        self.dpi = dpi;
        self
    }

    /// 1行を含むブロックを追加（簡略記法）
    pub fn line(mut self, line: LineBuilder) -> Self {
        self.block_counter += 1;
        let block = OcrBlock {
            id: blk(&self.block_counter.to_string()),
            block_type: BlockType::Paragraph,
            bbox: None,
            content: BlockContent::Lines {
                lines: vec![line.build()],
            },
            confidence: None,
        };
        self.blocks.push(block);
        self
    }

    /// 複数行を含むブロックを追加
    pub fn lines(mut self, lines: Vec<LineBuilder>) -> Self {
        self.block_counter += 1;
        let built_lines: Vec<OcrLine> = lines.into_iter().map(|l| l.build()).collect();
        let block = OcrBlock {
            id: blk(&self.block_counter.to_string()),
            block_type: BlockType::Paragraph,
            bbox: None,
            content: BlockContent::Lines { lines: built_lines },
            confidence: None,
        };
        self.blocks.push(block);
        self
    }

    /// テーブルブロックを追加
    pub fn table(mut self, table: TableBuilder) -> Self {
        self.block_counter += 1;
        let block = OcrBlock {
            id: blk(&self.block_counter.to_string()),
            block_type: BlockType::Table,
            bbox: None,
            content: BlockContent::Table {
                table: table.build(),
            },
            confidence: None,
        };
        self.blocks.push(block);
        self
    }

    /// OcrBlock を直接追加
    pub fn block(mut self, block: OcrBlock) -> Self {
        self.blocks.push(block);
        self
    }

    fn build(self, page_index: u32) -> OcrPage {
        OcrPage {
            page_index,
            width_px: self.width_px,
            height_px: self.height_px,
            dpi: self.dpi,
            blocks: self.blocks,
        }
    }
}

impl Default for PageBuilder {
    fn default() -> Self {
        Self::new()
    }
}

// ============================================================================
// Line Builder
// ============================================================================

/// OcrLine ビルダー
pub struct LineBuilder {
    id: LineId,
    text: String,
    bbox: Option<BBox>,
    tokens: Vec<OcrToken>,
}

impl LineBuilder {
    /// 指定 ID で作成
    pub fn new(id: LineId) -> Self {
        Self {
            id,
            text: String::new(),
            bbox: None,
            tokens: Vec::new(),
        }
    }

    /// 自動 ID で作成（簡略記法）
    pub fn auto() -> Self {
        Self::new(LineId::new())
    }

    /// Line の bbox を設定
    pub fn bbox(mut self, bbox: BBox) -> Self {
        self.bbox = Some(bbox);
        self
    }

    /// Token を追加（ID 自動生成）
    pub fn token(mut self, text: &str, bbox: Option<BBox>) -> Self {
        let token = TokenBuilder::auto()
            .text(text)
            .maybe_bbox(bbox)
            .build();
        self.tokens.push(token);
        self
    }

    /// Token を追加（ID 指定）
    pub fn token_with_id(mut self, id: TokenId, text: &str, bbox: Option<BBox>) -> Self {
        let token = TokenBuilder::new(id)
            .text(text)
            .maybe_bbox(bbox)
            .build();
        self.tokens.push(token);
        self
    }

    /// TokenBuilder から追加
    pub fn add_token(mut self, token: TokenBuilder) -> Self {
        self.tokens.push(token.build());
        self
    }

    fn build(mut self) -> OcrLine {
        // text を tokens から構築（未設定の場合）
        if self.text.is_empty() {
            self.text = self.tokens.iter().map(|t| t.text.as_str()).collect::<Vec<_>>().join("");
        }
        OcrLine {
            id: self.id,
            text: self.text,
            bbox: self.bbox,
            tokens: self.tokens,
            confidence: Some(0.9),
        }
    }
}

// ============================================================================
// Token Builder
// ============================================================================

/// OcrToken ビルダー
pub struct TokenBuilder {
    id: TokenId,
    text: String,
    bbox: Option<BBox>,
    confidence: f32,
}

impl TokenBuilder {
    /// 指定 ID で作成
    pub fn new(id: TokenId) -> Self {
        Self {
            id,
            text: String::new(),
            bbox: None,
            confidence: 0.9,
        }
    }

    /// 自動 ID で作成
    pub fn auto() -> Self {
        Self::new(TokenId::new())
    }

    pub fn text(mut self, text: &str) -> Self {
        self.text = text.to_string();
        self
    }

    pub fn bbox(mut self, bbox: BBox) -> Self {
        self.bbox = Some(bbox);
        self
    }

    pub fn maybe_bbox(mut self, bbox: Option<BBox>) -> Self {
        self.bbox = bbox;
        self
    }

    pub fn confidence(mut self, confidence: f32) -> Self {
        self.confidence = confidence;
        self
    }

    pub fn build(self) -> OcrToken {
        OcrToken {
            id: self.id,
            text: self.text,
            bbox: self.bbox,
            token_type: TokenType::Unknown,
            normalized: None,
            confidence: self.confidence,
            provenance: Provenance {
                engine: "test".to_string(),
                page_index: 0,
                engine_ref: None,
                created_at: None,
                bbox_filled_by: None,
            },
        }
    }
}

// ============================================================================
// Table Builder
// ============================================================================

/// TableBlock ビルダー
pub struct TableBuilder {
    rows: Vec<TableRow>,
    row_counter: usize,
}

impl TableBuilder {
    pub fn new() -> Self {
        Self {
            rows: Vec::new(),
            row_counter: 0,
        }
    }

    /// 行を追加
    pub fn row(mut self, cells: Vec<CellBuilder>) -> Self {
        let row_index = self.row_counter as u32;
        self.row_counter += 1;
        let built_cells: Vec<TableCell> = cells
            .into_iter()
            .enumerate()
            .map(|(col, c)| c.build(row_index, col as u32))
            .collect();
        self.rows.push(TableRow { cells: built_cells });
        self
    }

    fn build(self) -> TableBlock {
        // reading_order を rows から構築
        let reading_order: Vec<CellId> = self
            .rows
            .iter()
            .flat_map(|r| r.cells.iter().map(|c| c.id.clone()))
            .collect();

        TableBlock {
            rows: self.rows,
            headers: None,
            reading_order,
        }
    }
}

impl Default for TableBuilder {
    fn default() -> Self {
        Self::new()
    }
}

// ============================================================================
// Cell Builder
// ============================================================================

/// TableCell ビルダー
pub struct CellBuilder {
    id: CellId,
    text: String,
    bbox: Option<BBox>,
    tokens: Vec<OcrToken>,
}

impl CellBuilder {
    /// 指定 ID で作成
    pub fn new(id: CellId) -> Self {
        Self {
            id,
            text: String::new(),
            bbox: None,
            tokens: Vec::new(),
        }
    }

    /// 自動 ID で作成
    pub fn auto() -> Self {
        Self::new(CellId::new())
    }

    pub fn text(mut self, text: &str) -> Self {
        self.text = text.to_string();
        self
    }

    pub fn bbox(mut self, bbox: BBox) -> Self {
        self.bbox = Some(bbox);
        self
    }

    pub fn maybe_bbox(mut self, bbox: Option<BBox>) -> Self {
        self.bbox = bbox;
        self
    }

    fn build(self, row_index: u32, col_index: u32) -> TableCell {
        TableCell {
            id: self.id,
            row_index,
            col_index,
            row_span: 1,
            col_span: 1,
            text: self.text,
            tokens: self.tokens,
            bbox: self.bbox,
            confidence: 0.9,
            is_header: false,
        }
    }
}

// ============================================================================
// Response Builder (for apply tests)
// ============================================================================

/// BBoxFillResponse ビルダー
pub struct ResponseBuilder {
    doc_id: String,
    page_index: u32,
    hints: Vec<BBoxHint>,
    errors: Vec<FillError>,
}

impl ResponseBuilder {
    pub fn new(doc_id: &str, page_index: u32) -> Self {
        Self {
            doc_id: doc_id.to_string(),
            page_index,
            hints: Vec::new(),
            errors: Vec::new(),
        }
    }

    /// Token hint を追加
    pub fn token_hint(mut self, id: TokenId, bbox: BBox, confidence: f32) -> Self {
        self.hints.push(BBoxHint {
            id: ElementId::Token(id),
            bbox,
            confidence,
            evidence: None,
        });
        self
    }

    /// Line hint を追加
    pub fn line_hint(mut self, id: LineId, bbox: BBox, confidence: f32) -> Self {
        self.hints.push(BBoxHint {
            id: ElementId::Line(id),
            bbox,
            confidence,
            evidence: None,
        });
        self
    }

    /// Cell hint を追加
    pub fn cell_hint(mut self, id: CellId, bbox: BBox, confidence: f32) -> Self {
        self.hints.push(BBoxHint {
            id: ElementId::Cell(id),
            bbox,
            confidence,
            evidence: None,
        });
        self
    }

    /// 生の BBoxHint を追加
    pub fn hint(mut self, hint: BBoxHint) -> Self {
        self.hints.push(hint);
        self
    }

    pub fn build(self) -> BBoxFillResponse {
        BBoxFillResponse {
            doc_id: self.doc_id,
            page_index: self.page_index,
            hints: self.hints,
            errors: self.errors,
        }
    }
}

// ============================================================================
// Tests
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_element_id_helpers() {
        assert_eq!(tok("1").0, "tok_1");
        assert_eq!(ln("abc").0, "ln_abc");
        assert_eq!(cel("x").0, "cel_x");
        assert_eq!(blk("2").0, "blk_2");
    }

    #[test]
    fn test_doc_builder_single_page() {
        let token_id = tok("1");
        let doc = DocBuilder::new()
            .page(
                PageBuilder::new()
                    .line(LineBuilder::new(ln("1")).token_with_id(token_id.clone(), "test", None)),
            )
            .build();

        assert_eq!(doc.pages.len(), 1);
        assert_eq!(doc.pages[0].page_index, 0);

        if let BlockContent::Lines { lines } = &doc.pages[0].blocks[0].content {
            assert_eq!(lines[0].tokens[0].id, token_id);
            assert_eq!(lines[0].tokens[0].text, "test");
            assert!(lines[0].tokens[0].bbox.is_none());
        } else {
            panic!("Expected Lines content");
        }
    }

    #[test]
    fn test_doc_builder_with_bbox() {
        let doc = DocBuilder::new()
            .page(
                PageBuilder::new()
                    .size(800, 600, 100)
                    .line(
                        LineBuilder::auto()
                            .token("A", Some(bbox(0.0, 0.0, 50.0, 20.0)))
                            .token("B", None),
                    ),
            )
            .build();

        assert_eq!(doc.pages[0].width_px, 800);
        assert_eq!(doc.pages[0].height_px, 600);

        if let BlockContent::Lines { lines } = &doc.pages[0].blocks[0].content {
            assert!(lines[0].tokens[0].bbox.is_some());
            assert!(lines[0].tokens[1].bbox.is_none());
        }
    }

    #[test]
    fn test_table_builder() {
        let doc = DocBuilder::new()
            .page(
                PageBuilder::new().table(
                    TableBuilder::new().row(vec![
                        CellBuilder::new(cel("1")).text("A"),
                        CellBuilder::new(cel("2")).text("B").bbox(bbox(0.0, 0.0, 50.0, 20.0)),
                    ]),
                ),
            )
            .build();

        if let BlockContent::Table { table } = &doc.pages[0].blocks[0].content {
            assert_eq!(table.rows.len(), 1);
            assert_eq!(table.rows[0].cells.len(), 2);
            assert_eq!(table.rows[0].cells[0].id, cel("1"));
            assert!(table.rows[0].cells[0].bbox.is_none());
            assert!(table.rows[0].cells[1].bbox.is_some());
        } else {
            panic!("Expected Table content");
        }
    }

    #[test]
    fn test_response_builder() {
        let token_id = tok("1");
        let response = ResponseBuilder::new("doc_1", 0)
            .token_hint(token_id.clone(), bbox(10.0, 20.0, 100.0, 40.0), 0.9)
            .build();

        assert_eq!(response.hints.len(), 1);
        assert_eq!(response.hints[0].id, ElementId::Token(token_id));
        assert_eq!(response.hints[0].confidence, 0.9);
    }
}
