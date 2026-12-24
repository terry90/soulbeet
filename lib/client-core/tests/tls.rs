use std::sync::Arc;
use std::time::Duration;

use client_core::api_http_client_builder;
use rustls::crypto::aws_lc_rs::{self, kx_group};
use rustls::crypto::SupportedKxGroup;
use rustls::pki_types::PrivatePkcs8KeyDer;
use rustls::{version, ServerConfig, SupportedProtocolVersion};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio_rustls::TlsAcceptor;

async fn connect(
    version: &'static SupportedProtocolVersion,
    group: &'static dyn SupportedKxGroup,
    trust: bool,
) {
    let identity = rcgen::generate_simple_self_signed(vec!["127.0.0.1".into()]).unwrap();
    let cert = identity.cert.der().clone();
    let mut provider = aws_lc_rs::default_provider();
    provider.kx_groups = vec![group];
    let config = ServerConfig::builder_with_provider(Arc::new(provider))
        .with_protocol_versions(&[version])
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(
            vec![cert.clone()],
            PrivatePkcs8KeyDer::from(identity.signing_key.serialize_der()).into(),
        )
        .unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = async {
        let (socket, _) = listener.accept().await.unwrap();
        let handshake = TlsAcceptor::from(Arc::new(config)).accept(socket).await;
        if !trust {
            assert!(handshake.is_err());
            return;
        }
        let mut tls = handshake.unwrap();
        assert_eq!(
            tls.get_ref()
                .1
                .negotiated_key_exchange_group()
                .unwrap()
                .name(),
            group.name()
        );
        const EXPECTED: &[u8] = b"GET /api/client/bootstrap ";
        let mut buf = [0; EXPECTED.len()];
        tls.read_exact(&mut buf).await.unwrap();
        assert_eq!(&buf, EXPECTED);
        tls.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}")
            .await
            .unwrap();
        tls.shutdown().await.unwrap();
    };
    let mut client = api_http_client_builder().no_proxy();
    if trust {
        client = client.add_root_certificate(reqwest::Certificate::from_der(&cert).unwrap());
    }
    let request = client
        .build()
        .unwrap()
        .get(format!("https://{addr}/api/client/bootstrap"))
        .send();
    tokio::time::timeout(Duration::from_secs(5), async {
        let (response, ()) = tokio::join!(request, server);
        if trust {
            assert_eq!(response.unwrap().text().await.unwrap(), "{}");
        } else {
            assert!(response.unwrap_err().is_connect());
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn native_tls_supports_hybrid_and_classical_servers() {
    connect(&version::TLS13, kx_group::X25519MLKEM768, true).await;
    connect(&version::TLS13, kx_group::X25519, true).await;
    connect(&version::TLS12, kx_group::SECP256R1, true).await;
    connect(&version::TLS13, kx_group::X25519MLKEM768, false).await;
}
