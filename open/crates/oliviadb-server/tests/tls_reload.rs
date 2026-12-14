// SPDX-License-Identifier: Apache-2.0
//! The certificate of a TLS listener is replaced without a restart (issue 173, SIGHUP): a
//! handshake after the reload shows the new certificate, a pair that does not match is
//! refused and the old certificate stays.

// rustls 0.23.48 deprecates the ring provider constructor (no post-quantum key exchange); the
// ring provider is chosen on purpose, so the warning is allowed in this file.
#![allow(deprecated)]

use rustls::pki_types::ServerName;
use std::sync::Arc;

/// The leaf certificate the server presents in a TLS 1.3 handshake (no verification: it is
/// the certificate that is being looked at), run between two in-memory connections.
fn presented(cfg: &Arc<rustls::ServerConfig>) -> Vec<u8> {
    #[derive(Debug)]
    struct Any;
    impl rustls::client::danger::ServerCertVerifier for Any {
        fn verify_server_cert(
            &self,
            _: &rustls::pki_types::CertificateDer<'_>,
            _: &[rustls::pki_types::CertificateDer<'_>],
            _: &ServerName<'_>,
            _: &[u8],
            _: rustls::pki_types::UnixTime,
        ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
            Ok(rustls::client::danger::ServerCertVerified::assertion())
        }
        fn verify_tls12_signature(
            &self,
            _: &[u8],
            _: &rustls::pki_types::CertificateDer<'_>,
            _: &rustls::DigitallySignedStruct,
        ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
            Ok(rustls::client::danger::HandshakeSignatureValid::assertion())
        }
        fn verify_tls13_signature(
            &self,
            _: &[u8],
            _: &rustls::pki_types::CertificateDer<'_>,
            _: &rustls::DigitallySignedStruct,
        ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
            Ok(rustls::client::danger::HandshakeSignatureValid::assertion())
        }
        fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
            rustls::crypto::ring::default_provider().signature_verification_algorithms.supported_schemes()
        }
    }
    let ccfg = rustls::ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
        .with_protocol_versions(&[&rustls::version::TLS13])
        .unwrap()
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(Any))
        .with_no_client_auth();
    let mut c = rustls::ClientConnection::new(Arc::new(ccfg), ServerName::try_from("localhost").unwrap()).unwrap();
    let mut s = rustls::ServerConnection::new(cfg.clone()).unwrap();
    while c.is_handshaking() || s.is_handshaking() {
        let mut buf = vec![];
        c.write_tls(&mut buf).unwrap();
        if !buf.is_empty() {
            s.read_tls(&mut buf.as_slice()).unwrap();
            s.process_new_packets().unwrap();
        }
        let mut buf = vec![];
        s.write_tls(&mut buf).unwrap();
        if !buf.is_empty() {
            c.read_tls(&mut buf.as_slice()).unwrap();
            c.process_new_packets().unwrap();
        }
    }
    c.peer_certificates().unwrap()[0].as_ref().to_vec()
}

#[test]
fn a_reload_changes_the_certificate_new_connections_get() {
    let a = rcgen::generate_simple_self_signed(vec!["localhost".to_string()]).unwrap();
    let b = rcgen::generate_simple_self_signed(vec!["localhost".to_string()]).unwrap();
    let (cfg, handle) = oliviadb_server::tls_config_reloadable(a.cert.pem().as_bytes(), a.signing_key.serialize_pem().as_bytes()).unwrap();
    assert_eq!(presented(&cfg), a.cert.der().as_ref());
    handle.reload(b.cert.pem().as_bytes(), b.signing_key.serialize_pem().as_bytes()).unwrap();
    assert_eq!(presented(&cfg), b.cert.der().as_ref(), "the same listener configuration presents the new certificate");
    // A certificate with another certificate's key is refused; the current one stays.
    let e = handle.reload(a.cert.pem().as_bytes(), b.signing_key.serialize_pem().as_bytes()).unwrap_err();
    assert!(!e.is_empty());
    assert_eq!(presented(&cfg), b.cert.der().as_ref());
    assert!(handle.reload(b"not pem", b"not pem").is_err());
}
