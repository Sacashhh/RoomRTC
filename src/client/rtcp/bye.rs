use crate::client::rtcp::packet::{RtcpHeader, RtcpPacketType};

#[derive(Debug, Clone)]
pub struct ByePacket {
    pub header: RtcpHeader,
    pub ssrc: u32,
    pub reason: Option<String>,
}

impl ByePacket {
    ///Crea un paquete RTCP BYE listo para enviar
    pub fn new_bye(ssrc: u32, reason: Option<String>) -> Self {
        let reason_bytes = {
            let mut l = 0;
            if let Some(r) = &reason {
                l = r.len() + 1;
            }
            l
        };

        let total_bytes = 4 + 4 + reason_bytes;

        let length_words = total_bytes.div_ceil(4);
        let length = (length_words - 1) as u16;

        let header = RtcpHeader {
            version: 2,
            padding: false,
            report_count: 1,
            packet_type: RtcpPacketType::Bye,
            length,
        };

        ByePacket {
            header,
            ssrc,
            reason,
        }
    }

    /// Deserializa el paquete RTCP BYE desde bytes
    pub fn from_bytes(bytes: &[u8]) -> Self {
        if bytes.len() < 8 {
            return ByePacket {
                header: RtcpHeader {
                    version: 2,
                    padding: false,
                    report_count: 0,
                    packet_type: RtcpPacketType::Bye,
                    length: 0,
                },
                ssrc: 0,
                reason: None,
            };
        }

        let first = bytes[0];
        let version = first >> 6;
        let padding = ((first >> 5) & 1) == 1;
        let report_count = first & 0x1F;
        let length = u16::from_be_bytes([bytes[2], bytes[3]]);

        let ssrc = {
            let mut b = [0; 4];
            b.copy_from_slice(&bytes[4..8]);
            u32::from_be_bytes(b)
        };

        let mut reason = None;
        let mut offset: usize = 8;

        if bytes.len() > offset {
            let reason_len = bytes[offset] as usize;
            offset += 1;

            if bytes.len() >= offset + reason_len {
                let r = &bytes[offset..offset + reason_len];
                reason = Some(String::from_utf8_lossy(r).to_string());
            }
        }

        ByePacket {
            header: RtcpHeader {
                version,
                padding,
                report_count,
                packet_type: RtcpPacketType::Bye,
                length,
            },
            ssrc,
            reason,
        }
    }

    ///Serializa el paquete RTCP a bytes
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut bytes = Vec::new();

        let first_byte = (self.header.version << 6)
            | ((self.header.padding as u8) << 5)
            | (self.header.report_count & 0x1F);
        bytes.push(first_byte);

        bytes.push(self.header.packet_type as u8);

        bytes.extend_from_slice(&self.header.length.to_be_bytes());

        bytes.extend_from_slice(&self.ssrc.to_be_bytes());

        if let Some(reason) = &self.reason {
            let reason_bytes = reason.as_bytes();
            bytes.push(reason_bytes.len() as u8);
            bytes.extend_from_slice(reason_bytes);
            if bytes.len() % 4 != 0 {
                let padding = 4 - (bytes.len() % 4);
                bytes.extend(vec![0; padding]);
            }
        }
        bytes
    }
}

#[cfg(test)]
mod bye_tests {
    use super::*;

    #[test]
    fn test_bye_packet_new() {
        let packet = ByePacket::new_bye(1234, Some("Leaving".to_string()));
        assert_eq!(packet.ssrc, 1234);
        assert_eq!(packet.reason, Some("Leaving".to_string()));
        assert_eq!(packet.header.version, 2);
        assert_eq!(packet.header.report_count, 1);
        assert!(matches!(packet.header.packet_type, RtcpPacketType::Bye));
    }

    #[test]
    fn test_bye_packet_to_from_bytes() {
        let original = ByePacket::new_bye(5678, Some("Test Reason".to_string()));
        let bytes = original.to_bytes();
        let decoded = ByePacket::from_bytes(&bytes);

        assert_eq!(decoded.ssrc, 5678);
        assert_eq!(decoded.reason, Some("Test Reason".to_string()));
    }
}
