# Mathpix Adapter 仕様

## 概要

Mathpix OCR API を呼び出し、結果を共通スキーマに変換する。

## API エンドポイント

```
POST https://api.mathpix.com/v3/text
```

## 認証

| ヘッダー | 説明 |
|----------|------|
| `app_id` | Mathpix アプリケーション ID |
| `app_key` | Mathpix アプリケーションキー |

## リクエスト形式

```json
{
    "src": "data:image/png;base64,{base64_encoded_image}",
    "formats": ["text", "data", "html"],
    "data_options": {
        "include_asciimath": true,
        "include_latex": true
    },
    "include_line_data": true
}
```

## レスポンス → 共通スキーマ変換

| Mathpix フィールド | 共通スキーマ |
|-------------------|-------------|
| `text` | `OcrResult.text` |
| `confidence` | `OcrResult.confidence` |
| `line_data` | `Block.lines` に変換 |

## エラーハンドリング

| HTTP ステータス | 対応 |
|----------------|------|
| 401 | 認証エラー → APIキー確認を促す |
| 429 | レート制限 → リトライ |
| 5xx | サーバーエラー → リトライ |

## TODO

- [ ] line_data から BoundingBox への変換ロジック
- [ ] 表形式データの検出・変換ロジック
- [ ] リトライ戦略の詳細（間隔、最大回数）
