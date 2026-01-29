//! Mill Sheet Extraction - ルールベース抽出エンジン
//!
//! OcrDocument（bbox付き）を入力とし、MillSheet を出力する。
//!
//! 設計方針:
//! - LLMに丸投げしない。キーワード＋近傍ルール＋数値パターンで抽出
//! - 失敗しても静かに落ちる（panic しない、None で保持）
//! - 見つからない項目は None、無理に1つに決めない
//! - bbox 情報を保持（説明可能性）

use crate::mill_sheet_schema::*;
use crate::ocr_schema::{BBox, BlockContent, OcrBlock, OcrDocument};

// ============================================================================
// Public API
// ============================================================================

/// OcrDocument から MillSheet を抽出する
pub fn extract_mill_sheet(doc: &OcrDocument) -> MillSheet {
    let mut sheet = MillSheet::new();
    sheet.source_doc_id = Some(doc.doc_id.clone());

    // 全ページからフラットな行リストを作成
    let lines = collect_all_lines(doc);

    // --- Stamp detection (must run BEFORE header extraction) ---
    let stamp_line_indices = detect_stamp_lines(&lines);
    extract_stamp_info(&lines, &stamp_line_indices, &mut sheet);

    // --- Header fields (stamp-aware) ---
    extract_header_fields(&lines, &stamp_line_indices, &mut sheet);

    // --- Chemistry table ---
    extract_chemistry(&lines, &mut sheet);

    // --- Mechanical properties ---
    extract_mechanical(&lines, &mut sheet);

    // --- Treatment ---
    extract_treatment(&lines, &mut sheet);

    // --- Review flags ---
    generate_review_flags(&mut sheet);

    sheet
}

// ============================================================================
// Line collection
// ============================================================================

/// ドキュメントに含まれる全テキスト行を収集
struct FlatLine {
    text: String,
    bbox: Option<BBox>,
    page_index: u32,
}

fn collect_all_lines(doc: &OcrDocument) -> Vec<FlatLine> {
    let mut result = Vec::new();
    for page in &doc.pages {
        for block in &page.blocks {
            collect_lines_from_block(block, page.page_index, &mut result);
        }
    }
    result
}

fn collect_lines_from_block(block: &OcrBlock, page_index: u32, out: &mut Vec<FlatLine>) {
    match &block.content {
        BlockContent::Lines { lines } => {
            for line in lines {
                out.push(FlatLine {
                    text: line.text.clone(),
                    bbox: line.bbox,
                    page_index,
                });
            }
        }
        BlockContent::Table { table } => {
            for row in &table.rows {
                for cell in &row.cells {
                    out.push(FlatLine {
                        text: cell.text.clone(),
                        bbox: cell.bbox,
                        page_index,
                    });
                }
            }
        }
    }
}

// ============================================================================
// Text normalization
// ============================================================================

/// 全角数字・記号をASCIIに正規化
fn normalize_fullwidth(s: &str) -> String {
    s.chars()
        .map(|c| {
            match c {
                '\u{FF10}'..='\u{FF19}' => (c as u32 - 0xFF10 + 0x30) as u8 as char, // ０-９
                '\u{FF21}'..='\u{FF3A}' => (c as u32 - 0xFF21 + 0x41) as u8 as char, // Ａ-Ｚ
                '\u{FF41}'..='\u{FF5A}' => (c as u32 - 0xFF41 + 0x61) as u8 as char, // ａ-ｚ
                '\u{FF0E}' => '.',                                                     // ．
                '\u{FF0D}' | '\u{2212}' => '-',                                        // －, −
                '\u{FF0B}' => '+',                                                     // ＋
                '\u{FF05}' => '%',                                                     // ％
                '\u{3000}' => ' ',                                                     // 　(全角スペース)
                _ => c,
            }
        })
        .collect()
}

// ============================================================================
// Stamp / Seal detection
// ============================================================================

/// スタンプ・角印・受領印・検収印・承認印を示すキーワード
const STAMP_KEYWORDS: &[&str] = &[
    // 印鑑・スタンプ系
    "受領", "検収", "承認", "確認", "担当", "照査",
    "課長", "部長", "係長", "主任",
    // 英語系
    "APPROVED", "CHECKED", "VERIFIED", "RECEIVED",
    "ACCEPTED", "CONFIRMED",
    // 印（suffix）
    "印", "㊞",
];

/// スタンプ周辺の特徴的なパターン（行全体が短い + キーワードに一致）
const STAMP_PROXIMITY_KEYWORDS: &[&str] = &[
    "受領印", "検収印", "承認印", "確認印", "担当印", "照査印",
    "受領済", "検収済", "承認済",
    "角印", "社印", "丸印",
];

/// 全行をスキャンしてスタンプ行のインデックスを返す
fn detect_stamp_lines(lines: &[FlatLine]) -> Vec<usize> {
    let mut stamp_indices = Vec::new();

    for (i, line) in lines.iter().enumerate() {
        if is_stamp_like_text(&line.text) {
            stamp_indices.push(i);
        }
    }

    // スタンプ行の近傍（上下2行）もスタンプ領域とみなす
    let mut expanded = Vec::new();
    for &idx in &stamp_indices {
        let start = idx.saturating_sub(2);
        let end = std::cmp::min(idx + 3, lines.len());
        for j in start..end {
            if !expanded.contains(&j) {
                expanded.push(j);
            }
        }
    }

    expanded.sort();
    expanded
}

/// テキストがスタンプ的かどうか判定
fn is_stamp_like_text(text: &str) -> bool {
    let trimmed = text.trim();

    // 空行は対象外
    if trimmed.is_empty() {
        return false;
    }

    let normalized = normalize_fullwidth(trimmed);
    let upper = normalized.to_uppercase();

    // 完全一致系（短いテキスト + スタンプキーワード）
    for kw in STAMP_PROXIMITY_KEYWORDS {
        if upper.contains(&kw.to_uppercase()) {
            return true;
        }
    }

    // 短い行（10文字以下）で STAMP_KEYWORDS に一致
    if trimmed.chars().count() <= 10 {
        for kw in STAMP_KEYWORDS {
            if upper.contains(&kw.to_uppercase()) {
                return true;
            }
        }
    }

    // 「○○ 印」パターン（名前 + 印）
    if trimmed.ends_with('印') && trimmed.chars().count() <= 8 {
        return true;
    }

    false
}

/// 行インデックスがスタンプ領域に属するか
fn is_stamp_line(line_index: usize, stamp_indices: &[usize]) -> bool {
    stamp_indices.contains(&line_index)
}

/// スタンプ領域の行には confidence を減点する
/// base_confidence からスタンプ領域なら -0.30 のペナルティ
fn stamp_penalized_confidence(
    base_confidence: f32,
    line_index: usize,
    stamp_indices: &[usize],
) -> f32 {
    if is_stamp_line(line_index, stamp_indices) {
        (base_confidence - 0.30).max(0.10)
    } else {
        base_confidence
    }
}

/// スタンプ情報を MillSheet に抽出
fn extract_stamp_info(lines: &[FlatLine], stamp_indices: &[usize], sheet: &mut MillSheet) {
    for &idx in stamp_indices {
        if idx >= lines.len() {
            continue;
        }
        let line = &lines[idx];
        let trimmed = line.text.trim();
        if trimmed.is_empty() {
            continue;
        }

        // スタンプの種類を推定
        let stamp_type = classify_stamp_type(trimmed);

        sheet.stamp_info.stamps.push(StampCandidate {
            text: trimmed.to_string(),
            stamp_type,
            bbox: line.bbox,
            confidence: 0.70,
        });
    }
}

/// スタンプの種類を推定
fn classify_stamp_type(text: &str) -> StampType {
    let upper = text.to_uppercase();
    let normalized = normalize_fullwidth(text);

    if normalized.contains("受領") || upper.contains("RECEIVED") {
        StampType::Receipt
    } else if normalized.contains("検収") || upper.contains("ACCEPTED") {
        StampType::Acceptance
    } else if normalized.contains("承認") || upper.contains("APPROVED") {
        StampType::Approval
    } else if normalized.contains("角印") || normalized.contains("社印") {
        StampType::CompanySeal
    } else if normalized.contains("担当") || normalized.contains("係長")
        || normalized.contains("課長") || normalized.contains("部長")
    {
        StampType::PersonalSeal
    } else {
        StampType::Unknown
    }
}

// ============================================================================
// Keyword matching
// ============================================================================

/// キーワードマッチ結果
struct KeywordMatch<'a> {
    /// マッチした行
    line: &'a FlatLine,
    /// 行リスト内のインデックス
    line_index: usize,
    /// キーワードの後ろ（値部分）のテキスト
    value_text: String,
    /// マッチしたキーワード
    keyword: String,
}

/// 行リストからキーワードに一致する行を検索し、キーワード右側のテキストを返す
fn find_keyword_value<'a>(
    lines: &'a [FlatLine],
    keywords: &[&str],
) -> Vec<KeywordMatch<'a>> {
    let mut matches = Vec::new();

    for (idx, line) in lines.iter().enumerate() {
        let normalized = normalize_fullwidth(&line.text);
        let upper = normalized.to_uppercase();

        for &kw in keywords {
            let kw_upper = kw.to_uppercase();
            if let Some(pos) = upper.find(&kw_upper) {
                let after = &normalized[pos + kw.len()..];
                // キーワード直後の区切り文字をスキップ
                let value = after
                    .trim_start_matches(|c: char| {
                        c == ':' || c == '：' || c == '.' || c == '．'
                            || c == ' ' || c == '\t'
                    })
                    .trim()
                    .to_string();

                if !value.is_empty() {
                    matches.push(KeywordMatch {
                        line,
                        line_index: idx,
                        value_text: value,
                        keyword: kw.to_string(),
                    });
                }
            }
        }
    }

    matches
}

/// キーワードマッチから Candidate を生成
fn keyword_match_to_candidate(m: &KeywordMatch, confidence: f32) -> Candidate<String> {
    Candidate {
        value: m.value_text.clone(),
        confidence,
        reason: format!("keyword match: \"{}\"", m.keyword),
        source_bbox: m.line.bbox,
        source_text: Some(m.line.text.clone()),
    }
}

// ============================================================================
// Header fields extraction
// ============================================================================

fn extract_header_fields(lines: &[FlatLine], stamp_indices: &[usize], sheet: &mut MillSheet) {
    // Heat No
    let heat_keywords = &[
        "Heat No", "Heat No.", "HEAT NO", "Ch. No", "Charge No",
        "チャージNo", "チャージNO", "溶鋼番号", "HEAT NUMBER",
    ];
    for m in find_keyword_value(lines, heat_keywords) {
        let conf = stamp_penalized_confidence(0.85, m.line_index, stamp_indices);
        sheet.heat_no.push(keyword_match_to_candidate(&m, conf));
    }

    // Material Grade
    let grade_keywords = &[
        "Material", "Grade", "Steel Grade", "鋼種", "材質", "品名",
        "MATERIAL", "GRADE",
    ];
    for m in find_keyword_value(lines, grade_keywords) {
        let conf = stamp_penalized_confidence(0.80, m.line_index, stamp_indices);
        sheet.material_grade.push(keyword_match_to_candidate(&m, conf));
    }

    // Standard
    let std_keywords = &[
        "Specification", "Standard", "Std.", "規格", "SPECIFICATION",
    ];
    for m in find_keyword_value(lines, std_keywords) {
        sheet.standard.push(keyword_match_to_candidate(&m, 0.80));
    }
    // JIS/ASTM/EN パターンも直接探す
    extract_standard_by_pattern(lines, sheet);

    // Product Form
    let form_keywords = &[
        "Product", "Shape", "形状", "品種", "PRODUCT",
    ];
    for m in find_keyword_value(lines, form_keywords) {
        sheet.product_form.push(keyword_match_to_candidate(&m, 0.75));
    }

    // Dimensions
    let dim_keywords = &[
        "Size", "Dim", "寸法", "DIMENSION", "SIZE",
    ];
    for m in find_keyword_value(lines, dim_keywords) {
        sheet.dimensions.push(keyword_match_to_candidate(&m, 0.75));
    }

    // Lot No
    let lot_keywords = &[
        "Lot No", "Lot No.", "Coil No", "ロットNo", "LOT NO",
    ];
    for m in find_keyword_value(lines, lot_keywords) {
        sheet.lot_no.push(keyword_match_to_candidate(&m, 0.80));
    }

    // Certificate No
    let cert_keywords = &[
        "Certificate No", "Cert No", "検査証明書番号", "成績表No",
        "CERTIFICATE NO", "TEST CERTIFICATE",
    ];
    for m in find_keyword_value(lines, cert_keywords) {
        sheet.cert_no.push(keyword_match_to_candidate(&m, 0.80));
    }

    // Quantity
    let qty_keywords = &[
        "Quantity", "数量", "Weight", "重量", "QUANTITY", "QTY",
    ];
    for m in find_keyword_value(lines, qty_keywords) {
        sheet.quantity.push(keyword_match_to_candidate(&m, 0.75));
    }

    // Manufacturer - stamp-sensitive: stamp matches go to distributor
    let mfr_keywords = &[
        "Manufacturer", "製造者", "メーカー", "Mill", "MANUFACTURER",
    ];
    for m in find_keyword_value(lines, mfr_keywords) {
        if is_stamp_line(m.line_index, stamp_indices) {
            // スタンプ領域のメーカー名は distributor に隔離
            sheet.distributor.push(Candidate {
                value: m.value_text.clone(),
                confidence: 0.50,
                reason: format!("stamp area: keyword \"{}\" (demoted from manufacturer)", m.keyword),
                source_bbox: m.line.bbox,
                source_text: Some(m.line.text.clone()),
            });
        } else {
            sheet.manufacturer.push(keyword_match_to_candidate(&m, 0.75));
        }
    }

    // Inspection Date - stamp-sensitive
    let date_keywords = &[
        "Date", "Test Date", "検査年月日", "日付", "DATE", "INSPECTION DATE",
    ];
    for m in find_keyword_value(lines, date_keywords) {
        let conf = stamp_penalized_confidence(0.70, m.line_index, stamp_indices);
        sheet.inspection_date.push(keyword_match_to_candidate(&m, conf));
    }

    // Customer - stamp-sensitive
    let cust_keywords = &[
        "Customer", "お届け先", "宛先", "CUSTOMER",
    ];
    for m in find_keyword_value(lines, cust_keywords) {
        let conf = stamp_penalized_confidence(0.70, m.line_index, stamp_indices);
        sheet.customer.push(keyword_match_to_candidate(&m, conf));
    }
    // 「御中」で終わる行からも抽出
    extract_customer_by_suffix(lines, sheet);

    // Order No
    let order_keywords = &[
        "Order No", "P/O No", "注文番号", "ORDER NO",
    ];
    for m in find_keyword_value(lines, order_keywords) {
        sheet.order_no.push(keyword_match_to_candidate(&m, 0.75));
    }
}

/// JIS G xxxx / ASTM Axxx / EN xxxxx パターンを直接検出
fn extract_standard_by_pattern(lines: &[FlatLine], sheet: &mut MillSheet) {
    let patterns: &[(&str, &str)] = &[
        ("JIS", r"JIS\s+[A-Z]\s*\d{4}"),
        ("ASTM", r"ASTM\s+[A-Z]\d{1,4}"),
        ("EN", r"EN\s+\d{4,5}"),
    ];

    for line in lines {
        let normalized = normalize_fullwidth(&line.text);
        for (label, _pattern_desc) in patterns {
            // 簡易マッチ: 正規表現ライブラリ非依存
            if let Some(value) = find_standard_in_text(&normalized, label) {
                sheet.standard.push(Candidate {
                    value,
                    confidence: 0.85,
                    reason: format!("pattern match: {} standard", label),
                    source_bbox: line.bbox,
                    source_text: Some(line.text.clone()),
                });
            }
        }
    }
}

/// テキスト内から "JIS G 4051" 等を検出（正規表現なし）
fn find_standard_in_text(text: &str, prefix: &str) -> Option<String> {
    let upper = text.to_uppercase();
    let prefix_upper = prefix.to_uppercase();

    let start = upper.find(&prefix_upper)?;
    let rest = &text[start..];

    // prefix + optional space + letter/digit sequence を取得
    let end = rest
        .char_indices()
        .skip(prefix.len())
        .find(|(_, c)| {
            !c.is_ascii_alphanumeric() && *c != ' ' && *c != '-' && *c != '.'
        })
        .map(|(i, _)| i)
        .unwrap_or(rest.len());

    let candidate = rest[..end].trim().to_string();
    if candidate.len() > prefix.len() + 2 {
        Some(candidate)
    } else {
        None
    }
}

/// 「御中」で終わる行から顧客名を推定
fn extract_customer_by_suffix(lines: &[FlatLine], sheet: &mut MillSheet) {
    for line in lines {
        let trimmed = line.text.trim();
        if trimmed.ends_with("御中") {
            let name = trimmed.trim_end_matches("御中").trim().to_string();
            if !name.is_empty() {
                sheet.customer.push(Candidate {
                    value: name,
                    confidence: 0.80,
                    reason: "suffix match: 御中".to_string(),
                    source_bbox: line.bbox,
                    source_text: Some(line.text.clone()),
                });
            }
        }
    }
}

// ============================================================================
// Chemistry extraction
// ============================================================================

/// 化学成分テーブルの領域を検出するキーワード
const CHEMISTRY_KEYWORDS: &[&str] = &[
    "CHEMICAL COMPOSITION",
    "Chemical Composition",
    "化学成分",
    "CHEMISTRY",
    "CHEMICAL ANALYSIS",
    "Chemical Analysis",
    "成分",
];

/// 元素記号一覧（化学成分テーブルのヘッダ検出用）
const ELEMENT_SYMBOLS: &[&str] = &[
    "C", "Si", "Mn", "P", "S", "Cr", "Ni", "Mo", "Cu", "V",
    "Al", "Ti", "Nb", "B", "N", "W", "Co", "Ceq", "CE",
];

fn extract_chemistry(lines: &[FlatLine], sheet: &mut MillSheet) {
    // 1. 化学成分セクションの開始位置を検出
    let section_start = find_section_start(lines, CHEMISTRY_KEYWORDS);

    // 2. 元素ヘッダ行を探す
    let header_line_idx = find_element_header_line(lines, section_start);
    let header_line_idx = match header_line_idx {
        Some(idx) => idx,
        None => return, // ヘッダが見つからなければ化学成分なし
    };

    // 3. ヘッダ行から元素の列位置を推定
    let element_columns = parse_element_header(&lines[header_line_idx]);
    if element_columns.is_empty() {
        return;
    }

    // 4. ヘッダの次の行から値を読み取る
    let data_lines = &lines[header_line_idx + 1..];
    let mut row_count = 0;

    for line in data_lines {
        let normalized = normalize_fullwidth(&line.text);
        let trimmed = normalized.trim();

        // 空行またはセクション切り替えで終了
        if trimmed.is_empty() || is_section_boundary(trimmed) {
            break;
        }

        // 分析種別を判定
        let analysis_type = detect_analysis_type(trimmed);

        // テキストベースで値を分割・対応付け
        let values = split_values_by_position(trimmed, &element_columns);

        for (element, raw_value) in &values {
            let entry = sheet
                .chemistry
                .elements
                .entry(element.clone())
                .or_default();

            match analysis_type {
                AnalysisType::Spec => {
                    if let Some(spec) = parse_chem_spec(raw_value) {
                        entry.spec = Some(ChemSpec {
                            min: spec.0,
                            max: spec.1,
                            raw: raw_value.clone(),
                            source_bbox: line.bbox,
                        });
                    }
                }
                _ => {
                    let parsed = parse_number(raw_value);
                    entry.values.insert(
                        analysis_type.clone(),
                        ChemValue {
                            value: parsed,
                            raw: raw_value.clone(),
                            source_bbox: line.bbox,
                            confidence: if parsed.is_some() { 0.90 } else { 0.50 },
                        },
                    );
                }
            }
        }

        row_count += 1;
        if row_count > 5 {
            // 安全弁: 化学成分は通常3行以内（spec, ladle, product）
            break;
        }
    }

    // テーブル全体の bbox を推定
    if !sheet.chemistry.is_empty() {
        sheet.chemistry.table_bbox = estimate_section_bbox(lines, header_line_idx, row_count);
    }
}

/// セクション開始行のインデックスを探す
fn find_section_start(lines: &[FlatLine], keywords: &[&str]) -> usize {
    for (i, line) in lines.iter().enumerate() {
        let upper = normalize_fullwidth(&line.text).to_uppercase();
        for kw in keywords {
            if upper.contains(&kw.to_uppercase()) {
                return i;
            }
        }
    }
    0 // 見つからなければ先頭から
}

/// 元素記号を含むヘッダ行を探す
fn find_element_header_line(lines: &[FlatLine], start: usize) -> Option<usize> {
    for (i, line) in lines.iter().enumerate().skip(start) {
        let words: Vec<&str> = line.text.split_whitespace().collect();
        let element_count = words
            .iter()
            .filter(|w| ELEMENT_SYMBOLS.contains(&w.trim_matches(|c: char| !c.is_alphanumeric())))
            .count();

        // 3つ以上の元素記号があればヘッダ行とみなす
        if element_count >= 3 {
            return Some(i);
        }
    }
    None
}

/// ヘッダ行から元素名とおおよそのテキスト位置を取得
fn parse_element_header(line: &FlatLine) -> Vec<(String, usize)> {
    let text = &line.text;
    let mut result = Vec::new();

    for word_start in text.match_indices(|c: char| !c.is_whitespace()) {
        let start = word_start.0;
        let word_end = text[start..]
            .find(|c: char| c.is_whitespace())
            .map(|e| start + e)
            .unwrap_or(text.len());
        let word = &text[start..word_end];
        let clean = word.trim_matches(|c: char| !c.is_alphanumeric());

        if ELEMENT_SYMBOLS.contains(&clean) {
            result.push((clean.to_string(), start));
        }
    }

    result
}

/// セクション境界かどうか判定
fn is_section_boundary(text: &str) -> bool {
    let upper = text.to_uppercase();
    let boundary_keywords = [
        "MECHANICAL", "機械的性質", "HEAT TREATMENT", "熱処理",
        "REMARK", "備考", "NOTE", "ULTRASONIC", "超音波",
    ];
    boundary_keywords.iter().any(|kw| upper.contains(kw))
}

/// 分析種別をテキストから推定
fn detect_analysis_type(text: &str) -> AnalysisType {
    let upper = text.to_uppercase();
    if upper.contains("SPEC") || upper.contains("規格") || upper.contains("STANDARD") {
        AnalysisType::Spec
    } else if upper.contains("LADLE") || upper.contains("溶鋼") || upper.contains("HEAT ANALYSIS") {
        AnalysisType::Ladle
    } else if upper.contains("PRODUCT") || upper.contains("製品") || upper.contains("CHECK") {
        AnalysisType::Product
    } else {
        AnalysisType::Unknown
    }
}

/// テキスト行を列位置に基づいて元素と値のペアに分割
fn split_values_by_position(
    text: &str,
    element_columns: &[(String, usize)],
) -> Vec<(String, String)> {
    let mut result = Vec::new();

    // まず行頭のラベル部分（Spec, Ladle 等）をスキップして数値部分を取得
    let tokens: Vec<&str> = text.split_whitespace().collect();

    // ラベルをスキップ（先頭が元素記号でなく数値でもないならラベル）
    let value_start = tokens
        .iter()
        .position(|t| {
            let clean = t.trim_matches(|c: char| !c.is_alphanumeric() && c != '.' && c != '-');
            is_numeric_like(clean) || clean == "Tr" || clean == "tr" || clean == "N.D."
        })
        .unwrap_or(tokens.len());

    let value_tokens = &tokens[value_start..];

    // 元素数と値の数が一致する場合、順番に対応付け
    for (i, (element, _)) in element_columns.iter().enumerate() {
        if i < value_tokens.len() {
            result.push((element.clone(), value_tokens[i].to_string()));
        }
    }

    result
}

/// 数値風の文字列かどうか
fn is_numeric_like(s: &str) -> bool {
    if s.is_empty() {
        return false;
    }
    // "0.44", "0.42-0.48", "max 0.030", "<=0.030", "<0.001" etc.
    s.chars().any(|c| c.is_ascii_digit())
}

/// 化学成分の規格値をパース（範囲）
fn parse_chem_spec(raw: &str) -> Option<(Option<f64>, Option<f64>)> {
    let s = raw.trim();

    // "max 0.030" / "0.030以下" / "<=0.030"
    if s.starts_with("max") || s.starts_with("MAX") || s.contains("以下") || s.starts_with("<=") {
        let num = extract_first_number(s);
        return Some((None, num));
    }

    // "min 16.0" / "16.0以上" / ">=16.0"
    if s.starts_with("min") || s.starts_with("MIN") || s.contains("以上") || s.starts_with(">=") {
        let num = extract_first_number(s);
        return Some((num, None));
    }

    // "0.42-0.48" or "0.42~0.48"
    let parts: Vec<&str> = s.split(|c| c == '-' || c == '~').collect();
    if parts.len() == 2 {
        let min = parts[0].trim().parse::<f64>().ok();
        let max = parts[1].trim().parse::<f64>().ok();
        if min.is_some() || max.is_some() {
            return Some((min, max));
        }
    }

    // 単一の数値の場合（exact value = both min and max）
    if let Ok(v) = s.parse::<f64>() {
        return Some((Some(v), Some(v)));
    }

    None
}

/// 文字列から最初の数値を抽出
fn extract_first_number(s: &str) -> Option<f64> {
    let mut num_str = String::new();
    let mut found_digit = false;

    for c in s.chars() {
        if c.is_ascii_digit() || c == '.' {
            num_str.push(c);
            found_digit = true;
        } else if found_digit {
            break;
        }
    }

    num_str.parse::<f64>().ok()
}

/// 数値をパース
fn parse_number(s: &str) -> Option<f64> {
    let trimmed = s.trim();
    // Tr / tr / N.D. はトレース量
    if trimmed == "Tr" || trimmed == "tr" || trimmed == "N.D." {
        return Some(0.0);
    }
    // "<0.001" 等
    let cleaned = trimmed.trim_start_matches('<').trim_start_matches('>');
    cleaned.parse::<f64>().ok()
}

// ============================================================================
// Mechanical properties extraction
// ============================================================================

const MECHANICAL_KEYWORDS: &[&str] = &[
    "MECHANICAL PROPERTIES",
    "Mechanical Properties",
    "機械的性質",
    "MECHANICAL",
    "機械試験",
];

/// 機械特性のキーワードと内部キー
const MECH_FIELD_PATTERNS: &[(&[&str], &str)] = &[
    (&["Tensile Strength", "T.S.", "UTS", "引張強さ", "TENSILE"], "tensile_strength"),
    (&["Yield Strength", "Y.S.", "0.2% PS", "降伏点", "耐力", "YIELD"], "yield_strength"),
    (&["Elongation", "El.", "EL", "伸び", "ELONG"], "elongation"),
    (&["Reduction of Area", "R.A.", "絞り", "REDUCTION"], "reduction_of_area"),
    (&["Hardness", "HB", "HRC", "HV", "硬さ", "硬度", "HARDNESS"], "hardness"),
    (&["Impact", "Charpy", "シャルピー", "衝撃値", "IMPACT"], "impact_value"),
];

fn extract_mechanical(lines: &[FlatLine], sheet: &mut MillSheet) {
    let section_start = find_section_start(lines, MECHANICAL_KEYWORDS);

    // セクション開始から近い範囲（20行以内）で値を探す
    let search_range = &lines[section_start..std::cmp::min(section_start + 20, lines.len())];

    for (keywords, key) in MECH_FIELD_PATTERNS {
        for m in find_keyword_value(search_range, keywords) {
            let parsed = parse_mech_value(&m.value_text);
            let prop = sheet
                .mechanical
                .properties
                .entry(key.to_string())
                .or_default();

            prop.result = Some(MechValue {
                value: parsed.0,
                unit: parsed.1,
                raw: m.value_text.clone(),
                source_bbox: m.line.bbox,
                confidence: if parsed.0.is_some() { 0.85 } else { 0.50 },
            });
        }
    }
}

/// 機械特性の値と単位をパース
/// 例: "620 MPa", "63.2 kgf/mm2", "22 %", "187 HB"
fn parse_mech_value(text: &str) -> (Option<f64>, Option<String>) {
    let s = text.trim();

    // 数値部分と単位部分を分離
    let mut num_end = 0;
    for (i, c) in s.char_indices() {
        if c.is_ascii_digit() || c == '.' || c == '-' {
            num_end = i + c.len_utf8();
        } else if num_end > 0 {
            break;
        }
    }

    if num_end == 0 {
        return (None, None);
    }

    let num_str = &s[..num_end];
    let unit_str = s[num_end..].trim().to_string();

    let value = num_str.parse::<f64>().ok();
    let unit = if unit_str.is_empty() {
        None
    } else {
        Some(unit_str)
    };

    (value, unit)
}

// ============================================================================
// Treatment extraction
// ============================================================================

fn extract_treatment(lines: &[FlatLine], sheet: &mut MillSheet) {
    let ht_keywords = &[
        "Heat Treatment", "H.T.", "熱処理", "HEAT TREATMENT",
    ];
    for m in find_keyword_value(lines, ht_keywords) {
        sheet.heat_treatment.push(keyword_match_to_candidate(&m, 0.80));
    }

    let surface_keywords = &[
        "Surface", "表面", "Finish", "SURFACE",
    ];
    for m in find_keyword_value(lines, surface_keywords) {
        sheet.surface_condition.push(keyword_match_to_candidate(&m, 0.75));
    }
}

// ============================================================================
// Review flags generation
// ============================================================================

fn generate_review_flags(sheet: &mut MillSheet) {
    // 必須フィールドのチェック
    if sheet.heat_no.is_empty() {
        sheet.flag_review(
            "heat_no",
            "Heat number not found - document identity unclear",
            ReviewSeverity::Missing,
        );
    } else if sheet.heat_no.len() > 1 {
        sheet.flag_review(
            "heat_no",
            "Multiple heat number candidates found",
            ReviewSeverity::Ambiguous,
        );
    }

    if sheet.material_grade.is_empty() {
        sheet.flag_review(
            "material_grade",
            "Material grade not found",
            ReviewSeverity::Missing,
        );
    }

    if sheet.standard.is_empty() {
        sheet.flag_review(
            "standard",
            "No standard/specification identified",
            ReviewSeverity::Missing,
        );
    }

    if sheet.chemistry.is_empty() {
        sheet.flag_review(
            "chemistry",
            "No chemical composition data found",
            ReviewSeverity::Missing,
        );
    }

    if sheet.mechanical.is_empty() {
        sheet.flag_review(
            "mechanical",
            "No mechanical property data found",
            ReviewSeverity::Missing,
        );
    }

    // 低 confidence 候補のチェック
    check_low_confidence(&sheet.heat_no, "heat_no", &mut sheet.review_flags);
    check_low_confidence(&sheet.material_grade, "material_grade", &mut sheet.review_flags);
}

fn check_low_confidence(
    field: &CandidateField<String>,
    field_name: &str,
    flags: &mut Vec<ReviewFlag>,
) {
    if let Some(best) = field.best() {
        if best.confidence < 0.70 {
            flags.push(ReviewFlag {
                field: field_name.to_string(),
                reason: format!(
                    "Low confidence ({:.0}%) for best candidate: \"{}\"",
                    best.confidence * 100.0,
                    best.value
                ),
                severity: ReviewSeverity::LowConfidence,
            });
        }
    }
}

// ============================================================================
// Utility
// ============================================================================

/// セクションの bbox を推定（ヘッダ行から data_rows 行分）
fn estimate_section_bbox(
    lines: &[FlatLine],
    header_idx: usize,
    data_rows: usize,
) -> Option<BBox> {
    let end_idx = std::cmp::min(header_idx + data_rows + 1, lines.len());
    let section_lines = &lines[header_idx..end_idx];

    let bboxes: Vec<&BBox> = section_lines.iter().filter_map(|l| l.bbox.as_ref()).collect();
    if bboxes.is_empty() {
        return None;
    }

    let x0 = bboxes.iter().map(|b| b.x0).fold(f32::INFINITY, f32::min);
    let y0 = bboxes.iter().map(|b| b.y0).fold(f32::INFINITY, f32::min);
    let x1 = bboxes.iter().map(|b| b.x1).fold(f32::NEG_INFINITY, f32::max);
    let y1 = bboxes.iter().map(|b| b.y1).fold(f32::NEG_INFINITY, f32::max);

    BBox::new(x0, y0, x1, y1).ok()
}

// ============================================================================
// Tests
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ocr_schema::*;
    use std::collections::HashMap;

    /// テスト用に最小限の OcrDocument を作成
    fn make_test_doc(line_texts: &[&str]) -> OcrDocument {
        let lines: Vec<OcrLine> = line_texts
            .iter()
            .enumerate()
            .map(|(i, text)| OcrLine {
                id: LineId::new(),
                text: text.to_string(),
                bbox: Some(BBox::new_unchecked(
                    0.0,
                    i as f32 * 30.0,
                    500.0,
                    (i as f32 + 1.0) * 30.0,
                )),
                tokens: Vec::new(),
                confidence: Some(0.9),
            })
            .collect();

        let block = OcrBlock {
            id: BlockId::new(),
            block_type: BlockType::Paragraph,
            bbox: None,
            content: BlockContent::Lines { lines },
            confidence: None,
        };

        let page = OcrPage {
            page_index: 0,
            width_px: 1654,
            height_px: 2339,
            dpi: 200,
            blocks: vec![block],
        };

        OcrDocument {
            schema_version: OCR_SCHEMA_VERSION.to_string(),
            doc_id: "test-doc".to_string(),
            source: SourceRef::default(),
            engine: EngineInfo {
                name: "test".to_string(),
                model: None,
                requested: OcrRequestOptions::default(),
                raw_response_kept: false,
            },
            pages: vec![page],
            artifacts: Artifacts::default(),
            meta: HashMap::new(),
        }
    }

    #[test]
    fn test_normalize_fullwidth() {
        assert_eq!(normalize_fullwidth("０．４４"), "0.44");
        assert_eq!(normalize_fullwidth("ＳＵＳ３０４"), "SUS304");
        assert_eq!(normalize_fullwidth("１２３　ＭＰａ"), "123 MPa");
    }

    #[test]
    fn test_extract_heat_no() {
        let doc = make_test_doc(&[
            "MATERIAL TEST CERTIFICATE",
            "Heat No. A12345",
            "Grade: S45C",
        ]);
        let sheet = extract_mill_sheet(&doc);
        assert!(!sheet.heat_no.is_empty());
        assert_eq!(sheet.heat_no.best().unwrap().value, "A12345");
    }

    #[test]
    fn test_extract_material_grade() {
        let doc = make_test_doc(&[
            "Steel Grade: SUS304",
        ]);
        let sheet = extract_mill_sheet(&doc);
        assert!(!sheet.material_grade.is_empty());
        assert_eq!(sheet.material_grade.best().unwrap().value, "SUS304");
    }

    #[test]
    fn test_extract_standard_pattern() {
        let doc = make_test_doc(&[
            "Specification: JIS G 4051",
            "Also see ASTM A276",
        ]);
        let sheet = extract_mill_sheet(&doc);
        assert!(sheet.standard.len() >= 2);
    }

    #[test]
    fn test_extract_customer_gochu() {
        let doc = make_test_doc(&[
            "株式会社テスト 御中",
        ]);
        let sheet = extract_mill_sheet(&doc);
        assert!(!sheet.customer.is_empty());
        assert_eq!(sheet.customer.best().unwrap().value, "株式会社テスト");
    }

    #[test]
    fn test_parse_chem_spec_range() {
        let result = parse_chem_spec("0.42-0.48");
        assert!(result.is_some());
        let (min, max) = result.unwrap();
        assert!((min.unwrap() - 0.42).abs() < 0.001);
        assert!((max.unwrap() - 0.48).abs() < 0.001);
    }

    #[test]
    fn test_parse_chem_spec_max() {
        let result = parse_chem_spec("max 0.030");
        assert!(result.is_some());
        let (min, max) = result.unwrap();
        assert!(min.is_none());
        assert!((max.unwrap() - 0.030).abs() < 0.0001);
    }

    #[test]
    fn test_parse_mech_value() {
        assert_eq!(parse_mech_value("620 MPa"), (Some(620.0), Some("MPa".to_string())));
        assert_eq!(parse_mech_value("22.5 %"), (Some(22.5), Some("%".to_string())));
        assert_eq!(parse_mech_value("187 HB"), (Some(187.0), Some("HB".to_string())));
    }

    #[test]
    fn test_parse_number_trace() {
        assert_eq!(parse_number("Tr"), Some(0.0));
        assert_eq!(parse_number("N.D."), Some(0.0));
        assert_eq!(parse_number("0.44"), Some(0.44));
        assert_eq!(parse_number("<0.001"), Some(0.001));
    }

    #[test]
    fn test_review_flags_missing() {
        let doc = make_test_doc(&["some random text"]);
        let sheet = extract_mill_sheet(&doc);
        assert!(!sheet.review_flags.is_empty());
        assert!(sheet
            .review_flags
            .iter()
            .any(|f| f.field == "heat_no" && f.severity == ReviewSeverity::Missing));
    }

    #[test]
    fn test_chemistry_extraction() {
        let doc = make_test_doc(&[
            "CHEMICAL COMPOSITION (%)",
            "       C      Si     Mn     P      S",
            "Ladle  0.44   0.24   0.75   0.018  0.012",
        ]);
        let sheet = extract_mill_sheet(&doc);
        assert!(!sheet.chemistry.is_empty());
        assert!(sheet.chemistry.elements.contains_key("C"));
    }

    #[test]
    fn test_mechanical_extraction() {
        let doc = make_test_doc(&[
            "MECHANICAL PROPERTIES",
            "Tensile Strength: 620 MPa",
            "Yield Strength: 450 MPa",
            "Elongation: 22 %",
        ]);
        let sheet = extract_mill_sheet(&doc);
        assert!(!sheet.mechanical.is_empty());
        assert!(sheet.mechanical.properties.contains_key("tensile_strength"));
    }

    #[test]
    fn test_empty_document() {
        let doc = make_test_doc(&[]);
        let sheet = extract_mill_sheet(&doc);
        assert!(sheet.heat_no.is_empty());
        assert!(sheet.chemistry.is_empty());
        // review flags should flag all missing
        assert!(sheet.review_flags.len() >= 3);
    }

    #[test]
    fn test_heat_treatment_extraction() {
        let doc = make_test_doc(&[
            "Heat Treatment: Q&T 860C/OQ + 600C/AC",
        ]);
        let sheet = extract_mill_sheet(&doc);
        assert!(!sheet.heat_treatment.is_empty());
        assert!(sheet.heat_treatment.best().unwrap().value.contains("Q&T"));
    }

    #[test]
    fn test_fullwidth_in_extraction() {
        let doc = make_test_doc(&[
            "Ｈｅａｔ　Ｎｏ．　Ａ１２３４５",
        ]);
        let sheet = extract_mill_sheet(&doc);
        // 全角でもマッチすること
        assert!(!sheet.heat_no.is_empty());
    }

    // --- Stamp detection tests ---

    #[test]
    fn test_stamp_detection_basic() {
        assert!(is_stamp_like_text("承認印"));
        assert!(is_stamp_like_text("受領済"));
        assert!(is_stamp_like_text("検収印"));
        assert!(is_stamp_like_text("担当"));   // 短いテキスト + キーワード
        assert!(is_stamp_like_text("課長"));
        assert!(is_stamp_like_text("APPROVED"));
        assert!(!is_stamp_like_text("Heat No. A12345")); // 通常テキスト
        assert!(!is_stamp_like_text("CHEMICAL COMPOSITION")); // 長い通常テキスト
    }

    #[test]
    fn test_stamp_line_detection() {
        let lines = vec![
            FlatLine { text: "Heat No. A12345".to_string(), bbox: None, page_index: 0 },
            FlatLine { text: "Grade: S45C".to_string(), bbox: None, page_index: 0 },
            FlatLine { text: "承認印".to_string(), bbox: None, page_index: 0 },
            FlatLine { text: "田中太郎".to_string(), bbox: None, page_index: 0 },
            FlatLine { text: "2024-03-15".to_string(), bbox: None, page_index: 0 },
        ];
        let indices = detect_stamp_lines(&lines);
        // "承認印" (idx 2) is stamp, neighbors 0-4 included
        assert!(indices.contains(&2));
        assert!(indices.contains(&3)); // neighbor
    }

    #[test]
    fn test_stamp_penalizes_manufacturer() {
        // 全行がスタンプ近傍（"受領印" idx=1, 近傍=0-3）→ 全て distributor へ
        let doc = make_test_doc(&[
            "Manufacturer: Daido Steel",
            "受領印",
            "Manufacturer: ABC Trading Co.",
        ]);
        let sheet = extract_mill_sheet(&doc);

        // 全行がスタンプ領域内なので manufacturer は空
        assert!(sheet.manufacturer.is_empty());
        // 代わりに distributor に隔離される
        assert!(!sheet.distributor.is_empty());
        assert!(sheet.distributor.len() >= 2); // 複数キーワードが同一行にマッチしうる
    }

    #[test]
    fn test_stamp_manufacturer_isolation() {
        // メーカー名がスタンプ領域外にある場合
        let doc = make_test_doc(&[
            "Manufacturer: Daido Steel",
            "Heat No. A12345",
            "Grade: S45C",
            "CHEMICAL COMPOSITION (%)",
            "       C      Si     Mn     P      S",
            "Ladle  0.44   0.24   0.75   0.018  0.012",
            "MECHANICAL PROPERTIES",
            "Tensile Strength: 620 MPa",
            "",
            "",
            "承認印",
            "Manufacturer: ABC商事",
        ]);
        let sheet = extract_mill_sheet(&doc);

        // 本文の "Daido Steel" は manufacturer に入る（スタンプから遠い）
        assert!(!sheet.manufacturer.is_empty());
        let best_mfr = sheet.manufacturer.best().unwrap();
        assert_eq!(best_mfr.value, "Daido Steel");
        assert!(best_mfr.confidence >= 0.70);

        // スタンプ近傍の "ABC商事" は distributor に隔離される
        assert!(!sheet.distributor.is_empty());
    }

    #[test]
    fn test_stamp_penalizes_date() {
        let doc = make_test_doc(&[
            "Test Date: 2024-03-15",
            "",
            "",
            "",
            "",
            "承認印",
            "Date: 2024-03-20",
        ]);
        let sheet = extract_mill_sheet(&doc);
        assert!(!sheet.inspection_date.is_empty());

        // 本文近傍の日付が最高 confidence
        let best = sheet.inspection_date.best().unwrap();
        assert_eq!(best.value, "2024-03-15");
        assert!(best.confidence >= 0.60);
    }

    #[test]
    fn test_classify_stamp_type() {
        assert_eq!(classify_stamp_type("受領印"), StampType::Receipt);
        assert_eq!(classify_stamp_type("検収"), StampType::Acceptance);
        assert_eq!(classify_stamp_type("APPROVED"), StampType::Approval);
        assert_eq!(classify_stamp_type("角印"), StampType::CompanySeal);
        assert_eq!(classify_stamp_type("担当"), StampType::PersonalSeal);
        assert_eq!(classify_stamp_type("㊞"), StampType::Unknown);
    }

    #[test]
    fn test_stamp_info_populated() {
        let doc = make_test_doc(&[
            "Heat No. A12345",
            "受領印",
            "検収印",
        ]);
        let sheet = extract_mill_sheet(&doc);
        assert!(!sheet.stamp_info.is_empty());
        assert!(sheet.stamp_info.stamps.iter().any(|s| s.stamp_type == StampType::Receipt));
        assert!(sheet.stamp_info.stamps.iter().any(|s| s.stamp_type == StampType::Acceptance));
    }
}
