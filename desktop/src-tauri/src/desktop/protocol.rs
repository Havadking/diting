//! 自定义异步图片协议 `diting-img://`。
//!
//! 拦截前端发往 `http://diting-img.localhost/img?u=<remote_url>`（非 Windows 为 `diting-img://localhost/img?u=...`）
//! 的图片请求，通过注入的异步 fetcher 读取本地缓存或代理拉取，避免 WebView2 直接访问外部图床。

use std::future::Future;
use std::sync::Arc;

use tauri::http::{header, Response, StatusCode};
use tauri::Runtime;
use url::Url;

/// 图片自定义协议名。
pub const IMAGE_PROTOCOL_SCHEME: &str = "diting-img";
/// 本地缓存图片的 HTTP 强缓存头。
pub const IMAGE_CACHE_CONTROL: &str = "public, max-age=604800, immutable";

/// 图片协议处理器成功返回的数据载荷。
#[derive(Debug, Clone)]
pub struct ProtocolImageData {
    pub bytes: Vec<u8>,
    pub content_type: String,
}

/// 图片协议处理器错误分类（映射到对应 HTTP 状态码）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProtocolImageError {
    /// 参数缺失、协议非法或域名不在白名单内（HTTP 403）。
    Forbidden(String),
    /// 目标图片不存在（HTTP 404）。
    NotFound(String),
    /// 上游图床拉取或读写缓存失败（HTTP 502）。
    Upstream(String),
}

/// 从自定义协议请求 URI 中解析并校验 `?u=` 远程图片 URL 参数。
pub fn extract_image_url_param(request_uri: &str) -> Result<String, ProtocolImageError> {
    let parsed = Url::parse(request_uri)
        .or_else(|_| {
            Url::parse("http://diting-img.localhost")
                .and_then(|base| base.join(request_uri))
        })
        .map_err(|_| ProtocolImageError::Forbidden("请求地址格式非法".to_string()))?;

    let remote_url = parsed
        .query_pairs()
        .find_map(|(k, v)| (k == "u").then(|| v.into_owned()))
        .unwrap_or_default();

    let trimmed = remote_url.trim();
    if trimmed.is_empty() {
        return Err(ProtocolImageError::Forbidden("缺少图片地址参数 u".to_string()));
    }

    let remote = Url::parse(trimmed)
        .map_err(|_| ProtocolImageError::Forbidden("图片地址格式非法".to_string()))?;
    match remote.scheme() {
        "http" | "https" => Ok(trimmed.to_string()),
        _ => Err(ProtocolImageError::Forbidden(
            "仅允许 http/https 图片协议".to_string(),
        )),
    }
}

/// 将图片获取结果封装为标准 HTTP 响应。
pub fn build_http_response(
    result: Result<ProtocolImageData, ProtocolImageError>,
) -> Response<Vec<u8>> {
    match result {
        Ok(data) => {
            let ct = if data.content_type.trim().is_empty() {
                "application/octet-stream"
            } else {
                data.content_type.as_str()
            };
            Response::builder()
                .status(StatusCode::OK)
                .header(header::CONTENT_TYPE, ct)
                .header(header::CACHE_CONTROL, IMAGE_CACHE_CONTROL)
                .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
                .body(data.bytes)
                .unwrap_or_else(|_| Response::new(Vec::new()))
        }
        Err(err) => {
            let (status, message) = match err {
                ProtocolImageError::Forbidden(m) => (StatusCode::FORBIDDEN, m),
                ProtocolImageError::NotFound(m) => (StatusCode::NOT_FOUND, m),
                ProtocolImageError::Upstream(m) => (StatusCode::BAD_GATEWAY, m),
            };
            Response::builder()
                .status(status)
                .header(header::CONTENT_TYPE, "text/plain; charset=utf-8")
                .header(header::CACHE_CONTROL, "no-store")
                .body(message.into_bytes())
                .unwrap_or_else(|_| Response::new(Vec::new()))
        }
    }
}

/// 在 `tauri::Builder` 上注册异步图片协议 `diting-img://`。
///
/// 通过传入异步 `fetcher` 闭包与 `crawler::images` 解耦：
/// `fetcher` 接收已解码的远程 URL，负责白名单校验、命中本地缓存或回源拉取并返回字节与 MIME 类型。
pub fn register_image_protocol<R, F, Fut>(
    builder: tauri::Builder<R>,
    fetcher: F,
) -> tauri::Builder<R>
where
    R: Runtime,
    F: Fn(String) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Result<ProtocolImageData, ProtocolImageError>> + Send + 'static,
{
    let fetcher = Arc::new(fetcher);
    builder.register_asynchronous_uri_scheme_protocol(
        IMAGE_PROTOCOL_SCHEME,
        move |_ctx, request, responder| {
            let uri = request.uri().to_string();
            let remote_url = match extract_image_url_param(&uri) {
                Ok(u) => u,
                Err(err) => {
                    responder.respond(build_http_response(Err(err)));
                    return;
                }
            };

            let fetcher = Arc::clone(&fetcher);
            tauri::async_runtime::spawn(async move {
                let res = fetcher(remote_url).await;
                responder.respond(build_http_response(res));
            });
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_extract_image_url_param_windows_and_unix() {
        let win_uri =
            "http://diting-img.localhost/img?u=https%3A%2F%2Fgbfek.dfcfw.com%2Fpic%2Fa.jpg";
        assert_eq!(
            extract_image_url_param(win_uri).unwrap(),
            "https://gbfek.dfcfw.com/pic/a.jpg"
        );

        let unix_uri =
            "diting-img://localhost/img?u=https%3A%2F%2Fs.thsi.cn%2Fimg%2Fb.png%3Fx%3D1";
        assert_eq!(
            extract_image_url_param(unix_uri).unwrap(),
            "https://s.thsi.cn/img/b.png?x=1"
        );
    }

    #[test]
    fn test_extract_image_url_param_rejects_invalid() {
        assert!(matches!(
            extract_image_url_param("http://diting-img.localhost/img"),
            Err(ProtocolImageError::Forbidden(_))
        ));
        assert!(matches!(
            extract_image_url_param("http://diting-img.localhost/img?u="),
            Err(ProtocolImageError::Forbidden(_))
        ));
        assert!(matches!(
            extract_image_url_param("http://diting-img.localhost/img?u=file%3A%2F%2F%2FC%3A%2Fsecret.txt"),
            Err(ProtocolImageError::Forbidden(_))
        ));
    }

    #[test]
    fn test_build_http_response_headers_and_status() {
        let ok = build_http_response(Ok(ProtocolImageData {
            bytes: vec![1, 2, 3],
            content_type: "image/png".to_string(),
        }));
        assert_eq!(ok.status(), StatusCode::OK);
        assert_eq!(ok.headers()[header::CONTENT_TYPE], "image/png");
        assert_eq!(ok.headers()[header::CACHE_CONTROL], IMAGE_CACHE_CONTROL);
        assert_eq!(ok.body(), &vec![1, 2, 3]);

        let forbidden = build_http_response(Err(ProtocolImageError::Forbidden("禁止".into())));
        assert_eq!(forbidden.status(), StatusCode::FORBIDDEN);

        let not_found = build_http_response(Err(ProtocolImageError::NotFound("缺失".into())));
        assert_eq!(not_found.status(), StatusCode::NOT_FOUND);

        let upstream = build_http_response(Err(ProtocolImageError::Upstream("超时".into())));
        assert_eq!(upstream.status(), StatusCode::BAD_GATEWAY);
    }
}
