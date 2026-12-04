use dimpl::certificate::generate_self_signed_certificate;
use dimpl::DtlsCertificate;
use sha2::{Digest, Sha256};

#[derive(Clone, Debug)]
pub struct DtlsCertificateWrapper {
    pub cert: DtlsCertificate,
    pub fingerprint: String,
}

impl DtlsCertificateWrapper {
    pub fn generate() -> Result<Self, String> {
        // Genera par de claves + certificado X.509 auto-firmado usando dimpl
        let cert = generate_self_signed_certificate()
            .map_err(|e| format!("No se pudo generar certificado DTLS: {}", e))?;

        // Obtener certificado en DER para fingerprint
        let der = &cert.certificate;
        let mut hasher = Sha256::new();
        hasher.update(der);
        let hash = hasher.finalize();
        let fingerprint = hash
            .iter()
            .map(|b| format!("{:02X}", b))
            .collect::<Vec<_>>()
            .join(":");

        Ok(Self { cert, fingerprint })
    }
}

#[cfg(test)]
mod dtls_tests {
    use super::*;

    #[test]
    fn test_dtls_certificate_generate() {
        let cert_wrapper = DtlsCertificateWrapper::generate();
        assert!(cert_wrapper.is_ok());

        let wrapper = cert_wrapper.unwrap();
        assert!(!wrapper.fingerprint.is_empty());
        assert!(wrapper.fingerprint.contains(':'));
    }
}
