# FaxOCR

ローカル限定のOCR CLIツール。Google Cloud Vision + Gemini でテキスト認識・整形を実行します。

## 特徴

- PNG/JPG画像、PDF（1ページ目）に対応
- Google Cloud Vision API で OCR
- Gemini API で Markdown 整形
- bbox fill（実験的）：欠損バウンディングボックスを Gemini Vision で補完
- 再実行制御（SHA256ハッシュによるキャッシュ）
- GUI モード対応

## 必要環境

### 環境変数

```bash
# 必須: Google Cloud Vision API キー
export GOOGLE_CLOUD_API_KEY="your_google_cloud_api_key"

# 必須: Gemini API キー（Google AI Studio から取得）
export GEMINI_API_KEY="your_gemini_api_key"
```

### Ubuntu/Debian

```bash
# poppler-utils（PDF変換用）
sudo apt install -y poppler-utils

# Rust (未インストールの場合)
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
```

### macOS

```bash
brew install poppler
```

### Windows

[Poppler for Windows](https://github.com/oschwartz10612/poppler-windows/releases) から `pdftocairo.exe` を取得してPATHに追加

## ビルド

```bash
cargo build --release
```

## 使い方

### GUI モード

```bash
# 引数なしで起動すると GUI モードが起動
faxocr
```

### CLI モード

```bash
# 画像をOCR
faxocr run --in ./samples/document.png --out ./jobs

# PDFをOCR（1ページ目のみ）
faxocr run --in ./samples/document.pdf --out ./jobs --dpi 200

# bbox fill を有効化（実験的）
faxocr run --in ./samples/document.png --out ./jobs --bbox-fill
```

### オプション

```
faxocr run [OPTIONS] --in <INPUT>

Options:
  -i, --in <INPUT>              入力ファイル（PNG, JPG, PDF）
  -o, --out <OUTPUT>            出力ディレクトリ [default: ./jobs]
      --dpi <DPI>               PDF→PNG変換時のDPI [default: 200]
      --export <EXPORT>         エクスポート形式（カンマ区切り）[default: json,md]
      --force                   強制再OCR（キャッシュ無視）
      --google-api-key <KEY>    Google Cloud Vision API Key（env: GOOGLE_CLOUD_API_KEY）
      --gemini-api-key <KEY>    Gemini API Key（env: GEMINI_API_KEY）
      --bbox-fill               bbox fill を有効化（実験的、GEMINI_API_KEY 必須）
      --searchable-pdf          検索可能PDF出力（画像+透明テキスト）
      --font-path <PATH>        TrueType フォントファイル（日本語対応、--searchable-pdf と併用）
      --font-postscript-name <NAME>  フォントの PostScript 名（省略時は自動検出）
  -h, --help                    ヘルプ表示
  -V, --version                 バージョン表示
```

### 出力ファイル

`jobs/<job_id>/` ディレクトリに以下が生成されます：

| ファイル | 説明 |
|----------|------|
| `original.<ext>` | 元ファイルのコピー |
| `input.png` | PDFから変換された画像（画像入力時も正規化） |
| `processed.png` | 前処理後の画像 |
| `processed.sha256` | processed.pngのハッシュ（キャッシュ用） |
| `ocr.json` | Google Vision API レスポンス |
| `gemini_output.md` | Gemini 整形後の Markdown |
| `output.md` | 抽出テキスト（Markdown形式） |
| `ocr_enriched.json` | bbox fill 後の OcrDocument（--bbox-fill 時のみ） |
| `searchable.pdf` | 検索可能PDF（--searchable-pdf 時のみ） |
| `log.txt` | 処理ログ |

## 処理フロー

```
入力 (PNG/JPG/PDF)
    │
    ▼
[PDF→PNG変換] (pdftocairoを使用、1ページ目のみ)
    │
    ▼
[ハッシュチェック] (同一なら再OCRスキップ)
    │
    ▼
[Google Vision OCR]
    │
    ▼
[BBox Fill] (--bbox-fill 時のみ、Gemini Vision で欠損bbox補完)
    │
    ▼
[Gemini 整形] (Markdown形式に整形)
    │
    ▼
[エクスポート] (JSON, Markdown)
```

## 再実行制御

- `processed.png` の SHA256 ハッシュを保存
- 同一ハッシュの場合は OCR をスキップ（API コスト削減）
- `--force` フラグで強制再実行

## Searchable PDF

`--searchable-pdf` フラグで、OCR結果を透明テキストとして画像に重ねた検索可能PDFを生成します。

**ASCII モード（デフォルト）:**
- フォント指定なし → 組み込み Helvetica（ASCII のみ）
- 日本語文字は透明テキストに含まれません

**日本語 / Unicode モード:**
- `--font-path` で TrueType フォントを指定 → Type0 (CIDFontType2) で全文字を埋め込み
- PostScript 名はフォントファイルから自動検出（`--font-postscript-name` で上書き可）

**制約:**
- 1ページのみ
- PDF入力時は前段正規化が前提（1ページ、回転なし、MediaBoxのみ、DCTDecode画像）

```bash
# ASCII のみ
faxocr run --in ./samples/document.png --out ./jobs --searchable-pdf

# 日本語対応（実務推奨）— 環境に存在する TrueType フォントを指定
faxocr run --in ./samples/fax.pdf --out ./jobs \
  --searchable-pdf --font-path ./fonts/NotoSansJP-Regular.ttf
```

## 開発

### テスト実行（Windows ネットワークドライブ使用時）

ネットワークドライブ上でビルドすると容量不足やファイルシステムエラーが発生する場合があります。
以下のように `CARGO_TARGET_DIR` と `CARGO_HOME` をローカルドライブに設定してください。

**PowerShell:**
```powershell
# ローカルの一時ディレクトリを使用
$env:CARGO_TARGET_DIR = "$env:TEMP\cargo-target\faxocr"
$env:CARGO_HOME = "$env:USERPROFILE\.cargo"

# 段階的に検証
cargo check                    # 構文チェック
cargo check --tests            # テストコードも含めて構文チェック
cargo test --test cli_smoke    # CLI スモークテストのみ実行
cargo test                     # 全テスト実行
```

**cmd.exe:**
```cmd
set CARGO_TARGET_DIR=%TEMP%\cargo-target\faxocr
set CARGO_HOME=%USERPROFILE%\.cargo
cargo check
cargo test
```

### テスト構成

| テスト | 説明 |
|--------|------|
| `cargo test` | 全テスト（v0.2.0 時点: lib 50 + bin 66 + CLI 7 = 123 本） |
| `cargo test bbox_fill` | bbox fill モジュールのテスト |
| `cargo test --test cli_smoke` | CLI 統合テスト |

CLI スモークテスト (`tests/cli_smoke.rs`) は `GOOGLE_CLOUD_API_KEY` が未設定の場合、実行テストをスキップします。

## ライセンス

MIT License
