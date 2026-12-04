use crate::client::rtcp::packet::{ReceptionReportBlock, RtcpHeader, RtcpPacketType};

#[derive(Debug, Default, Clone)]
pub struct LocalRtcpStats {
    pub packets_sent: u32,
    pub bytes_sent: u32,
    pub last_rtp_timestamp: u32,
}

#[derive(Debug, Clone)]
pub struct RtcpSenderInfo {
    pub ntp_timestamp: u64,
    pub rtp_timestamp: u32,
    pub packet_count: u32,
    pub octet_count: u32,
}

#[derive(Debug, Clone)]
pub struct SrPacket {
    pub header: RtcpHeader,
    pub ssrc: u32,
    pub sender_info: RtcpSenderInfo,
    pub reports: Vec<ReceptionReportBlock>,
}

impl SrPacket {
    pub fn to_bytes(&self) -> Vec<u8> {
        let report_count = self.reports.len() as u8;

        let rtcp_body_len = 4 + 4 + 20 + 24 * self.reports.len();
        debug_assert_eq!(rtcp_body_len % 4, 0);
        let length_words = (rtcp_body_len / 4) as u16;
        let length_field = length_words - 1;

        let mut header = self.header.clone();
        header.report_count = report_count;
        header.length = length_field;

        let mut bytes = Vec::with_capacity(rtcp_body_len);

        let first_byte =
            (header.version << 6) | ((header.padding as u8) << 5) | (header.report_count & 0x1F);
        bytes.push(first_byte);
        bytes.push(header.packet_type as u8);
        bytes.extend_from_slice(&header.length.to_be_bytes());

        bytes.extend_from_slice(&self.ssrc.to_be_bytes());

        bytes.extend_from_slice(&self.sender_info.ntp_timestamp.to_be_bytes());
        bytes.extend_from_slice(&self.sender_info.rtp_timestamp.to_be_bytes());
        bytes.extend_from_slice(&self.sender_info.packet_count.to_be_bytes());
        bytes.extend_from_slice(&self.sender_info.octet_count.to_be_bytes());

        for rb in &self.reports {
            bytes.extend_from_slice(&rb.to_bytes());
        }

        debug_assert_eq!(bytes.len(), rtcp_body_len);
        bytes
    }

    pub fn from_bytes(bytes: &[u8]) -> Self {
        if bytes.len() < 28 {
            return SrPacket {
                header: RtcpHeader {
                    version: 2,
                    padding: false,
                    report_count: 0,
                    packet_type: RtcpPacketType::Sr,
                    length: 0,
                },
                ssrc: 0,
                sender_info: RtcpSenderInfo {
                    ntp_timestamp: 0,
                    rtp_timestamp: 0,
                    packet_count: 0,
                    octet_count: 0,
                },
                reports: vec![],
            };
        }

        let first = bytes[0];
        let version = first >> 6;
        let padding = ((first >> 5) & 1) == 1;
        let report_count = first & 0x1F;

        let length = u16::from_be_bytes([bytes[2], bytes[3]]);

        let mut idx = 4;

        let ssrc = {
            let mut b = [0; 4];
            b.copy_from_slice(&bytes[idx..idx + 4]);
            u32::from_be_bytes(b)
        };
        idx += 4;

        let ntp_timestamp = {
            let mut b = [0; 8];
            b.copy_from_slice(&bytes[idx..idx + 8]);
            u64::from_be_bytes(b)
        };
        idx += 8;

        let rtp_timestamp = {
            let mut b = [0; 4];
            b.copy_from_slice(&bytes[idx..idx + 4]);
            u32::from_be_bytes(b)
        };
        idx += 4;

        let packet_count = {
            let mut b = [0; 4];
            b.copy_from_slice(&bytes[idx..idx + 4]);
            u32::from_be_bytes(b)
        };
        idx += 4;

        let octet_count = {
            let mut b = [0; 4];
            b.copy_from_slice(&bytes[idx..idx + 4]);
            u32::from_be_bytes(b)
        };
        idx += 4;

        let sender_info = RtcpSenderInfo {
            ntp_timestamp,
            rtp_timestamp,
            packet_count,
            octet_count,
        };

        let mut reports = Vec::new();

        for _ in 0..report_count {
            if idx + 24 > bytes.len() {
                break;
            }

            let ssrc_rb = {
                let mut b = [0; 4];
                b.copy_from_slice(&bytes[idx..idx + 4]);
                u32::from_be_bytes(b)
            };

            let highest_seq = {
                let mut b = [0; 4];
                b.copy_from_slice(&bytes[idx + 8..idx + 12]);
                u32::from_be_bytes(b)
            };

            let jitter = {
                let mut b = [0; 4];
                b.copy_from_slice(&bytes[idx + 12..idx + 16]);
                u32::from_be_bytes(b)
            };

            let lsr = {
                let mut b = [0; 4];
                b.copy_from_slice(&bytes[idx + 16..idx + 20]);
                u32::from_be_bytes(b)
            };

            let dlsr = {
                let mut b = [0; 4];
                b.copy_from_slice(&bytes[idx + 20..idx + 24]);
                u32::from_be_bytes(b)
            };

            let rb = ReceptionReportBlock {
                ssrc: ssrc_rb,
                fraction_lost: bytes[idx + 4],
                cumulative_lost: (((bytes[idx + 5] as i32) << 16)
                    | ((bytes[idx + 6] as i32) << 8)
                    | (bytes[idx + 7] as i32)),
                highest_seq,
                jitter,
                lsr,
                dlsr,
            };

            reports.push(rb);
            idx += 24;
        }

        SrPacket {
            header: RtcpHeader {
                version,
                padding,
                report_count,
                packet_type: RtcpPacketType::Sr,
                length,
            },
            ssrc,
            sender_info,
            reports,
        }
    }
}

#[cfg(test)]
mod sr_tests {
    use super::*;

    #[test]
    fn test_sr_packet_to_from_bytes() {
        let sender_info = RtcpSenderInfo {
            ntp_timestamp: 112233,
            rtp_timestamp: 445566,
            packet_count: 100,
            octet_count: 200,
        };

        let original = SrPacket {
            header: RtcpHeader {
                version: 2,
                padding: false,
                report_count: 0,
                packet_type: RtcpPacketType::Sr,
                length: 6,
            },
            ssrc: 9999,
            sender_info,
            reports: vec![],
        };

        let bytes = original.to_bytes();
        let decoded = SrPacket::from_bytes(&bytes);

        assert_eq!(decoded.ssrc, 9999);
        assert_eq!(decoded.sender_info.ntp_timestamp, 112233);
        assert_eq!(decoded.sender_info.rtp_timestamp, 445566);
        assert_eq!(decoded.sender_info.packet_count, 100);
        assert_eq!(decoded.sender_info.octet_count, 200);
        assert_eq!(decoded.reports.len(), 0);
    }
}
