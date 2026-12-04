use crate::client::rtcp::packet::{RtcpHeader, RtcpPacketType};

/// Packet Picture Loss Indication (PLI)
/// RFC 4585 - Section 6.3.1
///
/// 0                   1                   2                   3
/// 0 1 2 3 4 5 6 7 8 9 0 1 2 3 4 5 6 7 8 9 0 1 2 3 4 5 6 7 8 9 0 1
/// +-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+
/// |V=2|P|   FMT=1 |   PT=206      |          length               |
/// +-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+
/// |                  SSRC of packet sender                        |
/// +-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+
/// |                  SSRC of media source                         |
/// +-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+
#[derive(Debug, Clone)]
pub struct PliPacket {
    pub header: RtcpHeader,
    pub sender_ssrc: u32,
    pub media_ssrc: u32,
}

impl PliPacket {
    pub fn new(sender_ssrc: u32, media_ssrc: u32) -> Self {
        PliPacket {
            header: RtcpHeader {
                version: 2,
                padding: false,
                report_count: 1, // FMT = 1 for PLI
                packet_type: RtcpPacketType::Psfb,
                length: 2, // (12 bytes / 4) - 1 = 2
            },
            sender_ssrc,
            media_ssrc,
        }
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(12);

        // Header
        // V=2, P=0, FMT=1 (stored in report_count)
        let first_byte = (2 << 6) | (1 & 0x1F);
        bytes.push(first_byte);
        bytes.push(self.header.packet_type as u8); // 206
        bytes.extend_from_slice(&self.header.length.to_be_bytes());

        // SSRCs
        bytes.extend_from_slice(&self.sender_ssrc.to_be_bytes());
        bytes.extend_from_slice(&self.media_ssrc.to_be_bytes());

        bytes
    }

    pub fn from_bytes(bytes: &[u8]) -> Self {
        if bytes.len() < 12 {
            // Return a default/empty packet if too short (should be handled by caller)
            return PliPacket::new(0, 0);
        }

        let first = bytes[0];
        let version = first >> 6;
        let padding = ((first >> 5) & 1) == 1;
        let fmt = first & 0x1F; // Should be 1 for PLI

        let length = u16::from_be_bytes([bytes[2], bytes[3]]);
        let sender_ssrc = u32::from_be_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]);
        let media_ssrc = u32::from_be_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]);

        PliPacket {
            header: RtcpHeader {
                version,
                padding,
                report_count: fmt,
                packet_type: RtcpPacketType::Psfb,
                length,
            },
            sender_ssrc,
            media_ssrc,
        }
    }
}

#[cfg(test)]
mod pli_tests {
    use super::*;

    #[test]
    fn test_pli_packet_new() {
        let packet = PliPacket::new(1234, 5678);
        assert_eq!(packet.sender_ssrc, 1234);
        assert_eq!(packet.media_ssrc, 5678);
        assert_eq!(packet.header.version, 2);
        assert_eq!(packet.header.report_count, 1);
        assert!(matches!(packet.header.packet_type, RtcpPacketType::Psfb));
    }

    #[test]
    fn test_pli_packet_to_from_bytes() {
        let original = PliPacket::new(1111, 2222);
        let bytes = original.to_bytes();
        let decoded = PliPacket::from_bytes(&bytes);

        assert_eq!(decoded.sender_ssrc, 1111);
        assert_eq!(decoded.media_ssrc, 2222);
    }
}
