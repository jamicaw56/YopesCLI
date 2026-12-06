//! One place every outbound HTTP client is built.
//!
//! The provider stream, model lists, image calls, web tools and the updater
//! all need the same things: a proxy when the machine sits behind one, an
//! extra root certificate for a corporate gateway, HTTP/1.1 when a middlebox
//! breaks HTTP/2, and connection tuning that stops a long stream from being
//! dropped between tokens. Keeping it here means a `/set` changes one thing,
//! and no client quietly forgets to honor it.
//!
//! Proxy: with no saved proxy, reqwest's own environment lookup applies
//! (`HTTPS_PROXY`, `HTTP_PROXY`, `ALL_PROXY`, `NO_PROXY`), which is what a
//! corporate network already sets.

use std::{
    collections::BTreeMap,
    sync::{OnceLock, RwLock},
    time::Duration,
};

use anyhow::{Context, Result};
use reqwest::{
    Certificate, Client, ClientBuilder, Proxy,
    header::{HeaderMap, HeaderName, HeaderValue},
};

/// How the next client is built. Written once at startup and again whenever a
/// `/set` changes one of the pieces.
#[derive(Default)]
struct Options {
    http2: bool,
    proxy: Option<String>,
    ca_bundle: Option<String>,
    headers: Vec<(String, String)>,
    /// The certificate file that could not be read, if any: startup reports it
    /// instead of failing every request with an opaque TLS error.
    ca_error: Option<String>,
}

static OPTIONS: OnceLock<RwLock<Options>> = OnceLock::new();

fn options() -> &'static RwLock<Options> {
    OPTIONS.get_or_init(|| {
        RwLock::new(Options {
            // HTTP/2 is on by default: providers negotiate it over ALPN and
            // fall back to HTTP/1.1 by themselves when they do not speak it.
            http2: true,
            ..Options::default()
        })
    })
}

/// Load what the saved config asks for. Called at startup and after a `/set`
/// that changes any of it.
pub fn configure(
    http2: bool,
    proxy: Option<String>,
    ca_bundle: Option<String>,
    headers: &BTreeMap<String, String>,
) {
    if let Ok(mut current) = options().write() {
        current.http2 = http2;
        current.proxy = proxy
            .map(|proxy| proxy.trim().to_owned())
            .filter(|proxy| !proxy.is_empty());
        current.ca_bundle = ca_bundle
            .map(|ca| ca.trim().to_owned())
            .filter(|ca| !ca.is_empty());
        current.headers = headers
            .iter()
            .map(|(name, value)| (name.clone(), value.clone()))
            .collect();
        current.ca_error = None;
    }
}

/// The certificate problem startup should mention, if the configured bundle
/// could not be loaded.
pub fn warning() -> Option<String> {
    options()
        .read()
        .ok()
        .and_then(|current| current.ca_error.clone())
}

/// The PEM certificates in a saved bundle. A bundle is a concatenation of
/// PEM blocks, so it is split and each block parsed on its own: that works
/// whichever TLS backend the build uses.
fn certificates(path: &str) -> Result<Vec<Certificate>> {
    let pem = std::fs::read_to_string(path)
        .with_context(|| format!("reading the custom certificate bundle at {path}"))?;
    let mut certificates = Vec::new();
    for block in pem.split("-----BEGIN CERTIFICATE-----").skip(1) {
        let block = format!("-----BEGIN CERTIFICATE-----{block}");
        let end = block
            .find("-----END CERTIFICATE-----")
            .map(|end| end + "-----END CERTIFICATE-----".len())
            .unwrap_or(block.len());
        let certificate = Certificate::from_pem(block[..end].as_bytes())
            .with_context(|| format!("parsing a certificate in {path}"))?;
        certificates.push(certificate);
    }
    if certificates.is_empty() {
        anyhow::bail!("no certificate found in {path}");
    }
    Ok(certificates)
}

/// A client builder with the shared tuning: keepalive, pool limits, proxy,
/// extra roots and the HTTP version the user asked for.
fn prepare() -> ClientBuilder {
    let (http2, proxy, ca_bundle, ca_error) = options()
        .read()
        .map(|current| {
            (
                current.http2,
                current.proxy.clone(),
                current.ca_bundle.clone(),
                current.ca_error.clone(),
            )
        })
        .unwrap_or((true, None, None, None));
    let mut builder = reqwest::Client::builder()
        .user_agent(concat!("yopes/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(15))
        // TCP keepalive notices a silently dead peer, and pool reuse keeps a
        // turn chain from paying a handshake per request.
        .tcp_keepalive(Duration::from_secs(30))
        .tcp_nodelay(true)
        .pool_idle_timeout(Duration::from_secs(30))
        .pool_max_idle_per_host(8);
    if http2 {
        // A stream can sit idle between chunks while the model thinks; a
        // keepalive ping keeps a proxy from closing it underneath the reader.
        builder = builder
            .http2_keep_alive_interval(Duration::from_secs(30))
            .http2_keep_alive_while_idle(true);
    } else {
        builder = builder.http1_only();
    }
    if let Some(proxy) = proxy {
        match Proxy::all(&proxy) {
            Ok(proxy) => builder = builder.proxy(proxy),
            Err(error) => {
                if let Ok(mut current) = options().write() {
                    current.ca_error = Some(format!("proxy {proxy} is not usable: {error}"));
                }
            }
        }
    }
    if let Some(path) = ca_bundle
        && ca_error.is_none()
    {
        match certificates(&path) {
            Ok(certificates) => {
                for certificate in certificates {
                    builder = builder.add_root_certificate(certificate);
                }
            }
            Err(error) => {
                if let Ok(mut current) = options().write() {
                    current.ca_error = Some(format!("{error:#}"));
                }
            }
        }
    }
    builder
}

/// A client for anything that talks to the outside world.
pub fn builder() -> ClientBuilder {
    prepare()
}

/// The same tuning for the blocking clients: the synchronous web tools, MCP
/// servers, the updater and the weather lookup all sit behind one proxy and
/// one trust store too.
pub fn blocking_builder() -> reqwest::blocking::ClientBuilder {
    let (http2, proxy, ca_bundle) = options()
        .read()
        .map(|current| {
            (
                current.http2,
                current.proxy.clone(),
                current.ca_bundle.clone(),
            )
        })
        .unwrap_or((true, None, None));
    let mut builder = reqwest::blocking::Client::builder()
        .user_agent(concat!("yopes/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(15))
        .tcp_keepalive(Duration::from_secs(30));
    if !http2 {
        builder = builder.http1_only();
    }
    if let Some(proxy) = proxy
        && let Ok(proxy) = Proxy::all(&proxy)
    {
        builder = builder.proxy(proxy);
    }
    if let Some(path) = ca_bundle
        && let Ok(certificates) = certificates(&path)
    {
        for certificate in certificates {
            builder = builder.add_root_certificate(certificate);
        }
    }
    builder
}

/// A client for the provider: the shared tuning plus the saved extra headers,
/// which gateways use for referer and organization ids.
pub fn provider_builder() -> ClientBuilder {
    let headers = options()
        .read()
        .map(|current| current.headers.clone())
        .unwrap_or_default();
    let mut builder = prepare();
    if headers.is_empty() {
        return builder;
    }
    let mut map = HeaderMap::new();
    for (name, value) in headers {
        let Ok(name) = HeaderName::from_bytes(name.trim().as_bytes()) else {
            continue;
        };
        let Ok(value) = HeaderValue::from_str(value.trim()) else {
            continue;
        };
        map.insert(name, value);
    }
    builder = builder.default_headers(map);
    builder
}

/// A provider client, built now.
pub fn provider_client() -> Result<Client> {
    provider_builder()
        .build()
        .context("creating the provider HTTP client")
}

#[cfg(test)]
mod tests {
    use super::certificates;
    use std::io::Write;

    /// A bundle of several PEM blocks loads as several roots, and a file with
    /// no certificate is reported instead of silently trusted.
    #[test]
    fn a_bundle_is_split_into_every_certificate() {
        // A throwaway self-signed certificate, valid only for this test.
        const PEM: &str = include_str!("../tests/fixtures/extra-root.crt");
        let path = crate::temp::unique_dir("yopes-ca").join("bundle.pem");
        let mut file = std::fs::File::create(&path).unwrap();
        file.write_all(PEM.as_bytes()).unwrap();
        file.write_all(b"\n").unwrap();
        file.write_all(PEM.as_bytes()).unwrap();
        let loaded = certificates(path.to_str().unwrap()).unwrap();
        assert_eq!(loaded.len(), 2, "both blocks should parse");
        let _ = std::fs::remove_dir_all(path.parent().unwrap());

        let empty = crate::temp::unique_dir("yopes-ca-empty").join("bundle.pem");
        std::fs::write(&empty, "not a certificate").unwrap();
        let error = certificates(empty.to_str().unwrap()).unwrap_err();
        assert!(format!("{error:#}").contains("no certificate"));
        let _ = std::fs::remove_dir_all(empty.parent().unwrap());
    }
}
