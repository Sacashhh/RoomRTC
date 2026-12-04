use crate::client::{packets::rtp::RtpPacket, rtcp::packet::RtcpPacket};

/// Representa un paquete de red que puede ser RTP, RTCP o Data Channel
#[derive(Debug, Clone)]
pub enum NetworkPacket {
    Rtp(RtpPacket),
    Rtcp(RtcpPacket),
    DataChannel(Vec<u8>), // ← AGREGADO para soporte de Data Channel
}

impl NetworkPacket {
    /// Convierte el paquete a bytes para enviar por la red
    pub fn to_bytes(&self) -> Vec<u8> {
        match self {
            NetworkPacket::Rtp(rtp) => rtp.to_bytes(),
            NetworkPacket::Rtcp(rtcp) => rtcp.to_bytes(),
            NetworkPacket::DataChannel(data) => {
                // ✅ FIX: Validar tamaño ANTES de enviar
                if data.len() > 65535 {
                    eprintln!(
                        "[CRITICAL] DC payload too large: {} bytes (max 65535)",
                        data.len()
                    );
                    return Vec::new(); // No enviar
                }

                let mut bytes = Vec::with_capacity(3 + data.len());
                bytes.push(0xDC);
                let len = data.len() as u16;
                bytes.extend_from_slice(&len.to_be_bytes());
                bytes.extend_from_slice(data);
                bytes
            }
        }
    }

    /// ← AGREGADO: Verificar si un paquete es Data Channel
    pub fn is_data_channel(data: &[u8]) -> bool {
        !data.is_empty() && data[0] == 0xDC
    }

    /// ← AGREGADO: Extraer payload de un paquete Data Channel
    pub fn from_data_channel_bytes(data: &[u8]) -> Result<Vec<u8>, String> {
        if data.len() < 3 {
            return Err("Data Channel packet too short".to_string());
        }
        if data[0] != 0xDC {
            return Err("Not a Data Channel packet".to_string());
        }

        let len = u16::from_be_bytes([data[1], data[2]]) as usize;

        // ✅ FIX: Validar longitud declarada vs real
        if data.len() < 3 + len {
            return Err(format!(
                "Data Channel packet truncated: declared {} bytes, got {} bytes",
                len,
                data.len() - 3
            ));
        }

        // ✅ FIX: Solo extraer los bytes declarados
        Ok(data[3..3 + len].to_vec())
    }
}

#[cfg(test)]
mod network_tests {
    use super::*;

    #[test]
    fn test_is_data_channel() {
        assert!(NetworkPacket::is_data_channel(&[0xDC, 0x00, 0x01]));
        assert!(!NetworkPacket::is_data_channel(&[0x00, 0xDC, 0x01]));
        assert!(!NetworkPacket::is_data_channel(&[]));
    }

    #[test]
    fn test_to_bytes_data_channel() {
        let payload = vec![0x01, 0x02, 0x03];
        let packet = NetworkPacket::DataChannel(payload.clone());
        let bytes = packet.to_bytes();

        assert_eq!(bytes[0], 0xDC);
        assert_eq!(bytes[1], 0x00);
        assert_eq!(bytes[2], 0x03);
        assert_eq!(&bytes[3..], &payload[..]);
    }

    #[test]
    fn test_to_bytes_data_channel_too_large() {
        let payload = vec![0x00; 65536];
        let packet = NetworkPacket::DataChannel(payload);
        let bytes = packet.to_bytes();

        assert!(bytes.is_empty());
    }

    #[test]
    fn test_from_data_channel_bytes_valid() {
        let bytes = vec![0xDC, 0x00, 0x02, 0xFF, 0xAA];
        let result = NetworkPacket::from_data_channel_bytes(&bytes);

        assert!(result.is_ok());
        assert_eq!(result.unwrap(), vec![0xFF, 0xAA]);
    }

    #[test]
    fn test_from_data_channel_bytes_too_short() {
        let bytes = vec![0xDC, 0x00];
        let result = NetworkPacket::from_data_channel_bytes(&bytes);
        assert!(result.is_err());
    }

    #[test]
    fn test_from_data_channel_bytes_invalid_header() {
        let bytes = vec![0x00, 0x00, 0x02, 0xFF, 0xAA];
        let result = NetworkPacket::from_data_channel_bytes(&bytes);
        assert!(result.is_err());
    }

    #[test]
    fn test_from_data_channel_bytes_truncated() {
        let bytes = vec![0xDC, 0x00, 0x05, 0xFF, 0xAA]; // says length 5, but provides 2
        let result = NetworkPacket::from_data_channel_bytes(&bytes);
        assert!(result.is_err());
    }
}
