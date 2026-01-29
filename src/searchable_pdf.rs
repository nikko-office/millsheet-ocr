//! Searchable PDF generator
//!
//! Four public entry points:
//!
//! - [`build`] — image bytes (PNG / JPEG) + OCR lines → searchable PDF (ASCII).
//! - [`build_from_image_pdf`] — 1-page image-only PDF + OCR lines → searchable PDF (ASCII).
//! - [`build_with_font`] — image bytes + OCR lines + embedded TrueType font → searchable
//!   PDF with full Unicode / CJK support.
//! - [`build_from_image_pdf_with_font`] — 1-page image PDF + OCR lines + embedded font →
//!   searchable PDF with full Unicode / CJK support.
//!
//! All produce a PDF with:
//!   - Layer 1: the original image (visual, DCTDecode)
//!   - Layer 2: invisible text positioned over the image (Tr 3)
//!
//! # Image embedding
//!
//!   - JPEG input → DCTDecode passthrough (no re-encoding)
//!   - PNG input  → decoded → re-encoded as JPEG → DCTDecode
//!
//! # Coordinate conversion
//!
//!   OCR coords: pixels, origin = top-left, Y increases downward
//!   PDF coords: points (1pt = 1/72 inch), origin = bottom-left, Y increases upward
//!
//! # `build_from_image_pdf` / `build_from_image_pdf_with_font` preconditions
//!
//! The source PDF **must** be pre-normalised by the caller:
//!
//!   - 1 page only (`Pages.Count == 1`)
//!   - No rotation (`Page.Rotate` absent or 0)
//!   - `MediaBox` only (no `CropBox` / `TrimBox` / `BleedBox` / `ArtBox`)
//!   - Image XObject uses `DCTDecode` (JPEG) filter
//!
//! Violations return [`Error::UnsupportedPdfStructure`] or
//! [`Error::UnsupportedPdfImageFilter`].
//!
//! # ASCII vs CJK paths
//!
//! [`build`] and [`build_from_image_pdf`] use Helvetica Type1 and strip
//! non-ASCII characters.  [`build_with_font`] and [`build_from_image_pdf_with_font`]
//! embed a caller-supplied TrueType font as a Type0 composite font
//! (CIDFontType2 + Identity-H + ToUnicode CMap), enabling Japanese and
//! other CJK text to be searchable and copy-pasteable.

use lopdf::content::{Content, Operation};
use lopdf::{dictionary, Document, Object, Stream};
use std::collections::HashMap;
use std::io::Cursor;

// ---------------------------------------------------------------------------
// Public types
// ---------------------------------------------------------------------------

/// A single line of OCR text with its bounding box (in pixels, top-left origin).
#[derive(Debug, Clone)]
pub struct TextLine {
    pub text: String,
    /// Left edge in pixels
    pub x0: f32,
    /// Top edge in pixels
    pub y0: f32,
    /// Right edge in pixels
    pub x1: f32,
    /// Bottom edge in pixels
    pub y1: f32,
}

#[derive(Debug)]
pub enum Error {
    /// The supplied bytes are not a supported image format, or decoding failed
    InvalidImage(String),
    /// lopdf encoding / IO error
    Pdf(String),
    /// The source PDF has a structure this function does not support
    /// (e.g. multi-page, rotated page, CropBox/TrimBox present)
    UnsupportedPdfStructure(String),
    /// The Image XObject uses a filter other than DCTDecode
    UnsupportedPdfImageFilter(String),
    /// The supplied font bytes could not be parsed as a valid TrueType/OpenType font
    InvalidFont(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::InvalidImage(msg) => write!(f, "InvalidImage: {}", msg),
            Error::Pdf(msg) => write!(f, "PdfError: {}", msg),
            Error::UnsupportedPdfStructure(msg) => {
                write!(
                    f,
                    "UnsupportedPdfStructure: {}. \
                     Pre-normalise the PDF before passing to build_from_image_pdf \
                     (single page, no rotation, MediaBox only).",
                    msg
                )
            }
            Error::UnsupportedPdfImageFilter(msg) => {
                write!(
                    f,
                    "UnsupportedPdfImageFilter: {}. \
                     Pre-convert the image to JPEG (DCTDecode) in the source PDF.",
                    msg
                )
            }
            Error::InvalidFont(msg) => write!(f, "InvalidFont: {}", msg),
        }
    }
}

impl std::error::Error for Error {}

// ---------------------------------------------------------------------------
// Font abstraction
// ---------------------------------------------------------------------------

/// Font specification for the invisible text layer.
///
/// Describes which PDF font object to create and how it is referenced
/// in the content stream's `Tf` operator and the page `Resources` dictionary.
#[derive(Debug, Clone)]
struct FontSpec {
    /// PDF resource name used in the content stream `Tf` operator and the
    /// page `Resources/Font` dictionary (e.g. `"F1"`).
    resource_name: String,
    /// PostScript base font name (e.g. `"Helvetica"`).
    base_font: String,
}

/// Text encoding strategy for PDF string objects.
///
/// Determines how OCR text is serialised into bytes for a `Tj` operator.
#[derive(Debug, Clone)]
enum TextEncoding {
    /// ASCII-safe Latin-1: strip non-ASCII, escape PDF specials.
    /// Uses `StringFormat::Literal` (parenthesised string).
    AsciiLatin1,
    /// CID-encoded: each character mapped to a 2-byte big-endian CID value.
    /// Used with Identity-H encoding and Type0 composite fonts.
    /// Uses `StringFormat::Hexadecimal` (angle-bracket string).
    CidEncoded,
}

impl FontSpec {
    /// Default font specification: Helvetica Type1 (ASCII only).
    fn default_ascii() -> Self {
        FontSpec {
            resource_name: "F1".to_string(),
            base_font: "Helvetica".to_string(),
        }
    }

    /// Font specification for CJK Type0 composite font.
    fn for_cjk(postscript_name: &str) -> Self {
        FontSpec {
            resource_name: "F1".to_string(),
            base_font: postscript_name.to_string(),
        }
    }

    /// Create the PDF Type1 font dictionary and add it to `doc`.
    ///
    /// Returns the lopdf [`ObjectId`](lopdf::ObjectId) for use in the page
    /// `Resources` dictionary.
    fn add_to_document(&self, doc: &mut Document) -> lopdf::ObjectId {
        doc.add_object(dictionary! {
            "Type" => "Font",
            "Subtype" => "Type1",
            "BaseFont" => self.base_font.as_str(),
        })
    }

    /// Create the full Type0 composite font object graph and add to `doc`.
    ///
    /// Constructs (bottom-up): FontFile2, FontDescriptor, CIDToGIDMap,
    /// CIDFont (descendant), ToUnicode CMap, and the top-level Type0 font.
    /// Returns the ObjectId of the Type0 font for the page Resources dict.
    fn add_to_document_type0(
        &self,
        doc: &mut Document,
        ctx: &Type0FontContext<'_>,
    ) -> lopdf::ObjectId {
        // 1. FontFile2 — embedded TrueType font (full, no subsetting)
        let font_file2_stream = Stream::new(
            dictionary! {
                "Length1" => ctx.font_bytes.len() as i64,
            },
            ctx.font_bytes.to_vec(),
        );
        let font_file2_id = doc.add_object(font_file2_stream);

        // 2. FontDescriptor
        let face = ctx.face;
        let units_per_em = face.units_per_em() as f32;
        let scale_to_1000 = if units_per_em > 0.0 {
            1000.0 / units_per_em
        } else {
            1.0
        };
        let ascent = (face.ascender() as f32 * scale_to_1000) as i64;
        let descent = (face.descender() as f32 * scale_to_1000) as i64;
        let cap_height = face
            .capital_height()
            .map(|h| (h as f32 * scale_to_1000) as i64)
            .unwrap_or(ascent);
        let bbox = face.global_bounding_box();
        let pdf_bbox = vec![
            Object::Integer((bbox.x_min as f32 * scale_to_1000) as i64),
            Object::Integer((bbox.y_min as f32 * scale_to_1000) as i64),
            Object::Integer((bbox.x_max as f32 * scale_to_1000) as i64),
            Object::Integer((bbox.y_max as f32 * scale_to_1000) as i64),
        ];

        let font_descriptor = dictionary! {
            "Type"        => "FontDescriptor",
            "FontName"    => ctx.postscript_name,
            "Flags"       => 4_i64,
            "FontBBox"    => pdf_bbox,
            "ItalicAngle" => Object::Integer(0),
            "Ascent"      => Object::Integer(ascent),
            "Descent"     => Object::Integer(descent),
            "CapHeight"   => Object::Integer(cap_height),
            "StemV"       => Object::Integer(80),
            "FontFile2"   => font_file2_id,
        };
        let font_descriptor_id = doc.add_object(font_descriptor);

        // 3. CIDToGIDMap stream
        let cid_to_gid_bytes = build_cid_to_gid_map_bytes(ctx.cid_mapping);
        let cid_to_gid_stream = Stream::new(dictionary! {}, cid_to_gid_bytes);
        let cid_to_gid_id = doc.add_object(cid_to_gid_stream);

        // 4. CIDSystemInfo
        let cid_system_info = dictionary! {
            "Registry"   => Object::String(b"Adobe".to_vec(), lopdf::StringFormat::Literal),
            "Ordering"   => Object::String(b"Identity".to_vec(), lopdf::StringFormat::Literal),
            "Supplement"  => Object::Integer(0),
        };
        let cid_system_info_id = doc.add_object(cid_system_info);

        // 5. CIDFont (descendant)
        let cid_font = dictionary! {
            "Type"           => "Font",
            "Subtype"        => "CIDFontType2",
            "BaseFont"       => ctx.postscript_name,
            "CIDSystemInfo"  => cid_system_info_id,
            "FontDescriptor" => font_descriptor_id,
            "CIDToGIDMap"    => cid_to_gid_id,
            "DW"             => Object::Integer(1000),
        };
        let cid_font_id = doc.add_object(cid_font);

        // 6. ToUnicode CMap stream
        let to_unicode_bytes = build_to_unicode_cmap(ctx.cid_mapping);
        let to_unicode_stream = Stream::new(dictionary! {}, to_unicode_bytes);
        let to_unicode_id = doc.add_object(to_unicode_stream);

        // 7. Type0 (composite) font
        let type0_font = dictionary! {
            "Type"            => "Font",
            "Subtype"         => "Type0",
            "BaseFont"        => ctx.postscript_name,
            "Encoding"        => "Identity-H",
            "DescendantFonts" => vec![cid_font_id.into()],
            "ToUnicode"       => to_unicode_id,
        };
        doc.add_object(type0_font)
    }
}

impl TextEncoding {
    /// Default encoding: ASCII-safe Latin-1.
    fn default_ascii() -> Self {
        TextEncoding::AsciiLatin1
    }

    /// Encode text with an optional CID mapping.
    ///
    /// - `AsciiLatin1` ignores the mapping and delegates to `to_pdf_latin1`.
    /// - `CidEncoded` looks up each char in the mapping; chars not found are
    ///   silently skipped.  Each CID is emitted as 2-byte big-endian.
    fn encode_with_mapping(&self, text: &str, mapping: Option<&CidMapping>) -> Vec<u8> {
        match self {
            TextEncoding::AsciiLatin1 => to_pdf_latin1(text),
            TextEncoding::CidEncoded => {
                let mapping = mapping.expect("CidEncoded requires CidMapping");
                let mut out = Vec::with_capacity(text.len() * 2);
                for ch in text.chars() {
                    if let Some(&cid) = mapping.char_to_cid.get(&ch) {
                        out.push((cid >> 8) as u8);
                        out.push((cid & 0xFF) as u8);
                    }
                }
                out
            }
        }
    }

    /// The lopdf `StringFormat` to use for `Tj` operands.
    fn string_format(&self) -> lopdf::StringFormat {
        match self {
            TextEncoding::AsciiLatin1 => lopdf::StringFormat::Literal,
            TextEncoding::CidEncoded => lopdf::StringFormat::Hexadecimal,
        }
    }
}

// ---------------------------------------------------------------------------
// CID mapping (for Type0 / CJK path)
// ---------------------------------------------------------------------------

/// CID mapping table for Type0/CIDFontType2 font encoding.
///
/// Maps Unicode characters to sequential CID values (1..N),
/// and records each CID's corresponding font GID (glyph index).
/// CID 0 is reserved for .notdef.
struct CidMapping {
    /// char → CID (1-based; 0 = .notdef)
    char_to_cid: HashMap<char, u16>,
    /// CID index → GID in the font (index 0 = CID 1)
    cid_to_gid: Vec<u16>,
    /// CID index → Unicode char (index 0 = CID 1)
    cid_to_char: Vec<char>,
}

impl CidMapping {
    /// Build a CID mapping from all text lines using the given font face.
    ///
    /// Iterates every character in every line.  For each unique character
    /// that has a glyph in the font, assigns a sequential CID (1, 2, 3, ...).
    /// Characters without glyphs are silently skipped.
    fn build(lines: &[TextLine], face: &ttf_parser::Face<'_>) -> Self {
        let mut char_to_cid = HashMap::new();
        let mut cid_to_gid = Vec::new();
        let mut cid_to_char = Vec::new();

        for line in lines {
            for ch in line.text.chars() {
                if char_to_cid.contains_key(&ch) {
                    continue;
                }
                if let Some(gid) = face.glyph_index(ch) {
                    let cid = (cid_to_gid.len() + 1) as u16;
                    char_to_cid.insert(ch, cid);
                    cid_to_gid.push(gid.0);
                    cid_to_char.push(ch);
                }
            }
        }

        CidMapping {
            char_to_cid,
            cid_to_gid,
            cid_to_char,
        }
    }

    /// Max CID value assigned (0 if no characters mapped).
    fn max_cid(&self) -> u16 {
        self.cid_to_gid.len() as u16
    }
}

/// Context for constructing a Type0 composite font in the PDF.
struct Type0FontContext<'a> {
    font_bytes: &'a [u8],
    postscript_name: &'a str,
    cid_mapping: &'a CidMapping,
    face: &'a ttf_parser::Face<'a>,
}

// ---------------------------------------------------------------------------
// Public API — ASCII
// ---------------------------------------------------------------------------

/// Build a searchable PDF from image bytes (PNG or JPEG) and OCR text lines.
///
/// # Arguments
/// * `image_bytes` – raw image file bytes (JPEG or PNG)
/// * `width_px`    – image width in pixels
/// * `height_px`   – image height in pixels
/// * `dpi`         – scanning/rendering DPI (used for coordinate conversion)
/// * `lines`       – OCR text lines with bounding boxes in pixel coordinates
///
/// # Preconditions
/// * `width_px` and `height_px` **must** match the actual dimensions encoded in
///   `image_bytes`.  A mismatch will not panic, but the resulting PDF layout is
///   undefined (image may appear stretched or cropped).
/// * Only ASCII text is rendered.  Non-ASCII characters in [`TextLine::text`]
///   are silently stripped; the line itself is still emitted if any ASCII
///   characters remain.
///
/// # Image handling
/// * JPEG input is embedded as-is via DCTDecode (no re-encoding).
/// * PNG input is decoded and re-encoded as JPEG before embedding.
///   This avoids FlateDecode/Predictor complexity in the MVP.
///
/// # Returns
/// The PDF file contents as a byte vector.
pub fn build(
    image_bytes: &[u8],
    width_px: u32,
    height_px: u32,
    dpi: u32,
    lines: &[TextLine],
) -> Result<Vec<u8>, Error> {
    let jpeg_bytes = to_jpeg(image_bytes)?;

    let font_spec = FontSpec::default_ascii();
    let encoding = TextEncoding::default_ascii();

    let dpi_f = dpi as f32;
    let scale = 72.0 / dpi_f;
    let page_w_pt = width_px as f32 * scale;
    let page_h_pt = height_px as f32 * scale;

    let mut doc = Document::with_version("1.5");
    let font_id = font_spec.add_to_document(&mut doc);

    let img_id = add_jpeg_xobject(&mut doc, &jpeg_bytes, width_px as i64, height_px as i64, "DeviceRGB", 8);

    let content_ops =
        build_content_ops(page_w_pt, page_h_pt, scale, lines, &font_spec, &encoding, None);
    let content_id = add_content_stream(&mut doc, &content_ops)?;

    assemble_single_page_pdf(
        &mut doc,
        &font_spec.resource_name,
        font_id,
        img_id,
        content_id,
        page_w_pt,
        page_h_pt,
    )
}

/// Build a searchable PDF from a 1-page image-only PDF and OCR text lines.
///
/// Extracts the page geometry and DCTDecode (JPEG) image from `pdf_bytes`,
/// then produces a **new** PDF with the original image plus an invisible
/// text overlay at the given OCR positions.
///
/// # Preconditions (caller must ensure)
///
/// The source PDF must be normalised before calling this function:
///
/// | Condition | Violation error |
/// |---|---|
/// | `Pages.Count == 1` | [`Error::UnsupportedPdfStructure`] |
/// | `Page.Rotate` absent or 0 | [`Error::UnsupportedPdfStructure`] |
/// | No `CropBox` / `TrimBox` / `BleedBox` / `ArtBox` | [`Error::UnsupportedPdfStructure`] |
/// | Image XObject `Filter == DCTDecode` | [`Error::UnsupportedPdfImageFilter`] |
///
/// Only the first `Subtype=Image` XObject on the page is used.
/// ASCII text only (same as [`build`]).
pub fn build_from_image_pdf(
    pdf_bytes: &[u8],
    dpi: u32,
    lines: &[TextLine],
) -> Result<Vec<u8>, Error> {
    let src_doc = Document::load_mem(pdf_bytes)
        .map_err(|e| Error::Pdf(format!("load source PDF: {}", e)))?;

    let ExtractedPdfImage {
        page_w_pt,
        page_h_pt,
        img_width,
        img_height,
        color_space,
        bits_per_component,
        jpeg_bytes,
    } = extract_pdf_page_image(&src_doc)?;

    let font_spec = FontSpec::default_ascii();
    let encoding = TextEncoding::default_ascii();
    let scale = 72.0 / dpi as f32;

    let mut doc = Document::with_version("1.5");
    let font_id = font_spec.add_to_document(&mut doc);

    let img_id = add_jpeg_xobject(&mut doc, &jpeg_bytes, img_width, img_height, &color_space, bits_per_component);

    let content_ops =
        build_content_ops(page_w_pt, page_h_pt, scale, lines, &font_spec, &encoding, None);
    let content_id = add_content_stream(&mut doc, &content_ops)?;

    assemble_single_page_pdf(
        &mut doc,
        &font_spec.resource_name,
        font_id,
        img_id,
        content_id,
        page_w_pt,
        page_h_pt,
    )
}

// ---------------------------------------------------------------------------
// Public API — CJK (with embedded font)
// ---------------------------------------------------------------------------

/// Build a searchable PDF with embedded CJK font support.
///
/// Same as [`build`] but uses a caller-supplied TrueType/OpenType font
/// for the invisible text layer, enabling Japanese and other CJK text
/// to be searchable and copy-pasteable.
///
/// # Arguments
/// * `image_bytes` – raw image file bytes (JPEG or PNG)
/// * `width_px`, `height_px` – image dimensions in pixels
/// * `dpi` – scanning/rendering DPI
/// * `lines` – OCR text lines with bounding boxes in pixel coordinates
/// * `font_bytes` – raw bytes of a TrueType (.ttf) or OpenType (.otf) font file
/// * `font_postscript_name` – PostScript name for the font (e.g. `"NotoSansJP-Regular"`)
///
/// # Font handling
/// The font is embedded in full (no subsetting).  Characters in `lines` that
/// have no glyph in the font are silently skipped.
///
/// # Errors
/// * [`Error::InvalidFont`] – `font_bytes` could not be parsed
/// * [`Error::InvalidImage`] – image format not supported
/// * [`Error::Pdf`] – PDF construction error
pub fn build_with_font(
    image_bytes: &[u8],
    width_px: u32,
    height_px: u32,
    dpi: u32,
    lines: &[TextLine],
    font_bytes: &[u8],
    font_postscript_name: &str,
) -> Result<Vec<u8>, Error> {
    let jpeg_bytes = to_jpeg(image_bytes)?;

    let face = ttf_parser::Face::parse(font_bytes, 0)
        .map_err(|e| Error::InvalidFont(format!("ttf-parser: {}", e)))?;
    let cid_mapping = CidMapping::build(lines, &face);

    let font_spec = FontSpec::for_cjk(font_postscript_name);
    let encoding = TextEncoding::CidEncoded;

    let dpi_f = dpi as f32;
    let scale = 72.0 / dpi_f;
    let page_w_pt = width_px as f32 * scale;
    let page_h_pt = height_px as f32 * scale;

    let mut doc = Document::with_version("1.5");

    let ctx = Type0FontContext {
        font_bytes,
        postscript_name: font_postscript_name,
        cid_mapping: &cid_mapping,
        face: &face,
    };
    let font_id = font_spec.add_to_document_type0(&mut doc, &ctx);

    let img_id = add_jpeg_xobject(&mut doc, &jpeg_bytes, width_px as i64, height_px as i64, "DeviceRGB", 8);

    let content_ops = build_content_ops(
        page_w_pt,
        page_h_pt,
        scale,
        lines,
        &font_spec,
        &encoding,
        Some(&cid_mapping),
    );
    let content_id = add_content_stream(&mut doc, &content_ops)?;

    assemble_single_page_pdf(
        &mut doc,
        &font_spec.resource_name,
        font_id,
        img_id,
        content_id,
        page_w_pt,
        page_h_pt,
    )
}

/// Build a searchable PDF from a 1-page image PDF with embedded CJK font support.
///
/// Same as [`build_from_image_pdf`] but with CJK font embedding.
/// See [`build_with_font`] for font parameter details.
pub fn build_from_image_pdf_with_font(
    pdf_bytes: &[u8],
    dpi: u32,
    lines: &[TextLine],
    font_bytes: &[u8],
    font_postscript_name: &str,
) -> Result<Vec<u8>, Error> {
    let src_doc = Document::load_mem(pdf_bytes)
        .map_err(|e| Error::Pdf(format!("load source PDF: {}", e)))?;

    let ExtractedPdfImage {
        page_w_pt,
        page_h_pt,
        img_width,
        img_height,
        color_space,
        bits_per_component,
        jpeg_bytes,
    } = extract_pdf_page_image(&src_doc)?;

    let face = ttf_parser::Face::parse(font_bytes, 0)
        .map_err(|e| Error::InvalidFont(format!("ttf-parser: {}", e)))?;
    let cid_mapping = CidMapping::build(lines, &face);

    let font_spec = FontSpec::for_cjk(font_postscript_name);
    let encoding = TextEncoding::CidEncoded;
    let scale = 72.0 / dpi as f32;

    let mut doc = Document::with_version("1.5");

    let ctx = Type0FontContext {
        font_bytes,
        postscript_name: font_postscript_name,
        cid_mapping: &cid_mapping,
        face: &face,
    };
    let font_id = font_spec.add_to_document_type0(&mut doc, &ctx);

    let img_id = add_jpeg_xobject(&mut doc, &jpeg_bytes, img_width, img_height, &color_space, bits_per_component);

    let content_ops = build_content_ops(
        page_w_pt,
        page_h_pt,
        scale,
        lines,
        &font_spec,
        &encoding,
        Some(&cid_mapping),
    );
    let content_id = add_content_stream(&mut doc, &content_ops)?;

    assemble_single_page_pdf(
        &mut doc,
        &font_spec.resource_name,
        font_id,
        img_id,
        content_id,
        page_w_pt,
        page_h_pt,
    )
}

// ---------------------------------------------------------------------------
// Internals — shared helpers
// ---------------------------------------------------------------------------

/// Add a JPEG image XObject to the document and return its ObjectId.
fn add_jpeg_xobject(
    doc: &mut Document,
    jpeg_bytes: &[u8],
    width: i64,
    height: i64,
    color_space: &str,
    bits_per_component: i64,
) -> lopdf::ObjectId {
    let img_stream = Stream::new(
        dictionary! {
            "Type"             => "XObject",
            "Subtype"          => "Image",
            "Width"            => width,
            "Height"           => height,
            "ColorSpace"       => Object::Name(color_space.as_bytes().to_vec()),
            "BitsPerComponent" => bits_per_component,
            "Filter"           => "DCTDecode",
        },
        jpeg_bytes.to_vec(),
    );
    doc.add_object(img_stream)
}

/// Encode content operations into a stream and add to the document.
fn add_content_stream(doc: &mut Document, content: &Content) -> Result<lopdf::ObjectId, Error> {
    let content_bytes = content
        .encode()
        .map_err(|e| Error::Pdf(format!("content encode: {}", e)))?;
    let content_stream = Stream::new(dictionary! {}, content_bytes);
    Ok(doc.add_object(content_stream))
}

/// Assemble Page → Pages → Catalog, set trailer, serialize to bytes.
///
/// Shared by all four public `build*` functions.
fn assemble_single_page_pdf(
    doc: &mut Document,
    font_resource_name: &str,
    font_id: lopdf::ObjectId,
    img_id: lopdf::ObjectId,
    content_id: lopdf::ObjectId,
    page_w_pt: f32,
    page_h_pt: f32,
) -> Result<Vec<u8>, Error> {
    let mut font_resource_dict = lopdf::Dictionary::new();
    font_resource_dict.set(font_resource_name, font_id);

    let resources_id = doc.add_object(dictionary! {
        "Font"    => font_resource_dict,
        "XObject" => dictionary! { "Im1" => img_id },
    });

    let page_id = doc.add_object(dictionary! {
        "Type"      => "Page",
        "MediaBox"  => vec![
            Object::Integer(0),
            Object::Integer(0),
            Object::Real(page_w_pt),
            Object::Real(page_h_pt),
        ],
        "Contents"  => content_id,
        "Resources" => resources_id,
    });

    let pages_id = doc.add_object(dictionary! {
        "Type"  => "Pages",
        "Count" => Object::Integer(1),
        "Kids"  => vec![page_id.into()],
    });

    if let Ok(page_dict) = doc.get_object_mut(page_id) {
        if let Object::Dictionary(ref mut dict) = page_dict {
            dict.set("Parent", pages_id);
        }
    }

    let catalog_id = doc.add_object(dictionary! {
        "Type"  => "Catalog",
        "Pages" => pages_id,
    });

    doc.trailer.set("Root", catalog_id);

    let mut buf = Vec::new();
    doc.save_to(&mut Cursor::new(&mut buf))
        .map_err(|e| Error::Pdf(format!("save: {}", e)))?;

    Ok(buf)
}

// ---------------------------------------------------------------------------
// Internals — image conversion
// ---------------------------------------------------------------------------

/// Detect image format from magic bytes and return JPEG data for embedding.
///
/// - JPEG (FF D8): returned as-is (DCTDecode passthrough, no re-encoding).
/// - PNG (89 50 4E 47): decoded via the `image` crate, then re-encoded as
///   JPEG.  This is the MVP approach — it avoids implementing FlateDecode
///   with PNG Predictor filters in the PDF stream, keeping the embedding
///   pipeline uniform (always DCTDecode).
/// - Other: returns `Error::InvalidImage`.
fn to_jpeg(image_bytes: &[u8]) -> Result<Vec<u8>, Error> {
    if image_bytes.len() < 4 {
        return Err(Error::InvalidImage("image data too short".into()));
    }

    // JPEG: starts with FF D8
    if image_bytes[0] == 0xFF && image_bytes[1] == 0xD8 {
        return Ok(image_bytes.to_vec());
    }

    // PNG: starts with 89 50 4E 47
    if image_bytes[0] == 0x89
        && image_bytes[1] == 0x50
        && image_bytes[2] == 0x4E
        && image_bytes[3] == 0x47
    {
        let img = image::load_from_memory(image_bytes)
            .map_err(|e| Error::InvalidImage(format!("PNG decode failed: {}", e)))?;
        let rgb = image::DynamicImage::ImageRgb8(img.to_rgb8());
        let mut buf = Cursor::new(Vec::new());
        rgb.write_to(&mut buf, image::ImageFormat::Jpeg)
            .map_err(|e| Error::InvalidImage(format!("JPEG re-encode failed: {}", e)))?;
        return Ok(buf.into_inner());
    }

    Err(Error::InvalidImage(
        "unsupported format: expected JPEG (FF D8) or PNG (89 50 4E 47)".into(),
    ))
}

// ---------------------------------------------------------------------------
// Internals — text encoding (ASCII path)
// ---------------------------------------------------------------------------

/// Sanitise text to ASCII-safe bytes for a PDF literal string.
/// Non-ASCII bytes are silently removed (the line is kept, only the
/// non-ASCII characters are stripped).  `(`, `)`, and `\` are escaped.
fn to_pdf_latin1(text: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len());
    for b in text.bytes() {
        match b {
            b'(' => { out.push(b'\\'); out.push(b'('); }
            b')' => { out.push(b'\\'); out.push(b')'); }
            b'\\' => { out.push(b'\\'); out.push(b'\\'); }
            0x20..=0x7E => out.push(b),
            _ => {}
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Internals — CID helpers (CJK path)
// ---------------------------------------------------------------------------

/// Build the binary CIDToGIDMap stream content.
///
/// Format: 2 bytes per CID (big-endian u16 GID).
/// CID 0 → GID 0 (.notdef), CID 1..N → actual GIDs.
fn build_cid_to_gid_map_bytes(mapping: &CidMapping) -> Vec<u8> {
    let max_cid = mapping.max_cid();
    let mut bytes = Vec::with_capacity((max_cid as usize + 1) * 2);

    // CID 0 → GID 0 (.notdef)
    bytes.push(0);
    bytes.push(0);

    for &gid in &mapping.cid_to_gid {
        bytes.push((gid >> 8) as u8);
        bytes.push((gid & 0xFF) as u8);
    }

    bytes
}

/// Build the ToUnicode CMap stream content.
///
/// Standard Adobe CMap format with `beginbfchar` entries (max 100 per block).
fn build_to_unicode_cmap(mapping: &CidMapping) -> Vec<u8> {
    let mut cmap = String::new();

    cmap.push_str("/CIDInit /ProcSet findresource begin\n");
    cmap.push_str("12 dict begin\n");
    cmap.push_str("begincmap\n");
    cmap.push_str("/CIDSystemInfo\n");
    cmap.push_str("<< /Registry (Adobe)\n");
    cmap.push_str("/Ordering (UCS)\n");
    cmap.push_str("/Supplement 0\n");
    cmap.push_str(">> def\n");
    cmap.push_str("/CMapName /Adobe-Identity-UCS def\n");
    cmap.push_str("/CMapType 2 def\n");
    cmap.push_str("1 begincodespacerange\n");
    cmap.push_str("<0000> <FFFF>\n");
    cmap.push_str("endcodespacerange\n");

    let chars: Vec<_> = mapping.cid_to_char.iter().enumerate().collect();
    for chunk in chars.chunks(100) {
        cmap.push_str(&format!("{} beginbfchar\n", chunk.len()));
        for &(idx, &ch) in chunk {
            let cid = (idx + 1) as u16;
            let unicode = ch as u32;
            if unicode <= 0xFFFF {
                cmap.push_str(&format!("<{:04X}> <{:04X}>\n", cid, unicode));
            } else {
                // Supplementary plane: UTF-16 surrogate pair
                let hi = ((unicode - 0x10000) >> 10) + 0xD800;
                let lo = ((unicode - 0x10000) & 0x3FF) + 0xDC00;
                cmap.push_str(&format!("<{:04X}> <{:04X}{:04X}>\n", cid, hi, lo));
            }
        }
        cmap.push_str("endbfchar\n");
    }

    cmap.push_str("endcmap\n");
    cmap.push_str("CMapName currentdict /CMap defineresource pop\n");
    cmap.push_str("end\n");
    cmap.push_str("end\n");

    cmap.into_bytes()
}

// ---------------------------------------------------------------------------
// Internals — content stream
// ---------------------------------------------------------------------------

/// Build the PDF content stream operations:
///   1. Draw the image (fills entire page)
///   2. Draw invisible text lines at OCR positions
fn build_content_ops(
    page_w: f32,
    page_h: f32,
    scale: f32,
    lines: &[TextLine],
    font_spec: &FontSpec,
    encoding: &TextEncoding,
    cid_mapping: Option<&CidMapping>,
) -> Content {
    let mut ops: Vec<Operation> = Vec::new();

    // ---- 1. Draw image (full page) -----------------------------------------
    ops.push(Operation::new("q", vec![]));
    ops.push(Operation::new(
        "cm",
        vec![
            page_w.into(),
            0_i32.into(),
            0_i32.into(),
            page_h.into(),
            0_i32.into(),
            0_i32.into(),
        ],
    ));
    ops.push(Operation::new("Do", vec![Object::Name(b"Im1".to_vec())]));
    ops.push(Operation::new("Q", vec![]));

    // ---- 2. Invisible text layer -------------------------------------------
    if lines.is_empty() {
        return Content { operations: ops };
    }

    ops.push(Operation::new("BT", vec![]));

    ops.push(Operation::new(
        "Tf",
        vec![
            Object::Name(font_spec.resource_name.as_bytes().to_vec()),
            1_i32.into(),
        ],
    ));

    // Text rendering mode 3 = invisible (neither fill nor stroke)
    ops.push(Operation::new("Tr", vec![3_i32.into()]));

    let str_format = encoding.string_format();

    for line in lines {
        let text_bytes = encoding.encode_with_mapping(&line.text, cid_mapping);
        if text_bytes.is_empty() {
            continue;
        }

        // Convert OCR bbox (px, top-left) → PDF baseline (pt, bottom-left)
        let x_pt = line.x0 * scale;
        let y_pt = page_h - (line.y1 * scale);
        let line_h_pt = (line.y1 - line.y0) * scale;
        let font_size = (line_h_pt * 0.85).clamp(4.0, 48.0);

        ops.push(Operation::new(
            "Tm",
            vec![
                font_size.into(),
                0_i32.into(),
                0_i32.into(),
                font_size.into(),
                x_pt.into(),
                y_pt.into(),
            ],
        ));

        ops.push(Operation::new(
            "Tj",
            vec![Object::String(text_bytes, str_format.clone())],
        ));
    }

    ops.push(Operation::new("ET", vec![]));

    Content { operations: ops }
}

// ---------------------------------------------------------------------------
// Internals — PDF source extraction
// ---------------------------------------------------------------------------

/// Convert a lopdf `Object` (Integer or Real) to `f32`.
fn obj_as_f32(obj: &Object) -> Option<f32> {
    match obj {
        Object::Integer(i) => Some(*i as f32),
        Object::Real(r) => Some(*r as f32),
        _ => None,
    }
}

/// Extracted image data from a 1-page PDF (internal use only).
struct ExtractedPdfImage {
    page_w_pt: f32,
    page_h_pt: f32,
    img_width: i64,
    img_height: i64,
    color_space: String,
    bits_per_component: i64,
    jpeg_bytes: Vec<u8>,
}

/// Extract page geometry and the first DCTDecode image from a 1-page PDF.
///
/// Traverses Catalog → Pages → Kids\[0\] → Page, reads MediaBox for page
/// dimensions, then finds the first Image XObject with DCTDecode filter.
fn extract_pdf_page_image(doc: &Document) -> Result<ExtractedPdfImage, Error> {
    // ---- Navigate to Page ---------------------------------------------------
    let catalog_ref = match doc.trailer.get(b"Root") {
        Ok(Object::Reference(id)) => *id,
        _ => return Err(Error::Pdf("trailer missing Root reference".into())),
    };
    let catalog_dict = match doc.get_object(catalog_ref) {
        Ok(Object::Dictionary(ref d)) => d,
        _ => return Err(Error::Pdf("Catalog is not a Dictionary".into())),
    };
    let pages_ref = match catalog_dict.get(b"Pages") {
        Ok(Object::Reference(id)) => *id,
        _ => return Err(Error::Pdf("Catalog.Pages missing".into())),
    };
    let pages_dict = match doc.get_object(pages_ref) {
        Ok(Object::Dictionary(ref d)) => d,
        _ => return Err(Error::Pdf("Pages is not a Dictionary".into())),
    };
    // ---- Validate: single page only -----------------------------------------
    if let Ok(count_obj) = pages_dict.get(b"Count") {
        let count = match count_obj {
            Object::Integer(c) => *c,
            _ => 0,
        };
        if count > 1 {
            return Err(Error::UnsupportedPdfStructure(format!(
                "multi-page PDF not supported: Pages.Count = {}",
                count
            )));
        }
    }

    let kids = match pages_dict.get(b"Kids") {
        Ok(Object::Array(ref arr)) => arr,
        _ => return Err(Error::Pdf("Pages.Kids missing or not an Array".into())),
    };
    if kids.is_empty() {
        return Err(Error::Pdf("Pages.Kids is empty".into()));
    }
    let page_ref = match &kids[0] {
        Object::Reference(id) => *id,
        _ => return Err(Error::Pdf("Kids[0] is not a Reference".into())),
    };
    let page_dict = match doc.get_object(page_ref) {
        Ok(Object::Dictionary(ref d)) => d,
        _ => return Err(Error::Pdf("Page is not a Dictionary".into())),
    };

    // ---- Validate: no rotation ----------------------------------------------
    if let Ok(rotate_obj) = page_dict.get(b"Rotate") {
        let rotate = match rotate_obj {
            Object::Integer(r) => *r,
            _ => 0,
        };
        if rotate != 0 {
            return Err(Error::UnsupportedPdfStructure(format!(
                "rotated page not supported: Page.Rotate = {}",
                rotate
            )));
        }
    }

    // ---- Validate: no alternative page boxes --------------------------------
    for box_name in &[&b"CropBox"[..], &b"TrimBox"[..], &b"BleedBox"[..], &b"ArtBox"[..]] {
        if page_dict.get(*box_name).is_ok() {
            return Err(Error::UnsupportedPdfStructure(format!(
                "/{} present; only MediaBox is supported",
                String::from_utf8_lossy(box_name)
            )));
        }
    }

    // ---- MediaBox → page size in points ------------------------------------
    let media_box = match page_dict.get(b"MediaBox") {
        Ok(Object::Array(ref arr)) if arr.len() >= 4 => arr,
        _ => return Err(Error::Pdf("Page.MediaBox missing or invalid".into())),
    };
    let x0 = obj_as_f32(&media_box[0]).unwrap_or(0.0);
    let y0 = obj_as_f32(&media_box[1]).unwrap_or(0.0);
    let x1 = obj_as_f32(&media_box[2])
        .ok_or_else(|| Error::Pdf("MediaBox[2] not a number".into()))?;
    let y1 = obj_as_f32(&media_box[3])
        .ok_or_else(|| Error::Pdf("MediaBox[3] not a number".into()))?;
    let page_w_pt = x1 - x0;
    let page_h_pt = y1 - y0;
    if page_w_pt <= 0.0 || page_h_pt <= 0.0 {
        return Err(Error::Pdf(format!(
            "invalid page size: {}x{} pt",
            page_w_pt, page_h_pt
        )));
    }

    // ---- Resources.XObject → first DCTDecode Image -------------------------
    let resources_obj = page_dict
        .get(b"Resources")
        .map_err(|_| Error::Pdf("Page.Resources missing".into()))?;
    let resources_dict = match resources_obj {
        Object::Dictionary(ref d) => d,
        Object::Reference(id) => match doc.get_object(*id) {
            Ok(Object::Dictionary(ref d)) => d,
            _ => return Err(Error::Pdf("Resources is not a Dictionary".into())),
        },
        _ => return Err(Error::Pdf("Resources is not a Dictionary".into())),
    };
    let xobject_obj = resources_dict
        .get(b"XObject")
        .map_err(|_| Error::Pdf("Resources.XObject missing".into()))?;
    let xobject_dict = match xobject_obj {
        Object::Dictionary(ref d) => d,
        Object::Reference(id) => match doc.get_object(*id) {
            Ok(Object::Dictionary(ref d)) => d,
            _ => return Err(Error::Pdf("XObject is not a Dictionary".into())),
        },
        _ => return Err(Error::Pdf("XObject is not a Dictionary".into())),
    };

    for (_key, val) in xobject_dict.iter() {
        let stream_id = match val {
            Object::Reference(id) => *id,
            _ => continue,
        };
        let stream = match doc.get_object(stream_id) {
            Ok(Object::Stream(ref s)) => s,
            _ => continue,
        };

        match stream.dict.get(b"Subtype") {
            Ok(Object::Name(ref name)) if name == b"Image" => {}
            _ => continue,
        }

        let is_dct = match stream.dict.get(b"Filter") {
            Ok(Object::Name(ref n)) => n == b"DCTDecode",
            Ok(Object::Array(ref arr)) => {
                arr.len() == 1
                    && matches!(&arr[0], Object::Name(ref n) if n == b"DCTDecode")
            }
            _ => false,
        };
        if !is_dct {
            let filter_desc = match stream.dict.get(b"Filter") {
                Ok(Object::Name(ref n)) => String::from_utf8_lossy(n).to_string(),
                _ => "unknown".to_string(),
            };
            return Err(Error::UnsupportedPdfImageFilter(format!(
                "expected DCTDecode, got {}",
                filter_desc
            )));
        }

        let img_width = match stream.dict.get(b"Width") {
            Ok(Object::Integer(w)) => *w,
            _ => return Err(Error::Pdf("Image missing Width".into())),
        };
        let img_height = match stream.dict.get(b"Height") {
            Ok(Object::Integer(h)) => *h,
            _ => return Err(Error::Pdf("Image missing Height".into())),
        };
        let color_space = match stream.dict.get(b"ColorSpace") {
            Ok(Object::Name(ref name)) => String::from_utf8_lossy(name).to_string(),
            _ => "DeviceRGB".to_string(),
        };
        let bits_per_component = match stream.dict.get(b"BitsPerComponent") {
            Ok(Object::Integer(b)) => *b,
            _ => 8,
        };

        return Ok(ExtractedPdfImage {
            page_w_pt,
            page_h_pt,
            img_width,
            img_height,
            color_space,
            bits_per_component,
            jpeg_bytes: stream.content.clone(),
        });
    }

    Err(Error::Pdf("no Image XObject found in page".into()))
}

// ---------------------------------------------------------------------------
// Unit tests
// ---------------------------------------------------------------------------
#[cfg(test)]
mod tests {
    use super::*;

    /// Minimal 1×1 white JPEG (valid SOI/EOI markers)
    fn tiny_jpeg() -> Vec<u8> {
        vec![
            0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10, 0x4A, 0x46, 0x49, 0x46, 0x00, 0x01, 0x01, 0x00,
            0x00, 0x01, 0x00, 0x01, 0x00, 0x00, 0xFF, 0xDB, 0x00, 0x43, 0x00, 0x08, 0x06, 0x06,
            0x07, 0x06, 0x05, 0x08, 0x07, 0x07, 0x07, 0x09, 0x09, 0x08, 0x0A, 0x0C, 0x14, 0x0D,
            0x0C, 0x0B, 0x0B, 0x0C, 0x19, 0x12, 0x13, 0x0F, 0x14, 0x1D, 0x1A, 0x1F, 0x1E, 0x1D,
            0x1A, 0x1C, 0x1C, 0x20, 0x24, 0x2E, 0x27, 0x20, 0x22, 0x2C, 0x23, 0x1C, 0x1C, 0x28,
            0x37, 0x29, 0x2C, 0x30, 0x31, 0x34, 0x34, 0x34, 0x1F, 0x27, 0x39, 0x3D, 0x38, 0x32,
            0x3C, 0x2E, 0x33, 0x34, 0x32, 0xFF, 0xC0, 0x00, 0x0B, 0x08, 0x00, 0x01, 0x00, 0x01,
            0x01, 0x01, 0x11, 0x00, 0xFF, 0xC4, 0x00, 0x1F, 0x00, 0x00, 0x01, 0x05, 0x01, 0x01,
            0x01, 0x01, 0x01, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x02,
            0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x09, 0x0A, 0x0B, 0xFF, 0xC4, 0x00, 0xB5, 0x10,
            0x00, 0x02, 0x01, 0x03, 0x03, 0x02, 0x04, 0x03, 0x05, 0x05, 0x04, 0x04, 0x00, 0x00,
            0x01, 0x7D, 0x01, 0x02, 0x03, 0x00, 0x04, 0x11, 0x05, 0x12, 0x21, 0x31, 0x41, 0x06,
            0x13, 0x51, 0x61, 0x07, 0x22, 0x71, 0x14, 0x32, 0x81, 0x91, 0xA1, 0x08, 0x23, 0x42,
            0xB1, 0xC1, 0x15, 0x52, 0xD1, 0xF0, 0x24, 0x33, 0x62, 0x72, 0x82, 0x09, 0x0A, 0x16,
            0x17, 0x18, 0x19, 0x1A, 0x25, 0x26, 0x27, 0x28, 0x29, 0x2A, 0x34, 0x35, 0x36, 0x37,
            0x38, 0x39, 0x3A, 0x43, 0x44, 0x45, 0x46, 0x47, 0x48, 0x49, 0x4A, 0x53, 0x54, 0x55,
            0x56, 0x57, 0x58, 0x59, 0x5A, 0x63, 0x64, 0x65, 0x66, 0x67, 0x68, 0x69, 0x6A, 0x73,
            0x74, 0x75, 0x76, 0x77, 0x78, 0x79, 0x7A, 0x83, 0x84, 0x85, 0x86, 0x87, 0x88, 0x89,
            0x8A, 0x92, 0x93, 0x94, 0x95, 0x96, 0x97, 0x98, 0x99, 0x9A, 0xA2, 0xA3, 0xA4, 0xA5,
            0xA6, 0xA7, 0xA8, 0xA9, 0xAA, 0xB2, 0xB3, 0xB4, 0xB5, 0xB6, 0xB7, 0xB8, 0xB9, 0xBA,
            0xC2, 0xC3, 0xC4, 0xC5, 0xC6, 0xC7, 0xC8, 0xC9, 0xCA, 0xD2, 0xD3, 0xD4, 0xD5, 0xD6,
            0xD7, 0xD8, 0xD9, 0xDA, 0xE1, 0xE2, 0xE3, 0xE4, 0xE5, 0xE6, 0xE7, 0xE8, 0xE9, 0xEA,
            0xF1, 0xF2, 0xF3, 0xF4, 0xF5, 0xF6, 0xF7, 0xF8, 0xF9, 0xFA, 0xFF, 0xDA, 0x00, 0x08,
            0x01, 0x01, 0x00, 0x00, 0x3F, 0x00, 0x7B, 0x94, 0x11, 0x00, 0x00, 0x00, 0x00, 0x00,
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xFF, 0xD9,
        ]
    }

    /// Helper: load PDF, find the page content stream, decode it, return as String
    fn extract_content_stream_text(pdf_bytes: &[u8]) -> String {
        let doc = Document::load_mem(pdf_bytes).expect("load");
        let pages = doc.get_pages();
        let (_page_num, page_id) = pages.into_iter().next().expect("at least 1 page");
        let page_obj = doc.get_object(page_id).expect("page object");
        if let Object::Dictionary(ref dict) = page_obj {
            if let Ok(Object::Reference(content_ref)) = dict.get(b"Contents") {
                if let Ok(Object::Stream(ref stream)) = doc.get_object(*content_ref) {
                    let bytes = &stream.content;
                    return String::from_utf8_lossy(bytes).to_string();
                }
            }
        }
        panic!("could not extract content stream");
    }

    /// Generate a tiny 2×2 white PNG using the `image` crate
    fn tiny_png() -> Vec<u8> {
        let rgb = image::RgbImage::from_pixel(2, 2, image::Rgb([255u8, 255, 255]));
        let img = image::DynamicImage::ImageRgb8(rgb);
        let mut buf = Cursor::new(Vec::new());
        img.write_to(&mut buf, image::ImageFormat::Png).unwrap();
        buf.into_inner()
    }

    /// Load the test CJK font from tests/fixtures/.
    /// Panics with a helpful message if the fixture is missing.
    fn load_test_font() -> Vec<u8> {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests")
            .join("fixtures")
            .join("test_cjk_font.ttf");
        std::fs::read(&path).unwrap_or_else(|e| {
            panic!(
                "CJK test font not found at {}: {}. \
                 Place a CJK-capable TTF (e.g. Noto Sans JP) there.",
                path.display(),
                e
            )
        })
    }

    // ========================================================================
    // Existing tests (ASCII path)
    // ========================================================================

    #[test]
    fn rejects_unsupported_format() {
        let gif_header = vec![0x47, 0x49, 0x46, 0x38, 0x39, 0x61];
        let result = build(&gif_header, 100, 100, 200, &[]);
        assert!(result.is_err());
        match result.unwrap_err() {
            Error::InvalidImage(_) => {}
            other => panic!("expected InvalidImage, got: {:?}", other),
        }
    }

    #[test]
    fn rejects_too_short_input() {
        let result = build(&[0xFF], 1, 1, 200, &[]);
        assert!(result.is_err());
        match result.unwrap_err() {
            Error::InvalidImage(_) => {}
            other => panic!("expected InvalidImage, got: {:?}", other),
        }
    }

    #[test]
    fn produces_valid_pdf_no_text() {
        let jpeg = tiny_jpeg();
        let pdf = build(&jpeg, 1, 1, 200, &[]).expect("build should succeed");
        assert!(pdf.starts_with(b"%PDF-"), "output must be a PDF");
        let doc = Document::load_mem(&pdf).expect("lopdf should parse our output");
        let catalog = doc.trailer.get(b"Root").expect("Root in trailer");
        assert!(matches!(catalog, Object::Reference(_)));
    }

    #[test]
    fn produces_valid_pdf_with_text() {
        let jpeg = tiny_jpeg();
        let lines = vec![
            TextLine {
                text: "Hello World".into(),
                x0: 10.0,
                y0: 20.0,
                x1: 200.0,
                y1: 40.0,
            },
            TextLine {
                text: "Line 2".into(),
                x0: 10.0,
                y0: 50.0,
                x1: 150.0,
                y1: 70.0,
            },
        ];
        let pdf = build(&jpeg, 1700, 2200, 200, &lines).expect("build should succeed");
        let doc = Document::load_mem(&pdf).expect("lopdf should parse our output");
        let pages = doc.get_pages();
        assert_eq!(pages.len(), 1);

        let content_text = extract_content_stream_text(&pdf);
        assert!(content_text.contains("BT"), "decoded content must have BT");
        assert!(content_text.contains("ET"), "decoded content must have ET");
        assert!(content_text.contains("3 Tr"), "decoded content must have 3 Tr (invisible)");
        assert!(content_text.contains("Tj"), "decoded content must have Tj");
        assert!(content_text.contains("/Im1"), "decoded content must reference Im1");
        assert!(content_text.contains("Do"), "decoded content must have Do");
    }

    #[test]
    fn content_stream_decoded_has_all_operators() {
        let jpeg = tiny_jpeg();
        let lines = vec![TextLine {
            text: "Test".into(),
            x0: 0.0,
            y0: 0.0,
            x1: 100.0,
            y1: 20.0,
        }];

        let pdf = build(&jpeg, 100, 100, 72, &lines).expect("build");
        let content_text = extract_content_stream_text(&pdf);

        assert!(content_text.contains("Do"), "must have Do operator for image");
        assert!(content_text.contains("cm"), "must have cm operator for transform");
        assert!(content_text.contains("BT"), "must have BT (Begin Text)");
        assert!(content_text.contains("ET"), "must have ET (End Text)");
        assert!(content_text.contains("3 Tr"), "must have 3 Tr (invisible text)");
        assert!(content_text.contains("Tm"), "must have Tm (Text Matrix)");
        assert!(content_text.contains("Tj"), "must have Tj (Show Text)");
    }

    #[test]
    fn to_pdf_latin1_escapes_parens() {
        let escaped = to_pdf_latin1("hello (world)");
        let s = String::from_utf8_lossy(&escaped);
        assert_eq!(s, r"hello \(world\)");
    }

    #[test]
    fn to_pdf_latin1_strips_non_ascii() {
        let escaped = to_pdf_latin1("日本語");
        assert!(escaped.is_empty());
    }

    #[test]
    fn to_pdf_latin1_keeps_ascii_around_non_ascii() {
        let escaped = to_pdf_latin1("abc日本語def");
        assert_eq!(&escaped, b"abcdef");
    }

    #[test]
    fn coordinate_conversion_sanity() {
        let dpi: f32 = 200.0;
        let scale = 72.0 / dpi;
        let page_h_pt = 2200.0 * scale;
        let y1_ocr: f32 = 130.0;
        let y_pdf = page_h_pt - y1_ocr * scale;
        assert!(y_pdf > 0.0);
        assert!(y_pdf < page_h_pt);
    }

    #[test]
    fn accepts_png_input() {
        let png = tiny_png();
        let pdf = build(&png, 2, 2, 200, &[]).expect("PNG input should be accepted");
        assert!(pdf.starts_with(b"%PDF-"), "output must be a PDF");
        let doc = Document::load_mem(&pdf).expect("lopdf should parse our output");
        let pages = doc.get_pages();
        assert_eq!(pages.len(), 1);
    }

    #[test]
    fn png_input_with_text_has_correct_operators() {
        let png = tiny_png();
        let lines = vec![TextLine {
            text: "PNG text".into(),
            x0: 0.0,
            y0: 0.0,
            x1: 2.0,
            y1: 1.0,
        }];
        let pdf = build(&png, 2, 2, 200, &lines).expect("PNG with text should succeed");
        let content_text = extract_content_stream_text(&pdf);
        assert!(content_text.contains("BT"), "must have BT");
        assert!(content_text.contains("3 Tr"), "must have 3 Tr (invisible)");
        assert!(content_text.contains("Tj"), "must have Tj");
        assert!(content_text.contains("Do"), "must have Do");
    }

    #[test]
    fn pdf_structure_has_parent_resources_xobject() {
        let jpeg = tiny_jpeg();
        let lines = vec![TextLine {
            text: "Structure test".into(),
            x0: 0.0,
            y0: 0.0,
            x1: 100.0,
            y1: 20.0,
        }];
        let pdf = build(&jpeg, 100, 100, 200, &lines).expect("build");
        let doc = Document::load_mem(&pdf).expect("load");
        let pages = doc.get_pages();
        assert_eq!(pages.len(), 1);
        let (_page_num, page_id) = pages.into_iter().next().unwrap();
        let page_obj = doc.get_object(page_id).expect("page object");
        let page_dict = match page_obj {
            Object::Dictionary(ref d) => d,
            _ => panic!("Page must be a Dictionary"),
        };

        let parent = page_dict.get(b"Parent").expect("Page must have /Parent");
        assert!(matches!(parent, Object::Reference(_)), "/Parent must be a Reference");

        let resources_ref = page_dict.get(b"Resources").expect("Page must have /Resources");
        let resources_id = match resources_ref {
            Object::Reference(id) => *id,
            _ => panic!("/Resources must be a Reference"),
        };
        let resources_obj = doc.get_object(resources_id).expect("Resources object");
        let resources_dict = match resources_obj {
            Object::Dictionary(ref d) => d,
            _ => panic!("Resources must be a Dictionary"),
        };
        let xobject_val = resources_dict.get(b"XObject").expect("Resources must have /XObject");
        let xobject_dict = match xobject_val {
            Object::Dictionary(ref d) => d,
            Object::Reference(id) => match doc.get_object(*id).expect("deref XObject") {
                Object::Dictionary(ref d) => d,
                _ => panic!("XObject must be a Dictionary"),
            },
            _ => panic!("XObject must be a Dictionary or Reference"),
        };
        let im1 = xobject_dict.get(b"Im1").expect("XObject must have /Im1");
        let im1_id = match im1 {
            Object::Reference(id) => *id,
            _ => panic!("/Im1 must be a Reference"),
        };
        let im1_obj = doc.get_object(im1_id).expect("Im1 object");
        match im1_obj {
            Object::Stream(ref stream) => {
                let subtype = stream.dict.get(b"Subtype").expect("Image must have /Subtype");
                match subtype {
                    Object::Name(name) => assert_eq!(name, b"Image"),
                    _ => panic!("/Subtype must be a Name"),
                }
            }
            _ => panic!("Im1 must be a Stream"),
        }
    }

    #[test]
    fn pdf_catalog_traversal_and_font_resource() {
        let jpeg = tiny_jpeg();
        let lines = vec![TextLine {
            text: "Catalog test".into(),
            x0: 0.0,
            y0: 0.0,
            x1: 100.0,
            y1: 20.0,
        }];
        let pdf = build(&jpeg, 200, 200, 200, &lines).expect("build");
        let doc = Document::load_mem(&pdf).expect("load");

        let catalog_ref = match doc.trailer.get(b"Root").expect("Root") {
            Object::Reference(id) => *id,
            _ => panic!("Root must be a Reference"),
        };
        let catalog_dict = match doc.get_object(catalog_ref).expect("Catalog") {
            Object::Dictionary(ref d) => d,
            _ => panic!("Catalog must be a Dictionary"),
        };
        let pages_ref = match catalog_dict.get(b"Pages").expect("Catalog.Pages") {
            Object::Reference(id) => *id,
            _ => panic!("Catalog.Pages must be a Reference"),
        };
        let pages_dict = match doc.get_object(pages_ref).expect("Pages") {
            Object::Dictionary(ref d) => d,
            _ => panic!("Pages must be a Dictionary"),
        };
        let kids = match pages_dict.get(b"Kids").expect("Pages.Kids") {
            Object::Array(ref arr) => arr,
            _ => panic!("Kids must be an Array"),
        };
        assert!(!kids.is_empty(), "Kids must have at least 1 entry");
        let page_ref = match &kids[0] {
            Object::Reference(id) => *id,
            _ => panic!("Kids[0] must be a Reference"),
        };
        let page_dict = match doc.get_object(page_ref).expect("Page") {
            Object::Dictionary(ref d) => d,
            _ => panic!("Page must be a Dictionary"),
        };

        assert!(page_dict.get(b"Parent").is_ok(), "Page must have /Parent");

        let resources_ref = match page_dict.get(b"Resources").expect("Page.Resources") {
            Object::Reference(id) => *id,
            _ => panic!("Resources must be a Reference"),
        };
        let resources_dict = match doc.get_object(resources_ref).expect("Resources") {
            Object::Dictionary(ref d) => d,
            _ => panic!("Resources must be a Dictionary"),
        };
        let font_val = resources_dict.get(b"Font").expect("Resources.Font");
        let font_dict = match font_val {
            Object::Dictionary(ref d) => d,
            Object::Reference(id) => match doc.get_object(*id).expect("deref Font") {
                Object::Dictionary(ref d) => d,
                _ => panic!("Font must be a Dictionary"),
            },
            _ => panic!("Font must be a Dictionary or Reference"),
        };
        assert!(
            font_dict.get(b"F1").is_ok(),
            "Font dict must contain resource name 'F1'"
        );

        let xobject_val = resources_dict.get(b"XObject").expect("Resources.XObject");
        let xobject_dict = match xobject_val {
            Object::Dictionary(ref d) => d,
            Object::Reference(id) => match doc.get_object(*id).expect("deref XObject") {
                Object::Dictionary(ref d) => d,
                _ => panic!("XObject must be a Dictionary"),
            },
            _ => panic!("XObject must be a Dictionary or Reference"),
        };
        let has_image = xobject_dict.iter().any(|(_key, val)| {
            if let Object::Reference(obj_id) = val {
                if let Ok(Object::Stream(ref stream)) = doc.get_object(*obj_id) {
                    if let Ok(Object::Name(ref name)) = stream.dict.get(b"Subtype") {
                        return name == b"Image";
                    }
                }
            }
            false
        });
        assert!(has_image, "XObject must contain at least one Image");
    }

    #[test]
    fn build_from_image_pdf_preserves_structure() {
        let jpeg = tiny_jpeg();
        let source_pdf = build(&jpeg, 100, 100, 200, &[]).expect("build source PDF");
        let lines = vec![TextLine {
            text: "Overlay text".into(),
            x0: 10.0,
            y0: 10.0,
            x1: 90.0,
            y1: 30.0,
        }];
        let output = build_from_image_pdf(&source_pdf, 200, &lines)
            .expect("build_from_image_pdf should succeed");
        let doc = Document::load_mem(&output).expect("load output PDF");

        let catalog_ref = match doc.trailer.get(b"Root").expect("Root") {
            Object::Reference(id) => *id,
            _ => panic!("Root must be a Reference"),
        };
        let catalog_dict = match doc.get_object(catalog_ref).expect("Catalog") {
            Object::Dictionary(ref d) => d,
            _ => panic!("Catalog must be a Dictionary"),
        };
        let pages_ref = match catalog_dict.get(b"Pages").expect("Catalog.Pages") {
            Object::Reference(id) => *id,
            _ => panic!("Pages must be a Reference"),
        };
        let pages_dict = match doc.get_object(pages_ref).expect("Pages") {
            Object::Dictionary(ref d) => d,
            _ => panic!("Pages must be a Dictionary"),
        };
        let count = match pages_dict.get(b"Count").expect("Pages.Count") {
            Object::Integer(c) => *c,
            _ => panic!("Count must be Integer"),
        };
        assert_eq!(count, 1, "Pages.Count must be 1");

        let kids = match pages_dict.get(b"Kids").expect("Pages.Kids") {
            Object::Array(ref arr) => arr,
            _ => panic!("Kids must be Array"),
        };
        let page_ref = match &kids[0] {
            Object::Reference(id) => *id,
            _ => panic!("Kids[0] must be a Reference"),
        };
        let page_dict = match doc.get_object(page_ref).expect("Page") {
            Object::Dictionary(ref d) => d,
            _ => panic!("Page must be a Dictionary"),
        };
        assert!(page_dict.get(b"Parent").is_ok(), "Page must have /Parent");

        let resources_ref = match page_dict.get(b"Resources").expect("Resources") {
            Object::Reference(id) => *id,
            _ => panic!("Resources must be a Reference"),
        };
        let resources_dict = match doc.get_object(resources_ref).expect("Resources") {
            Object::Dictionary(ref d) => d,
            _ => panic!("Resources must be a Dictionary"),
        };
        let font_val = resources_dict.get(b"Font").expect("Resources.Font");
        let font_dict = match font_val {
            Object::Dictionary(ref d) => d,
            Object::Reference(id) => match doc.get_object(*id).expect("deref Font") {
                Object::Dictionary(ref d) => d,
                _ => panic!("Font must be Dict"),
            },
            _ => panic!("Font must be Dict or Ref"),
        };
        assert!(font_dict.get(b"F1").is_ok(), "Font must have F1");

        let xobject_val = resources_dict.get(b"XObject").expect("Resources.XObject");
        let xobject_dict = match xobject_val {
            Object::Dictionary(ref d) => d,
            Object::Reference(id) => match doc.get_object(*id).expect("deref XObject") {
                Object::Dictionary(ref d) => d,
                _ => panic!("XObject must be Dict"),
            },
            _ => panic!("XObject must be Dict or Ref"),
        };
        let has_image = xobject_dict.iter().any(|(_key, val)| {
            if let Object::Reference(obj_id) = val {
                if let Ok(Object::Stream(ref stream)) = doc.get_object(*obj_id) {
                    if let Ok(Object::Name(ref name)) = stream.dict.get(b"Subtype") {
                        return name == b"Image";
                    }
                }
            }
            false
        });
        assert!(has_image, "XObject must contain at least one Image");
    }

    #[test]
    fn rejects_rotated_pdf() {
        let jpeg = tiny_jpeg();
        let source_pdf = build(&jpeg, 100, 100, 200, &[]).expect("build source");
        let mut doc = Document::load_mem(&source_pdf).expect("load");
        let pages = doc.get_pages();
        let (_num, page_id) = pages.into_iter().next().expect("page");
        if let Ok(obj) = doc.get_object_mut(page_id) {
            if let Object::Dictionary(ref mut dict) = obj {
                dict.set("Rotate", Object::Integer(90));
            }
        }
        let mut buf = Vec::new();
        doc.save_to(&mut Cursor::new(&mut buf)).expect("save modified PDF");

        let result = build_from_image_pdf(&buf, 200, &[]);
        assert!(result.is_err(), "rotated PDF should be rejected");
        match result.unwrap_err() {
            Error::UnsupportedPdfStructure(msg) => {
                assert!(msg.contains("Rotate"), "error should mention Rotate: {}", msg);
            }
            other => panic!("expected UnsupportedPdfStructure, got: {:?}", other),
        }
    }

    #[test]
    fn rejects_non_dct_image_filter() {
        let jpeg = tiny_jpeg();
        let source_pdf = build(&jpeg, 100, 100, 200, &[]).expect("build source");
        let mut doc = Document::load_mem(&source_pdf).expect("load");
        let image_stream_id = doc
            .objects
            .iter()
            .find_map(|(id, obj)| {
                if let Object::Stream(ref s) = obj {
                    if let Ok(Object::Name(ref name)) = s.dict.get(b"Subtype") {
                        if name == b"Image" {
                            return Some(*id);
                        }
                    }
                }
                None
            })
            .expect("must find Image XObject");

        if let Some(Object::Stream(ref mut s)) = doc.objects.get_mut(&image_stream_id) {
            s.dict.set("Filter", Object::Name(b"FlateDecode".to_vec()));
        }

        let mut buf = Vec::new();
        doc.save_to(&mut Cursor::new(&mut buf)).expect("save modified PDF");

        let result = build_from_image_pdf(&buf, 200, &[]);
        assert!(result.is_err(), "non-DCTDecode image should be rejected");
        match result.unwrap_err() {
            Error::UnsupportedPdfImageFilter(msg) => {
                assert!(
                    msg.contains("FlateDecode"),
                    "error should mention FlateDecode: {}",
                    msg
                );
            }
            other => panic!("expected UnsupportedPdfImageFilter, got: {:?}", other),
        }
    }

    #[test]
    fn zero_overlay_produces_no_text_operators() {
        let jpeg = tiny_jpeg();
        let pdf = build(&jpeg, 100, 100, 200, &[]).expect("build with no lines");
        let content = extract_content_stream_text(&pdf);
        assert!(content.contains("Do"), "image must still be drawn");
        assert!(!content.contains("BT"), "no BT when zero lines");
        assert!(!content.contains("Tj"), "no Tj when zero lines");
    }

    // ========================================================================
    // New tests — CJK path
    // ========================================================================

    #[test]
    fn empty_font_bytes_returns_invalid_font() {
        let jpeg = tiny_jpeg();
        let lines = vec![TextLine {
            text: "test".into(),
            x0: 0.0,
            y0: 0.0,
            x1: 100.0,
            y1: 20.0,
        }];
        let result = build_with_font(&jpeg, 100, 100, 200, &lines, &[], "Empty");
        assert!(result.is_err());
        match result.unwrap_err() {
            Error::InvalidFont(_) => {}
            other => panic!("expected InvalidFont, got: {:?}", other),
        }
    }

    #[test]
    fn to_unicode_cmap_format() {
        // Build a small mapping manually and verify the CMap string
        let mut mapping = CidMapping {
            char_to_cid: HashMap::new(),
            cid_to_gid: vec![36, 37],
            cid_to_char: vec!['A', 'B'],
        };
        mapping.char_to_cid.insert('A', 1);
        mapping.char_to_cid.insert('B', 2);

        let cmap = build_to_unicode_cmap(&mapping);
        let cmap_str = String::from_utf8(cmap).unwrap();

        assert!(cmap_str.contains("beginbfchar"), "must have beginbfchar");
        assert!(cmap_str.contains("<0001> <0041>"), "CID 1 -> U+0041 (A)");
        assert!(cmap_str.contains("<0002> <0042>"), "CID 2 -> U+0042 (B)");
        assert!(cmap_str.contains("endbfchar"), "must have endbfchar");
        assert!(cmap_str.contains("endcmap"), "must have endcmap");
    }

    #[test]
    fn cid_to_gid_map_binary_format() {
        let mapping = CidMapping {
            char_to_cid: HashMap::new(),
            cid_to_gid: vec![0x1538, 0x0C8A],
            cid_to_char: vec!['請', '求'],
        };

        let bytes = build_cid_to_gid_map_bytes(&mapping);

        // CID 0 → GID 0
        assert_eq!(bytes[0], 0x00);
        assert_eq!(bytes[1], 0x00);
        // CID 1 → GID 0x1538
        assert_eq!(bytes[2], 0x15);
        assert_eq!(bytes[3], 0x38);
        // CID 2 → GID 0x0C8A
        assert_eq!(bytes[4], 0x0C);
        assert_eq!(bytes[5], 0x8A);

        assert_eq!(bytes.len(), 6);
    }

    #[test]
    fn cjk_text_produces_valid_pdf() {
        let font_bytes = load_test_font();
        let jpeg = tiny_jpeg();
        let lines = vec![TextLine {
            text: "請求書ABC".into(),
            x0: 10.0,
            y0: 20.0,
            x1: 200.0,
            y1: 40.0,
        }];

        let pdf = build_with_font(&jpeg, 200, 200, 200, &lines, &font_bytes, "TestCJKFont")
            .expect("build_with_font should succeed");

        assert!(pdf.starts_with(b"%PDF-"));

        let doc = Document::load_mem(&pdf).expect("lopdf should parse output");
        let pages = doc.get_pages();
        assert_eq!(pages.len(), 1);

        let content = extract_content_stream_text(&pdf);
        assert!(content.contains("BT"));
        assert!(content.contains("3 Tr"));
        assert!(content.contains("Tj"));
    }

    #[test]
    fn mixed_ascii_cjk_text() {
        let font_bytes = load_test_font();
        let jpeg = tiny_jpeg();
        let lines = vec![TextLine {
            text: "Invoice 請求書 #123".into(),
            x0: 10.0,
            y0: 20.0,
            x1: 300.0,
            y1: 40.0,
        }];

        let pdf = build_with_font(&jpeg, 300, 200, 200, &lines, &font_bytes, "TestCJKFont")
            .expect("mixed text should succeed");

        assert!(pdf.starts_with(b"%PDF-"));
        let doc = Document::load_mem(&pdf).expect("parse");
        assert_eq!(doc.get_pages().len(), 1);
    }

    #[test]
    fn cid_mapping_assigns_sequential_cids() {
        let font_bytes = load_test_font();
        let face = ttf_parser::Face::parse(&font_bytes, 0).unwrap();

        let lines = vec![
            TextLine { text: "AB".into(), x0: 0.0, y0: 0.0, x1: 10.0, y1: 10.0 },
            TextLine { text: "BA".into(), x0: 0.0, y0: 0.0, x1: 10.0, y1: 10.0 },
        ];

        let mapping = CidMapping::build(&lines, &face);

        // Only 2 unique chars: A and B
        assert_eq!(mapping.max_cid(), 2);
        assert_eq!(mapping.char_to_cid[&'A'], 1);
        assert_eq!(mapping.char_to_cid[&'B'], 2);
    }

    #[test]
    fn missing_glyph_chars_skipped() {
        let font_bytes = load_test_font();
        let jpeg = tiny_jpeg();
        // Use a rare emoji that likely has no glyph in a CJK font
        let lines = vec![TextLine {
            text: "A\u{1F600}B".into(),
            x0: 0.0,
            y0: 0.0,
            x1: 100.0,
            y1: 20.0,
        }];

        let pdf = build_with_font(&jpeg, 100, 100, 200, &lines, &font_bytes, "TestCJKFont")
            .expect("should succeed, skipping missing glyphs");

        assert!(pdf.starts_with(b"%PDF-"));
    }

    #[test]
    fn build_from_image_pdf_with_font_roundtrip() {
        let font_bytes = load_test_font();
        let jpeg = tiny_jpeg();

        // Create source image-only PDF
        let source_pdf = build(&jpeg, 100, 100, 200, &[]).expect("source");

        // Add CJK overlay
        let lines = vec![TextLine {
            text: "AB".into(),
            x0: 10.0,
            y0: 10.0,
            x1: 90.0,
            y1: 30.0,
        }];
        let output =
            build_from_image_pdf_with_font(&source_pdf, 200, &lines, &font_bytes, "TestCJK")
                .expect("with_font should succeed");

        let doc = Document::load_mem(&output).expect("parse");
        assert_eq!(doc.get_pages().len(), 1);
    }
}
