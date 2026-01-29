# 例1: 単一ページFAX注文書

## 入力

- ファイル: `order_20240128.pdf`
- 1ページ、A4縦
- 内容: 鋼材注文表

## OCR生出力（Mathpix）

```json
{
  "text": "日興金属株式会社 御中\n\n注文書\n\n品名 | 数量 | 切断寸法\n角パイプ 50x50 | 10本 | L2300\n丸パイプ φ48.6 | 5本 | L1500\n\n納期: 2024/02/01",
  "confidence": 0.92,
  "line_data": [...]
}
```

## 統一スキーマ変換後（OcrDocument）

```json
{
  "schema_version": "1.0.0",
  "doc_id": "doc_a1b2c3d4-e5f6-7890-abcd-ef1234567890",
  "source": {
    "filename": "order_20240128.pdf",
    "mime": "application/pdf",
    "sha256": "abc123..."
  },
  "engine": {
    "name": "mathpix",
    "model": null,
    "requested": {
      "keep_layout": true,
      "want_bbox": true,
      "prefer_japanese": true,
      "detect_tables": true,
      "target_dpi": 200
    },
    "raw_response_kept": true
  },
  "pages": [
    {
      "page_index": 0,
      "width_px": 1654,
      "height_px": 2339,
      "dpi": 200,
      "blocks": [
        {
          "id": "blk_11111111-1111-1111-1111-111111111111",
          "block_type": "paragraph",
          "bbox": { "x0": 100, "y0": 50, "x1": 500, "y1": 100 },
          "content": {
            "type": "lines",
            "lines": [
              {
                "id": "ln_22222222-2222-2222-2222-222222222222",
                "text": "日興金属株式会社 御中",
                "bbox": { "x0": 100, "y0": 50, "x1": 400, "y1": 80 },
                "tokens": [
                  {
                    "id": "tok_33333333-3333-3333-3333-333333333333",
                    "text": "日興金属株式会社",
                    "bbox": { "x0": 100, "y0": 50, "x1": 300, "y1": 80 },
                    "token_type": "japanese_text",
                    "confidence": 0.95,
                    "provenance": {
                      "engine": "mathpix",
                      "page_index": 0
                    }
                  }
                ]
              }
            ]
          }
        },
        {
          "id": "blk_44444444-4444-4444-4444-444444444444",
          "block_type": "table",
          "bbox": { "x0": 50, "y0": 200, "x1": 800, "y1": 500 },
          "content": {
            "type": "table",
            "table": {
              "rows": [
                {
                  "cells": [
                    {
                      "id": "cel_55555555-5555-5555-5555-555555555555",
                      "row_index": 0,
                      "col_index": 0,
                      "text": "品名",
                      "bbox": { "x0": 50, "y0": 200, "x1": 250, "y1": 250 },
                      "confidence": 0.98,
                      "is_header": true
                    },
                    {
                      "id": "cel_66666666-6666-6666-6666-666666666666",
                      "row_index": 0,
                      "col_index": 1,
                      "text": "数量",
                      "bbox": { "x0": 250, "y0": 200, "x1": 400, "y1": 250 },
                      "confidence": 0.98,
                      "is_header": true
                    },
                    {
                      "id": "cel_77777777-7777-7777-7777-777777777777",
                      "row_index": 0,
                      "col_index": 2,
                      "text": "切断寸法",
                      "bbox": { "x0": 400, "y0": 200, "x1": 600, "y1": 250 },
                      "confidence": 0.98,
                      "is_header": true
                    }
                  ]
                },
                {
                  "cells": [
                    {
                      "id": "cel_88888888-8888-8888-8888-888888888888",
                      "row_index": 1,
                      "col_index": 0,
                      "text": "角パイプ 50x50",
                      "bbox": null,
                      "confidence": 0.90,
                      "is_header": false
                    },
                    {
                      "id": "cel_99999999-9999-9999-9999-999999999999",
                      "row_index": 1,
                      "col_index": 1,
                      "text": "10本",
                      "bbox": null,
                      "confidence": 0.92,
                      "is_header": false
                    },
                    {
                      "id": "cel_aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa",
                      "row_index": 1,
                      "col_index": 2,
                      "text": "L2300",
                      "tokens": [
                        {
                          "id": "tok_bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb",
                          "text": "L2300",
                          "bbox": null,
                          "token_type": "dimension",
                          "normalized": {
                            "kind": "dimension",
                            "dim_kind": "linear",
                            "raw": "L2300",
                            "value": 2300.0,
                            "unit": "mm"
                          },
                          "confidence": 0.88
                        }
                      ],
                      "bbox": null,
                      "confidence": 0.88,
                      "is_header": false
                    }
                  ]
                }
              ],
              "reading_order": [
                "cel_55555555-5555-5555-5555-555555555555",
                "cel_66666666-6666-6666-6666-666666666666",
                "cel_77777777-7777-7777-7777-777777777777",
                "cel_88888888-8888-8888-8888-888888888888",
                "cel_99999999-9999-9999-9999-999999999999",
                "cel_aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa"
              ]
            }
          }
        }
      ]
    }
  ]
}
```

## bbox欠損箇所

以下のセルに `bbox: null` が存在：
- `cel_88888888-...` (角パイプ 50x50)
- `cel_99999999-...` (10本)
- `cel_aaaaaaaa-...` (L2300)
- `tok_bbbbbbbb-...` (L2300 トークン)

## BBoxFillRequest

```json
{
  "doc_id": "doc_a1b2c3d4-e5f6-7890-abcd-ef1234567890",
  "page_index": 0,
  "page_width_px": 1654,
  "page_height_px": 2339,
  "page_image_base64": "iVBORw0KGgoAAAANSUhEUg...",
  "targets": [
    {
      "id": "cel_88888888-8888-8888-8888-888888888888",
      "kind": "cell",
      "text": "角パイプ 50x50",
      "hint_region": { "x0": 50, "y0": 250, "x1": 250, "y1": 350 }
    },
    {
      "id": "cel_99999999-9999-9999-9999-999999999999",
      "kind": "cell",
      "text": "10本"
    },
    {
      "id": "tok_bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb",
      "kind": "token",
      "text": "L2300"
    }
  ]
}
```

## BBoxFillResponse

```json
{
  "doc_id": "doc_a1b2c3d4-e5f6-7890-abcd-ef1234567890",
  "page_index": 0,
  "hints": [
    {
      "id": "cel_88888888-8888-8888-8888-888888888888",
      "bbox": { "x0": 52, "y0": 255, "x1": 248, "y1": 305 },
      "confidence": 0.91
    },
    {
      "id": "cel_99999999-9999-9999-9999-999999999999",
      "bbox": { "x0": 252, "y0": 255, "x1": 398, "y1": 305 },
      "confidence": 0.89
    },
    {
      "id": "tok_bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb",
      "bbox": { "x0": 420, "y0": 260, "x1": 520, "y1": 300 },
      "confidence": 0.85
    }
  ],
  "errors": []
}
```

## 適用後の OcrDocument（該当セル抜粋）

```json
{
  "id": "cel_88888888-8888-8888-8888-888888888888",
  "text": "角パイプ 50x50",
  "bbox": { "x0": 52, "y0": 255, "x1": 248, "y1": 305 },
  "confidence": 0.91,
  "tokens": [
    {
      "id": "tok_...",
      "provenance": {
        "engine": "mathpix",
        "bbox_filled_by": {
          "engine": "gemini-vision",
          "filled_at": "2024-01-28T12:00:00Z",
          "original_confidence": 0.91
        }
      }
    }
  ]
}
```

## 整形結果（Markdown）

```markdown
日興金属株式会社 御中

## 注文書

| 品名 | 数量 | 切断寸法 |
|------|------|----------|
| 角パイプ 50x50 | 10本 | L2300 |
| 丸パイプ φ48.6 | 5本 | L1500 |

納期: 2024/02/01
```
