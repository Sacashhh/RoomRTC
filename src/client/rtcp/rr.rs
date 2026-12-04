use std::time::Instant;

use crate::client::rtcp::packet::{ReceptionReportBlock, RtcpHeader, RtcpPacketType};

#[derive(Debug, Clone)]
pub struct RemoteRtcpStats {
    pub base_seq: u32,
    pub highest_seq: u32,
    pub packets_received: u32,
    pub cumulative_lost: i32,
    pub jitter: u32,
    pub transit: i64,

    pub last_sr_ntp: u32,
    pub last_sr_arrival: Instant,

    pub clock_rate: u32,
    pub first_arrival: Instant,
    pub first_rtp_timestamp: u32,
}

#[derive(Debug, Clone)]
pub struct RrPacket {
    pub header: RtcpHeader,
    pub ssrc: u32,
    pub reports: Vec<ReceptionReportBlock>,
}

impl RrPacket {
    pub fn to_bytes(&self) -> Vec<u8> {
        let report_count = self.reports.len() as u8;

        let rtcp_body_len = 4 + 4 + 24 * self.reports.len();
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

        for rb in &self.reports {
            bytes.extend_from_slice(&rb.to_bytes());
        }

        debug_assert_eq!(bytes.len(), rtcp_body_len);
        bytes
    }

    pub fn from_bytes(bytes: &[u8]) -> Self {
        if bytes.len() < 8 {
            return RrPacket {
                header: RtcpHeader {
                    version: 2,
                    padding: false,
                    report_count: 0,
                    packet_type: RtcpPacketType::Rr,
                    length: 0,
                },
                ssrc: 0,
                reports: vec![],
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

        let mut idx = 8;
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

        RrPacket {
            header: RtcpHeader {
                version,
                padding,
                report_count,
                packet_type: RtcpPacketType::Rr,
                length,
            },
            ssrc,
            reports,
        }
    }
}

#[cfg(test)]
mod rr_tests {
    use super::*;

    #[test]
    fn test_rr_packet_to_from_bytes() {
        let rb = ReceptionReportBlock {
            ssrc: 9876,
            fraction_lost: 1,
            cumulative_lost: 2,
            highest_seq: 3,
            jitter: 4,
            lsr: 5,
            dlsr: 6,
        };

        let original = RrPacket {
            header: RtcpHeader {
                version: 2,
                padding: false,
                report_count: 1,
                packet_type: RtcpPacketType::Rr,
                length: 7,
            },
            ssrc: 1234,
            reports: vec![rb.clone()],
        };

        let bytes = original.to_bytes();
        let decoded = RrPacket::from_bytes(&bytes);

        assert_eq!(decoded.ssrc, 1234);
        assert_eq!(decoded.reports.len(), 1);
        assert_eq!(decoded.reports[0].ssrc, 9876);
        assert_eq!(decoded.reports[0].fraction_lost, 1);
        assert_eq!(decoded.reports[0].highest_seq, 3);
    }
}
