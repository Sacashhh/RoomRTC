use nokhwa::utils::{
    ApiBackend, CameraFormat, CameraIndex, FrameFormat, RequestedFormat, RequestedFormatType,
    Resolution,
};
use vpx_rs::YUVImageData;
use yuv::{
    rgb_to_yuv420, BufferStoreMut, YuvChromaSubsampling, YuvPlanarImageMut, YuvRange,
    YuvStandardMatrix,
};

use nokhwa::{query, Camera};
use std::error::Error;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::SyncSender;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::config_loader::Config;
use crate::logger::Logger;

#[derive(Debug, Clone, Copy)]
pub struct VideoConfig {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub bitrate: u32,
    pub payload_size: usize,
}

impl VideoConfig {
    pub const CLOCK_RATE: u32 = 90_000;

    pub fn from_config(config: &Config) -> Self {
        Self {
            width: config.get_int("video_width", 1280) as u32,
            height: config.get_int("video_height", 720) as u32,
            fps: config.get_int("video_fps", 30) as u32,
            bitrate: config.get_int("video_bitrate", 800_000) as u32,
            payload_size: config.get_int("payload_size", 1200) as usize,
        }
    }

    pub fn capture_frame(&self) -> Result<RgbFrame, String> {
        Err("No implementado".to_string())
    }

    #[inline]
    pub fn rtp_timestamp_step(&self) -> u32 {
        Self::CLOCK_RATE / self.fps
    }

    #[inline]
    pub fn frame_duration_ms(&self) -> u64 {
        (1000 / self.fps) as u64
    }
}

pub struct CameraController {
    pub running: Arc<Mutex<bool>>,
    pub logger: Logger,
}

pub struct RgbFrame {
    pub buffer: Arc<[u8]>,
    pub width: u32,
    pub height: u32,
    pub ssrc: Option<u32>,
}

impl CameraController {
    pub fn new(logger: Logger) -> Self {
        Self {
            running: Arc::new(Mutex::new(false)),
            logger,
        }
    }

    fn set_running(&self, value: bool) {
        match self.running.lock() {
            Ok(mut r) => *r = value,
            Err(e) => {
                let mut r = e.into_inner();
                *r = value;
            }
        }
    }

    pub fn start_camera(&self) {
        self.set_running(true);
        self.logger.info("[CAMERA] encendida".to_string());
    }

    pub fn stop_camera(&self) {
        self.set_running(false);
        self.logger.info("[CAMERA] apagada".to_string());
    }

    pub fn is_running(&self) -> bool {
        match self.running.lock() {
            Ok(r) => *r,
            Err(e) => *e.into_inner(),
        }
    }
}

fn try_camera(index: CameraIndex, resolution: Resolution, logger: &Logger) -> Option<Camera> {
    let formatos = [FrameFormat::MJPEG, FrameFormat::YUYV];

    for fmt in formatos.iter() {
        let camera_format = CameraFormat::new(resolution, *fmt, 30);
        let requested = RequestedFormat::new::<nokhwa::pixel_format::RgbFormat>(
            RequestedFormatType::Closest(camera_format),
        );

        match Camera::new(index.clone(), requested) {
            Ok(mut cam) => match cam.open_stream() {
                Ok(_) => {
                    logger.info(format!(
                        "[OK] Cámara {:?} abierta con formato {:?}",
                        index, fmt
                    ));
                    return Some(cam);
                }
                Err(e) => {
                    logger.info(format!(
                        "[WARN] No se pudo abrir el stream {:?} con formato {:?}: {:?}",
                        index, fmt, e
                    ));
                }
            },
            Err(e) => {
                logger.info(format!(
                    "[WARN] No se pudo crear la cámara {:?} con formato {:?}: {:?}",
                    index, fmt, e
                ));
            }
        }
    }

    match Camera::new(
        index.clone(),
        RequestedFormat::new::<nokhwa::pixel_format::RgbFormat>(RequestedFormatType::None),
    ) {
        Ok(mut cam) => match cam.open_stream() {
            Ok(_) => {
                logger.info(format!(
                    "[OK] Cámara {:?} abierta con formato fallback",
                    index
                ));
                Some(cam)
            }
            Err(e) => {
                logger.error(format!(
                    "[ERROR] No se pudo abrir cámara {:?} en fallback: {:?}",
                    index, e
                ));
                None
            }
        },
        Err(e) => {
            logger.error(format!(
                "[ERROR] No se pudo crear cámara {:?} en fallback: {:?}",
                index, e
            ));
            None
        }
    }
}

pub fn rgb_to_i420(frame: &RgbFrame) -> Result<Vec<u8>, String> {
    let w = frame.width;
    let h = frame.height;
    let rgb = frame.buffer.clone();
    let stride = w * 3;

    let mut yuv = YuvPlanarImageMut::<u8>::alloc(w, h, YuvChromaSubsampling::Yuv420);

    rgb_to_yuv420(
        &mut yuv,
        &rgb,
        stride,
        YuvRange::Limited,
        YuvStandardMatrix::Bt601,
        yuv::YuvConversionMode::Balanced,
    )
    .map_err(|e| format!("Error convirtiendo RGB a YUV420: {:?}", e))?;

    let mut out = Vec::with_capacity((w * h * 3 / 2) as usize);

    match &yuv.y_plane {
        BufferStoreMut::Borrowed(slice) => out.extend_from_slice(slice),
        BufferStoreMut::Owned(vec) => out.extend_from_slice(vec),
    }
    match &yuv.u_plane {
        BufferStoreMut::Borrowed(slice) => out.extend_from_slice(slice),
        BufferStoreMut::Owned(vec) => out.extend_from_slice(vec),
    }
    match &yuv.v_plane {
        BufferStoreMut::Borrowed(slice) => out.extend_from_slice(slice),
        BufferStoreMut::Owned(vec) => out.extend_from_slice(vec),
    }
    Ok(out)
}

pub fn i420_to_rgb_vpx(decoded: &YUVImageData<'_, u8>, ssrc: u32) -> Result<RgbFrame, String> {
    let planes = decoded.planes();
    let y_plane = planes.y;
    let y_stride = planes.y_stride();

    let (u_plane, u_stride, v_plane, v_stride) = match &planes.uv {
        vpx_rs::image::UVImagePlanes::Separate(uv_planes) => (
            uv_planes.u,
            uv_planes.u_stride(),
            uv_planes.v,
            uv_planes.v_stride(),
        ),
        _ => return Err("Formato UV no soportado (entrelazado)".to_string()),
    };

    let y_stride_u32 = y_stride as u32;
    let u_stride_u32 = u_stride as u32;
    let v_stride_u32 = v_stride as u32;
    let width = decoded.width() as u32;
    let height = decoded.height() as u32;

    let planar = yuv::YuvPlanarImage {
        y_plane,
        y_stride: y_stride_u32,
        u_plane,
        u_stride: u_stride_u32,
        v_plane,
        v_stride: v_stride_u32,
        width,
        height,
    };

    let mut rgb = vec![0u8; (width * height * 3) as usize];

    yuv::yuv420_to_rgb(
        &planar,
        &mut rgb,
        width * 3,
        yuv::YuvRange::Limited,
        yuv::YuvStandardMatrix::Bt601,
    )
    .map_err(|e| format!("Error convirtiendo YUV a RGB: {:?}", e))?;

    Ok(RgbFrame {
        buffer: rgb.into(),
        width,
        height,
        ssrc: Some(ssrc),
    })
}

pub fn start_camera(
    call_running: Arc<AtomicBool>,
    controller: Arc<CameraController>,
    rgb_tx_vp8: SyncSender<RgbFrame>,
    rgb_tx_ui: SyncSender<RgbFrame>,
    ssrc: u32,
    video_config: VideoConfig,
) -> Result<(), Box<dyn Error>> {
    let logger = &controller.logger;
    let resolution = Resolution::new(video_config.width, video_config.height);

    let cameras = match query(ApiBackend::Video4Linux) {
        Ok(cam_list) => cam_list
            .into_iter()
            .filter(|info| matches!(info.index(), CameraIndex::Index(0)))
            .collect::<Vec<_>>(),
        Err(e) => {
            logger.error(format!("[ERROR] No se pudieron listar cámaras: {:?}", e));
            return Err(Box::new(e));
        }
    };

    if cameras.is_empty() {
        return Err("No se detectaron cámaras físicas disponibles".into());
    }

    let mut cam_ref: Option<Camera> = None;

    for info in cameras.into_iter() {
        let index = info.index();
        if let Some(cam) = try_camera(index.clone(), resolution, logger) {
            cam_ref = Some(cam);
            break;
        }
    }

    if cam_ref.is_none() {
        return Err("[CAMERA ERROR] no se pudo abrir ninguna camara".into());
    }

    let black_buffer_size = (video_config.width * video_config.height * 3) as usize;
    let black_buffer_vec = vec![0u8; black_buffer_size];
    let black_frame_data: Arc<[u8]> = black_buffer_vec.into();

    logger.info("[CAMERA] Loop iniciado con LOGS DE DEBUG".to_string());

    let mut last_stat_time = Instant::now();
    let mut captured_frames = 0;
    let mut dropped_vp8 = 0;
    let mut dropped_ui = 0;
    let mut decode_errors = 0;
    let mut hardware_errors = 0;

    while call_running.load(Ordering::SeqCst) {
        let cam = match cam_ref.as_mut() {
            Some(c) => c,
            None => break,
        };
        let is_running = controller.is_running();

        let raw_frame_result = cam.frame();

        let data: Arc<[u8]> = if is_running {
            match raw_frame_result {
                Ok(f) => {
                    captured_frames += 1;
                    match f.decode_image::<nokhwa::pixel_format::RgbFormat>() {
                        Ok(decoded) => decoded.into_raw().into(),
                        Err(e) => {
                            decode_errors += 1;
                            if decode_errors == 1 || decode_errors % 100 == 0 {
                                logger.error(format!(
                                    "[DECODE ERROR] Fallo al convertir frame: {:?}",
                                    e
                                ));
                            }
                            black_frame_data.clone()
                        }
                    }
                }
                Err(e) => {
                    hardware_errors += 1;
                    logger.error(format!(
                        "[HW ERROR] Fallo al leer de la cámara (total {}): {:?}",
                        hardware_errors, e
                    ));
                    std::thread::sleep(Duration::from_millis(10));
                    continue;
                }
            }
        } else {
            if raw_frame_result.is_err() {
                std::thread::sleep(Duration::from_millis(10));
            }
            black_frame_data.clone()
        };

        let rgb_frame_vp8 = RgbFrame {
            buffer: data.clone(),
            width: video_config.width,
            height: video_config.height,
            ssrc: Some(ssrc),
        };

        match rgb_tx_vp8.try_send(rgb_frame_vp8) {
            Ok(_) => {}
            Err(std::sync::mpsc::TrySendError::Full(_)) => {
                dropped_vp8 += 1;
            }
            Err(std::sync::mpsc::TrySendError::Disconnected(_)) => {
                logger.error("[CAMERA CRITICAL] El canal VP8 se desconectó (Encoder murió). Apagando cámara.".to_string());
                break;
            }
        }

        let rgb_frame_ui = RgbFrame {
            buffer: data,
            width: video_config.width,
            height: video_config.height,
            ssrc: None,
        };

        match rgb_tx_ui.try_send(rgb_frame_ui) {
            Ok(_) => {}
            Err(std::sync::mpsc::TrySendError::Full(_)) => {
                dropped_ui += 1;
            }
            Err(std::sync::mpsc::TrySendError::Disconnected(_)) => {
                logger.error(
                    "[CAMERA CRITICAL] El canal UI se desconectó. Apagando cámara.".to_string(),
                );
                break;
            }
        }

        if last_stat_time.elapsed().as_secs() >= 1 {
            if is_running {
                if dropped_vp8 > 0 || dropped_ui > 0 || decode_errors > 0 || hardware_errors > 0 {
                    logger.info(format!(
                        "[CAM STATS] FPS Cap: {} | Drops VP8: {} | Drops UI: {} | Errores HW/Dec: {}/{}", 
                        captured_frames, dropped_vp8, dropped_ui, hardware_errors, decode_errors
                    ));
                } else {
                    logger.info(format!("[CAM OK] FPS: {}", captured_frames));
                }
            }
            captured_frames = 0;
            dropped_vp8 = 0;
            dropped_ui = 0;
            last_stat_time = Instant::now();
        }
    }

    logger.info("[THREAD] thread camara finalizado".to_string());
    Ok(())
}
