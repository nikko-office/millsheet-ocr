# BBox Filler API 仕様

## 概要

OCR で bbox が取得できなかった要素に対して、原本PDF/画像と照合し bbox を後付けで埋める。

**役割**：
- 入力：`OcrDocument`（bboxが `None` の要素を含む）＋ 原本PDF/ページ画像
- 出力：同じ `OcrDocument` だが、該当要素に bbox が入っている（＋信頼度更新）

**設計方針**：
- LLM を"判断者"にしないで、**座標推定器**として扱う
- bbox埋めは「図面の意味」じゃなくて **文字列と場所のアライメント**の問題に落とす

---

## 欠損単位の定義（重要）

### 対象となる要素

| 単位 | ID型 | collect対象 | 備考 |
|------|------|------------|------|
| Token | `TokenId` | `bbox == None` | **最優先** |
| Line | `LineId` | `bbox == None` | Token bbox から算出も可 |
| Cell | `CellId` | `bbox == None` | 表内セル |

### collect.rs が収集する欠損の定義

```rust
struct MissingBBox {
    id: ElementId,              // TokenId | LineId | CellId
    kind: ElementKind,          // Token | Line | Cell
    text: String,               // 探索対象テキスト
    page_index: u32,
    context: SearchContext,     // 周辺情報（オプション）
}

enum ElementId {
    Token(TokenId),
    Line(LineId),
    Cell(CellId),
}

enum ElementKind {
    Token,
    Line,
    Cell,
}
```

---

## Stable ID による参照（必須）

**index 依存は禁止**。API 往復では必ず stable ID で参照する。

### リクエスト時

```
BBoxTarget {
    id: ElementId,              // TokenId / LineId / CellId
    text: String,
    kind: ElementKind,
}
```

### レスポンス時

```
BBoxHint {
    id: ElementId,              // 同じ ID を返す
    bbox: BBox,
    confidence: f32,
}
```

### マッチングルール

1. レスポンスの `id` がリクエストの `id` と**完全一致**する場合のみ適用
2. 一致しない場合は **reject**（部分一致は認めない）

---

## レスポンス整合性チェック（apply 時）

### BBox バリデーション

返ってきた bbox に対して以下をチェック：

| 条件 | 対応 |
|------|------|
| `x0 >= x1` または `y0 >= y1` | **reject**（適用しない） |
| 座標が負値 | **reject** |
| `x1 > page_width` または `y1 > page_height` | **clamp**（ページ境界に切り詰め） |
| confidence < min_confidence | **skip**（低信頼度としてカウント） |

### 処理結果の記録

```rust
struct ApplyResult {
    applied: usize,             // 正常適用
    rejected_invalid: usize,    // 無効な bbox で reject
    rejected_no_match: usize,   // ID 不一致で reject
    clamped: usize,             // clamp して適用
    skipped_low_conf: usize,    // 低信頼度でスキップ
}
```

---

## 部分更新のルール

### 更新対象

| フィールド | 更新 | 条件 |
|------------|------|------|
| `bbox` | **必ず更新** | valid な bbox が返った場合 |
| `confidence` | **上書き** | bbox 更新時に推論エンジンの confidence で上書き |
| `provenance` | **追記** | `bbox_filled_by` フィールドを追加 |
| `text` | **更新しない** | bbox filler はテキストを変更しない |

### Provenance への追記

```rust
// bbox 適用後
token.provenance.bbox_filled_by = Some(BBoxFillInfo {
    engine: "gemini-vision",
    filled_at: "2024-01-28T12:00:00Z",
    original_confidence: 0.85,
});
```

---

## BBoxFiller trait

```rust
#[async_trait]
trait BBoxFiller {
    async fn fill_bboxes(
        &self,
        source: &OcrInput,
        doc: OcrDocument,
        opts: BBoxFillOptions,
    ) -> Result<(OcrDocument, BBoxFillResult)>;
}
```

### BBoxFillOptions

```rust
struct BBoxFillOptions {
    // 対象選択
    fill_tokens: bool,          // Token の bbox を埋める（default: true）
    fill_lines: bool,           // Line の bbox を埋める（default: true）
    fill_cells: bool,           // Cell の bbox を埋める（default: true）

    // フォールバック
    allow_line_fallback: bool,  // Token bbox 失敗時に Line bbox で代替
    derive_line_from_tokens: bool, // Token bbox から Line bbox を算出

    // フィルタ
    min_confidence: f32,        // これ未満は適用しない（default: 0.65）
    max_pages: Option<u32>,     // 最大処理ページ数

    // デバッグ
    keep_evidence: bool,        // 推論根拠を保持
    dry_run: bool,              // 適用せずに結果のみ返す
}
```

---

## PageImageProvider

ページ画像の取得を抽象化するインターフェース。

### 設計意図

- `fill_bboxes()` がページ画像をどこから取得するかを知る必要がない
- テスト時はモック、実行時は PDF/ファイルから取得
- 遅延ロード対応（必要なページのみ取得）

### PageImageProvider trait

```rust
#[async_trait]
pub trait PageImageProvider: Send + Sync {
    /// 指定ページの画像を取得
    async fn get_page_image(&self, page_index: u32) -> Result<PageImage, PageImageError>;

    /// 利用可能なページ数を返す
    fn page_count(&self) -> u32;
}
```

### PageImage

```rust
pub struct PageImage {
    pub page_index: u32,
    pub width_px: u32,
    pub height_px: u32,
    pub dpi: u32,
    pub format: ImageFormat,   // Png | Jpeg
    pub data: Vec<u8>,         // PNG/JPEG エンコード済みバイト列
}

impl PageImage {
    /// Base64 エンコード（API 送信用）
    pub fn to_base64(&self) -> String;
}
```

### PageImageError

```rust
pub enum PageImageError {
    PageNotFound(u32),          // 指定ページが存在しない
    ExtractionFailed(String),   // 画像抽出に失敗
    IoError(std::io::Error),    // IO エラー
    Other(String),              // その他
}
```

### 実装例

| 実装 | 用途 | 備考 |
|------|------|------|
| `MockPageImageProvider` | テスト | 事前設定したダミー画像を返す |
| `InMemoryPageImageProvider` | GUI | 読み込み済み画像リストから提供 |
| `PdfPageImageProvider` | CLI/バッチ | PDF からページ画像を抽出（将来実装） |

### fill_bboxes での利用

```rust
pub async fn fill_bboxes(
    doc: OcrDocument,
    filler: &dyn BBoxFiller,
    opts: &BBoxFillOptions,
    image_provider: &dyn PageImageProvider,  // ← HashMap ではなく trait
) -> Result<(OcrDocument, FillResult), FillClientError>
```

### エラーハンドリング

| エラー | 対応 |
|--------|------|
| `PageNotFound` | 警告ログ出力、そのページをスキップ |
| その他 | `inference_errors` に記録、そのページをスキップ |

---

## 推論API リクエスト/レスポンス

### BBoxFillRequest（ページ単位）

```rust
struct BBoxFillRequest {
    doc_id: String,
    page_index: u32,
    page_width_px: u32,
    page_height_px: u32,

    // 画像データ（いずれか必須）
    page_image_base64: Option<String>,  // PNG/JPEG
    pdf_page_base64: Option<String>,    // 単一ページ PDF

    targets: Vec<BBoxTarget>,
}
```

### BBoxTarget

```rust
struct BBoxTarget {
    id: String,                 // ElementId の文字列表現
    kind: String,               // "token" | "line" | "cell"
    text: String,               // 探索対象テキスト
    hint_region: Option<BBox>,  // 探索範囲のヒント（あれば）
}
```

### BBoxFillResponse

```rust
struct BBoxFillResponse {
    doc_id: String,
    page_index: u32,
    hints: Vec<BBoxHint>,
    errors: Vec<FillError>,     // 失敗した target の情報
}
```

### BBoxHint

```rust
struct BBoxHint {
    id: String,                 // 対象の ElementId
    bbox: BBox,                 // 推定された bbox
    confidence: f32,            // 0.0 - 1.0
    evidence: Option<String>,   // 根拠（デバッグ用）
}
```

### FillError

```rust
struct FillError {
    id: String,
    reason: String,             // "not_found" | "ambiguous" | "low_quality"
}
```

---

## バッチ制限

### 制限値

| パラメータ | デフォルト | 説明 |
|------------|-----------|------|
| `max_targets_per_request` | 50 | 1リクエストあたりの最大 target 数 |
| `max_concurrent_pages` | 5 | 同時処理する最大ページ数 |

### 制限超過時の挙動

**自動分割方式**を採用：

1. **targets 超過時**
   - 1ページ内の targets が `max_targets_per_request` を超えた場合
   - 自動的に複数リクエストに分割して送信
   - レスポンスをマージして返す

2. **ページ並列度の制御**
   - `max_concurrent_pages` を超えるページは順次処理
   - 並列度はエンジン実装側で制御

### 設定方法

```rust
struct BBoxFillOptions {
    // ... 既存フィールド ...

    // バッチ制限（追加）
    max_targets_per_request: usize,  // default: 50
    max_concurrent_pages: usize,     // default: 5
}
```

### 運用上の注意

- **LLM の入力制限**: Gemini 等の Vision API は画像＋プロンプトの合計トークン数に上限がある。targets が多いとプロンプトが長くなるため、`max_targets_per_request` は控えめに設定すること。
- **レート制限**: API のレート制限に注意。`max_concurrent_pages` を下げることで回避可能。
- **リトライ**: 分割後の個別リクエストが失敗しても、他のリクエストは継続する（部分失敗許容）。

---

## 処理フロー

```
1. collect
   - OcrDocument から bbox == None の要素を収集
   - ElementId で一意に識別
   ↓
2. request（ページ単位）
   - 各ページについて BBoxFillRequest を構築
   - 推論エンジンへ送信
   ↓
3. validate
   - レスポンスの bbox をバリデーション
   - reject / clamp を判定
   ↓
4. apply
   - valid な bbox を OcrDocument に適用
   - provenance を更新
```

---

## 推論API用プロンプト（LLM使用時）

```
あなたは画像内のテキスト位置を特定する座標推定器です。

入力:
- ページ画像（PNG）
- 探索対象テキストのリスト（targets）

タスク:
各 target.text が画像内のどこに書かれているかを探し、
bbox を [x0, y0, x1, y1] 形式で返してください。

座標系:
- 原点: 左上
- 単位: ピクセル
- x0 < x1, y0 < y1 であること

ルール:
- 見つからない場合は hints に含めず、errors に追加
- 複数候補がある場合は最も confidence が高いものを1つだけ返す
- 推測で位置を返すのは禁止
- confidence を必ず付与（0.0-1.0）

出力: BBoxFillResponse JSON のみ
```

---

## 設計上の注意

1. **bbox埋めは必ずページ単位**
   - 大きいPDFを一括でやると壊れる
   - ページごとに独立した座標系

2. **ID は stable ID を使う**
   - index 依存は事故の元
   - リクエスト/レスポンスで同じ ID を往復

3. **部分失敗を許容する**
   - 一部の要素が失敗しても他は適用
   - 失敗理由を errors で返す

4. **Token bbox が無理なら Line bbox**
   - ハイライト用途なら Line 単位で十分
   - `derive_line_from_tokens` で Token から算出も可

5. **バッチ制限を意識する**
   - LLM の入力長制限に注意
   - 超過時は自動分割、エラーではない
