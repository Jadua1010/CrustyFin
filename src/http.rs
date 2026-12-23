use anyhow::Result;
use futures::{FutureExt, future::BoxFuture};
use gpui::http_client::{self, AsyncBody, HttpClient, RedirectPolicy, Response};
use std::io::Read;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Semaphore;

const MAX_CONCURRENT_IMAGE_HTTP: usize = 16;

fn sort_addrs_prefer_ipv4(addrs: &mut [SocketAddr]) {
    // Prefer IPv4 on dual-stack hosts so broken/blackholed IPv6 doesn't stall connections
    // (IPv6 addresses are retained after IPv4 as a fallback).
    addrs.sort_by_key(|a| if a.is_ipv4() { 0u8 } else { 1u8 });
}

#[derive(Debug)]
struct PreferIpv4Resolver;

impl reqwest::dns::Resolve for PreferIpv4Resolver {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        Box::pin(async move {
            let mut addrs: Vec<SocketAddr> =
                tokio::net::lookup_host((name.as_str(), 0)).await?.collect();
            sort_addrs_prefer_ipv4(&mut addrs);
            let iter: reqwest::dns::Addrs = Box::new(addrs.into_iter());
            Ok(iter)
        })
    }
}

pub fn build_reqwest_client(request_timeout: Option<Duration>) -> reqwest::Client {
    build_reqwest_client_with_redirect(request_timeout, true)
}

pub fn build_reqwest_client_with_redirect(
    request_timeout: Option<Duration>,
    follow_redirects: bool,
) -> reqwest::Client {
    let policy = if follow_redirects {
        reqwest::redirect::Policy::default()
    } else {
        reqwest::redirect::Policy::none()
    };
    build_reqwest_client_with_policy(request_timeout, policy)
}

/// Client for credentialed Jellyfin API calls.
///
/// Redirects are followed only within the same origin, including scheme and port. reqwest strips the standard `Authorization` header on cross-host
/// redirects but not custom headers such as `X-Emby-Authorization`, which also carries the token,
/// so cross-host hops are refused outright.
pub fn build_api_client(request_timeout: Option<Duration>) -> reqwest::Client {
    let policy = reqwest::redirect::Policy::custom(|attempt| {
        if attempt.previous().len() >= 10 {
            return attempt.error("too many redirects");
        }
        let Some(prev) = attempt.previous().last() else {
            return attempt.follow();
        };
        let next = attempt.url();
        if next.origin() == prev.origin() {
            attempt.follow()
        } else {
            attempt.error("refusing cross-origin redirect for an authenticated request")
        }
    });
    build_reqwest_client_with_policy(request_timeout, policy)
}

/// Like [`build_reqwest_client`] but with an explicit redirect policy, e.g. one that refuses
/// cross-origin hops (API calls carrying credentials) or pins trusted hosts (updater downloads).
pub fn build_reqwest_client_with_policy(
    request_timeout: Option<Duration>,
    redirect_policy: reqwest::redirect::Policy,
) -> reqwest::Client {
    let mut builder = reqwest::Client::builder()
        .user_agent(concat!("JaduaMediaClient/", env!("CARGO_PKG_VERSION")))
        .pool_max_idle_per_host(16)
        .connect_timeout(Duration::from_secs(5))
        .dns_resolver(Arc::new(PreferIpv4Resolver))
        .redirect(redirect_policy);
    if let Some(t) = request_timeout {
        builder = builder.timeout(t);
    }
    builder
        .build()
        .expect("Could not construct the HTTP client with the specified redirect policy")
}

// --- Transient image failure tracking ---------------------------------------------------------
//
// GPUI's image caches memoise failed loads for the life of the cache, so an image that failed
// while the server was briefly unreachable would stay blank until restart. The image client
// records URIs that failed for transient reasons (network error, 5xx, 408, 429; never 404), and
// once any request to a server succeeds again the UI evicts those entries so they reload.

const MAX_TRACKED_IMAGE_FAILURES: usize = 4096;
static TRANSIENT_IMAGE_FAILURES: std::sync::LazyLock<
    std::sync::Mutex<std::collections::HashSet<String>>,
> = std::sync::LazyLock::new(Default::default);
static IMAGE_RETRY_READY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn is_transient_status(code: u16) -> bool {
    code >= 500 || code == 408 || code == 429
}

fn record_transient_image_failure(uri: &str) {
    let mut set = TRANSIENT_IMAGE_FAILURES
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    if set.len() < MAX_TRACKED_IMAGE_FAILURES {
        set.insert(uri.to_string());
    }
}

static NETWORK_TROUBLE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Record that a request failed at the transport level (refused, timed out, DNS...). The UI's
/// connectivity monitor then probes the active server to decide whether it is really offline.
pub fn note_network_trouble() {
    NETWORK_TROUBLE.store(true, std::sync::atomic::Ordering::Release);
}

/// Return (and clear) whether any transport failure was seen since the last call.
pub fn take_network_trouble() -> bool {
    NETWORK_TROUBLE.swap(false, std::sync::atomic::Ordering::AcqRel)
}

/// Call after any successful server response: arms a retry of images that failed transiently.
pub fn note_server_reachable() {
    let pending = !TRANSIENT_IMAGE_FAILURES
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .is_empty();
    if pending {
        IMAGE_RETRY_READY.store(true, std::sync::atomic::Ordering::Release);
    }
}

/// If the server has been reachable again since images failed, return (and forget) their URIs so
/// the caller can evict them from the image caches.
pub fn take_retryable_image_failures() -> Vec<String> {
    if !IMAGE_RETRY_READY.swap(false, std::sync::atomic::Ordering::AcqRel) {
        return Vec::new();
    }
    TRANSIENT_IMAGE_FAILURES
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .drain()
        .collect()
}

pub struct ReqwestHttpClient {
    client: reqwest::Client,
    no_redirect_client: reqwest::Client,
    user_agent: http_client::http::HeaderValue,
    semaphore: Arc<Semaphore>,
}

impl ReqwestHttpClient {
    pub fn new() -> Arc<Self> {
        let client = build_reqwest_client(Some(Duration::from_secs(15)));
        let no_redirect_client =
            build_reqwest_client_with_redirect(Some(Duration::from_secs(15)), false);
        Arc::new(Self {
            client,
            no_redirect_client,
            user_agent: http_client::http::HeaderValue::from_static(concat!(
                "JaduaMediaClient/",
                env!("CARGO_PKG_VERSION")
            )),
            semaphore: Arc::new(Semaphore::new(MAX_CONCURRENT_IMAGE_HTTP)),
        })
    }
}

impl HttpClient for ReqwestHttpClient {
    fn type_name(&self) -> &'static str {
        "ReqwestHttpClient"
    }

    fn user_agent(&self) -> Option<&http_client::http::HeaderValue> {
        Some(&self.user_agent)
    }

    fn send(
        &self,
        mut req: http_client::http::Request<AsyncBody>,
    ) -> BoxFuture<'static, Result<Response<AsyncBody>>> {
        let semaphore = self.semaphore.clone();
        let follow_redirects = req
            .extensions()
            .get::<RedirectPolicy>()
            .cloned()
            .unwrap_or(RedirectPolicy::FollowAll);
        let client = match follow_redirects {
            RedirectPolicy::FollowAll | RedirectPolicy::FollowLimit(1..) => self.client.clone(),
            RedirectPolicy::NoFollow | RedirectPolicy::FollowLimit(0) => {
                self.no_redirect_client.clone()
            }
        };

        crate::tokio_rt::run_tokio(async move {
            let _permit = semaphore.acquire_owned().await?;
            let method = reqwest::Method::from_bytes(req.method().as_str().as_bytes())?;
            let uri = req.uri().to_string();

            let mut builder = client.request(method, &uri);
            for (name, val) in req.headers() {
                if let Ok(rn) = reqwest::header::HeaderName::from_bytes(name.as_str().as_bytes())
                    && let Ok(rv) = reqwest::header::HeaderValue::from_bytes(val.as_bytes())
                {
                    builder = builder.header(rn, rv);
                }
            }

            let mut body_bytes = Vec::new();
            match &mut req.body_mut().0 {
                http_client::Inner::Empty => {}
                http_client::Inner::Bytes(cursor) => {
                    cursor.read_to_end(&mut body_bytes)?;
                }
                http_client::Inner::AsyncReader(reader) => {
                    use futures::AsyncReadExt;
                    reader.read_to_end(&mut body_bytes).await?;
                }
            }
            if !body_bytes.is_empty() {
                builder = builder.body(body_bytes);
            }

            let resp = match builder.send().await {
                Ok(r) => r,
                Err(err) => {
                    record_transient_image_failure(&uri);
                    note_network_trouble();
                    return Err(err.into());
                }
            };
            if is_transient_status(resp.status().as_u16()) {
                record_transient_image_failure(&uri);
            } else if resp.status().is_success() {
                note_server_reachable();
            }
            let status = http_client::StatusCode::from_u16(resp.status().as_u16())?;
            let mut resp_builder = Response::builder().status(status);
            for (k, v) in resp.headers() {
                resp_builder = resp_builder.header(k.as_str(), v.as_bytes());
            }
            let bytes = resp.bytes().await?;
            let out = resp_builder.body(AsyncBody::from_bytes(bytes))?;
            Ok(out)
        })
        .boxed()
    }

    fn proxy(&self) -> Option<&http_client::Url> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

    #[test]
    fn sort_addrs_prefer_ipv4_places_ipv4_before_ipv6() {
        let v6_a = SocketAddr::new(IpAddr::V6(Ipv6Addr::LOCALHOST), 443);
        let v6_b = SocketAddr::new(
            IpAddr::V6("2606:4700:3036::ac43:a8b4".parse().unwrap()),
            443,
        );
        let v4_a = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(104, 21, 79, 22)), 443);
        let v4_b = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(172, 67, 168, 180)), 443);

        let mut addrs = vec![v6_a, v4_a, v6_b, v4_b];
        sort_addrs_prefer_ipv4(&mut addrs);

        assert_eq!(addrs, vec![v4_a, v4_b, v6_a, v6_b]);
    }

    /// Minimal one-shot HTTP server on 127.0.0.1: replies with `response` and reports the request head.
    fn one_shot_server(response: String) -> (u16, std::sync::mpsc::Receiver<String>) {
        use std::io::{Read as _, Write as _};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            if let Ok((mut sock, _)) = listener.accept() {
                let mut buf = Vec::new();
                let mut chunk = [0u8; 1024];
                while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
                    match sock.read(&mut chunk) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => buf.extend_from_slice(&chunk[..n]),
                    }
                }
                let _ = tx.send(String::from_utf8_lossy(&buf).into_owned());
                let _ = sock.write_all(response.as_bytes());
            }
        });
        (port, rx)
    }

    fn redirect_to(location: &str) -> String {
        format!(
            "HTTP/1.1 302 Found\r\nLocation: {location}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        )
    }

    const OK_RESPONSE: &str = "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok";

    #[test]
    fn api_client_refuses_cross_origin_redirects() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let send = |url: String| {
            rt.block_on(async {
                build_api_client(Some(Duration::from_secs(5)))
                    .get(url)
                    .header("X-Emby-Authorization", "MediaBrowser Token=\"secret\"")
                    .send()
                    .await
            })
        };

        // Different ports on one host may belong to different servers.
        let (b_port, b_rx) = one_shot_server(OK_RESPONSE.to_string());
        let (a_port, _a_rx) =
            one_shot_server(redirect_to(&format!("http://127.0.0.1:{b_port}/next")));
        assert!(send(format!("http://127.0.0.1:{a_port}/start")).is_err());
        assert!(b_rx.recv_timeout(Duration::from_millis(500)).is_err());

        // Different host name: refused before the token header can reach the other host.
        let (c_port, c_rx) = one_shot_server(OK_RESPONSE.to_string());
        let (d_port, _d_rx) =
            one_shot_server(redirect_to(&format!("http://localhost:{c_port}/steal")));
        assert!(send(format!("http://127.0.0.1:{d_port}/start")).is_err());
        assert!(
            c_rx.recv_timeout(Duration::from_millis(500)).is_err(),
            "cross-host target was contacted"
        );
    }
}
