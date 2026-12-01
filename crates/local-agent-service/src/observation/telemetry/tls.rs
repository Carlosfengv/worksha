use axum_server::tls_rustls::RustlsConfig;
use local_agent_core::{observation::telemetry, providers::files};
use rcgen::{
    BasicConstraints, CertificateParams, CertifiedIssuer, ExtendedKeyUsagePurpose, IsCa, KeyPair,
    KeyUsagePurpose,
};
use serde::{Deserialize, Serialize};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};
use tokio_rustls::rustls::{
    self,
    pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer},
};
use zeroize::Zeroizing;

const ERROR: &str = "无法读取或生成遥测接收端证书";

#[derive(Serialize, Deserialize)]
struct Material {
    certificate: Vec<u8>,
    private_key: Zeroizing<Vec<u8>>,
    ca: String,
}

pub fn config(root: &Path, create: bool) -> Result<(RustlsConfig, PathBuf), &'static str> {
    let directory = telemetry::directory(root);
    let path = directory.join("tls.json");
    let ca_path = directory.join("otlp-ca.pem");
    let bytes = files::read(&path).map_err(|_| ERROR)?.bytes;
    let mut material = match bytes {
        Some(bytes) if bytes.len() <= 16_384 => {
            serde_json::from_slice::<Material>(&Zeroizing::new(bytes)).map_err(|_| ERROR)?
        }
        None if create => {
            let new = generate()?;
            let bytes = Zeroizing::new(serde_json::to_vec(&new).map_err(|_| ERROR)?);
            files::atomic_write_new_private(&path, &bytes).map_err(|_| ERROR)?;
            new
        }
        _ => return Err(ERROR),
    };
    match files::read(&ca_path).map_err(|_| ERROR)?.bytes {
        Some(bytes) if bytes == material.ca.as_bytes() => {}
        None if create => {
            files::atomic_write_new_private(&ca_path, material.ca.as_bytes()).map_err(|_| ERROR)?
        }
        _ => return Err(ERROR),
    }
    let server_key = PrivatePkcs8KeyDer::from(std::mem::take(&mut *material.private_key));
    let root = Arc::new(rustls::crypto::ring::default_provider());
    let mut config = rustls::ServerConfig::builder_with_provider(root)
        .with_safe_default_protocol_versions()
        .map_err(|_| ERROR)?
        .with_no_client_auth()
        .with_single_cert(
            vec![CertificateDer::from(material.certificate)],
            PrivateKeyDer::Pkcs8(server_key),
        )
        .map_err(|_| ERROR)?;
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    Ok((RustlsConfig::from_config(Arc::new(config)), ca_path))
}

fn generate() -> Result<Material, &'static str> {
    let mut ca = CertificateParams::default();
    ca.distinguished_name
        .push(rcgen::DnType::CommonName, "Worksha telemetry");
    ca.is_ca = IsCa::Ca(BasicConstraints::Constrained(0));
    ca.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];
    let ca_key = KeyPair::generate().map_err(|_| ERROR)?;
    let issuer = CertifiedIssuer::self_signed(ca, ca_key).map_err(|_| ERROR)?;
    let mut params = CertificateParams::new(vec!["127.0.0.1".into()]).map_err(|_| ERROR)?;
    params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
    params.key_usages = vec![KeyUsagePurpose::DigitalSignature];
    let key = KeyPair::generate().map_err(|_| ERROR)?;
    let certificate = params.signed_by(&key, &issuer).map_err(|_| ERROR)?;
    Ok(Material {
        certificate: certificate.der().to_vec(),
        private_key: Zeroizing::new(key.serialize_der()),
        ca: issuer.pem(),
    })
}
