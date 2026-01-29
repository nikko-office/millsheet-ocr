# FaxOCR 仕様概要

## 目的

FAX注文書などの業務文書を OCR し、構造化されたデータとして出力する。

## 対象文書

- 建設資材（鋼材・角パイプなど）のFAX注文書
- 表形式のデータを含む業務文書

## 処理フロー（概要）

```
入力画像/PDF
    |
    v
[前処理] A4正規化、回転補正
    |
    v
[OCR] テキスト抽出 + bounding box
    |
    v
[整形] Markdown テーブル化
    |
    v
出力（JSON / Markdown）
```

## モジュール構成

| モジュール | 役割 |
|------------|------|
| ocr_schema | OCR結果の共通スキーマ定義 |
| mathpix_adapter | Mathpix API との通信 |
| jpn_md_adapter | 日本語Markdown整形 |
| bbox_filler | 空欄セルの推論・補完 |
| merge_rules | 複数OCR結果のマージルール |

## TODO

- [ ] 各モジュールの責務境界を明確化
- [ ] エラーハンドリング方針
- [ ] キャッシュ戦略
