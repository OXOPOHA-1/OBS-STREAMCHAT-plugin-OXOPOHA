//! TLS back ends.
//!
//! Windows uses the operating system's own TLS (schannel through `native-tls`): some services,
//! Kick among them, answer other TLS fingerprints with "403 blocked by security policy". Other
//! systems use rustls with the *ring* provider passed explicitly (never installed as the
//! process default: other OBS plugins in the same process may use rustls too) and the platform's
//! certificate verifier. Both offer only HTTP/1.1 through ALPN.

use std::sync::Arc;

use streamchat_core::net::{BoxFuture, NetError};

use crate::stream::BoxIo;

/// Wraps a connected stream in TLS for `host` (which is also the name the certificate must carry).
pub(crate) trait TlsConnect: Send + Sync + 'static {
    fn connect<'a>(&'a self, host: &'a str, io: BoxIo) -> BoxFuture<'a, Result<BoxIo, NetError>>;
}

/// The back end for this system. Never fails: a back end that could not be set up reports its
/// error on every connection instead.
pub(crate) fn system() -> Arc<dyn TlsConnect> {
    #[cfg(windows)]
    let made = native::NativeTls::new();
    #[cfg(not(windows))]
    let made = rustls_tls::RustlsTls::new();
    match made {
        Ok(tls) => Arc::new(tls),
        Err(e) => {
            log::error!(target: "net", "TLS is not available: {e}");
            Arc::new(Unavailable(e))
        }
    }
}

struct Unavailable(String);

impl TlsConnect for Unavailable {
    fn connect<'a>(&'a self, _: &'a str, _: BoxIo) -> BoxFuture<'a, Result<BoxIo, NetError>> {
        Box::pin(async move { Err(NetError::Tls(self.0.clone())) })
    }
}

#[cfg(windows)]
pub(crate) mod native {
    use super::*;

    pub(crate) struct NativeTls(tokio_native_tls::TlsConnector);

    impl NativeTls {
        pub(crate) fn new() -> Result<NativeTls, String> {
            let connector = native_tls::TlsConnector::builder().request_alpns(&["http/1.1"]).build();
            connector.map(|c| NativeTls(c.into())).map_err(|e| e.to_string())
        }
    }

    impl TlsConnect for NativeTls {
        fn connect<'a>(&'a self, host: &'a str, io: BoxIo) -> BoxFuture<'a, Result<BoxIo, NetError>> {
            Box::pin(async move {
                let tls = self.0.connect(host, io).await.map_err(|e| NetError::Tls(e.to_string()))?;
                Ok(Box::new(tls) as BoxIo)
            })
        }
    }
}

#[cfg(any(not(windows), test))]
pub(crate) mod rustls_tls {
    use rustls::ClientConfig;
    use rustls::pki_types::ServerName;
    use rustls_platform_verifier::BuilderVerifierExt;

    use super::*;

    pub(crate) struct RustlsTls(tokio_rustls::TlsConnector);

    impl RustlsTls {
        pub(crate) fn new() -> Result<RustlsTls, String> {
            // Deprecated only because ring lacks post-quantum key exchange, which nothing here needs.
            #[allow(deprecated)]
            let provider = Arc::new(rustls::crypto::ring::default_provider());
            let mut config = ClientConfig::builder_with_provider(provider)
                .with_safe_default_protocol_versions()
                .and_then(|b| b.with_platform_verifier())
                .map_err(|e| e.to_string())?
                .with_no_client_auth();
            config.alpn_protocols = vec![b"http/1.1".to_vec()];
            Ok(RustlsTls(Arc::new(config).into()))
        }
    }

    impl TlsConnect for RustlsTls {
        fn connect<'a>(&'a self, host: &'a str, io: BoxIo) -> BoxFuture<'a, Result<BoxIo, NetError>> {
            Box::pin(async move {
                let name = ServerName::try_from(host.to_string()).map_err(|e| NetError::BadUrl(e.to_string()))?;
                let tls = self.0.connect(name, io).await.map_err(|e| NetError::Tls(e.to_string()))?;
                Ok(Box::new(tls) as BoxIo)
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use tokio::io::AsyncReadExt;
    use tokio::net::{TcpListener, TcpStream};

    use super::*;
    use crate::hello::{find_sni, record_len, split_hello};
    use crate::route::Strategy;

    /// The first TLS record a back end sends to `host`, captured by a local listener.
    async fn capture(tls: Arc<dyn TlsConnect>, host: &'static str) -> Vec<u8> {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let client = tokio::spawn(async move {
            let tcp = TcpStream::connect(addr).await.unwrap();
            let _ = tls.connect(host, Box::new(tcp)).await;
        });
        let (mut sock, _) = listener.accept().await.unwrap();
        let mut rec = vec![0u8; 5];
        sock.read_exact(&mut rec).await.unwrap();
        let len = record_len(&rec).expect("a TLS handshake record");
        rec.resize(len, 0);
        sock.read_exact(&mut rec[5..]).await.unwrap();
        drop(sock);
        let _ = client.await;
        rec
    }

    fn check_real_hello(name: &str, rec: &[u8]) {
        let sni = find_sni(rec).unwrap_or_else(|| panic!("{name}: no SNI found"));
        assert_eq!(&rec[sni.clone()], b"www.youtube.com", "{name}");
        for strategy in Strategy::ALL {
            let parts = split_hello(rec, strategy);
            assert!(parts.len() >= 2 || strategy == Strategy::Tlsrec, "{name} {strategy}");
            let joined = parts.concat();
            assert_eq!(crate::hello::tests::unframe(&joined), crate::hello::tests::unframe(rec), "{name} {strategy}");
            // no single write carries the whole name
            for p in &parts {
                assert!(!p.windows(15).any(|w| w == b"www.youtube.com"), "{name} {strategy}");
            }
        }
    }

    #[tokio::test]
    async fn real_client_hellos_are_found_and_cut() {
        let tls = rustls_tls::RustlsTls::new().unwrap();
        let rec = capture(Arc::new(tls), "www.youtube.com").await;
        check_real_hello("rustls", &rec);
        #[cfg(windows)]
        {
            let tls = native::NativeTls::new().unwrap();
            let rec = capture(Arc::new(tls), "www.youtube.com").await;
            check_real_hello("schannel", &rec);
        }
    }
}
