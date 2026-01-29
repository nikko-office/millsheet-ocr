# 60: Mill Sheet (Material Certificate) - Extraction Field Definition

## Purpose

This document defines **what** to extract from mill sheets / material certificates.
No implementation details here. This is the "domain dictionary" for Phase 2+ extraction logic.

---

## 1. Header / Identification Fields

| Field Name | Internal Key | Typical Labels on Document | Example Values | Notes |
|---|---|---|---|---|
| Heat No / Charge No | `heat_no` | "Heat No.", "Ch. No.", "Charge No.", "溶鋼番号", "チャージNo." | `A12345`, `H-2024-0987` | Primary identifier. Almost always present. |
| Material Grade | `material_grade` | "Material", "Grade", "鋼種", "材質", "品名" | `S45C`, `SUS304`, `AISI 4140`, `SCM435` | May include JIS / ASTM / EN notation. |
| Standard / Specification | `standard` | "Specification", "Std.", "規格", "Standard" | `JIS G 4051`, `ASTM A276`, `EN 10088-3` | Governs allowed ranges for chemistry / mechanical. |
| Product Form | `product_form` | "Product", "Shape", "形状", "品種" | "Round Bar", "丸棒", "Plate", "Pipe" | Describes physical form of the material. |
| Dimensions / Size | `dimensions` | "Size", "寸法", "Dim." | `φ50 x 3000L`, `25.4mm x 6m` | May be multiple values; diameter, length, thickness. |
| Lot No / Coil No | `lot_no` | "Lot No.", "Coil No.", "ロットNo." | `L-20240315-01` | Secondary identifier for tracing. |
| Certificate No | `cert_no` | "Certificate No.", "検査証明書番号", "成績表No." | `MC-2024-12345` | Document-level ID. |
| Quantity / Weight | `quantity` | "Quantity", "数量", "Weight", "重量" | `5 pcs`, `1500 kg`, `3本` | May be pieces, weight, or length. |

---

## 2. Manufacturer / Source Fields

| Field Name | Internal Key | Typical Labels | Example Values | Notes |
|---|---|---|---|---|
| Manufacturer | `manufacturer` | "Manufacturer", "製造者", "メーカー", "Mill" | "Daido Steel", "大同特殊鋼" | Usually at top or bottom of certificate. |
| Mill / Plant | `mill_plant` | "Works", "Plant", "製造所", "工場" | "Chita Works", "知多工場" | Specific factory within manufacturer. |
| Inspection Date | `inspection_date` | "Date", "検査年月日", "Test Date", "日付" | `2024-03-15`, `令和6年3月15日` | Date of testing / certification. |
| Inspector | `inspector` | "Inspector", "検査員", "Approved by" | Name or stamp | Often a stamp or printed name. |
| Customer / Destination | `customer` | "Customer", "お届け先", "宛先", "御中" | Company name | The recipient of the certificate. |
| Order No / PO No | `order_no` | "Order No.", "注文番号", "P/O No." | `PO-2024-0042` | Links to purchasing. |

---

## 3. Chemical Composition (Chemistry Table)

### Structure

Chemistry is typically presented as a table:

```
         C      Si     Mn     P      S      Cr     Ni     Mo     Cu     V
Spec  0.42-  0.15-  0.60-  max    max
      0.48   0.35   0.90   0.030  0.035
Ladle 0.44   0.24   0.75   0.018  0.012
Product 0.43 0.23   0.74   0.019  0.013
```

### Element List (Common)

| Element | Symbol | Typical Unit | Notes |
|---|---|---|---|
| Carbon | C | % (mass) | Always present |
| Silicon | Si | % | Almost always present |
| Manganese | Mn | % | Almost always present |
| Phosphorus | P | % | Almost always present, max spec |
| Sulfur | S | % | Almost always present, max spec |
| Chromium | Cr | % | Stainless steels, alloy steels |
| Nickel | Ni | % | Stainless steels, alloy steels |
| Molybdenum | Mo | % | Alloy steels (SCM, SNCM) |
| Copper | Cu | % | Sometimes reported, especially stainless |
| Vanadium | V | % | Tool steels, spring steels |
| Aluminum | Al | % | Killed steels |
| Titanium | Ti | % | Stabilized stainless steels |
| Niobium | Nb | % | Microalloyed steels |
| Boron | B | ppm or % | Hardenability steels |
| Nitrogen | N | ppm or % | Duplex, austenitic stainless |
| Tungsten | W | % | Tool steels |
| Cobalt | Co | % | High-temperature alloys |
| Ceq / CE | Ceq | % | Carbon equivalent (calculated) |

### Value Patterns

- Single value: `0.44`
- Range (spec): `0.42-0.48`, `0.42~0.48`
- Max only: `max 0.030`, `0.030以下`, `<=0.030`
- Min only: `min 16.0`, `16.0以上`, `>=16.0`
- Trace / Not detected: `Tr`, `tr`, `< 0.001`, `N.D.`

### Analysis Types

| Type | Internal Key | Typical Labels | Notes |
|---|---|---|---|
| Specification | `spec` | "Spec", "規格値", "Standard" | Allowed range per standard |
| Ladle Analysis | `ladle` | "Ladle", "溶鋼分析", "Heat Analysis" | Analysis of molten steel |
| Product Analysis | `product` | "Product", "製品分析", "Check Analysis" | Analysis of final product |

---

## 4. Mechanical Properties

### Common Properties

| Property | Internal Key | Typical Labels | Unit | Example |
|---|---|---|---|---|
| Tensile Strength | `tensile_strength` | "Tensile Strength", "引張強さ", "T.S.", "UTS" | MPa, N/mm2, kgf/mm2 | `620 MPa`, `63.2 kgf/mm2` |
| Yield Strength | `yield_strength` | "Yield Strength", "降伏点", "Y.S.", "0.2% PS", "耐力" | MPa, N/mm2, kgf/mm2 | `450 MPa` |
| Elongation | `elongation` | "Elongation", "伸び", "El.", "EL" | % | `22 %`, `22.5` |
| Reduction of Area | `reduction_of_area` | "Reduction of Area", "絞り", "R.A." | % | `55 %` |
| Hardness | `hardness` | "Hardness", "硬さ", "硬度", "HB", "HRC", "HV" | HB, HRC, HV | `187 HB`, `20 HRC` |
| Impact Value | `impact_value` | "Impact", "衝撃値", "Charpy", "シャルピー" | J/cm2, kgf-m/cm2 | `45 J/cm2` |
| Bend Test | `bend_test` | "Bend Test", "曲げ試験" | (result) | "Good", "No crack", "良好" |

### Value with Condition

Mechanical properties often have test conditions:

- Temperature: `@20C`, `at -40C`, `(室温)`
- Specimen: `JIS No.4`, `ASTM E8`
- Direction: `L` (longitudinal), `T` (transverse)
- Thickness position: `1/4t`, `1/2t`

---

## 5. Treatment / Processing Fields

| Field Name | Internal Key | Typical Labels | Example Values | Notes |
|---|---|---|---|---|
| Heat Treatment | `heat_treatment` | "Heat Treatment", "熱処理", "H.T." | "Q&T 860C/OQ + 600C/AC", "焼入焼戻" | Quench & temper, normalize, anneal, etc. |
| Surface Condition | `surface_condition` | "Surface", "表面", "Finish" | "Black", "Turned", "Peeled", "黒皮", "ピーリング" | Surface treatment applied. |
| Delivery Condition | `delivery_condition` | "Delivery Condition", "納入状態" | "As rolled", "Normalized" | State in which material was delivered. |

---

## 6. Additional Tests / Remarks

| Field Name | Internal Key | Typical Labels | Notes |
|---|---|---|---|
| Ultrasonic Test | `ut_result` | "U.T.", "UT", "超音波探傷" | Result: "Accepted", "合格", or defect class |
| Magnetic Particle Test | `mt_result` | "M.T.", "MT", "磁粉探傷" | Result: "Accepted", "合格" |
| Grain Size | `grain_size` | "Grain Size", "結晶粒度" | ASTM No. or JIS grain size number |
| Non-metallic Inclusions | `inclusions` | "NMI", "非金属介在物", "清浄度" | JIS / ASTM ratings |
| Decarburization | `decarburization` | "Decarburization", "脱炭" | Depth in mm |
| Remarks | `remarks` | "Remarks", "備考", "Note" | Free text |

---

## 7. Layout Patterns (Observation)

### Pattern A: Header + Two Tables (Most Common)

```
+------------------------------------+
| Manufacturer Logo / Name           |
| Certificate No.  Date              |
+------------------------------------+
| Heat No | Grade | Standard | Size  |
+------------------------------------+
| CHEMICAL COMPOSITION (%)           |
|   C  | Si | Mn | P  | S  | Cr |...|
| Spec   values                      |
| Ladle  values                      |
| Product values                     |
+------------------------------------+
| MECHANICAL PROPERTIES              |
| T.S. | Y.S. | El. | R.A. | HB    |
| Spec   values                      |
| Result values                      |
+------------------------------------+
| Heat Treatment / Remarks           |
+------------------------------------+
```

### Pattern B: Dense Japanese Format

- Vertical labels on left
- Dense grid with thin borders
- Mix of full-width / half-width numbers
- May use `令和` era dates

### Pattern C: Multi-Heat / Multi-Product

- Single document covers multiple heats or products
- Same header, repeated rows in chemistry / mechanical
- Heat No appears as row key

---

## 8. Known OCR Challenges

| Challenge | Example | Mitigation Strategy |
|---|---|---|
| Element symbols vs text | "C" (Carbon) vs "C" in other context | Position-based: must be in chemistry table header row |
| Units confusion | `kgf/mm2` vs `N/mm2` | Keep raw + parsed; flag unit ambiguity |
| Full-width digits | `０．４４` vs `0.44` | Normalize full-width to half-width before parsing |
| Similar characters | `S` vs `5`, `O` vs `0`, `l` vs `1` | Use element/property context + expected ranges |
| Merged cells | Spec range `0.42-0.48` in one cell | Parse as range pattern, not two values |
| Multi-line headers | "Tensile\nStrength" split across lines | Merge adjacent bbox when header keyword partial match |
| Fax degradation | Low contrast, noise, skew | Rely on existing preprocess pipeline; accept lower confidence |

---

## 9. Extraction Priority (Implementation Order)

### Must-Have (Phase 2 initial)
1. `heat_no` - Without this, the document has no identity
2. `material_grade` - Core identifier
3. `standard` - Governs interpretation of all values
4. Chemistry table (at least C, Si, Mn, P, S)
5. `tensile_strength`, `yield_strength`, `elongation`

### Should-Have (Phase 2 expansion)
6. Full chemistry (Cr, Ni, Mo, Cu, V, etc.)
7. `hardness`
8. `manufacturer`, `inspection_date`
9. `heat_treatment`
10. `dimensions`, `quantity`

### Nice-to-Have (Phase 3+)
11. UT/MT results
12. Grain size, inclusions
13. Multiple heat support
14. Remarks parsing
