use crate::logger::Logger;
use native_tls::{Identity, TlsAcceptor};
use std::fs::File;
use std::io::Read;

/// Crea un TlsAcceptor a partir de los archivos de certificado y clave privada
///
/// # Argumentos
/// * `cert_path` - Ruta al archivo del certificado (.pem)
/// * `key_path` - Ruta al archivo de la clave privada (.pem)
///
/// # Errores
/// Retorna error si:
/// - Los archivos no existen o no se pueden leer
/// - El formato de certificado/clave es inválido
/// - No se puede crear el TlsAcceptor
pub fn create_tls_acceptor(
    cert_path: &str,
    key_path: &str,
    logger: &Logger,
) -> Result<TlsAcceptor, Box<dyn std::error::Error>> {
    logger.info(format!("[TLS] Cargando certificado desde: {}", cert_path));
    logger.info(format!("[TLS] Cargando clave privada desde: {}", key_path));

    let mut cert_file = File::open(cert_path)?;
    let mut cert_bytes = Vec::new();
    cert_file.read_to_end(&mut cert_bytes)?;

    let mut key_file = File::open(key_path)?;
    let mut key_bytes = Vec::new();
    key_file.read_to_end(&mut key_bytes)?;

    let identity = Identity::from_pkcs8(&cert_bytes, &key_bytes)?;
    let acceptor = TlsAcceptor::new(identity)?;

    logger.info("[TLS] Configuración TLS cargada exitosamente".to_string());
    Ok(acceptor)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_create_tls_acceptor_missing_files() {
        let logger = Logger::new("tls_test", false).unwrap();
        let result = create_tls_acceptor("non_existent_cert.pem", "non_existent_key.pem", &logger);
        assert!(result.is_err());
    }
}
