use crate::errors::Error;
use std::sync::atomic::{AtomicU16, AtomicU32, Ordering};

// https://datatracker.ietf.org/doc/html/rfc3550#section-5
#[derive(Debug, Clone)]
pub struct RtpHeader {
    /// Version del protocol (2 bits)
    pub version: u8,
    /// Si el header tiene padding o no (1 bit)
    pub padding: bool,
    /// Si tiene alguna extension o no (1 bit)
    pub extension: bool,
    /// Cuenta la cantidad de mezclas de fuentes (4 bits)
    pub csrc_count: u8,
    /// Si existe un marker para ver donde termina o empieza un nuevo frame (1 bit)
    pub marker: bool,
    /// Identifica el tipo de payload que va a tener (7 bits)
    pub payload_type: u8,
    /// Numero incremental por cada paquete RTP enviado (16 bits)
    pub sequence_number: u16,
    /// Momento de reproducción de los paquetes (32 bits)
    pub timestamp: u32,
    /// Numero identificador del emisor (32 bits)
    pub ssrc: u32,
}

impl RtpHeader {
    pub fn new(sequence_number: u16, timestamp: u32, ssrc: u32) -> Self {
        RtpHeader {
            version: 2,
            padding: false,
            extension: false,
            csrc_count: 0,
            marker: false,
            payload_type: 96, // Dynamic payload type para datos de aplicación
            sequence_number,
            timestamp,
            ssrc,
        }
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut header = Vec::new();

        // Byte 0: V(2) | P(1) | X(1) | CC(4)
        let b0 = (self.version << 6)
            | ((self.padding as u8) << 5)
            | ((self.extension as u8) << 4)
            | (self.csrc_count & 0b0000_1111);

        // Byte 1: M(1) | PT(7)
        let b1 = ((self.marker as u8) << 7) | (self.payload_type & 0b0111_1111);

        header.push(b0);
        header.push(b1);

        // Sequence number (2 bytes)
        header.extend_from_slice(&self.sequence_number.to_be_bytes());

        // Timestamp (4 bytes)
        header.extend_from_slice(&self.timestamp.to_be_bytes());

        // SSRC (4 bytes)
        header.extend_from_slice(&self.ssrc.to_be_bytes());

        header
    }
}

#[derive(Debug, Clone)]
pub struct RtpPacket {
    pub header: RtpHeader,
    pub payload: Vec<u8>,
}

impl RtpPacket {
    pub fn new(sequence_number: u16, timestamp: u32, ssrc: u32, payload: Vec<u8>) -> Self {
        let header = RtpHeader::new(sequence_number, timestamp, ssrc);
        RtpPacket { header, payload }
    }

    /// Convierte el paquete RTP a bytes listos para enviar
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut rtp_packet = Vec::new();

        // Byte 0: V(2) | P(1) | X(1) | CC(4)
        let b0 = (self.header.version << 6)
            | ((self.header.padding as u8) << 5)
            | ((self.header.extension as u8) << 4)
            | (self.header.csrc_count & 0b0000_1111);

        // Byte 1: M(1) | PT(7)
        let b1 = ((self.header.marker as u8) << 7) | (self.header.payload_type & 0b0111_1111);

        rtp_packet.push(b0);
        rtp_packet.push(b1);

        // Sequence number (2 bytes)
        rtp_packet.extend_from_slice(&self.header.sequence_number.to_be_bytes());

        // Timestamp (4 bytes)
        rtp_packet.extend_from_slice(&self.header.timestamp.to_be_bytes());

        // SSRC (4 bytes)
        rtp_packet.extend_from_slice(&self.header.ssrc.to_be_bytes());

        // Payload
        rtp_packet.extend_from_slice(&self.payload);

        rtp_packet
    }

    /// Recibe los bytes y devuelve un paquete Rtp
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, Error> {
        if bytes.len() < 12 {
            return Err(Error::CriticalIO(String::from(
                "Paquete RTP demasiado corto (mínimo 12 bytes)",
            )));
        }

        let b0 = bytes[0];
        let b1 = bytes[1];

        // Extraer campos del primer byte
        let version = b0 >> 6;
        let padding = (b0 & 0b0010_0000) != 0;
        let extension = (b0 & 0b0001_0000) != 0;
        let csrc_count = b0 & 0b0000_1111;

        // Extraer campos del segundo byte
        let marker = (b1 & 0b1000_0000) != 0;
        let payload_type = b1 & 0b0111_1111;

        // Extraer sequence number
        let sequence_number = u16::from_be_bytes([bytes[2], bytes[3]]);

        // Extraer timestamp
        let timestamp = u32::from_be_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]);

        // Extraer SSRC
        let ssrc = u32::from_be_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]);

        // El payload empieza desde el byte 12
        let payload = bytes[12..].to_vec();

        let header = RtpHeader {
            version,
            padding,
            extension,
            csrc_count,
            marker,
            payload_type,
            sequence_number,
            timestamp,
            ssrc,
        };

        Ok(RtpPacket { header, payload })
    }

    /// Verifica si un paquete de bytes es RTP válido
    pub fn is_rtp(bytes: &[u8]) -> bool {
        if bytes.len() < 12 {
            return false;
        }

        let version = bytes[0] >> 6;
        if version != 2 {
            return false;
        }

        let pt = bytes[1] & 0x7F; // RTCP usa valores > 127 si se interpretara igual

        // RTP usa payload types fuera del rango RTCP
        !(200..=204).contains(&pt)
    }
}

/// Sesión RTP que mantiene el estado para enviar/recibir paquetes
pub struct RtpSession {
    ssrc: u32,
    sequence_number: AtomicU16,
    timestamp: AtomicU32,
    clock_rate: u32, // Hz - para calcular timestamps
}

impl RtpSession {
    /// Crea una nueva sesión RTP
    pub fn new(ssrc: u32, clock_rate: u32) -> Self {
        RtpSession {
            ssrc,
            sequence_number: AtomicU16::new(rand::random_u16()),
            timestamp: AtomicU32::new(0),
            clock_rate,
        }
    }

    /// Genera un SSRC aleatorio basado en timestamp y otras fuentes de entropía
    pub fn generate_ssrc() -> u32 {
        use std::time::{SystemTime, UNIX_EPOCH};

        let nanos = match SystemTime::now().duration_since(UNIX_EPOCH) {
            Ok(d) => d.as_nanos(),
            Err(_) => 0,
        };
        // Mezclar varios componentes para generar SSRC único
        ((nanos & 0xFFFFFFFF) as u32)
            .wrapping_mul(2654435761) // Número primo para mejor distribución
            .wrapping_add(rand::random_u32())
    }

    /// Crea un paquete RTP con el payload dado
    pub fn create_packet(&self, payload: Vec<u8>) -> RtpPacket {
        let seq = self.sequence_number.fetch_add(1, Ordering::SeqCst);
        let ts = self.timestamp.load(Ordering::SeqCst);

        RtpPacket::new(seq, ts, self.ssrc, payload)
    }

    /// Avanza el timestamp según el tiempo transcurrido
    /// duration_ms: duración en milisegundos desde el último paquete
    pub fn advance_timestamp(&self, duration_ms: u32) {
        let increment = (self.clock_rate * duration_ms) / 1000;
        self.timestamp.fetch_add(increment, Ordering::SeqCst);
    }

    /// Obtiene el sequence number actual sin incrementarlo
    pub fn current_sequence(&self) -> u16 {
        self.sequence_number.load(Ordering::SeqCst)
    }

    /// Obtiene el timestamp actual
    pub fn current_timestamp(&self) -> u32 {
        self.timestamp.load(Ordering::SeqCst)
    }

    /// Obtiene el SSRC de esta sesión
    pub fn ssrc(&self) -> u32 {
        self.ssrc
    }
}

mod rand {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    fn xorshift_state() -> u64 {
        let nanos = match SystemTime::now().duration_since(UNIX_EPOCH) {
            Ok(d) => d.as_nanos(),
            Err(_) => 0,
        };

        let counter = COUNTER.fetch_add(1, Ordering::SeqCst);
        let ptr = &counter as *const _ as u64;

        nanos as u64 ^ counter ^ ptr
    }

    pub fn random_u16() -> u16 {
        let mut x = xorshift_state();
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        (x & 0xFFFF) as u16
    }

    pub fn random_u32() -> u32 {
        let mut x = xorshift_state();
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        (x & 0xFFFFFFFF) as u32
    }
}

#[cfg(test)]
mod rtp_tests {
    use super::*;

    #[test]
    fn test_rtp_header_new() {
        let header = RtpHeader::new(100, 8000, 12345);

        assert_eq!(header.version, 2);
        assert!(!header.padding);
        assert!(!header.extension);
        assert_eq!(header.csrc_count, 0);
        assert!(!header.marker);
        assert_eq!(header.payload_type, 96);
        assert_eq!(header.sequence_number, 100);
        assert_eq!(header.timestamp, 8000);
        assert_eq!(header.ssrc, 12345);
    }

    #[test]
    fn test_rtp_header_default_values() {
        let header = RtpHeader::new(0, 0, 0);

        assert_eq!(header.version, 2);
        assert_eq!(header.payload_type, 96);
        assert!(!header.padding);
        assert!(!header.extension);
        assert!(!header.marker);
    }

    #[test]
    fn test_rtp_packet_new() {
        let payload = vec![1, 2, 3, 4, 5];
        let packet = RtpPacket::new(42, 1000, 999, payload.clone());

        assert_eq!(packet.header.sequence_number, 42);
        assert_eq!(packet.header.timestamp, 1000);
        assert_eq!(packet.header.ssrc, 999);
        assert_eq!(packet.payload, payload);
    }

    #[test]
    fn test_rtp_packet_to_bytes() {
        let payload = vec![0xAA, 0xBB, 0xCC];
        let packet = RtpPacket::new(1, 2000, 3000, payload);

        let bytes = packet.to_bytes();

        // 12 bytes de header + 3 bytes de payload
        assert_eq!(bytes.len(), 15);
        assert_eq!(bytes[0] >> 6, 2);
        assert_eq!(bytes[1] & 0b0111_1111, 96);
        assert_eq!(&bytes[12..], &[0xAA, 0xBB, 0xCC]);
    }

    #[test]
    fn test_rtp_packet_to_bytes_sequence_number() {
        let packet = RtpPacket::new(0x1234, 0, 0, vec![]);
        let bytes = packet.to_bytes();

        let seq = u16::from_be_bytes([bytes[2], bytes[3]]);
        assert_eq!(seq, 0x1234);
    }

    #[test]
    fn test_rtp_packet_to_bytes_timestamp() {
        let packet = RtpPacket::new(0, 0x12345678, 0, vec![]);
        let bytes = packet.to_bytes();

        let timestamp = u32::from_be_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]);
        assert_eq!(timestamp, 0x12345678);
    }

    #[test]
    fn test_rtp_packet_to_bytes_ssrc() {
        let packet = RtpPacket::new(0, 0, 0x87654321, vec![]);
        let bytes = packet.to_bytes();

        let ssrc = u32::from_be_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]);
        assert_eq!(ssrc, 0x87654321);
    }

    #[test]
    fn test_rtp_packet_from_bytes_valid() {
        let payload = vec![0x11, 0x22, 0x33];
        let original_packet = RtpPacket::new(100, 5000, 9999, payload.clone());
        let bytes = original_packet.to_bytes();

        // Reemplazo assert por expect
        let parsed_packet = RtpPacket::from_bytes(&bytes).expect("Debe parsear paquete válido");

        assert_eq!(parsed_packet.header.version, 2);
        assert_eq!(parsed_packet.header.sequence_number, 100);
        assert_eq!(parsed_packet.header.timestamp, 5000);
        assert_eq!(parsed_packet.header.ssrc, 9999);
        assert_eq!(parsed_packet.payload, payload);
    }

    #[test]
    fn test_rtp_packet_from_bytes_too_short() {
        let short_bytes = vec![0x80, 0x60, 0x00, 0x01];
        let result = RtpPacket::from_bytes(&short_bytes);
        assert!(result.is_err());
    }

    #[test]
    fn test_rtp_packet_from_bytes_minimum_size() {
        let min_bytes = vec![
            0x80, 0x60, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        ];

        let result = RtpPacket::from_bytes(&min_bytes);
        assert!(result.is_ok());

        let packet = result.expect("Paquete mínimo debe ser válido");
        assert!(packet.payload.is_empty());
    }

    #[test]
    fn test_rtp_packet_roundtrip() {
        let original_payload = vec![1, 2, 3, 4, 5, 6, 7, 8, 9, 10];
        let original = RtpPacket::new(777, 123456, 999888, original_payload.clone());

        let bytes = original.to_bytes();
        let parsed = RtpPacket::from_bytes(&bytes).expect("Roundtrip debe funcionar");

        assert_eq!(parsed.header.version, original.header.version);
        assert_eq!(
            parsed.header.sequence_number,
            original.header.sequence_number
        );
        assert_eq!(parsed.header.timestamp, original.header.timestamp);
        assert_eq!(parsed.header.ssrc, original.header.ssrc);
        assert_eq!(parsed.payload, original_payload);
    }

    #[test]
    fn test_rtp_packet_is_rtp_valid() {
        let packet = RtpPacket::new(1, 2, 3, vec![]);
        let bytes = packet.to_bytes();
        assert!(RtpPacket::is_rtp(&bytes));
    }

    #[test]
    fn test_rtp_packet_is_rtp_invalid_version() {
        let invalid = vec![
            0x40, 0x60, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        ];
        assert!(!RtpPacket::is_rtp(&invalid));
    }

    #[test]
    fn test_rtp_packet_is_rtp_too_short() {
        let short = vec![0x80, 0x60, 0x00, 0x01];
        assert!(!RtpPacket::is_rtp(&short));
    }

    #[test]
    fn test_rtp_packet_marker_bit() {
        let mut packet = RtpPacket::new(1, 2, 3, vec![]);
        packet.header.marker = true;

        let bytes = packet.to_bytes();
        let parsed = RtpPacket::from_bytes(&bytes).expect("Parsing failed");

        assert!(parsed.header.marker);
    }

    #[test]
    fn test_rtp_session_new() {
        let session = RtpSession::new(12345, 8000);

        assert_eq!(session.ssrc(), 12345);
        assert_eq!(session.clock_rate, 8000);
        assert_eq!(session.current_timestamp(), 0);
    }

    #[test]
    fn test_rtp_session_generate_ssrc_uniqueness() {
        let ssrc1 = RtpSession::generate_ssrc();
        let ssrc2 = RtpSession::generate_ssrc();
        let ssrc3 = RtpSession::generate_ssrc();

        assert_ne!(ssrc1, ssrc2);
        assert_ne!(ssrc2, ssrc3);
        assert_ne!(ssrc1, ssrc3);
    }

    #[test]
    fn test_rtp_session_create_packet() {
        let session = RtpSession::new(999, 8000);
        let payload = vec![0xAA, 0xBB, 0xCC];

        let packet = session.create_packet(payload.clone());

        assert_eq!(packet.header.ssrc, 999);
        assert_eq!(packet.payload, payload);
        assert!(packet.header.sequence_number > 0);
    }

    #[test]
    fn test_rtp_session_sequence_increment() {
        let session = RtpSession::new(111, 8000);

        let packet1 = session.create_packet(vec![1]);
        let packet2 = session.create_packet(vec![2]);
        let packet3 = session.create_packet(vec![3]);

        assert_eq!(
            packet2.header.sequence_number,
            packet1.header.sequence_number + 1
        );
        assert_eq!(
            packet3.header.sequence_number,
            packet2.header.sequence_number + 1
        );
    }
}
