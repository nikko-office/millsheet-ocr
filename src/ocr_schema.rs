//! OCR Schema - 共通スキーマ定義
//!
//! 仕様: spec/10_ocr_schema.md
//!
//! このモジュールは「全員が依存する契約」。
//! 変更時は spec と同期を保つこと。

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use uuid::Uuid;

/// スキーマバージョン
pub const OCR_SCHEMA_VERSION: &str = "1.0.0";

// ============================================================================
// Stable ID Types (newtype pattern)
// ============================================================================

/// Block の安定ID
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct BlockId(pub String);

impl BlockId {
    pub fn new() -> Self {
        Self(format!("blk_{}", Uuid::new_v4()))
    }
}

impl Default for BlockId {
    fn default() -> Self {
        Self::new()
    }
}

/// Line の安定ID
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct LineId(pub String);

impl LineId {
    pub fn new() -> Self {
        Self(format!("ln_{}", Uuid::new_v4()))
    }
}

impl Default for LineId {
    fn default() -> Self {
        Self::new()
    }
}

/// Token の安定ID
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TokenId(pub String);

impl TokenId {
    pub fn new() -> Self {
        Self(format!("tok_{}", Uuid::new_v4()))
    }
}

impl Default for TokenId {
    fn default() -> Self {
        Self::new()
    }
}

/// Cell の安定ID
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct CellId(pub String);

impl CellId {
    pub fn new() -> Self {
        Self(format!("cel_{}", Uuid::new_v4()))
    }
}

impl Default for CellId {
    fn default() -> Self {
        Self::new()
    }
}

// ============================================================================
// BBox - 座標系の固定仕様
// ============================================================================

/// 位置情報（Bounding Box）
///
/// 座標系:
/// - 原点: 左上
/// - X軸: 右方向が正
/// - Y軸: 下方向が正
/// - 単位: ピクセル
/// - 基準DPI: 200
///
/// 不変条件:
/// - x0 < x1
/// - y0 < y1
/// - 全座標 >= 0
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
pub struct BBox {
    /// 左端 X（ピクセル）
    pub x0: f32,
    /// 上端 Y（ピクセル）
    pub y0: f32,
    /// 右端 X（ピクセル）
    pub x1: f32,
    /// 下端 Y（ピクセル）
    pub y1: f32,
}

impl BBox {
    /// 新しい BBox を作成（バリデーション付き）
    pub fn new(x0: f32, y0: f32, x1: f32, y1: f32) -> Result<Self, BBoxError> {
        let bbox = Self { x0, y0, x1, y1 };
        bbox.validate()?;
        Ok(bbox)
    }

    /// バリデーションなしで作成（信頼できるソースからの場合のみ）
    pub fn new_unchecked(x0: f32, y0: f32, x1: f32, y1: f32) -> Self {
        Self { x0, y0, x1, y1 }
    }

    /// 幅を取得
    pub fn width(&self) -> f32 {
        (self.x1 - self.x0).max(0.0)
    }

    /// 高さを取得
    pub fn height(&self) -> f32 {
        (self.y1 - self.y0).max(0.0)
    }

    /// バリデーション
    pub fn validate(&self) -> Result<(), BBoxError> {
        if self.x0 < 0.0 || self.y0 < 0.0 {
            return Err(BBoxError::NegativeCoordinate);
        }
        if self.x0 >= self.x1 {
            return Err(BBoxError::InvalidXRange);
        }
        if self.y0 >= self.y1 {
            return Err(BBoxError::InvalidYRange);
        }
        Ok(())
    }

    /// ページ境界でクランプ
    pub fn clamp_to_page(&self, page_width: f32, page_height: f32) -> Self {
        Self {
            x0: self.x0.max(0.0),
            y0: self.y0.max(0.0),
            x1: self.x1.min(page_width),
            y1: self.y1.min(page_height),
        }
    }

    /// 他の BBox を包含するか
    pub fn contains(&self, other: &BBox) -> bool {
        self.x0 <= other.x0 && self.y0 <= other.y0 && self.x1 >= other.x1 && self.y1 >= other.y1
    }
}

impl Default for BBox {
    fn default() -> Self {
        Self {
            x0: 0.0,
            y0: 0.0,
            x1: 1.0,
            y1: 1.0,
        }
    }
}

/// BBox のエラー
#[derive(Debug, Clone, PartialEq)]
pub enum BBoxError {
    NegativeCoordinate,
    InvalidXRange,
    InvalidYRange,
}

impl std::fmt::Display for BBoxError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            BBoxError::NegativeCoordinate => write!(f, "Coordinate is negative"),
            BBoxError::InvalidXRange => write!(f, "x0 must be less than x1"),
            BBoxError::InvalidYRange => write!(f, "y0 must be less than y1"),
        }
    }
}

impl std::error::Error for BBoxError {}

// ============================================================================
// Document Structure
// ============================================================================

/// OCR結果の正本（最上位構造）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OcrDocument {
    pub schema_version: String,
    pub doc_id: String,
    pub source: SourceRef,
    pub engine: EngineInfo,
    pub pages: Vec<OcrPage>,
    pub artifacts: Artifacts,
    pub meta: HashMap<String, String>,
}

impl OcrDocument {
    /// 新しいドキュメントを作成
    pub fn new(source: SourceRef, engine: EngineInfo) -> Self {
        Self {
            schema_version: OCR_SCHEMA_VERSION.to_string(),
            doc_id: Uuid::new_v4().to_string(),
            source,
            engine,
            pages: Vec::new(),
            artifacts: Artifacts::default(),
            meta: HashMap::new(),
        }
    }

    /// バリデーション
    pub fn validate(&self) -> Result<(), ValidationError> {
        // doc_id チェック
        if self.doc_id.is_empty() {
            return Err(ValidationError::EmptyDocId);
        }

        // schema_version チェック
        if !self.schema_version.starts_with("1.") {
            return Err(ValidationError::InvalidSchemaVersion);
        }

        // ページのバリデーション
        for page in &self.pages {
            page.validate()?;
        }

        Ok(())
    }
}

/// 元ファイル参照
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SourceRef {
    pub filename: Option<String>,
    pub mime: String,
    pub sha256: Option<String>,
}

/// エンジン情報
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EngineInfo {
    pub name: String,
    pub model: Option<String>,
    pub requested: OcrRequestOptions,
    pub raw_response_kept: bool,
}

/// OCRリクエストオプション
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct OcrRequestOptions {
    pub keep_layout: bool,
    pub want_bbox: bool,
    pub prefer_japanese: bool,
    pub prefer_math_symbols: bool,
    pub detect_tables: bool,
    pub enable_preprocess: bool,
    pub target_dpi: u32,
}

/// 付帯出力
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Artifacts {
    pub markdown: Option<String>,
    pub html: Option<String>,
    pub latex: Option<String>,
    pub raw_ref: Option<String>,
}

// ============================================================================
// Page Structure
// ============================================================================

/// 1ページ分
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OcrPage {
    pub page_index: u32,
    pub width_px: u32,
    pub height_px: u32,
    pub dpi: u32,
    pub blocks: Vec<OcrBlock>,
}

impl OcrPage {
    pub fn validate(&self) -> Result<(), ValidationError> {
        if self.width_px == 0 || self.height_px == 0 {
            return Err(ValidationError::InvalidPageSize);
        }

        for block in &self.blocks {
            block.validate(self.width_px as f32, self.height_px as f32)?;
        }

        Ok(())
    }
}

// ============================================================================
// Block Structure
// ============================================================================

/// ブロック（段落/表/注記欄など）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OcrBlock {
    pub id: BlockId,
    pub block_type: BlockType,
    pub bbox: Option<BBox>,
    pub content: BlockContent,
    pub confidence: Option<f32>,
}

impl OcrBlock {
    pub fn validate(&self, page_width: f32, page_height: f32) -> Result<(), ValidationError> {
        if let Some(bbox) = &self.bbox {
            bbox.validate().map_err(|_| ValidationError::InvalidBBox)?;
            if bbox.x1 > page_width || bbox.y1 > page_height {
                // 警告のみ（clamp で対応可能）
            }
        }

        match &self.content {
            BlockContent::Lines { lines } => {
                for line in lines {
                    line.validate()?;
                }
            }
            BlockContent::Table { table } => {
                table.validate()?;
            }
        }

        Ok(())
    }
}

/// ブロック種別
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum BlockType {
    Paragraph,
    Table,
    TitleBlock,
    Notes,
    Unknown,
}

/// ブロックの内容
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum BlockContent {
    Lines { lines: Vec<OcrLine> },
    Table { table: TableBlock },
}

// ============================================================================
// Line Structure
// ============================================================================

/// 行
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OcrLine {
    pub id: LineId,
    pub text: String,
    pub bbox: Option<BBox>,
    pub tokens: Vec<OcrToken>,
    pub confidence: Option<f32>,
}

impl OcrLine {
    pub fn validate(&self) -> Result<(), ValidationError> {
        for token in &self.tokens {
            token.validate()?;
        }
        Ok(())
    }

    /// tokens から text を再構築
    pub fn rebuild_text(&mut self) {
        self.text = self.tokens.iter().map(|t| t.text.as_str()).collect::<Vec<_>>().join("");
    }

    /// tokens の bbox から line の bbox を算出
    pub fn derive_bbox_from_tokens(&mut self) {
        let bboxes: Vec<&BBox> = self.tokens.iter().filter_map(|t| t.bbox.as_ref()).collect();
        if bboxes.is_empty() {
            return;
        }

        let x0 = bboxes.iter().map(|b| b.x0).fold(f32::INFINITY, f32::min);
        let y0 = bboxes.iter().map(|b| b.y0).fold(f32::INFINITY, f32::min);
        let x1 = bboxes.iter().map(|b| b.x1).fold(f32::NEG_INFINITY, f32::max);
        let y1 = bboxes.iter().map(|b| b.y1).fold(f32::NEG_INFINITY, f32::max);

        self.bbox = Some(BBox::new_unchecked(x0, y0, x1, y1));
    }
}

// ============================================================================
// Token Structure (最小単位)
// ============================================================================

/// トークン（最小単位）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OcrToken {
    pub id: TokenId,
    pub text: String,
    pub bbox: Option<BBox>,
    pub token_type: TokenType,
    pub normalized: Option<NormalizedValue>,
    pub confidence: f32,
    pub provenance: Provenance,
}

impl OcrToken {
    pub fn validate(&self) -> Result<(), ValidationError> {
        if self.confidence < 0.0 || self.confidence > 1.0 {
            return Err(ValidationError::InvalidConfidence);
        }
        Ok(())
    }
}

/// トークン種別
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum TokenType {
    JapaneseText,
    LatinText,
    Number,
    Dimension,
    Symbol,
    Punctuation,
    Whitespace,
    Unknown,
}

/// 正規化された値
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum NormalizedValue {
    Number { value: f64 },
    Dimension {
        dim_kind: DimensionKind,
        raw: String,
        value: Option<f64>,
        unit: Option<String>,
    },
    Text { value: String },
}

/// 寸法の種別
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum DimensionKind {
    Diameter,
    Radius,
    Thread,
    Tolerance,
    Angle,
    Linear,
    Unknown,
}

/// 追跡情報
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Provenance {
    pub engine: String,
    pub page_index: u32,
    pub engine_ref: Option<String>,
    pub created_at: Option<String>,
    pub bbox_filled_by: Option<BBoxFillInfo>,
}

/// BBox補完情報
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BBoxFillInfo {
    pub engine: String,
    pub filled_at: String,
    pub original_confidence: f32,
}

// ============================================================================
// Table Structure
// ============================================================================

/// 表ブロック
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TableBlock {
    pub rows: Vec<TableRow>,
    pub headers: Option<Vec<String>>,
    pub reading_order: Vec<CellId>,
}

impl TableBlock {
    pub fn validate(&self) -> Result<(), ValidationError> {
        for row in &self.rows {
            for cell in &row.cells {
                cell.validate()?;
            }
        }
        Ok(())
    }
}

/// 表の行
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TableRow {
    pub cells: Vec<TableCell>,
}

/// 表のセル
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TableCell {
    pub id: CellId,
    pub row_index: u32,
    pub col_index: u32,
    pub row_span: u32,
    pub col_span: u32,
    pub text: String,
    pub tokens: Vec<OcrToken>,
    pub bbox: Option<BBox>,
    pub confidence: f32,
    pub is_header: bool,
}

impl TableCell {
    pub fn validate(&self) -> Result<(), ValidationError> {
        if self.confidence < 0.0 || self.confidence > 1.0 {
            return Err(ValidationError::InvalidConfidence);
        }
        Ok(())
    }
}

// ============================================================================
// Input Types
// ============================================================================

/// OCR入力
pub struct OcrInput {
    pub doc_id: String,
    pub mime: String,
    pub bytes: Vec<u8>,
    pub filename: Option<String>,
}

// ============================================================================
// ElementId - 統一ID型（JSON往復で型安全）
// ============================================================================

/// 要素の種別
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ElementKind {
    Token,
    Line,
    Cell,
}

/// 統一要素ID（Token/Line/Cell を一つの型で扱う）
///
/// JSON シリアライズ: prefix 付き文字列として保存
/// - Token: "tok_xxxxxxxx-..."
/// - Line:  "ln_xxxxxxxx-..."
/// - Cell:  "cel_xxxxxxxx-..."
///
/// デシリアライズ時に prefix から kind を復元
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ElementId {
    Token(TokenId),
    Line(LineId),
    Cell(CellId),
}

impl ElementId {
    /// 文字列から ElementId をパース（prefix で判定）
    pub fn parse(s: &str) -> Result<Self, ElementIdError> {
        if s.starts_with("tok_") {
            Ok(ElementId::Token(TokenId(s.to_string())))
        } else if s.starts_with("ln_") {
            Ok(ElementId::Line(LineId(s.to_string())))
        } else if s.starts_with("cel_") {
            Ok(ElementId::Cell(CellId(s.to_string())))
        } else {
            Err(ElementIdError::UnknownPrefix(s.to_string()))
        }
    }

    /// kind を取得
    pub fn kind(&self) -> ElementKind {
        match self {
            ElementId::Token(_) => ElementKind::Token,
            ElementId::Line(_) => ElementKind::Line,
            ElementId::Cell(_) => ElementKind::Cell,
        }
    }

    /// 文字列表現を取得
    pub fn as_str(&self) -> &str {
        match self {
            ElementId::Token(id) => &id.0,
            ElementId::Line(id) => &id.0,
            ElementId::Cell(id) => &id.0,
        }
    }

    /// kind との整合性をチェック
    pub fn validate_kind(&self, expected: ElementKind) -> Result<(), ElementIdError> {
        if self.kind() == expected {
            Ok(())
        } else {
            Err(ElementIdError::KindMismatch {
                id: self.as_str().to_string(),
                expected,
                actual: self.kind(),
            })
        }
    }
}

impl Serialize for ElementId {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for ElementId {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let s = String::deserialize(deserializer)?;
        ElementId::parse(&s).map_err(serde::de::Error::custom)
    }
}

/// ElementId のエラー
#[derive(Debug, Clone, PartialEq)]
pub enum ElementIdError {
    UnknownPrefix(String),
    KindMismatch {
        id: String,
        expected: ElementKind,
        actual: ElementKind,
    },
}

impl std::fmt::Display for ElementIdError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ElementIdError::UnknownPrefix(s) => {
                write!(f, "Unknown ID prefix: {} (expected tok_/ln_/cel_)", s)
            }
            ElementIdError::KindMismatch { id, expected, actual } => {
                write!(
                    f,
                    "Kind mismatch for {}: expected {:?}, got {:?}",
                    id, expected, actual
                )
            }
        }
    }
}

impl std::error::Error for ElementIdError {}

// ============================================================================
// BBox Fill Types (spec/40_bbox_filler_api.md)
// ============================================================================

/// 収集された bbox 欠損要素
#[derive(Debug, Clone)]
pub struct MissingBBox {
    pub id: ElementId,
    pub kind: ElementKind,
    pub text: String,
    pub page_index: u32,
    pub hint_region: Option<BBox>,
}

/// 推論APIへのリクエスト（ページ単位）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BBoxFillRequest {
    pub doc_id: String,
    pub page_index: u32,
    pub page_width_px: u32,
    pub page_height_px: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub page_image_base64: Option<String>,
    pub targets: Vec<BBoxTarget>,
}

/// 推論対象（1要素）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BBoxTarget {
    pub id: ElementId,
    pub kind: ElementKind,
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hint_region: Option<BBox>,
}

impl From<MissingBBox> for BBoxTarget {
    fn from(m: MissingBBox) -> Self {
        BBoxTarget {
            id: m.id,
            kind: m.kind,
            text: m.text,
            hint_region: m.hint_region,
        }
    }
}

/// 推論APIからのレスポンス
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BBoxFillResponse {
    pub doc_id: String,
    pub page_index: u32,
    pub hints: Vec<BBoxHint>,
    #[serde(default)]
    pub errors: Vec<FillError>,
}

/// 推論結果（1要素）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BBoxHint {
    pub id: ElementId,
    pub bbox: BBox,
    pub confidence: f32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub evidence: Option<String>,
}

/// 推論エラー（1要素）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FillError {
    pub id: ElementId,
    pub reason: FillErrorReason,
}

/// エラー理由
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum FillErrorReason {
    NotFound,
    Ambiguous,
    LowQuality,
    Other(String),
}

/// BBox Fill オプション
#[derive(Debug, Clone)]
pub struct BBoxFillOptions {
    /// Token の bbox を埋める
    pub fill_tokens: bool,
    /// Line の bbox を埋める
    pub fill_lines: bool,
    /// Cell の bbox を埋める
    pub fill_cells: bool,
    /// Token bbox から Line bbox を算出
    pub derive_line_from_tokens: bool,
    /// 最小信頼度（これ未満は適用しない）
    pub min_confidence: f32,
    /// 最大処理ページ数
    pub max_pages: Option<u32>,
    /// dry run（適用せずに結果のみ返す）
    pub dry_run: bool,
    /// 1リクエストあたりの最大ターゲット数（超過時は自動分割）
    pub max_targets_per_request: usize,
    /// 最大ページ並列数
    pub max_concurrent_pages: usize,
}

impl Default for BBoxFillOptions {
    fn default() -> Self {
        Self {
            fill_tokens: true,
            fill_lines: true,
            fill_cells: true,
            derive_line_from_tokens: true,
            min_confidence: 0.65,
            max_pages: None,
            dry_run: false,
            max_targets_per_request: 50,
            max_concurrent_pages: 5,
        }
    }
}

/// 適用結果
#[derive(Debug, Clone, Default)]
pub struct BBoxApplyResult {
    /// 正常適用
    pub applied: usize,
    /// 無効な bbox で reject
    pub rejected_invalid: usize,
    /// ID 不一致で reject
    pub rejected_no_match: usize,
    /// clamp して適用
    pub clamped: usize,
    /// 低信頼度でスキップ
    pub skipped_low_conf: usize,
}

impl BBoxApplyResult {
    pub fn merge(&mut self, other: &BBoxApplyResult) {
        self.applied += other.applied;
        self.rejected_invalid += other.rejected_invalid;
        self.rejected_no_match += other.rejected_no_match;
        self.clamped += other.clamped;
        self.skipped_low_conf += other.skipped_low_conf;
    }
}

// ============================================================================
// Validation
// ============================================================================

/// バリデーションエラー
#[derive(Debug, Clone, PartialEq)]
pub enum ValidationError {
    EmptyDocId,
    InvalidSchemaVersion,
    InvalidPageSize,
    InvalidBBox,
    InvalidConfidence,
    DuplicateId(String),
}

impl std::fmt::Display for ValidationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ValidationError::EmptyDocId => write!(f, "doc_id is empty"),
            ValidationError::InvalidSchemaVersion => write!(f, "Invalid schema version"),
            ValidationError::InvalidPageSize => write!(f, "Invalid page size"),
            ValidationError::InvalidBBox => write!(f, "Invalid bounding box"),
            ValidationError::InvalidConfidence => write!(f, "Confidence must be 0.0-1.0"),
            ValidationError::DuplicateId(id) => write!(f, "Duplicate ID: {}", id),
        }
    }
}

impl std::error::Error for ValidationError {}

// ============================================================================
// Token Classification
// ============================================================================

/// テキストからトークン種別を分類
pub fn classify_token(text: &str) -> (TokenType, Option<NormalizedValue>) {
    let s = text.trim();

    // 空白
    if s.is_empty() || s.chars().all(|c| c.is_whitespace()) {
        return (TokenType::Whitespace, None);
    }

    // 寸法（直径）
    if s.starts_with('φ') || s.starts_with('Φ') || s.starts_with('⌀') {
        let num: String = s.chars().skip(1).collect();
        let value = num.parse::<f64>().ok();
        return (
            TokenType::Dimension,
            Some(NormalizedValue::Dimension {
                dim_kind: DimensionKind::Diameter,
                raw: s.to_string(),
                value,
                unit: Some("mm".to_string()),
            }),
        );
    }

    // 半径 R
    if s.starts_with('R') && s.len() > 1 && s.chars().nth(1).map_or(false, |c| c.is_ascii_digit()) {
        let num = &s[1..];
        let value = num.parse::<f64>().ok();
        return (
            TokenType::Dimension,
            Some(NormalizedValue::Dimension {
                dim_kind: DimensionKind::Radius,
                raw: s.to_string(),
                value,
                unit: Some("mm".to_string()),
            }),
        );
    }

    // ねじ M
    if s.starts_with('M') && s.len() > 1 && s.chars().nth(1).map_or(false, |c| c.is_ascii_digit()) {
        return (
            TokenType::Dimension,
            Some(NormalizedValue::Dimension {
                dim_kind: DimensionKind::Thread,
                raw: s.to_string(),
                value: None,
                unit: None,
            }),
        );
    }

    // 角度
    if s.ends_with('°') {
        let num = s.trim_end_matches('°');
        let value = num.parse::<f64>().ok();
        return (
            TokenType::Dimension,
            Some(NormalizedValue::Dimension {
                dim_kind: DimensionKind::Angle,
                raw: s.to_string(),
                value,
                unit: Some("deg".to_string()),
            }),
        );
    }

    // 公差
    if s.contains('±') || (s.contains('+') && s.contains('-')) {
        return (
            TokenType::Dimension,
            Some(NormalizedValue::Dimension {
                dim_kind: DimensionKind::Tolerance,
                raw: s.to_string(),
                value: None,
                unit: Some("mm".to_string()),
            }),
        );
    }

    // 数値
    if let Ok(v) = s.parse::<f64>() {
        return (TokenType::Number, Some(NormalizedValue::Number { value: v }));
    }

    // 日本語（ひらがな/カタカナ/漢字を含む）
    if s.chars().any(|c| {
        ('\u{3040}'..='\u{309F}').contains(&c)  // ひらがな
            || ('\u{30A0}'..='\u{30FF}').contains(&c)  // カタカナ
            || ('\u{4E00}'..='\u{9FFF}').contains(&c)  // 漢字
    }) {
        return (
            TokenType::JapaneseText,
            Some(NormalizedValue::Text {
                value: s.to_string(),
            }),
        );
    }

    // ラテン文字
    if s.chars().all(|c| c.is_ascii_alphabetic()) {
        return (
            TokenType::LatinText,
            Some(NormalizedValue::Text {
                value: s.to_string(),
            }),
        );
    }

    (TokenType::Unknown, None)
}

// ============================================================================
// Tests
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_bbox_validation() {
        assert!(BBox::new(0.0, 0.0, 100.0, 100.0).is_ok());
        assert!(BBox::new(100.0, 0.0, 50.0, 100.0).is_err()); // x0 >= x1
        assert!(BBox::new(-10.0, 0.0, 100.0, 100.0).is_err()); // negative
    }

    #[test]
    fn test_stable_id_generation() {
        let id1 = TokenId::new();
        let id2 = TokenId::new();
        assert_ne!(id1, id2);
        assert!(id1.0.starts_with("tok_"));
    }

    #[test]
    fn test_classify_token() {
        assert_eq!(classify_token("φ12").0, TokenType::Dimension);
        assert_eq!(classify_token("R5").0, TokenType::Dimension);
        assert_eq!(classify_token("M6").0, TokenType::Dimension);
        assert_eq!(classify_token("90°").0, TokenType::Dimension);
        assert_eq!(classify_token("±0.1").0, TokenType::Dimension);
        assert_eq!(classify_token("123").0, TokenType::Number);
        assert_eq!(classify_token("内径").0, TokenType::JapaneseText);
        assert_eq!(classify_token("   ").0, TokenType::Whitespace);
    }

    #[test]
    fn test_document_validation() {
        let doc = OcrDocument::new(
            SourceRef::default(),
            EngineInfo {
                name: "test".to_string(),
                model: None,
                requested: OcrRequestOptions::default(),
                raw_response_kept: false,
            },
        );
        assert!(doc.validate().is_ok());
    }

    #[test]
    fn test_element_id_parse() {
        // Valid prefixes
        let tok = ElementId::parse("tok_12345678-1234-1234-1234-123456789012").unwrap();
        assert!(matches!(tok, ElementId::Token(_)));
        assert_eq!(tok.kind(), ElementKind::Token);

        let ln = ElementId::parse("ln_12345678-1234-1234-1234-123456789012").unwrap();
        assert!(matches!(ln, ElementId::Line(_)));
        assert_eq!(ln.kind(), ElementKind::Line);

        let cel = ElementId::parse("cel_12345678-1234-1234-1234-123456789012").unwrap();
        assert!(matches!(cel, ElementId::Cell(_)));
        assert_eq!(cel.kind(), ElementKind::Cell);

        // Invalid prefix
        let err = ElementId::parse("blk_12345678").unwrap_err();
        assert!(matches!(err, ElementIdError::UnknownPrefix(_)));
    }

    #[test]
    fn test_element_id_serde_roundtrip() {
        let original = ElementId::Token(TokenId::new());
        let json = serde_json::to_string(&original).unwrap();
        let restored: ElementId = serde_json::from_str(&json).unwrap();
        assert_eq!(original, restored);
    }

    #[test]
    fn test_element_id_validate_kind() {
        let tok = ElementId::Token(TokenId::new());
        assert!(tok.validate_kind(ElementKind::Token).is_ok());
        assert!(tok.validate_kind(ElementKind::Cell).is_err());
    }

    #[test]
    fn test_bbox_target_from_missing() {
        let missing = MissingBBox {
            id: ElementId::Token(TokenId::new()),
            kind: ElementKind::Token,
            text: "φ12".to_string(),
            page_index: 0,
            hint_region: Some(BBox::new_unchecked(10.0, 20.0, 50.0, 40.0)),
        };
        let target: BBoxTarget = missing.into();
        assert_eq!(target.text, "φ12");
        assert!(target.hint_region.is_some());
    }

    #[test]
    fn test_derive_bbox_from_tokens() {
        let mut line = OcrLine {
            id: LineId::new(),
            text: String::new(),
            bbox: None,
            tokens: vec![
                OcrToken {
                    id: TokenId::new(),
                    text: "A".to_string(),
                    bbox: Some(BBox::new_unchecked(0.0, 0.0, 10.0, 20.0)),
                    token_type: TokenType::LatinText,
                    normalized: None,
                    confidence: 0.9,
                    provenance: Provenance {
                        engine: "test".to_string(),
                        page_index: 0,
                        engine_ref: None,
                        created_at: None,
                        bbox_filled_by: None,
                    },
                },
                OcrToken {
                    id: TokenId::new(),
                    text: "B".to_string(),
                    bbox: Some(BBox::new_unchecked(10.0, 5.0, 25.0, 25.0)),
                    token_type: TokenType::LatinText,
                    normalized: None,
                    confidence: 0.9,
                    provenance: Provenance {
                        engine: "test".to_string(),
                        page_index: 0,
                        engine_ref: None,
                        created_at: None,
                        bbox_filled_by: None,
                    },
                },
            ],
            confidence: None,
        };

        line.derive_bbox_from_tokens();

        let bbox = line.bbox.unwrap();
        assert_eq!(bbox.x0, 0.0);
        assert_eq!(bbox.y0, 0.0);
        assert_eq!(bbox.x1, 25.0);
        assert_eq!(bbox.y1, 25.0);
    }
}
