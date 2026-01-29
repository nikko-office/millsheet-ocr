//! BBox 推論クライアント
//!
//! 仕様: spec/40_bbox_filler_api.md
//!
//! 推論エンジン（Gemini Vision等）への接続を抽象化する。

use crate::ocr_schema::{BBox, BBoxFillRequest, BBoxFillResponse, BBoxHint, ElementId, FillError, FillErrorReason};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use std::time::Duration;

// ============================================================================
// BBoxFiller Trait
// ============================================================================

/// BBox 推論エンジンの抽象インターフェース
#[async_trait]
pub trait BBoxFiller: Send + Sync {
    /// エンジン名を返す
    fn engine_name(&self) -> &str;

    /// ページ単位で bbox を推論
    ///
    /// # Arguments
    /// - `request`: 推論リクエスト（ページ画像＋対象要素リスト）
    ///
    /// # Returns
    /// - `BBoxFillResponse`: 推論結果
    async fn fill(&self, request: BBoxFillRequest) -> Result<BBoxFillResponse, FillClientError>;
}

/// 推論クライアントエラー
#[derive(Debug)]
pub enum FillClientError {
    /// API 接続エラー
    ConnectionError(String),
    /// レート制限
    RateLimited { retry_after_secs: Option<u64> },
    /// リクエストが大きすぎる
    RequestTooLarge { max_targets: usize },
    /// 不正なレスポンス
    InvalidResponse(String),
    /// その他
    Other(String),
}

impl std::fmt::Display for FillClientError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FillClientError::ConnectionError(msg) => write!(f, "Connection error: {}", msg),
            FillClientError::RateLimited { retry_after_secs } => {
                if let Some(secs) = retry_after_secs {
                    write!(f, "Rate limited, retry after {} seconds", secs)
                } else {
                    write!(f, "Rate limited")
                }
            }
            FillClientError::RequestTooLarge { max_targets } => {
                write!(f, "Request too large, max {} targets", max_targets)
            }
            FillClientError::InvalidResponse(msg) => write!(f, "Invalid response: {}", msg),
            FillClientError::Other(msg) => write!(f, "{}", msg),
        }
    }
}

impl std::error::Error for FillClientError {}

// ============================================================================
// Mock Implementation (for testing)
// ============================================================================

/// テスト用モッククライアント
#[cfg(test)]
pub struct MockBBoxFiller {
    pub responses: std::collections::HashMap<String, crate::ocr_schema::BBoxHint>,
    pub should_fail: bool,
    /// 呼び出し回数カウンター
    pub call_count: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    /// 失敗させる呼び出し番号（1-indexed）: 部分失敗テスト用
    pub fail_on_calls: Vec<usize>,
}

#[cfg(test)]
impl MockBBoxFiller {
    pub fn new() -> Self {
        Self {
            responses: std::collections::HashMap::new(),
            should_fail: false,
            call_count: std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0)),
            fail_on_calls: Vec::new(),
        }
    }

    /// 特定の ID に対するレスポンスを設定
    pub fn add_response(&mut self, id: &str, hint: crate::ocr_schema::BBoxHint) {
        self.responses.insert(id.to_string(), hint);
    }

    /// 呼び出し回数を取得
    pub fn get_call_count(&self) -> usize {
        self.call_count.load(std::sync::atomic::Ordering::SeqCst)
    }
}

#[cfg(test)]
#[async_trait]
impl BBoxFiller for MockBBoxFiller {
    fn engine_name(&self) -> &str {
        "mock"
    }

    async fn fill(&self, request: BBoxFillRequest) -> Result<BBoxFillResponse, FillClientError> {
        // 呼び出し回数をインクリメント（1-indexed）
        let call_num = self.call_count.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;

        // 全体失敗フラグ
        if self.should_fail {
            return Err(FillClientError::ConnectionError("Mock failure".to_string()));
        }

        // 特定呼び出し番号での失敗
        if self.fail_on_calls.contains(&call_num) {
            return Err(FillClientError::ConnectionError(format!(
                "Mock failure on call #{}",
                call_num
            )));
        }

        let mut hints = Vec::new();
        let mut errors = Vec::new();

        for target in &request.targets {
            let id_str = target.id.as_str();
            if let Some(hint) = self.responses.get(id_str) {
                hints.push(hint.clone());
            } else {
                errors.push(crate::ocr_schema::FillError {
                    id: target.id.clone(),
                    reason: crate::ocr_schema::FillErrorReason::NotFound,
                });
            }
        }

        Ok(BBoxFillResponse {
            doc_id: request.doc_id,
            page_index: request.page_index,
            hints,
            errors,
        })
    }
}

// ============================================================================
// Gemini Vision Implementation
// ============================================================================

/// リトライ設定
const MAX_RETRIES: u32 = 3;
const INITIAL_BACKOFF_MS: u64 = 1000;

/// Gemini Vision を使った推論クライアント
pub struct GeminiBBoxFiller {
    api_key: String,
    model: String,
    max_targets_per_request: usize,
    client: reqwest::Client,
    /// テスト用: API エンドポイントを上書き
    #[cfg(test)]
    pub base_url: Option<String>,
}

impl GeminiBBoxFiller {
    /// 環境変数 GEMINI_API_KEY から API キーを取得して作成
    pub fn from_env() -> Result<Self, FillClientError> {
        let api_key = std::env::var("GEMINI_API_KEY").map_err(|_| {
            FillClientError::Other("GEMINI_API_KEY environment variable not set".to_string())
        })?;
        Ok(Self::new(api_key))
    }

    pub fn new(api_key: String) -> Self {
        Self {
            api_key,
            model: "gemini-2.0-flash".to_string(),
            max_targets_per_request: 50,
            client: reqwest::Client::new(),
            #[cfg(test)]
            base_url: None,
        }
    }

    pub fn with_model(mut self, model: &str) -> Self {
        self.model = model.to_string();
        self
    }

    pub fn with_max_targets(mut self, max: usize) -> Self {
        self.max_targets_per_request = max;
        self
    }

    #[cfg(test)]
    pub fn with_base_url(mut self, url: &str) -> Self {
        self.base_url = Some(url.to_string());
        self
    }

    fn api_url(&self) -> String {
        #[cfg(test)]
        if let Some(ref base) = self.base_url {
            return format!("{}/v1beta/models/{}:generateContent", base, self.model);
        }

        format!(
            "https://generativelanguage.googleapis.com/v1beta/models/{}:generateContent",
            self.model
        )
    }

    /// リトライ可能なエラーかどうか
    fn is_retryable(status: reqwest::StatusCode) -> bool {
        status == reqwest::StatusCode::TOO_MANY_REQUESTS || status.is_server_error()
    }

    /// 指数バックオフで待機
    async fn backoff(attempt: u32) {
        let delay_ms = INITIAL_BACKOFF_MS * (1 << attempt);
        tokio::time::sleep(Duration::from_millis(delay_ms)).await;
    }

    /// Gemini API リクエストボディを構築
    fn build_request_body(&self, request: &BBoxFillRequest) -> GeminiRequest {
        let prompt = build_prompt(request);
        let image_base64 = request.page_image_base64.as_ref().unwrap();

        GeminiRequest {
            contents: vec![GeminiContent {
                parts: vec![
                    GeminiPart::Text { text: prompt },
                    GeminiPart::InlineData {
                        inline_data: GeminiInlineData {
                            mime_type: "image/png".to_string(),
                            data: image_base64.clone(),
                        },
                    },
                ],
            }],
            generation_config: GeminiGenerationConfig {
                response_mime_type: "application/json".to_string(),
                temperature: 0.1,
            },
        }
    }

    /// Gemini レスポンスをパース
    fn parse_response(
        &self,
        request: &BBoxFillRequest,
        gemini_response: GeminiResponse,
    ) -> Result<BBoxFillResponse, FillClientError> {
        // candidates[0].content.parts[0].text から JSON を取得
        let text = gemini_response
            .candidates
            .first()
            .and_then(|c| c.content.parts.first())
            .and_then(|p| match p {
                GeminiPart::Text { text } => Some(text.as_str()),
                _ => None,
            })
            .ok_or_else(|| {
                FillClientError::InvalidResponse("No text in Gemini response".to_string())
            })?;

        // LLM が返した JSON をパース
        let llm_response: LlmBBoxResponse = serde_json::from_str(text).map_err(|e| {
            FillClientError::InvalidResponse(format!("Failed to parse LLM JSON: {}", e))
        })?;

        // BBoxFillResponse に変換
        let hints = llm_response
            .hints
            .into_iter()
            .filter_map(|h| {
                // id から ElementId を復元
                let element_id = request
                    .targets
                    .iter()
                    .find(|t| t.id.as_str() == h.id)
                    .map(|t| t.id.clone())?;

                Some(BBoxHint {
                    id: element_id,
                    bbox: BBox::new_unchecked(h.bbox.x0, h.bbox.y0, h.bbox.x1, h.bbox.y1),
                    confidence: h.confidence,
                    evidence: None,
                })
            })
            .collect();

        let errors = llm_response
            .errors
            .into_iter()
            .filter_map(|e| {
                // id から ElementId を復元
                let element_id = request
                    .targets
                    .iter()
                    .find(|t| t.id.as_str() == e.id)
                    .map(|t| t.id.clone())
                    .or_else(|| ElementId::parse(&e.id).ok())?;

                Some(FillError {
                    id: element_id,
                    reason: match e.reason.as_str() {
                        "not_found" => FillErrorReason::NotFound,
                        "ambiguous" => FillErrorReason::Ambiguous,
                        "low_quality" => FillErrorReason::LowQuality,
                        _ => FillErrorReason::NotFound,
                    },
                })
            })
            .collect();

        Ok(BBoxFillResponse {
            doc_id: request.doc_id.clone(),
            page_index: request.page_index,
            hints,
            errors,
        })
    }
}

#[async_trait]
impl BBoxFiller for GeminiBBoxFiller {
    fn engine_name(&self) -> &str {
        &self.model
    }

    async fn fill(&self, request: BBoxFillRequest) -> Result<BBoxFillResponse, FillClientError> {
        // targets 数チェック
        if request.targets.len() > self.max_targets_per_request {
            return Err(FillClientError::RequestTooLarge {
                max_targets: self.max_targets_per_request,
            });
        }

        // 画像チェック
        if request.page_image_base64.is_none() {
            return Err(FillClientError::Other(
                "page_image_base64 is required".to_string(),
            ));
        }

        let url = format!("{}?key={}", self.api_url(), self.api_key);
        let body = self.build_request_body(&request);

        // リトライループ
        let mut last_error = None;
        for attempt in 0..MAX_RETRIES {
            if attempt > 0 {
                Self::backoff(attempt - 1).await;
            }

            let response = self
                .client
                .post(&url)
                .json(&body)
                .send()
                .await
                .map_err(|e| FillClientError::ConnectionError(e.to_string()))?;

            let status = response.status();

            if status.is_success() {
                let gemini_response: GeminiResponse = response.json().await.map_err(|e| {
                    FillClientError::InvalidResponse(format!("Failed to parse response: {}", e))
                })?;

                return self.parse_response(&request, gemini_response);
            }

            // リトライ可能かチェック
            if Self::is_retryable(status) {
                let retry_after = response
                    .headers()
                    .get("retry-after")
                    .and_then(|v| v.to_str().ok())
                    .and_then(|s| s.parse::<u64>().ok());

                last_error = Some(FillClientError::RateLimited {
                    retry_after_secs: retry_after,
                });
                continue;
            }

            // リトライ不可能なエラー
            let error_text = response.text().await.unwrap_or_default();
            return Err(FillClientError::Other(format!(
                "API error {}: {}",
                status, error_text
            )));
        }

        // リトライ上限到達
        Err(last_error.unwrap_or_else(|| {
            FillClientError::Other("Max retries exceeded".to_string())
        }))
    }
}

// ============================================================================
// Gemini API Types
// ============================================================================

#[derive(Debug, Serialize)]
struct GeminiRequest {
    contents: Vec<GeminiContent>,
    generation_config: GeminiGenerationConfig,
}

#[derive(Debug, Serialize)]
struct GeminiContent {
    parts: Vec<GeminiPart>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(untagged)]
enum GeminiPart {
    Text {
        text: String,
    },
    InlineData {
        #[serde(rename = "inlineData")]
        inline_data: GeminiInlineData,
    },
}

#[derive(Debug, Serialize, Deserialize)]
struct GeminiInlineData {
    #[serde(rename = "mimeType")]
    mime_type: String,
    data: String,
}

#[derive(Debug, Serialize)]
struct GeminiGenerationConfig {
    #[serde(rename = "responseMimeType")]
    response_mime_type: String,
    temperature: f32,
}

#[derive(Debug, Deserialize)]
struct GeminiResponse {
    candidates: Vec<GeminiCandidate>,
}

#[derive(Debug, Deserialize)]
struct GeminiCandidate {
    content: GeminiCandidateContent,
}

#[derive(Debug, Deserialize)]
struct GeminiCandidateContent {
    parts: Vec<GeminiPart>,
}

// ============================================================================
// LLM Response Types (from JSON output)
// ============================================================================

#[derive(Debug, Deserialize)]
struct LlmBBoxResponse {
    #[serde(default)]
    hints: Vec<LlmBBoxHint>,
    #[serde(default)]
    errors: Vec<LlmFillError>,
}

#[derive(Debug, Deserialize)]
struct LlmBBoxHint {
    id: String,
    bbox: LlmBBox,
    confidence: f32,
}

#[derive(Debug, Deserialize)]
struct LlmBBox {
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
}

#[derive(Debug, Deserialize)]
struct LlmFillError {
    id: String,
    reason: String,
}

// ============================================================================
// Prompt Template
// ============================================================================

/// 推論用プロンプトを生成
pub fn build_prompt(request: &BBoxFillRequest) -> String {
    let targets_json: Vec<serde_json::Value> = request
        .targets
        .iter()
        .map(|t| {
            serde_json::json!({
                "id": t.id.as_str(),
                "kind": format!("{:?}", t.kind).to_lowercase(),
                "text": t.text,
            })
        })
        .collect();

    format!(
        r#"あなたは画像内のテキスト位置を特定する座標推定器です。

入力:
- ページ画像（PNG）
- 探索対象テキストのリスト

タスク:
各 target.text が画像内のどこに書かれているかを探し、
bbox を {{"x0": number, "y0": number, "x1": number, "y1": number}} 形式で返してください。

座標系:
- 原点: 左上
- 単位: ピクセル
- 画像サイズ: {}x{} px
- x0 < x1, y0 < y1 であること

ルール:
- 見つからない場合は hints に含めず、errors に追加
- 複数候補がある場合は最も confidence が高いものを1つだけ返す
- 推測で位置を返すのは禁止
- confidence を必ず付与（0.0-1.0）

対象テキスト:
{}

出力: 以下の JSON 形式のみを返してください
{{
  "hints": [
    {{"id": "...", "bbox": {{"x0": ..., "y0": ..., "x1": ..., "y1": ...}}, "confidence": ...}}
  ],
  "errors": [
    {{"id": "...", "reason": "not_found"}}
  ]
}}"#,
        request.page_width_px,
        request.page_height_px,
        serde_json::to_string_pretty(&targets_json).unwrap_or_default()
    )
}

// ============================================================================
// Tests
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ocr_schema::*;

    #[test]
    fn test_build_prompt() {
        let request = BBoxFillRequest {
            doc_id: "test".to_string(),
            page_index: 0,
            page_width_px: 1654,
            page_height_px: 2339,
            page_image_base64: None,
            targets: vec![BBoxTarget {
                id: ElementId::Token(TokenId("tok_test".to_string())),
                kind: ElementKind::Token,
                text: "φ12".to_string(),
                hint_region: None,
            }],
        };

        let prompt = build_prompt(&request);
        assert!(prompt.contains("1654x2339"));
        assert!(prompt.contains("φ12"));
        assert!(prompt.contains("tok_test"));
    }

    #[tokio::test]
    async fn test_mock_filler() {
        let mut filler = MockBBoxFiller::new();

        let token_id = TokenId("tok_test".to_string());
        filler.add_response(
            "tok_test",
            BBoxHint {
                id: ElementId::Token(token_id.clone()),
                bbox: BBox::new_unchecked(10.0, 20.0, 100.0, 40.0),
                confidence: 0.9,
                evidence: None,
            },
        );

        let request = BBoxFillRequest {
            doc_id: "test".to_string(),
            page_index: 0,
            page_width_px: 1654,
            page_height_px: 2339,
            page_image_base64: Some("base64...".to_string()),
            targets: vec![BBoxTarget {
                id: ElementId::Token(token_id),
                kind: ElementKind::Token,
                text: "test".to_string(),
                hint_region: None,
            }],
        };

        let response = filler.fill(request).await.unwrap();
        assert_eq!(response.hints.len(), 1);
        assert!(response.errors.is_empty());
    }

    #[tokio::test]
    async fn test_mock_filler_not_found() {
        let filler = MockBBoxFiller::new(); // no responses configured

        let request = BBoxFillRequest {
            doc_id: "test".to_string(),
            page_index: 0,
            page_width_px: 1654,
            page_height_px: 2339,
            page_image_base64: Some("base64...".to_string()),
            targets: vec![BBoxTarget {
                id: ElementId::Token(TokenId("tok_unknown".to_string())),
                kind: ElementKind::Token,
                text: "unknown".to_string(),
                hint_region: None,
            }],
        };

        let response = filler.fill(request).await.unwrap();
        assert!(response.hints.is_empty());
        assert_eq!(response.errors.len(), 1);
        assert_eq!(response.errors[0].reason, FillErrorReason::NotFound);
    }

    // ========================================================================
    // GeminiBBoxFiller Tests (with wiremock)
    // ========================================================================

    use wiremock::matchers::{method, path_regex};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    fn create_test_request() -> BBoxFillRequest {
        BBoxFillRequest {
            doc_id: "test_doc".to_string(),
            page_index: 0,
            page_width_px: 1654,
            page_height_px: 2339,
            page_image_base64: Some("dGVzdA==".to_string()), // "test" in base64
            targets: vec![BBoxTarget {
                id: ElementId::Token(TokenId("tok_1".to_string())),
                kind: ElementKind::Token,
                text: "φ12".to_string(),
                hint_region: None,
            }],
        }
    }

    fn create_success_response() -> serde_json::Value {
        serde_json::json!({
            "candidates": [{
                "content": {
                    "parts": [{
                        "text": r#"{"hints":[{"id":"tok_1","bbox":{"x0":100,"y0":200,"x1":150,"y1":220},"confidence":0.95}],"errors":[]}"#
                    }]
                }
            }]
        })
    }

    #[tokio::test]
    async fn test_gemini_filler_success() {
        let mock_server = MockServer::start().await;

        Mock::given(method("POST"))
            .and(path_regex(r".*/v1beta/models/.*:generateContent"))
            .respond_with(ResponseTemplate::new(200).set_body_json(create_success_response()))
            .expect(1)
            .mount(&mock_server)
            .await;

        let filler = GeminiBBoxFiller::new("test_key".to_string())
            .with_base_url(&mock_server.uri());

        let request = create_test_request();
        let response = filler.fill(request).await.unwrap();

        assert_eq!(response.hints.len(), 1);
        assert_eq!(response.hints[0].bbox.x0, 100.0);
        assert_eq!(response.hints[0].confidence, 0.95);
        assert!(response.errors.is_empty());
    }

    #[test]
    fn test_is_retryable() {
        // 429 (Too Many Requests) はリトライ可能
        assert!(GeminiBBoxFiller::is_retryable(reqwest::StatusCode::TOO_MANY_REQUESTS));

        // 5xx はリトライ可能
        assert!(GeminiBBoxFiller::is_retryable(reqwest::StatusCode::INTERNAL_SERVER_ERROR));
        assert!(GeminiBBoxFiller::is_retryable(reqwest::StatusCode::BAD_GATEWAY));
        assert!(GeminiBBoxFiller::is_retryable(reqwest::StatusCode::SERVICE_UNAVAILABLE));

        // 4xx (429以外) はリトライ不可
        assert!(!GeminiBBoxFiller::is_retryable(reqwest::StatusCode::BAD_REQUEST));
        assert!(!GeminiBBoxFiller::is_retryable(reqwest::StatusCode::UNAUTHORIZED));
        assert!(!GeminiBBoxFiller::is_retryable(reqwest::StatusCode::FORBIDDEN));
        assert!(!GeminiBBoxFiller::is_retryable(reqwest::StatusCode::NOT_FOUND));

        // 2xx はリトライ不可
        assert!(!GeminiBBoxFiller::is_retryable(reqwest::StatusCode::OK));
    }

    #[tokio::test]
    async fn test_gemini_filler_4xx_immediate_failure() {
        let mock_server = MockServer::start().await;

        // 400 Bad Request は即失敗（リトライしない）
        Mock::given(method("POST"))
            .and(path_regex(r".*/v1beta/models/.*:generateContent"))
            .respond_with(ResponseTemplate::new(400).set_body_string("bad request"))
            .expect(1)
            .mount(&mock_server)
            .await;

        let filler = GeminiBBoxFiller::new("test_key".to_string())
            .with_base_url(&mock_server.uri());

        let request = create_test_request();
        let result = filler.fill(request).await;

        assert!(result.is_err());
        let err = result.unwrap_err();
        assert!(matches!(err, FillClientError::Other(_)));
    }

    #[tokio::test]
    async fn test_gemini_filler_invalid_json_failure() {
        let mock_server = MockServer::start().await;

        // 不正な JSON レスポンス
        Mock::given(method("POST"))
            .and(path_regex(r".*/v1beta/models/.*:generateContent"))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(serde_json::json!({
                    "candidates": [{
                        "content": {
                            "parts": [{
                                "text": "not valid json {{"
                            }]
                        }
                    }]
                })),
            )
            .expect(1)
            .mount(&mock_server)
            .await;

        let filler = GeminiBBoxFiller::new("test_key".to_string())
            .with_base_url(&mock_server.uri());

        let request = create_test_request();
        let result = filler.fill(request).await;

        assert!(result.is_err());
        let err = result.unwrap_err();
        assert!(matches!(err, FillClientError::InvalidResponse(_)));
    }

    #[tokio::test]
    async fn test_gemini_filler_5xx_retry_exhausted() {
        let mock_server = MockServer::start().await;

        // 全リトライが 500 で失敗
        Mock::given(method("POST"))
            .and(path_regex(r".*/v1beta/models/.*:generateContent"))
            .respond_with(ResponseTemplate::new(500).set_body_string("server error"))
            .expect(3) // MAX_RETRIES 回呼ばれる
            .mount(&mock_server)
            .await;

        let filler = GeminiBBoxFiller::new("test_key".to_string())
            .with_base_url(&mock_server.uri());

        let request = create_test_request();
        let result = filler.fill(request).await;

        assert!(result.is_err());
        // リトライ上限到達で RateLimited になるが、実際は 500 なので
        // 最後のエラーは RateLimited として報告される
        let err = result.unwrap_err();
        assert!(matches!(err, FillClientError::RateLimited { .. }));
    }

    #[tokio::test]
    async fn test_gemini_filler_request_too_large() {
        let filler = GeminiBBoxFiller::new("test_key".to_string()).with_max_targets(1);

        let request = BBoxFillRequest {
            doc_id: "test".to_string(),
            page_index: 0,
            page_width_px: 1654,
            page_height_px: 2339,
            page_image_base64: Some("test".to_string()),
            targets: vec![
                BBoxTarget {
                    id: ElementId::Token(TokenId("tok_1".to_string())),
                    kind: ElementKind::Token,
                    text: "a".to_string(),
                    hint_region: None,
                },
                BBoxTarget {
                    id: ElementId::Token(TokenId("tok_2".to_string())),
                    kind: ElementKind::Token,
                    text: "b".to_string(),
                    hint_region: None,
                },
            ],
        };

        let result = filler.fill(request).await;
        assert!(matches!(
            result,
            Err(FillClientError::RequestTooLarge { max_targets: 1 })
        ));
    }

    #[tokio::test]
    async fn test_gemini_filler_missing_image() {
        let filler = GeminiBBoxFiller::new("test_key".to_string());

        let request = BBoxFillRequest {
            doc_id: "test".to_string(),
            page_index: 0,
            page_width_px: 1654,
            page_height_px: 2339,
            page_image_base64: None, // 画像なし
            targets: vec![],
        };

        let result = filler.fill(request).await;
        assert!(matches!(result, Err(FillClientError::Other(_))));
    }
}
