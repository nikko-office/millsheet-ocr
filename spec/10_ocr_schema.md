# OCR スキーマ定義

## 概要

OCR エンジンの出力を統一的に扱うための共通スキーマ。
**Markdown を正本にしない。処理の正本は常に `OcrDocument`（JSON）とする。**

---

## 正規化の粒度（重要）

| 階層 | 単位 | 役割 |
|------|------|------|
| Document | 1ファイル | 入力単位、複数ページを含む |
| Page | 1ページ | 座標系の基準、独立した処理単位 |
| Block | 段落/表/注記欄 | 構造的なまとまり |
| Line | 1行 | 読み順の基本単位 |
| **Token** | **最小単位** | **マージ/補完/整形の操作対象** |

**Token が最小単位**。Token より小さい単位（文字単位）は扱わない。

---

## 座標系（BBox）の固定仕様

### 形式

```
BBox {
    x0: f32,  // 左端 X（ピクセル）
    y0: f32,  // 上端 Y（ピクセル）
    x1: f32,  // 右端 X（ピクセル）
    y1: f32,  // 下端 Y（ピクセル）
}
```

### 不変条件（必ず満たす）

```
x0 < x1
y0 < y1
x0 >= 0
y0 >= 0
```

### 座標系ルール

| 項目 | 値 |
|------|-----|
| 原点 | **左上** |
| X軸 | 右方向が正 |
| Y軸 | **下方向が正** |
| 単位 | **ピクセル**（整数推奨だが f32 で保持） |
| 基準DPI | 200（変換時はこれを前提） |

### PDF座標との変換

PDF座標（左下原点、ポイント単位）からの変換：
```
pixel_x = pdf_x * (dpi / 72.0)
pixel_y = (page_height_pt - pdf_y) * (dpi / 72.0)
```

---

## Stable ID（必須）

全ての構造要素は **UUID v4** の ID を持つ。
index 依存は事故の元。API往復では必ず ID で参照する。

```
BlockId(String)   // "blk_xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx"
LineId(String)    // "ln_xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx"
TokenId(String)   // "tok_xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx"
CellId(String)    // "cel_xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx"
```

プレフィックスは型安全のため推奨。

---

## 読み順（Reading Order）

### ルール

1. `Page.blocks` は **上から下、左から右** の読み順で格納
2. `Block.lines` は **上から下** の読み順で格納
3. `Line.tokens` は **左から右** の順で格納
4. **Table 内のセル**も `order` フィールドで読み順を明示

### Table の読み順

```
TableBlock {
    rows: Vec<TableRow>,     // 上から下
    reading_order: Vec<CellId>,  // 読み順（セルID列）
}

TableRow {
    cells: Vec<TableCell>,   // 左から右
}

TableCell {
    id: CellId,
    row_index: u32,
    col_index: u32,
    row_span: u32,           // default 1
    col_span: u32,           // default 1
    content: CellContent,    // tokens or nested
    bbox: Option<BBox>,
    confidence: Option<f32>,
}
```

---

## Confidence（信頼度）

### 配置ルール

| 階層 | confidence | 必須/任意 |
|------|------------|----------|
| Token | 文字認識の信頼度 | **必須**（bbox_fill/merge で使用） |
| Line | 行全体の信頼度 | 任意（Token から算出可） |
| Block | ブロック全体の信頼度 | 任意 |
| Cell | セル認識の信頼度 | **必須**（表処理で使用） |

### 値域

```
0.0 <= confidence <= 1.0
```

- `0.0`: 完全に不確実
- `1.0`: 完全に確実
- `None`: OCRエンジンが信頼度を返さなかった

---

## スキーマ定義

### OcrDocument（最上位）

```
OcrDocument {
    schema_version: String,     // "1.0.0"
    doc_id: String,             // UUIDv4
    source: SourceRef,
    engine: EngineInfo,
    pages: Vec<OcrPage>,
    artifacts: Artifacts,
    meta: HashMap<String, String>,
}
```

### SourceRef

```
SourceRef {
    filename: Option<String>,
    mime: String,               // "application/pdf" / "image/png"
    sha256: Option<String>,     // 入力ファイルのハッシュ
}
```

### EngineInfo

```
EngineInfo {
    name: String,               // "mathpix" / "google_vision" etc
    model: Option<String>,
    requested: OcrRequestOptions,
    raw_response_kept: bool,
}
```

### OcrRequestOptions

```
OcrRequestOptions {
    keep_layout: bool,
    want_bbox: bool,
    prefer_japanese: bool,
    prefer_math_symbols: bool,
    detect_tables: bool,
    enable_preprocess: bool,
    target_dpi: u32,            // default 200
}
```

---

### OcrPage

```
OcrPage {
    page_index: u32,            // 0-based
    width_px: u32,              // 必須
    height_px: u32,             // 必須
    dpi: u32,                   // 実際のDPI
    blocks: Vec<OcrBlock>,      // 読み順
}
```

---

### OcrBlock

```
OcrBlock {
    id: BlockId,
    block_type: BlockType,
    bbox: Option<BBox>,
    content: BlockContent,
    confidence: Option<f32>,
}
```

### BlockType

```
enum BlockType {
    Paragraph,
    Table,
    TitleBlock,
    Notes,
    Unknown,
}
```

### BlockContent

```
enum BlockContent {
    Lines { lines: Vec<OcrLine> },
    Table { table: TableBlock },
}
```

---

### OcrLine

```
OcrLine {
    id: LineId,
    text: String,               // tokens を結合した文字列
    bbox: Option<BBox>,
    tokens: Vec<OcrToken>,      // 左から右の順
    confidence: Option<f32>,
}
```

---

### OcrToken（最小単位）

```
OcrToken {
    id: TokenId,
    text: String,
    bbox: Option<BBox>,
    token_type: TokenType,
    normalized: Option<NormalizedValue>,
    confidence: f32,            // 必須
    provenance: Provenance,
}
```

### TokenType

```
enum TokenType {
    JapaneseText,
    LatinText,
    Number,
    Dimension,
    Symbol,
    Punctuation,
    Whitespace,
    Unknown,
}
```

### NormalizedValue

```
enum NormalizedValue {
    Number { value: f64 },
    Dimension {
        dim_kind: DimensionKind,
        raw: String,
        value: Option<f64>,
        unit: Option<String>,
    },
    Text { value: String },
}
```

### DimensionKind

```
enum DimensionKind {
    Diameter,   // φ
    Radius,     // R
    Thread,     // M
    Tolerance,  // ±
    Angle,      // °
    Linear,
    Unknown,
}
```

---

### Provenance（追跡情報）

```
Provenance {
    engine: String,
    page_index: u32,
    engine_ref: Option<String>,   // エンジン固有の参照ID
    created_at: String,           // ISO 8601
}
```

---

### TableBlock

```
TableBlock {
    rows: Vec<TableRow>,
    headers: Option<Vec<String>>,  // ヘッダー行のテキスト
    reading_order: Vec<CellId>,    // 読み順（セルID列）
}
```

### TableRow

```
TableRow {
    cells: Vec<TableCell>,
}
```

### TableCell

```
TableCell {
    id: CellId,
    row_index: u32,
    col_index: u32,
    row_span: u32,
    col_span: u32,
    text: String,
    tokens: Vec<OcrToken>,
    bbox: Option<BBox>,
    confidence: f32,              // 必須
    is_header: bool,
}
```

---

### Artifacts

```
Artifacts {
    markdown: Option<String>,
    html: Option<String>,
    latex: Option<String>,
    raw_ref: Option<String>,
}
```

---

## バリデーションルール

`OcrDocument.validate()` で以下を検証：

### 必須チェック

- [ ] `doc_id` が空でない
- [ ] `schema_version` が "1.x.x" 形式
- [ ] 全ての Page に `width_px`, `height_px` がある
- [ ] 全ての Token に `confidence` がある
- [ ] 全ての Cell に `confidence` がある

### BBox 整合性

- [ ] `x0 < x1` かつ `y0 < y1`
- [ ] 全座標が `0 <= coord <= page_size`
- [ ] 子要素の bbox が親の bbox に含まれる（概ね）

### ID 一意性

- [ ] 同一 Document 内で BlockId/LineId/TokenId/CellId が重複しない

### 読み順整合性

- [ ] Table の `reading_order` に含まれる CellId が全て存在する

---

## トークン分類ルール

| パターン | TokenType | DimensionKind |
|----------|-----------|---------------|
| `φ`, `Φ`, `⌀` + 数値 | Dimension | Diameter |
| `R` + 数値 | Dimension | Radius |
| `M` + 数値 | Dimension | Thread |
| 数値 + `°` | Dimension | Angle |
| `±` を含む | Dimension | Tolerance |
| 純粋な数値 | Number | - |
| ひらがな/カタカナ/漢字を含む | JapaneseText | - |
| 空白のみ | Whitespace | - |

---

## OcrEngine trait

```
trait OcrEngine {
    async fn recognize(&self, input: OcrInput, opts: OcrRequestOptions) -> Result<OcrDocument>;
}
```

### OcrInput

```
OcrInput {
    doc_id: String,
    mime: String,
    bytes: Vec<u8>,
    filename: Option<String>,
}
```
