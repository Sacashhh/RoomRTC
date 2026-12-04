# Módulo de Audio – Sistema WebRTC

## 1. Introducción

Este documento describe el funcionamiento del sistema de audio implementado dentro del proyecto WebRTC.

Se detallan las etapas de captura, codificación, empaquetado, transmisión, recepción, decodificación y reproducción del audio en tiempo real, así como los módulos del código involucrados en cada una de estas tareas.

---

## 2. Librerías Utilizadas

El sistema de audio se apoya principalmente en las siguientes librerías externas:

- **CPAL:** utilizada para la captura de audio desde el dispositivo de entrada (micrófono) y la reproducción del audio en el dispositivo de salida (parlantes).
- **Opus:** utilizada como códec de audio para la codificación y decodificación de los frames de audio, permitiendo transmisión eficiente y de baja latencia.

---

## 3. Funcionamiento General del Sistema de Audio

El flujo general del sistema de audio se compone de las siguientes etapas:

1. Captura del audio desde el dispositivo de entrada.  
2. Codificación del audio mediante el códec Opus.  
3. Empaquetado del audio en paquetes RTP.  
4. Envío de los paquetes RTP al peer remoto.  
5. Recepción de paquetes RTP entrantes.  
6. Desempaquetado de los datos de audio.  
7. Decodificación del audio.  
8. Reproducción del audio en el dispositivo de salida.

Este proceso se ejecuta de forma continua durante toda la llamada.

---

## 4. Captura de Audio (Input)

**Archivo:** `src/client/threads.rs`  
**Hilo de captura:** `audio_capture_thread`

La captura de audio se realiza mediante el hilo `audio_capture_thread`, el cual utiliza la librería **CPAL** para acceder al dispositivo de entrada configurado (micrófono).

Este hilo:

- Abre el stream de entrada.
- Recibe buffers de muestras PCM (`i16`).
- Convierte los datos en `Vec<i16>`.
- Envía los frames al canal correspondiente para su posterior codificación.

El control de mute se realiza mediante una bandera compartida (`audio_muted`), que impide el envío de frames cuando el usuario silencia el micrófono desde la interfaz.

---

## 5. Codificación Opus y Empaquetado RTP

**Archivos:**

- Codificación Opus: `src/client/threads.rs`
  - `opus_encoder_thread`
- Empaquetado RTP: `src/client/threads.rs`
  - `rtp_audio_packetizer_thread`
- Estructuras RTP: `src/client/packets/rtp.rs`

### Codificación Opus

El hilo `opus_encoder_thread` recibe los frames PCM desde el canal de captura, agrupa las muestras en frames de tamaño fijo (por ejemplo, 960 samples a 48 kHz) y los codifica utilizando **Opus**.  
El resultado es un `Vec<u8>` que representa el frame comprimido.

### Empaquetado RTP

El hilo `rtp_audio_packetizer_thread` recibe los frames Opus y genera paquetes RTP utilizando una sesión `RtpSession`.  
En cada paquete se configuran:

- `payload_type = 111` (Opus)
- `sequence_number`
- `timestamp`
- `ssrc`

Luego, el timestamp avanza según el tamaño del frame de audio y los paquetes son enviados al canal de transmisión de red.

---

## 6. Recepción y Desempaquetado de Audio (RTP)

**Archivo:** `src/client/threads.rs`  
**Funciones involucradas:**

- `packet_router_thread`
- `rtp_handler_thread`

La recepción de paquetes RTP de audio se realiza a través del hilo `packet_router_thread`, que se encarga de:

- Leer los paquetes entrantes de red.
- Detectar si corresponden a RTP de audio, RTP de video, RTCP o STUN.
- Redirigir los paquetes de audio al canal correspondiente.

Posteriormente, el hilo `rtp_handler_thread`:

- Convierte los bytes en estructuras `RtpPacket`.
- Aplica la operación de `unprotect` mediante SRTP si corresponde.
- Extrae el `payload` de audio.
- Actualiza estadísticas remotas del peer.
- Envía el payload Opus al hilo de decodificación.

---

## 7. Decodificación y Reproducción de Audio (Output)

**Archivo:** `src/client/threads.rs`

### Decodificación

El hilo `opus_decoder_thread` recibe los frames Opus y los decodifica a PCM utilizando **OpusDecoder**.  
El resultado es un buffer de muestras PCM (`Vec<i16>`), listo para reproducción.

### Reproducción

La reproducción final se realiza en el hilo `audio_playback_thread`, que:

- Abre un stream de salida con CPAL.
- Consume los buffers PCM decodificados.
- Los envía al dispositivo de salida (parlantes o auriculares).
- Utiliza buffers internos para evitar cortes por variaciones de red.

Este proceso completa el pipeline de audio desde la recepción de RTP hasta la reproducción sonora en el sistema local.

---

## 8. Consideraciones sobre la Calidad del Audio

La calidad final del audio depende tanto de las condiciones de la red como del dispositivo de captura utilizado. Factores como la latencia, la pérdida de paquetes y la calidad del micrófono influyen directamente en la experiencia de comunicación.

---
