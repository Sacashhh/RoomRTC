use std::{
    net::SocketAddr,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, RecvTimeoutError, Sender},
        Arc,
    },
    thread,
    time::{Duration, Instant},
};

use crate::sync_utils::secure_lock;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::SampleFormat;

use opus::{Application, Channels, Decoder as OpusDecoder, Encoder as OpusEncoder};

use crate::{
    client::{
        call::audio_jitter_buffer::AudioJitterBuffer,
        packets::rtp::{RtpPacket, RtpSession},
        peer::SharedPeerState,
        rtcp::{packet::update_remote_rtcp_stats, rr::RemoteRtcpStats},
    },
    logger::Logger,
};

use crate::client::packets::network::NetworkPacket;

const AUDIO_FRAME_SIZE: usize = 960; // 20 ms @ 48kHz mono

//
// =====================
// Captura y encode
// =====================
//

// Captura de micrófono → PCM i16
pub fn audio_capture_thread(
    running: Arc<AtomicBool>,
    audio_muted: Arc<AtomicBool>,
    pcm_tx: Sender<Vec<i16>>,
    logger: Logger,
) {
    let running_cb = Arc::clone(&running);
    let muted_cb = Arc::clone(&audio_muted);

    thread::spawn(move || {
        let mut pcm_buffer: Vec<i16> = Vec::with_capacity(AUDIO_FRAME_SIZE * 2);

        let host = cpal::default_host();
        let device = match host.default_input_device() {
            Some(d) => d,
            None => {
                logger.error("[AUDIO] No input device".to_string());
                return;
            }
        };

        let config = match device.default_input_config() {
            Ok(c) => c,
            Err(e) => {
                logger.error(format!(
                    "[AUDIO] No se pudo obtener config de entrada: {}",
                    e
                ));
                return;
            }
        };

        let sample_format = config.sample_format();
        let config: cpal::StreamConfig = config.into();

        let err_fn = |err| eprintln!("[AUDIO] input error: {:?}", err);

        logger.info(format!(
            "[AUDIO] Input dev: {:?}, Format: {:?}",
            match device.name() {
                Ok(n) => n,
                Err(_) => String::from("Unknown"),
            },
            sample_format
        ));

        let stream = match sample_format {
            SampleFormat::I16 => device.build_input_stream(
                &config,
                move |data: &[i16], _| {
                    if !running_cb.load(Ordering::SeqCst) {
                        return;
                    }

                    if muted_cb.load(Ordering::SeqCst) {
                        pcm_buffer.extend(std::iter::repeat_n(0i16, data.len()));
                    } else {
                        pcm_buffer.extend_from_slice(data);
                    }

                    while pcm_buffer.len() >= AUDIO_FRAME_SIZE {
                        let frame: Vec<i16> = pcm_buffer.drain(..AUDIO_FRAME_SIZE).collect();
                        let _ = pcm_tx.send(frame);
                    }
                },
                err_fn,
                None,
            ),

            SampleFormat::F32 => device.build_input_stream(
                &config,
                move |data: &[f32], _| {
                    if !running_cb.load(Ordering::SeqCst) {
                        return;
                    }

                    if muted_cb.load(Ordering::SeqCst) {
                        pcm_buffer.extend(std::iter::repeat_n(0i16, data.len()));
                    } else {
                        pcm_buffer.extend(
                            data.iter()
                                .map(|&s| (s.clamp(-1.0, 1.0) * i16::MAX as f32) as i16),
                        );
                    }

                    while pcm_buffer.len() >= AUDIO_FRAME_SIZE {
                        let frame: Vec<i16> = pcm_buffer.drain(..AUDIO_FRAME_SIZE).collect();
                        let _ = pcm_tx.send(frame);
                    }
                },
                err_fn,
                None,
            ),

            _ => {
                logger.error("[AUDIO] Formato de sample no soportado".to_string());
                return;
            }
        };

        let stream = match stream {
            Ok(s) => s,
            Err(e) => {
                logger.error(format!("[AUDIO] No se pudo crear stream de entrada: {}", e));
                return;
            }
        };

        if let Err(e) = stream.play() {
            logger.error(format!(
                "[AUDIO] No se pudo iniciar stream de entrada: {}",
                e
            ));
            return;
        }

        while running.load(Ordering::SeqCst) {
            thread::sleep(Duration::from_millis(100));
        }
    });
}

// Opus encoder
pub fn opus_encoder_thread(pcm_rx: Receiver<Vec<i16>>, opus_tx: Sender<Vec<u8>>, logger: Logger) {
    thread::spawn(move || {
        let mut encoder = match OpusEncoder::new(48_000, Channels::Mono, Application::Voip) {
            Ok(e) => e,
            Err(e) => {
                logger.error(format!("[OPUS] No se pudo crear encoder: {:?}", e));
                return;
            }
        };

        const FRAME_SIZE: usize = 960;
        let mut pcm_buffer = Vec::new();

        for pcm in pcm_rx {
            pcm_buffer.extend_from_slice(&pcm);

            while pcm_buffer.len() >= FRAME_SIZE {
                let frame: Vec<i16> = pcm_buffer.drain(..FRAME_SIZE).collect();

                let mut output = vec![0u8; 4000];
                match encoder.encode(&frame, &mut output) {
                    Ok(len) => {
                        output.truncate(len);
                        let _ = opus_tx.send(output);
                    }
                    Err(e) => {
                        logger.error(format!("[OPUS] Encode error: {:?}", e));
                    }
                }
            }
        }
    });
}

//
// =====================
// RTP audio
// =====================
//

pub fn rtp_audio_packetizer_thread(
    opus_rx: Receiver<Vec<u8>>,
    rtp_tx: Sender<Vec<RtpPacket>>,
    rtp_session: Arc<RtpSession>,
    audio_muted: Arc<AtomicBool>,
    logger: Logger,
) {
    thread::spawn(move || {
        const FRAME_SAMPLES: u32 = 960;

        for opus in opus_rx {
            if audio_muted.load(Ordering::SeqCst) {
                continue;
            }

            let mut pkt = rtp_session.create_packet(opus);
            pkt.header.payload_type = 111;
            pkt.header.marker = true;
            pkt.header.timestamp = rtp_session.current_timestamp();

            rtp_session.advance_timestamp(FRAME_SAMPLES);

            let _ = rtp_tx.send(vec![pkt]);
        }

        logger.info("[AUDIO] RTP packetizer detenido".to_string());
    });
}

// RTP → jitter buffer, con SRTP recovery integrado
pub fn rtp_handler_audio_thread(
    rtp_rx: Receiver<(SocketAddr, Vec<u8>)>,
    rtp_jitter_tx: Sender<(u32, RtpPacket)>,
    peer_state: SharedPeerState,
    logger: Logger,
) {
    thread::spawn(move || {
        for (addr, data) in rtp_rx {
            if NetworkPacket::is_data_channel(&data) {
                logger.info("[AUDIO] DataChannel mal ruteado a audio".to_string());
                continue;
            }

            let mut pkt = match RtpPacket::from_bytes(&data) {
                Ok(p) => p,
                Err(_) => continue,
            };

            let ssrc = pkt.header.ssrc;
            let seq = pkt.header.sequence_number;
            let timestamp = pkt.header.timestamp;
            let arrival = Instant::now();

            let mut drop_packet = false;

            {
                let mut state = secure_lock(&peer_state);

                if let Some(peer) = state.get_peer_by_addr_mut(&addr) {
                    peer.ssrcs.insert(ssrc);

                    let stats = peer
                        .remote_stats
                        .entry(ssrc)
                        .or_insert_with(|| RemoteRtcpStats {
                            base_seq: seq as u32,
                            highest_seq: seq as u32,
                            packets_received: 0,
                            cumulative_lost: 0,
                            jitter: 0,
                            transit: 0,
                            last_sr_ntp: 0,
                            last_sr_arrival: arrival,
                            clock_rate: 48_000,
                            first_arrival: arrival,
                            first_rtp_timestamp: timestamp,
                        });

                    update_remote_rtcp_stats(stats, seq, timestamp, arrival);

                    let max_seq_16bit = (stats.highest_seq & 0xFFFF) as u16;

                    if let Ok(mut ctx_opt) = peer.srtp_recv.lock() {
                        if let Some(ctx) = ctx_opt.as_mut() {
                            let current_roc = ctx.get_roc(ssrc);

                            // Detectar rollover natural
                            let rollover_detected = max_seq_16bit > 60000 && seq < 5000;

                            if rollover_detected {
                                let new_roc = ctx.increment_roc(ssrc);
                                logger.info(format!(
                                    "[SRTP AUDIO] ROLLOVER natural: {} → {} | ROC {} → {}",
                                    max_seq_16bit, seq, current_roc, new_roc
                                ));
                            }

                            let header_bytes = pkt.header.to_bytes();

                            match ctx.unprotect_rtp(&mut pkt.payload, &header_bytes) {
                                Ok(_) => {
                                    peer.srtp_auth_failures = 0;
                                }
                                Err(_) => {
                                    peer.srtp_auth_failures += 1;

                                    logger.error(format!(
                                        "[SRTP AUDIO FAIL] count={} seq={} max_seq={}",
                                        peer.srtp_auth_failures, seq, max_seq_16bit
                                    ));

                                    // Recovery en 50 fallos
                                    if peer.srtp_auth_failures == 50 {
                                        logger.error(
                                            "[SRTP AUDIO] 50 fallos - intentando ROC+1".to_string(),
                                        );

                                        let new_roc = ctx.increment_roc(ssrc);

                                        logger.info(format!(
                                            "[SRTP AUDIO] Recovery ROC={} | {}",
                                            new_roc,
                                            ctx.debug_info(ssrc)
                                        ));

                                        let mut retry_pkt = pkt.clone();
                                        let retry_header = retry_pkt.header.to_bytes();

                                        if ctx
                                            .unprotect_rtp(&mut retry_pkt.payload, &retry_header)
                                            .is_ok()
                                        {
                                            logger.info(
                                                "[SRTP AUDIO] ✓ Recovery exitoso".to_string(),
                                            );

                                            peer.srtp_auth_failures = 0;
                                            pkt = retry_pkt;
                                        } else {
                                            drop_packet = true;
                                        }
                                    } else {
                                        drop_packet = true;
                                    }

                                    // Log cada 100
                                    if peer.srtp_auth_failures % 100 == 0 {
                                        logger.error(format!(
                                            "[SRTP AUDIO] {} fallos acumulados | {}",
                                            peer.srtp_auth_failures,
                                            ctx.debug_info(ssrc)
                                        ));
                                    }

                                    // Reset duro en 300
                                    if peer.srtp_auth_failures >= 300 {
                                        logger.error(format!(
                                            "[SRTP AUDIO] RESET SRTP | {}",
                                            ctx.debug_info(ssrc)
                                        ));

                                        peer.srtp_auth_failures = 0;
                                        ctx.reset_ssrc(ssrc);
                                    }
                                }
                            }
                        }
                    }
                } else {
                    drop_packet = true;
                }
            }

            if drop_packet {
                continue;
            }

            if rtp_jitter_tx.send((ssrc, pkt)).is_err() {
                logger.error("[AUDIO] Jitter buffer desconectado".to_string());
                break;
            }
        }

        logger.info("[AUDIO] RTP audio handler detenido".to_string());
    });
}

//
// =====================
// Jitter buffer AUDIO
// =====================
//

pub fn audio_jitter_buffer_thread(
    rtp_in: Receiver<(u32, RtpPacket)>,
    opus_tx: Sender<Vec<u8>>,
    running: Arc<AtomicBool>,
    logger: Logger,
    jitter_delay_ms: u64,
) {
    thread::spawn(move || {
        let mut buffer = AudioJitterBuffer::new(80, 200);

        logger.info(format!(
            "[AUDIO] Jitter buffer iniciado ({} ms)",
            jitter_delay_ms
        ));

        while running.load(Ordering::SeqCst) {
            match rtp_in.recv_timeout(Duration::from_millis(5)) {
                Ok((_ssrc, pkt)) => {
                    buffer.insert(pkt.header.sequence_number, pkt.payload);
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }

            while let Some(opus) = buffer.pop() {
                let _ = opus_tx.send(opus);
            }
        }

        logger.info("[AUDIO] Audio jitter buffer detenido".to_string());
    });
}

//
// =====================
// Decode y playback
// =====================
//

pub fn opus_decoder_thread(opus_rx: Receiver<Vec<u8>>, pcm_tx: Sender<Vec<i16>>, logger: Logger) {
    thread::spawn(move || {
        let mut decoder = match OpusDecoder::new(48_000, Channels::Mono) {
            Ok(d) => d,
            Err(e) => {
                logger.error(format!("[OPUS] No se pudo crear decoder: {:?}", e));
                return;
            }
        };

        let mut output = vec![0i16; 1920];

        for opus in opus_rx {
            match decoder.decode(&opus, &mut output, false) {
                Ok(len) => {
                    let _ = pcm_tx.send(output[..len].to_vec());
                }
                Err(e) => {
                    logger.error(format!("[OPUS] Decode error: {:?}", e));
                }
            }
        }
    });
}

pub fn audio_playback_thread(pcm_rx: Receiver<Vec<i16>>, running: Arc<AtomicBool>, logger: Logger) {
    thread::spawn(move || {
        let host = cpal::default_host();
        let device = match host.default_output_device() {
            Some(d) => d,
            None => {
                logger.error("[AUDIO] No output device".to_string());
                return;
            }
        };

        let config = match device.default_output_config() {
            Ok(c) => c,
            Err(e) => {
                logger.error(format!(
                    "[AUDIO] No se pudo obtener config de salida: {}",
                    e
                ));
                return;
            }
        };

        let mut playback_buffer = Vec::new();

        let stream = match device.build_output_stream(
            &config.into(),
            move |data: &mut [i16], _| {
                while let Ok(pcm) = pcm_rx.try_recv() {
                    playback_buffer.extend_from_slice(&pcm);
                }

                let n = data.len().min(playback_buffer.len());

                data[..n].copy_from_slice(&playback_buffer[..n]);

                for s in &mut data[n..] {
                    *s = 0;
                }

                playback_buffer.drain(..n);
            },
            move |err| {
                eprintln!("[AUDIO] output error: {:?}", err);
            },
            None,
        ) {
            Ok(s) => s,
            Err(e) => {
                logger.error(format!("[AUDIO] No se pudo crear stream de salida: {}", e));
                return;
            }
        };

        if let Err(e) = stream.play() {
            logger.error(format!(
                "[AUDIO] No se pudo iniciar stream de salida: {}",
                e
            ));
            return;
        }

        while running.load(Ordering::SeqCst) {
            thread::sleep(Duration::from_millis(50));
        }
    });
}

#[cfg(test)]
mod audio_threads_tests {
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn test_opus_encoder_thread() {
        let (pcm_tx, pcm_rx) = mpsc::channel();
        let (opus_tx, opus_rx) = mpsc::channel();
        let logger = Logger::new("test", false).unwrap();

        opus_encoder_thread(pcm_rx, opus_tx, logger);

        let mut frame = vec![0i16; 960];
        for (i, sample) in frame.iter_mut().enumerate() {
            *sample = (i % 100) as i16;
        }

        pcm_tx.send(frame).unwrap();

        let encoded = opus_rx.recv_timeout(Duration::from_secs(1)).unwrap();
        assert!(!encoded.is_empty());
    }

    #[test]
    fn test_opus_decoder_thread() {
        let (opus_tx, opus_rx) = mpsc::channel();
        let (pcm_tx, pcm_rx) = mpsc::channel();
        let logger = Logger::new("test", false).unwrap();

        opus_decoder_thread(opus_rx, pcm_tx, logger);

        let mut encoder = OpusEncoder::new(48_000, Channels::Mono, Application::Voip).unwrap();
        let frame = vec![0i16; 960];
        let mut output = vec![0u8; 4000];
        let len = encoder.encode(&frame, &mut output).unwrap();
        output.truncate(len);

        opus_tx.send(output).unwrap();

        let decoded = pcm_rx.recv_timeout(Duration::from_secs(1)).unwrap();
        assert_eq!(decoded.len(), 960);
    }

    #[test]
    fn test_rtp_audio_packetizer() {
        let (opus_tx, opus_rx) = mpsc::channel();
        let (rtp_tx, rtp_rx) = mpsc::channel();
        let rtp_session = Arc::new(RtpSession::new(12345, 48_000));
        let muted = Arc::new(AtomicBool::new(false));
        let logger = Logger::new("test", false).unwrap();

        rtp_audio_packetizer_thread(opus_rx, rtp_tx, rtp_session, muted.clone(), logger);

        let fake_opus = vec![0x1, 0x2, 0x3, 0x4];
        opus_tx.send(fake_opus.clone()).unwrap();

        let packets = rtp_rx.recv_timeout(Duration::from_secs(1)).unwrap();
        assert_eq!(packets.len(), 1);
        assert_eq!(packets[0].payload, fake_opus);
        assert_eq!(packets[0].header.payload_type, 111);
        assert_eq!(packets[0].header.ssrc, 12345);

        muted.store(true, Ordering::SeqCst);
        opus_tx.send(fake_opus).unwrap();

        let timeout_result = rtp_rx.recv_timeout(Duration::from_millis(100));
        assert!(timeout_result.is_err());
    }
}
