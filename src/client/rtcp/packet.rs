use std::time::Instant;

use crate::client::peer::PeerInfo;
use crate::client::rtcp::bye::ByePacket;
use crate::client::rtcp::pli::PliPacket;
use crate::client::rtcp::rr::{RemoteRtcpStats, RrPacket};
use crate::client::rtcp::sr::SrPacket;
use crate::logger::Logger;

///Tipos de paquetes RTCP según RFC 3550
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RtcpPacketType {
    Sr = 200,   // Sender Report
    Rr = 201,   // Receiver Report
    Bye = 203,  // Goodbye
    Psfb = 206, // Payload Specific Feedback Message (RFC 4585)
}

/// TODO: documentar
#[derive(Debug, Clone)]
pub struct ReceptionReportBlock {
    pub ssrc: u32,            // SSRC del emisor al que se refiere este reporte
    pub fraction_lost: u8,    // pérdidas en el último intervalo (0..255)
    pub cumulative_lost: i32, // perdidos totales desde el inicio (signed 24 bits)
    pub highest_seq: u32,     // sequence number más alto recibido
    pub jitter: u32,          // jitter calculado
    pub lsr: u32,             // "Last SR" recibido de ese peer (NTP compactado)
    pub dlsr: u32,            // Delay desde el último SR en unidades de 1/65536 segundos
}

impl ReceptionReportBlock {
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(24);

        // SSRC
        bytes.extend_from_slice(&self.ssrc.to_be_bytes());

        // fraction_lost (1 byte) + cumulative_lost (24 bits con signo)
        bytes.push(self.fraction_lost);

        // cumulative_lost es un entero de 24 bits con signo (−2^23 .. 2^23−1)
        let clamped = self.cumulative_lost.clamp(-8_388_608, 8_388_607); //  2^23 - 1

        let lost_24 = clamped & 0x00FF_FFFF;
        bytes.push((lost_24 >> 16) as u8);
        bytes.push((lost_24 >> 8) as u8);
        bytes.push(lost_24 as u8);

        // highest_seq
        bytes.extend_from_slice(&self.highest_seq.to_be_bytes());
        // jitter
        bytes.extend_from_slice(&self.jitter.to_be_bytes());
        // lsr
        bytes.extend_from_slice(&self.lsr.to_be_bytes());
        // dlsr
        bytes.extend_from_slice(&self.dlsr.to_be_bytes());

        debug_assert_eq!(bytes.len(), 24);
        bytes
    }
}

///Cabecera genérica de RTCP (común a todos los tipos)
#[derive(Debug, Clone)]
pub struct RtcpHeader {
    pub version: u8, // normalmente 2
    pub padding: bool,
    pub report_count: u8, // número de bloques de reporte o SSRCs
    pub packet_type: RtcpPacketType,
    pub length: u16, // longitud en palabras de 32 bits menos 1
}

///Paquete RTCP genérico (por ahora solo usamos BYE)
#[derive(Debug, Clone)]
pub enum RtcpPacket {
    Sr(SrPacket),
    Rr(RrPacket),
    Bye(ByePacket),
    Pli(PliPacket),
}

impl RtcpPacket {
    pub fn new_bye(ssrc: u32, reason: Option<String>) -> Self {
        RtcpPacket::Bye(ByePacket::new_bye(ssrc, reason))
    }

    pub fn is_rtcp(bytes: &[u8]) -> bool {
        if bytes.len() < 4 {
            // No logueamos error aquí porque el router prueba varios protocolos
            return false;
        }

        let version = bytes[0] >> 6;
        if version != 2 {
            return false;
        }

        let pt = bytes[1];
        (200..=206).contains(&pt)
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        match self {
            RtcpPacket::Sr(sr_packet) => sr_packet.to_bytes(),
            RtcpPacket::Rr(rr_packet) => rr_packet.to_bytes(),
            RtcpPacket::Bye(bye_packet) => bye_packet.to_bytes(),
            RtcpPacket::Pli(pli_packet) => pli_packet.to_bytes(),
        }
    }

    pub fn from_bytes(bytes: &[u8], logger: &Logger) -> Self {
        if bytes.len() < 4 {
            logger.error("[RTCP] Paquete muy corto".to_string());
            return RtcpPacket::Rr(RrPacket {
                header: RtcpHeader {
                    version: 2,
                    padding: false,
                    report_count: 0,
                    packet_type: RtcpPacketType::Rr,
                    length: 0,
                },
                ssrc: 0,
                reports: vec![],
            });
        }

        let pt = bytes[1];

        match pt {
            200 => RtcpPacket::Sr(SrPacket::from_bytes(bytes)),
            201 => RtcpPacket::Rr(RrPacket::from_bytes(bytes)),
            203 => RtcpPacket::Bye(ByePacket::from_bytes(bytes)),
            206 => RtcpPacket::Pli(PliPacket::from_bytes(bytes)),
            _ => {
                logger.error(format!("[RTCP] Packet RTCP desconocido tipo {}", pt));
                RtcpPacket::Rr(RrPacket::from_bytes(bytes))
            }
        }
    }
}

pub fn update_remote_rtcp_stats(
    stats: &mut RemoteRtcpStats,
    seq: u16,
    timestamp: u32,
    arrival: Instant,
) {
    // 1) Paquetes recibidos
    stats.packets_received = stats.packets_received.wrapping_add(1);

    // 2) Highest sequence con manejo de rollover
    let seq_u32 = seq as u32;
    let prev_highest = stats.highest_seq & 0xFFFF; // últimos 16 bits
    let prev_cycles = stats.highest_seq >> 16; // ciclos anteriores

    let cycles = if prev_highest > 32768 && seq_u32 < prev_highest - 32768 {
        // Rollover detectado
        prev_cycles + 1
    } else if seq_u32 < prev_highest && prev_highest - seq_u32 < 32768 {
        // Paquete fuera de orden
        prev_cycles
    } else {
        prev_cycles
    };

    let extended_seq = (cycles << 16) | seq_u32;

    if extended_seq > stats.highest_seq {
        stats.highest_seq = extended_seq;
    }

    // 3) JITTER (RFC 3550)
    let arrival_secs =
        (arrival.duration_since(stats.first_arrival).as_nanos() as f64) / 1_000_000_000.0;
    let arrival_rtp = (arrival_secs * stats.clock_rate as f64) as i64;

    let transit = arrival_rtp - timestamp as i64;

    let d = transit - stats.transit;
    stats.transit = transit;

    let jitter_i64 = stats.jitter as i64;
    let new_jitter = jitter_i64 + ((d.abs() - jitter_i64) / 16);
    stats.jitter = new_jitter.clamp(0, u32::MAX as i64) as u32;

    // 4) CUMULATIVE LOST
    let expected = stats
        .highest_seq
        .wrapping_sub(stats.base_seq)
        .wrapping_add(1);

    let lost_i64 = expected as i64 - stats.packets_received as i64;

    stats.cumulative_lost = lost_i64.clamp(-8_388_608, 8_388_607) as i32;
}

pub fn now_ntp() -> u64 {
    let unix = match std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH) {
        Ok(d) => d,
        Err(_) => std::time::Duration::from_secs(0),
    };

    let seconds = unix.as_secs() + 2_208_988_800; // offset NTP
    let fraction = ((unix.subsec_nanos() as u64) << 32) / 1_000_000_000;

    (seconds << 32) | fraction
}

pub fn compute_dlsr(stats: &RemoteRtcpStats) -> u32 {
    let delay = Instant::now().saturating_duration_since(stats.last_sr_arrival);
    let secs = delay.as_secs();
    let subsec = delay.subsec_nanos() as u64;

    // delay en unidades de 1/65536 segundos
    let dlsr = (secs * 65_536) + ((subsec * 65_536) / 1_000_000_000);

    dlsr.min(u32::MAX as u64) as u32
}

pub fn calc_fraction_lost(stats: &RemoteRtcpStats) -> u8 {
    let expected = stats.highest_seq - stats.base_seq + 1;
    if expected == 0 {
        return 0;
    }

    let lost = expected.saturating_sub(stats.packets_received);
    ((lost * 256) / expected).min(255) as u8
}

pub fn build_reception_reports(peer: &PeerInfo) -> Vec<ReceptionReportBlock> {
    let mut blocks = Vec::new();

    for (ssrc, stats) in &peer.remote_stats {
        blocks.push(ReceptionReportBlock {
            ssrc: *ssrc,
            fraction_lost: calc_fraction_lost(stats),
            cumulative_lost: stats.cumulative_lost,
            highest_seq: stats.highest_seq,
            jitter: stats.jitter,
            lsr: stats.last_sr_ntp,
            dlsr: compute_dlsr(stats),
        });
    }

    blocks
}

//     ///Prueba que se pueda reconstruir correctamente un paquete desde bytes
//     #[test]
//     fn test_from_bytes() {
//         let original = RtcpPacket::new_bye(0x55667788, None);
//         let bytes = original.to_bytes();
//         let parsed = RtcpPacket::from_bytes(&bytes);

//         assert_eq!(parsed.header.version, 2);
//         assert_eq!(parsed.header.packet_type, RtcpPacketType::Bye);
//         assert_eq!(parsed.ssrc, 0x55667788);
//         assert_eq!(parsed.reason, None);
//     }

//     ///Verifica que la detección de paquete RTCP funcione correctamente.
//     #[test]
//     fn test_is_rtcp_valid_and_invalid() {
//         let packet = RtcpPacket::new_bye(0xDEADBEEF, None);
//         let bytes = packet.to_bytes();

//         assert!(RtcpPacket::is_rtcp(&bytes));

//         let mut invalid_bytes = bytes.clone();
//         invalid_bytes[0] = 0b00000001;
//         assert!(!RtcpPacket::is_rtcp(&invalid_bytes));

//         let short = vec![1, 2];
//         assert!(!RtcpPacket::is_rtcp(&short));
//     }

//     ///Test del envío real usando un socket UDP local
//     #[test]
//     fn test_send_bye_over_udp() {
//         let recv_socket = UdpSocket::bind("127.0.0.1:0");
//         let local_addr = recv_socket.local_addr();

//         let send_socket = UdpSocket::bind("127.0.0.1:0");

//         send_bye(
//             &send_socket,
//             &local_addr.to_string(),
//             0x10203040,
//             Some("Test".into()),
//         );

//         let mut buf = [0u8; 1500];
//         let (size, _) = recv_socket.recv_from(&mut buf);
//         let received = &buf[..size];

//         assert!(RtcpPacket::is_rtcp(received));

//         let parsed = RtcpPacket::from_bytes(received);
//         assert_eq!(parsed.ssrc, 0x10203040);
//         assert_eq!(parsed.reason, Some("Test".into()));
//     }
// }
