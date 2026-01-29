//! Mill Sheet Schema - ミルシート構造化データモデル
//!
//! 仕様: spec/60_mill_sheet_fields.md
//!
//! 設計方針:
//! - 値は Option（見つからなかった場合は None）
//! - 候補は複数持てる（Candidate<T>）
//! - 各候補に confidence + 根拠（reason）を持つ
//! - bbox 情報を保持（どこから読んだかの説明可能性）
//! - 100%確定を前提としない

use serde::{Deserialize, Serialize};
use std::collections::HashMap;

use crate::ocr_schema::BBox;

// ============================================================================
// Candidate: 候補値（確定ではない）
// ============================================================================

/// 抽出候補（1つの値 + 根拠）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Candidate<T> {
    /// 候補値
    pub value: T,
    /// 信頼度 (0.0 - 1.0)
    pub confidence: f32,
    /// 抽出根拠（人が読んで判断できる説明）
    pub reason: String,
    /// 値の出所（bbox 座標）
    pub source_bbox: Option<BBox>,
    /// 値のテキスト出所（OCR生テキスト）
    pub source_text: Option<String>,
}

/// 複数候補を保持するフィールド
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct CandidateField<T> {
    /// 候補リスト（confidence 降順で格納推奨）
    pub candidates: Vec<Candidate<T>>,
}

impl<T> CandidateField<T> {
    pub fn new() -> Self {
        Self {
            candidates: Vec::new(),
        }
    }

    pub fn push(&mut self, candidate: Candidate<T>) {
        self.candidates.push(candidate);
    }

    /// 最も confidence が高い候補を返す
    pub fn best(&self) -> Option<&Candidate<T>> {
        self.candidates
            .iter()
            .max_by(|a, b| a.confidence.partial_cmp(&b.confidence).unwrap_or(std::cmp::Ordering::Equal))
    }

    /// 候補があるか
    pub fn is_empty(&self) -> bool {
        self.candidates.is_empty()
    }

    /// 候補数
    pub fn len(&self) -> usize {
        self.candidates.len()
    }
}

// ============================================================================
// Chemistry: 化学成分
// ============================================================================

/// 化学成分の値（1つの元素の1つの分析種別）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChemValue {
    /// 解析された数値（%）
    pub value: Option<f64>,
    /// 生テキスト（OCRそのまま）
    pub raw: String,
    /// 値の出所 bbox
    pub source_bbox: Option<BBox>,
    /// 信頼度
    pub confidence: f32,
}

/// 化学成分の範囲仕様（規格値）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChemSpec {
    /// 下限
    pub min: Option<f64>,
    /// 上限
    pub max: Option<f64>,
    /// 生テキスト
    pub raw: String,
    /// 値の出所 bbox
    pub source_bbox: Option<BBox>,
}

/// 分析種別
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum AnalysisType {
    /// 規格値
    Spec,
    /// 溶鋼分析
    Ladle,
    /// 製品分析
    Product,
    /// 種別不明（単一行のみの場合）
    Unknown,
}

/// 1つの元素の化学成分データ
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ElementChemistry {
    /// 規格値（範囲）
    pub spec: Option<ChemSpec>,
    /// 分析値（分析種別ごと）
    pub values: HashMap<AnalysisType, ChemValue>,
}

/// 化学成分テーブル全体
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ChemistryTable {
    /// 元素記号 → 化学成分データ
    /// key: "C", "Si", "Mn", "P", "S", "Cr", "Ni", "Mo", etc.
    pub elements: HashMap<String, ElementChemistry>,
    /// テーブル全体の bbox（検出された表領域）
    pub table_bbox: Option<BBox>,
}

impl ChemistryTable {
    pub fn is_empty(&self) -> bool {
        self.elements.is_empty()
    }
}

// ============================================================================
// Mechanical Properties: 機械的性質
// ============================================================================

/// 機械特性の値（1つの特性）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MechValue {
    /// 解析された数値
    pub value: Option<f64>,
    /// 単位（MPa, %, HB, J/cm2 等）
    pub unit: Option<String>,
    /// 生テキスト
    pub raw: String,
    /// 値の出所 bbox
    pub source_bbox: Option<BBox>,
    /// 信頼度
    pub confidence: f32,
}

/// 機械特性の規格値
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MechSpec {
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub unit: Option<String>,
    pub raw: String,
    pub source_bbox: Option<BBox>,
}

/// 1つの機械特性のデータ
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct MechanicalProperty {
    /// 規格値
    pub spec: Option<MechSpec>,
    /// 実測値
    pub result: Option<MechValue>,
}

/// 機械特性テーブル全体
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct MechanicalProperties {
    /// 特性キー → データ
    /// key: "tensile_strength", "yield_strength", "elongation", etc.
    pub properties: HashMap<String, MechanicalProperty>,
    /// テーブル全体の bbox
    pub table_bbox: Option<BBox>,
}

impl MechanicalProperties {
    pub fn is_empty(&self) -> bool {
        self.properties.is_empty()
    }
}

// ============================================================================
// Stamp / Seal Info: スタンプ・角印・受領印等の隔離領域
// ============================================================================

/// スタンプ・角印・受領印・検収印・承認印の検出情報
///
/// ミルシートには発行元の印鑑やスタンプが押されていることが多い。
/// これらのOCR結果は「製造者名」「日付」等と誤認されやすいため、
/// 本文キーワード近傍の候補と分離して保持する。
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct StampInfo {
    /// 検出されたスタンプ候補（テキスト + 位置）
    pub stamps: Vec<StampCandidate>,
}

/// 1つのスタンプ候補
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StampCandidate {
    /// スタンプのテキスト内容
    pub text: String,
    /// スタンプの種類推定
    pub stamp_type: StampType,
    /// 位置情報
    pub bbox: Option<BBox>,
    /// 信頼度（スタンプであることの確信度）
    pub confidence: f32,
}

/// スタンプの種類
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum StampType {
    /// 角印（社印）
    CompanySeal,
    /// 受領印
    Receipt,
    /// 検収印
    Acceptance,
    /// 承認印
    Approval,
    /// 担当印
    PersonalSeal,
    /// 種別不明のスタンプ
    Unknown,
}

impl StampInfo {
    pub fn is_empty(&self) -> bool {
        self.stamps.is_empty()
    }
}

// ============================================================================
// MillSheet: 最上位構造
// ============================================================================

/// ミルシート構造化データ（1枚分）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MillSheet {
    // --- Header / Identification ---
    pub heat_no: CandidateField<String>,
    pub material_grade: CandidateField<String>,
    pub standard: CandidateField<String>,
    pub product_form: CandidateField<String>,
    pub dimensions: CandidateField<String>,
    pub lot_no: CandidateField<String>,
    pub cert_no: CandidateField<String>,
    pub quantity: CandidateField<String>,

    // --- Manufacturer / Source ---
    pub manufacturer: CandidateField<String>,
    pub mill_plant: CandidateField<String>,
    pub inspection_date: CandidateField<String>,
    pub customer: CandidateField<String>,
    pub order_no: CandidateField<String>,

    // --- Chemistry ---
    pub chemistry: ChemistryTable,

    // --- Mechanical ---
    pub mechanical: MechanicalProperties,

    // --- Treatment ---
    pub heat_treatment: CandidateField<String>,
    pub surface_condition: CandidateField<String>,

    // --- Stamp / Seal (isolated) ---
    /// スタンプ・角印・受領印等（本文とは分離して保持）
    pub stamp_info: StampInfo,
    /// 流通業者・商社（スタンプ由来の候補を隔離）
    pub distributor: CandidateField<String>,

    // --- Source tracing ---
    /// 元PDFファイル名
    pub source_pdf: Option<String>,
    /// OcrDocument の doc_id
    pub source_doc_id: Option<String>,

    // --- Extraction metadata ---
    /// 人が確認すべき項目リスト
    pub review_flags: Vec<ReviewFlag>,
}

/// 人が確認すべき項目
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReviewFlag {
    /// 対象フィールド名
    pub field: String,
    /// 理由
    pub reason: String,
    /// 深刻度
    pub severity: ReviewSeverity,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum ReviewSeverity {
    /// 値が見つからない
    Missing,
    /// 複数候補があり確定できない
    Ambiguous,
    /// 信頼度が低い
    LowConfidence,
    /// 規格値と実測値の整合性疑い
    SpecMismatch,
}

impl MillSheet {
    /// 空のミルシートを作成
    pub fn new() -> Self {
        Self {
            heat_no: CandidateField::new(),
            material_grade: CandidateField::new(),
            standard: CandidateField::new(),
            product_form: CandidateField::new(),
            dimensions: CandidateField::new(),
            lot_no: CandidateField::new(),
            cert_no: CandidateField::new(),
            quantity: CandidateField::new(),
            manufacturer: CandidateField::new(),
            mill_plant: CandidateField::new(),
            inspection_date: CandidateField::new(),
            customer: CandidateField::new(),
            order_no: CandidateField::new(),
            chemistry: ChemistryTable::default(),
            mechanical: MechanicalProperties::default(),
            heat_treatment: CandidateField::new(),
            surface_condition: CandidateField::new(),
            stamp_info: StampInfo::default(),
            distributor: CandidateField::new(),
            source_pdf: None,
            source_doc_id: None,
            review_flags: Vec::new(),
        }
    }

    /// 人が確認すべきフラグを追加
    pub fn flag_review(&mut self, field: &str, reason: &str, severity: ReviewSeverity) {
        self.review_flags.push(ReviewFlag {
            field: field.to_string(),
            reason: reason.to_string(),
            severity,
        });
    }

    /// 抽出結果のサマリを返す（何が見つかり何が欠けているか）
    pub fn summary(&self) -> ExtractionSummary {
        let mut found = Vec::new();
        let mut missing = Vec::new();

        let fields: &[(&str, bool)] = &[
            ("heat_no", !self.heat_no.is_empty()),
            ("material_grade", !self.material_grade.is_empty()),
            ("standard", !self.standard.is_empty()),
            ("product_form", !self.product_form.is_empty()),
            ("dimensions", !self.dimensions.is_empty()),
            ("lot_no", !self.lot_no.is_empty()),
            ("cert_no", !self.cert_no.is_empty()),
            ("quantity", !self.quantity.is_empty()),
            ("manufacturer", !self.manufacturer.is_empty()),
            ("inspection_date", !self.inspection_date.is_empty()),
            ("chemistry", !self.chemistry.is_empty()),
            ("mechanical", !self.mechanical.is_empty()),
            ("heat_treatment", !self.heat_treatment.is_empty()),
        ];

        for (name, has_value) in fields {
            if *has_value {
                found.push(name.to_string());
            } else {
                missing.push(name.to_string());
            }
        }

        ExtractionSummary {
            found_count: found.len(),
            missing_count: missing.len(),
            found_fields: found,
            missing_fields: missing,
            review_count: self.review_flags.len(),
            chemistry_elements: self.chemistry.elements.len(),
            mechanical_properties: self.mechanical.properties.len(),
        }
    }
}

impl Default for MillSheet {
    fn default() -> Self {
        Self::new()
    }
}

/// 抽出サマリ
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExtractionSummary {
    pub found_count: usize,
    pub missing_count: usize,
    pub found_fields: Vec<String>,
    pub missing_fields: Vec<String>,
    pub review_count: usize,
    pub chemistry_elements: usize,
    pub mechanical_properties: usize,
}

// ============================================================================
// Tests
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_empty_mill_sheet() {
        let sheet = MillSheet::new();
        assert!(sheet.heat_no.is_empty());
        assert!(sheet.chemistry.is_empty());
        assert!(sheet.mechanical.is_empty());
        assert!(sheet.review_flags.is_empty());
    }

    #[test]
    fn test_candidate_field_best() {
        let mut field = CandidateField::new();
        field.push(Candidate {
            value: "A12345".to_string(),
            confidence: 0.8,
            reason: "keyword match: Heat No.".to_string(),
            source_bbox: None,
            source_text: Some("Heat No. A12345".to_string()),
        });
        field.push(Candidate {
            value: "A12346".to_string(),
            confidence: 0.6,
            reason: "keyword match: Ch. No.".to_string(),
            source_bbox: None,
            source_text: Some("Ch. No. A12346".to_string()),
        });

        let best = field.best().unwrap();
        assert_eq!(best.value, "A12345");
        assert_eq!(best.confidence, 0.8);
    }

    #[test]
    fn test_summary_counts() {
        let mut sheet = MillSheet::new();
        sheet.heat_no.push(Candidate {
            value: "H001".to_string(),
            confidence: 0.9,
            reason: "test".to_string(),
            source_bbox: None,
            source_text: None,
        });
        sheet.material_grade.push(Candidate {
            value: "S45C".to_string(),
            confidence: 0.85,
            reason: "test".to_string(),
            source_bbox: None,
            source_text: None,
        });

        let summary = sheet.summary();
        assert_eq!(summary.found_count, 2);
        assert!(summary.found_fields.contains(&"heat_no".to_string()));
        assert!(summary.found_fields.contains(&"material_grade".to_string()));
        assert!(summary.missing_fields.contains(&"standard".to_string()));
    }

    #[test]
    fn test_review_flag() {
        let mut sheet = MillSheet::new();
        sheet.flag_review("heat_no", "Multiple candidates found", ReviewSeverity::Ambiguous);
        assert_eq!(sheet.review_flags.len(), 1);
        assert_eq!(sheet.review_flags[0].severity, ReviewSeverity::Ambiguous);
    }

    #[test]
    fn test_serde_roundtrip() {
        let mut sheet = MillSheet::new();
        sheet.heat_no.push(Candidate {
            value: "H001".to_string(),
            confidence: 0.9,
            reason: "test".to_string(),
            source_bbox: Some(BBox::new_unchecked(10.0, 20.0, 100.0, 40.0)),
            source_text: Some("Heat No. H001".to_string()),
        });
        sheet.chemistry.elements.insert("C".to_string(), ElementChemistry {
            spec: Some(ChemSpec {
                min: Some(0.42),
                max: Some(0.48),
                raw: "0.42-0.48".to_string(),
                source_bbox: None,
            }),
            values: {
                let mut m = HashMap::new();
                m.insert(AnalysisType::Ladle, ChemValue {
                    value: Some(0.44),
                    raw: "0.44".to_string(),
                    source_bbox: None,
                    confidence: 0.95,
                });
                m
            },
        });

        let json = serde_json::to_string_pretty(&sheet).unwrap();
        let restored: MillSheet = serde_json::from_str(&json).unwrap();
        assert_eq!(restored.heat_no.best().unwrap().value, "H001");
        assert!(restored.chemistry.elements.contains_key("C"));
    }
}
