use crate::{
    client::{
        call::video_jitter_buffer::VideoJitterBuffer,
        camera::{
            i420_to_rgb_vpx, rgb_to_i420, start_camera, CameraController, RgbFrame, VideoConfig,
        },
        packets::{
            network::NetworkPacket,
            rtp::{RtpPacket, RtpSession},
        },
        peer::SharedPeerState,
        rtcp::packet::update_remote_rtcp_stats,
        rtcp::{packet::RtcpPacket, pli::PliPacket, rr::RemoteRtcpStats},
        thread::JitterBufferConfig,
    },
    logger::Logger,
    sync_utils::secure_lock,
};

use std::{
    collections::HashMap,
    net::SocketAddr,
    num::NonZero,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, RecvTimeoutError, Sender, SyncSender, TrySendError},
        Arc, Mutex,
    },
    thread,
    time::{Duration, Instant},
};

use vpx_rs::{
    DecodedImageData, Decoder, DecoderConfig, Encoder, EncoderConfig, EncoderFrameFlags,
    EncodingDeadline, ImageFormat, Packet, RateControl, Timebase, YUVImageData,
};

//
// =====================
// Captura cámara
// =====================
//

pub fn camera_thread(
    call_running: Arc<AtomicBool>,
    camera_controller: Arc<CameraController>,
    rgb_tx_vp8: SyncSender<RgbFrame>,
    rgb_tx_ui: SyncSender<RgbFrame>,
    ssrc: u32,
    video_config: VideoConfig,
) {
    thread::spawn(move || {
        if let Err(e) = start_camera(
            call_running,
            camera_controller.clone(),
            rgb_tx_vp8,
            rgb_tx_ui,
            ssrc,
            video_config,
        ) {
            camera_controller
                .logger
                .error(format!("[Camera Error] {}", e));
        }
    });
}

//
// =====================
// Encode VP8
// =====================
//

pub fn vp8_thread(
    rgb_rx: Receiver<RgbFrame>,
    vp8_tx: Sender<Vec<u8>>,
    logger: Logger,
    video_config: VideoConfig,
    force_keyframe: Arc<AtomicBool>,
) {
    thread::spawn(move || {
        let cfg = video_config;

        let fps_value = if cfg.fps == 0 { 30 } else { cfg.fps };

        let mut encoder = {
            let config = match EncoderConfig::<u8>::new(
                vpx_rs::enc::CodecId::VP8,
                cfg.width,
                cfg.height,
                Timebase {
                    // SAFETY: 1 es siempre distinto de cero
                    num: unsafe { NonZero::new_unchecked(1) },
                    den: match NonZero::new(fps_value) {
                        Some(v) => v,
                        // SAFETY: 30 es siempre distinto de cero
                        None => unsafe { NonZero::new_unchecked(30) },
                    },
                },
                RateControl::ConstantBitRate(cfg.bitrate),
            ) {
                Ok(mut c) => {
                    c.lag_in_frames = 0;
                    c.kf_mode = vpx_rs::enc::KeyFrameMode::Auto {
                        min_dist: 0,
                        max_dist: 5,
                    };
                    c
                }
                Err(e) => {
                    logger.error(format!("[VP8] Error creando config del encoder: {:?}", e));
                    return;
                }
            };

            match Encoder::<u8>::new(config) {
                Ok(enc) => enc,
                Err(e) => {
                    logger.error(format!("[VP8] Error creando encoder: {:?}", e));
                    return;
                }
            }
        };

        for (frame_index, rgb_frame) in (0_i64..).zip(rgb_rx) {
            let yuv = match rgb_to_i420(&rgb_frame) {
                Ok(data) => data,
                Err(e) => {
                    logger.error(format!("[VP8] Error convirtiendo RGB a I420: {}", e));
                    continue;
                }
            };

            let image = match YUVImageData::<u8>::from_raw_data(
                ImageFormat::I420,
                cfg.width as usize,
                cfg.height as usize,
                &yuv,
            ) {
                Ok(img) => img,
                Err(e) => {
                    logger.error(format!("[VP8] Error creando imagen YUV: {:?}", e));
                    continue;
                }
            };

            let packets = match encoder.encode(
                frame_index,
                1,
                image,
                EncodingDeadline::Realtime,
                if frame_index == 0 || force_keyframe.swap(false, Ordering::Relaxed) {
                    logger.info("[VP8] Forzando Keyframe (PLI recibido)".to_string());
                    EncoderFrameFlags::FORCE_KF
                } else {
                    EncoderFrameFlags::empty()
                },
            ) {
                Ok(pkts) => pkts,
                Err(e) => {
                    logger.error(format!("[VP8] Error encoding frame: {:?}", e));
                    continue;
                }
            };

            for packet in packets {
                if let Packet::CompressedFrame(f) = packet {
                    let _ = vp8_tx.send(f.data.to_vec());
                }
            }
        }

        logger.info("[THREAD] Encoder VP8 detenido".to_string());
    });
}

//
// =====================
// RTP packetizer
// =====================
//

pub fn rtp_packetizer_thread(
    vp8_rx: Receiver<Vec<u8>>,
    rtp_batch_tx: Sender<Vec<RtpPacket>>,
    rtp_session: Arc<RtpSession>,
    logger: Logger,
    video_config: VideoConfig,
) {
    thread::spawn(move || {
        let cfg = video_config;

        for encoded_frame in vp8_rx {
            let chunks: Vec<&[u8]> = encoded_frame.chunks(cfg.payload_size).collect();

            let timestamp = rtp_session.current_timestamp();
            let mut batch = Vec::with_capacity(chunks.len());

            for (i, chunk) in chunks.into_iter().enumerate() {
                let mut pkt = rtp_session.create_packet(chunk.to_vec());
                pkt.header.timestamp = timestamp;
                pkt.header.marker = i + 1 == batch.capacity();
                batch.push(pkt);
            }

            rtp_session.advance_timestamp(cfg.rtp_timestamp_step());
            let _ = rtp_batch_tx.send(batch);
        }

        logger.info("[THREAD] RTP packetizer video detenido".to_string());
    });
}

pub fn rtp_handler_video_thread(
    rtp_rx: Receiver<(SocketAddr, Vec<u8>)>,
    rtp_jitter_tx: Sender<(u32, RtpPacket)>,
    peer_state: SharedPeerState,
    remote_ssrc: Arc<Mutex<Option<u32>>>,
    logger: Logger,
) {
    thread::spawn(move || {
        for (addr, data) in rtp_rx {
            // -------- Parse RTP --------
            let mut pkt = match RtpPacket::from_bytes(&data) {
                Ok(p) => p,
                Err(_) => continue,
            };

            let ssrc = pkt.header.ssrc;
            let seq = pkt.header.sequence_number;
            let timestamp = pkt.header.timestamp;
            let arrival = Instant::now();

            // -------- Registrar SSRC remoto --------
            {
                let mut r = secure_lock(&remote_ssrc);
                if r.is_none() {
                    *r = Some(ssrc);
                    logger.info(format!("[VIDEO] SSRC remoto asignado: {}", ssrc));
                }
            }

            // -------- Peer state + SRTP + RTCP --------
            {
                let mut state = secure_lock(&peer_state);

                if let Some(peer) = state.get_peer_by_addr_mut(&addr) {
                    peer.ssrcs.insert(ssrc);

                    // ---- RTCP stats (VIDEO = 90kHz) ----
                    let stats = peer.remote_stats.entry(ssrc).or_insert_with(|| {
                        RemoteRtcpStats {
                            base_seq: seq as u32,
                            highest_seq: seq as u32,
                            packets_received: 0,
                            cumulative_lost: 0,
                            jitter: 0,
                            transit: 0,
                            last_sr_ntp: 0,
                            last_sr_arrival: arrival,
                            clock_rate: 90_000, // VIDEO
                            first_arrival: arrival,
                            first_rtp_timestamp: timestamp,
                        }
                    });

                    update_remote_rtcp_stats(stats, seq, timestamp, arrival);

                    let max_seq_16bit = (stats.highest_seq & 0xFFFF) as u16;

                    // -------- SRTP (ANTES del jitter buffer) --------
                    if let Ok(mut ctx_opt) = peer.srtp_recv.lock() {
                        if let Some(ctx) = ctx_opt.as_mut() {
                            let current_roc = ctx.get_roc(ssrc);
                            let rollover_detected = max_seq_16bit > 60000 && seq < 5000;

                            if rollover_detected {
                                let new_roc = ctx.increment_roc(ssrc);
                                logger.info(format!(
                                    "[SRTP VIDEO] 🔄 ROLLOVER: max_seq={} → seq={} | ROC {} → {}",
                                    max_seq_16bit, seq, current_roc, new_roc
                                ));
                            }

                            let header_bytes = pkt.header.to_bytes();
                            match ctx.unprotect_rtp(&mut pkt.payload, &header_bytes) {
                                Ok(_) => {
                                    peer.srtp_video_auth_failures = 0;
                                }
                                Err(_) => {
                                    peer.srtp_video_auth_failures += 1;

                                    if peer.srtp_video_auth_failures == 50 {
                                        logger.error(
                                            "[SRTP VIDEO] 50 fallos - intentando ROC+1".to_string(),
                                        );
                                        let new_roc = ctx.increment_roc(ssrc);
                                        logger.info(format!(
                                            "[SRTP VIDEO] Recovery: ROC={} | {}",
                                            new_roc,
                                            ctx.debug_info(ssrc)
                                        ));

                                        let mut retry_pkt = pkt.clone();
                                        let header_bytes_retry = retry_pkt.header.to_bytes();

                                        if ctx
                                            .unprotect_rtp(
                                                &mut retry_pkt.payload,
                                                &header_bytes_retry,
                                            )
                                            .is_ok()
                                        {
                                            logger.info(
                                                "[SRTP VIDEO] ✓ Recovery exitoso".to_string(),
                                            );
                                            peer.srtp_video_auth_failures = 0;

                                            if rtp_jitter_tx.send((ssrc, retry_pkt)).is_err() {
                                                logger.error("[VIDEO] Video jitter buffer desconectado tras recovery".to_string());
                                            }
                                        }
                                    } else if peer.srtp_video_auth_failures % 100 == 0 {
                                        logger.error(format!(
                                            "[SRTP VIDEO] {} fallos | Seq={} | {}",
                                            peer.srtp_video_auth_failures,
                                            seq,
                                            ctx.debug_info(ssrc)
                                        ));
                                    }
                                    continue;
                                }
                            }
                        }
                    }
                }
            }

            // -------- RTP → Video Jitter Buffer --------
            if rtp_jitter_tx.send((ssrc, pkt)).is_err() {
                logger.error("[VIDEO] Video jitter buffer desconectado".to_string());
                break;
            }
        }

        logger.info("[THREAD] rtp_handler_video_thread finalizado".to_string());
    });
}

//
// =====================
// Jitter buffer VIDEO
// =====================
//

pub fn video_jitter_buffer_thread(
    rtp_in: Receiver<(u32, RtpPacket)>,
    frame_tx: SyncSender<(u32, Vec<u8>, bool)>,
    running: Arc<AtomicBool>,
    logger: Logger,
    config: JitterBufferConfig,
) {
    thread::spawn(move || {
        let mut buffer = VideoJitterBuffer::new(config.jitter_delay_ms);

        let mut cleanup_counter = 0;
        const CLEANUP_INTERVAL: u32 = 200;

        logger.info(format!(
            "[JITTER] Video jitter iniciado ({} ms)",
            config.jitter_delay_ms
        ));

        while running.load(Ordering::SeqCst) {
            match rtp_in.recv_timeout(Duration::from_millis(5)) {
                Ok((ssrc, pkt)) => {
                    buffer.insert(ssrc, pkt);
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }

            while let Some((ssrc, frame, discontinuity)) = buffer.get_frame_ready() {
                if discontinuity {
                    let mut addr = None;

                    if let Ok(state) = config.peer_state.lock() {
                        for peer in state.peers.values() {
                            if peer.ssrcs.contains(&ssrc) {
                                addr = Some(peer.remote_addr);
                                break;
                            }
                        }
                    }

                    if let Some(addr) = addr {
                        let pli = PliPacket::new(config.local_ssrc, ssrc);
                        let _ = config
                            .sender_tx
                            .send((addr, NetworkPacket::Rtcp(RtcpPacket::Pli(pli))));
                    }
                }

                match frame_tx.try_send((ssrc, frame, discontinuity)) {
                    Ok(_) => {}
                    Err(TrySendError::Full(_)) => {
                        logger.info("[JITTER] Decoder lleno, frame descartado".to_string());
                    }
                    Err(TrySendError::Disconnected(_)) => return,
                }
            }

            cleanup_counter += 1;
            if cleanup_counter >= CLEANUP_INTERVAL {
                cleanup_counter = 0;
                buffer.cleanup_old_frames();
            }
        }

        logger.info("[THREAD] Video jitter detenido".to_string());
    });
}

//
// =====================
// Decode VP8
// =====================
//

pub fn vp8_decoder_thread(
    frame_rx: Receiver<(u32, Vec<u8>, bool)>,
    decoders: Arc<Mutex<HashMap<u32, Decoder>>>,
    ui_tx_remote: SyncSender<RgbFrame>,
    remote_ssrc: Arc<Mutex<Option<u32>>>,
    logger: Logger,
    video_config: VideoConfig,
) {
    thread::spawn(move || {
        let cfg = video_config;

        let mut consecutive_errors = HashMap::<u32, u32>::new();
        let mut waiting_for_keyframe = HashMap::<u32, bool>::new();

        const MAX_ERRORS: u32 = 10;

        for (ssrc, frame_data, discontinuity) in frame_rx {
            if Some(ssrc) != *secure_lock(&remote_ssrc) {
                continue;
            }

            let is_keyframe = !frame_data.is_empty() && (frame_data[0] & 1) == 0;

            if discontinuity && !is_keyframe {
                waiting_for_keyframe.insert(ssrc, true);
                continue;
            }

            if match waiting_for_keyframe.get(&ssrc) {
                Some(w) => *w,
                None => false,
            } {
                if !is_keyframe {
                    continue;
                }
                waiting_for_keyframe.insert(ssrc, false);
            }

            let mut map = match decoders.lock() {
                Ok(m) => m,
                Err(e) => {
                    logger.error(format!("[VP8] Mutex decoders envenenado: {}", e));
                    break;
                }
            };
            let decoder = match map.entry(ssrc) {
                std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
                std::collections::hash_map::Entry::Vacant(entry) => {
                    match Decoder::new(DecoderConfig::new(
                        vpx_rs::dec::CodecId::VP8,
                        cfg.width,
                        cfg.height,
                    )) {
                        Ok(dec) => entry.insert(dec),
                        Err(e) => {
                            logger.error(format!(
                                "[VP8] Error creando decoder para SSRC {}: {:?}",
                                ssrc, e
                            ));
                            continue;
                        }
                    }
                }
            };

            match decoder.decode(&frame_data) {
                Ok(mut frames) => {
                    consecutive_errors.insert(ssrc, 0);
                    if let Some(decoded) = frames.next() {
                        if let DecodedImageData::Data8b(data) = decoded.data() {
                            match i420_to_rgb_vpx(&data, ssrc) {
                                Ok(rgb) => {
                                    let _ = ui_tx_remote.try_send(rgb);
                                }
                                Err(e) => {
                                    logger.error(format!(
                                        "[VP8] Error convirtiendo I420 a RGB: {}",
                                        e
                                    ));
                                }
                            }
                        }
                    }
                }
                Err(_) => {
                    let e = consecutive_errors.entry(ssrc).or_insert(0);
                    *e += 1;
                    if *e >= MAX_ERRORS {
                        map.remove(&ssrc);
                        waiting_for_keyframe.insert(ssrc, true);
                    }
                }
            }
        }

        logger.info("[THREAD] Decoder VP8 detenido".to_string());
    });
}

#[cfg(test)]
mod video_threads_tests {
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn test_rtp_packetizer_thread() {
        let (vp8_tx, vp8_rx) = mpsc::channel();
        let (rtp_tx, rtp_rx) = mpsc::channel();
        let rtp_session = Arc::new(RtpSession::new(54321, 90_000));
        let logger = Logger::new("test", false).unwrap();

        let video_config = VideoConfig {
            width: 640,
            height: 480,
            fps: 30,
            bitrate: 1000,
            payload_size: 1000,
        };

        rtp_packetizer_thread(vp8_rx, rtp_tx, rtp_session, logger, video_config);

        let payload_size = video_config.payload_size;
        let fake_vp8_frame = vec![0x99; payload_size + 10];

        vp8_tx.send(fake_vp8_frame.clone()).unwrap();

        let packets = rtp_rx.recv_timeout(Duration::from_secs(1)).unwrap();
        assert_eq!(packets.len(), 2);

        assert_eq!(packets[0].payload.len(), payload_size);
        assert!(!packets[0].header.marker);

        assert_eq!(packets[1].payload.len(), 10);
        assert!(packets[1].header.marker);
        assert_eq!(packets[0].header.timestamp, packets[1].header.timestamp);
        assert_eq!(packets[0].header.ssrc, 54321);
    }
}
