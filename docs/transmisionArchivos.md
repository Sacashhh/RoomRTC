# Módulo de Transferencia de Archivos – Sistema WebRTC

## 1. Introducción

Este documento describe el funcionamiento del sistema de transferencia de archivos y protocolo SCTP implementado dentro del proyecto WebRTC.

Se detallan las etapas de oferta, aceptación, fragmentación, transmisión, recepción, ensamblado y guardado de archivos, así como los módulos del código involucrados en cada una de estas tareas.

---

## 2. Archivos Involucrados

Los dos archivos principales del módulo son `src/client/sctp_channel.rs` y `src/client/sctp_transport.rs`. Participan además `src/client/peer.rs`, que aloja el SctpTransport dentro de cada PeerInfo, y `src/client/thread.rs`, que contiene sctp_receiver_thread y la lógica de despacho de paquetes DataChannel en rtp_sender_thread.

---

## 3. Arquitectura General del Canal de Datos

El sistema se organiza en tres capas con responsabilidades bien separadas.

1. La capa de protocolo de aplicación vive en sctp_channel.rs y define los mensajes del protocolo (SctpMessage), los eventos hacia la UI (SctpEvent), y toda la lógica de negocio de la transferencia. Es la capa que entiende qué significa enviar o recibir un archivo.
2. La capa de transporte vive en sctp_transport.rs y es un buffer de salida thread-safe. No entiende qué son los datos que almacena: solo provee una cola ordenada entre quien produce mensajes y quien los transmite físicamente.
3. La capa de red es el thread DTLS en peer.rs. Es quien realmente toma los bytes de SctpTransport, los encripta con DTLS y los envía por UDP. También recibe datos DTLS del socket y los entrega al sctp_receiver_thread.

---

## 4. Estructuras de Datos Principales

**SctpMessage — el protocolo de red**
Define los seis tipos de mensajes que viajan entre los dos extremos de la llamada:
`FileOffer` lleva el nombre, tamaño, tipo MIME y un UUID único del archivo. `FileAccept` y `FileReject` son las respuestas del receptor. `FileData` lleva el contenido fragmentado. `FileComplete` cierra la transferencia informando cuántos chunks y bytes se enviaron en total. `TextMessage` permite enviar mensajes de texto cortos por el mismo canal.

**SctpEvent — la API hacia la UI**
Es el conjunto de notificaciones que el módulo emite hacia la interfaz de usuario. `ChannelReady` indica que el handshake DTLS completó y el canal está disponible. `FileOfferReceived` notifica que llegó una oferta para que la UI muestre el diálogo de aceptación. `FileTransferProgress` actualiza el progreso periódicamente. `FileTransferComplete` entrega la ruta local del archivo guardado. `FileTransferFailed` informa errores con descripción.

**PendingSend y ActiveReceive**
`PendingSend` representa un archivo que el emisor quiere enviar pero cuya transferencia todavía no comenzó. Guarda la ruta en disco del archivo, su tamaño en bytes, y su nombre. Existe únicamente en el lado del emisor y su ciclo de vida es corto: nace cuando el usuario llama a send_file y muere cuando llega el `FileAccept` del receptor, momento en que el archivo pasa a ser transmitido activamente por send_file_data_thread.
`ActiveReceive` representa una transferencia que está actualmente en curso desde el punto de vista del receptor. Guarda el nombre, tamaño y tipo MIME del archivo (recibidos en el `FileOffer`), un `Vec<u8>` donde se acumulan los bytes a medida que llegan los chunks, y el momento en que comenzó la transferencia. Existe únicamente en el lado del receptor y su ciclo de vida es más largo: nace cuando llega el `FileOffer` y muere cuando llega `FileComplete` y el archivo se guarda en disco.

---

## 5. Flujo de Transmisión de un Archivo

**Paso 1: Oferta**

El emisor llama a `send_file(file_path)` en `SctpChannelManager`. Este método lee los metadatos del archivo, genera un UUID como file_id, verifica que el tamaño no supere los 100MB, detecta el tipo MIME con mime_guess, registra el archivo en pending_sends, y envía un `FileOffer` al remoto. El archivo no se lee del disco todavía.

**Paso 2: Aceptación o rechazo**

El receptor recibe el `FileOffer` en `handle_incoming_message`, crea una entrada en `active_receives`, y emite `SctpEvent::FileOfferReceived` para que la UI muestre el diálogo. Si el usuario acepta, la UI llama a `accept_file(file_id)`, que envía un `FileAccept` al emisor y queda esperando los chunks.

**Paso 3: Envío de datos (send_file_data_thread)**

Al llegar el `FileAccept`, el emisor localiza el archivo en `pending_sends`, lo elimina de ahí, y spawna `send_file_data_thread`. Este thread lee el archivo completo en memoria, lo divide en chunks de 1024 bytes, y los envía uno a uno.
Para cada chunk se construye un `FileData`, se serializa a través de `send_message`, y se encola en `SctpTransport`. Si la cola está llena, aplica un backoff creciente de 20ms, 50ms y 100ms antes de reintentar, hasta un máximo de 200 intentos. Si agota los intentos o encuentra un error no recuperable, envía un `FileReject` al receptor para que limpie su estado y retorna error.
El thread hace un yield de 10ms cada 10 chunks para no monopolizar la CPU ni saturar las colas intermedias, lo que le da tiempo al thread DTLS para consumir y transmitir lo acumulado. Cada 10 chunks enviados, el thread de envío SCTP duerme 10ms. Durante esos 10ms no consume CPU y el scheduler puede ejecutar otros threads, en particular el thread DTLS que necesita tomar el mutex de SctpTransport, llamar a poll_outgoing para sacar datos de la cola, encriptarlos con DTLS, y enviarlos por el socket UDP.

---

## 6. Flujo de Recepción de un Archivo

**Recepción de chunks**
Cada `FileData` que llega contiene únicamente `file_id` y `data`. El handler localiza el `ActiveReceive` correspondiente por `file_id` y concatena los bytes directamente al final de `data_received`.
**Recepción de FileComplete**
Cuando llega `FileComplete`, el handler elimina la entrada de `active_receives` y ejecuta una verificación de integridad del protocolo: comparar `data_received.len()` con `file_size`
**Guardado**
Si la verificación de tamaño pasa, se llama directamente a `save_file` con el contenido completo de `data_received`

---

## 7. SctpTransport — la Capa de Buffer

`SctpTransport` es el componente que desacopla el ritmo de producción de mensajes del ritmo de transmisión por la red.
Su estructura central es una `VecDeque<Vec<u8>>` protegida por Mutex. Se usa `VecDeque` porque opera como cola FIFO estricta: `push_back` encola nuevos datos y `pop_front` los consume en orden. 
El `AtomicBool` `has_pending` es una optimización de rendimiento: el thread DTLS puede consultar este flag sin tomar el mutex para saber si vale la pena intentar `poll_outgoing`. Solo cuando `has_pending` es true toma el lock. Cuando `poll_outgoing` devuelve None (cola vacía), resetea el flag a false.
`push_front` permite devolver un chunk al frente de la cola cuando el thread DTLS recibe `TransmitQueueFull` de la librería DTLS, preservando el orden de los datos sin perder el chunk.
`mark_ready` activa el flag `is_ready` después del handshake DTLS. Antes de esto, cualquier llamada a send retorna error, lo que evita intentar transmitir antes de que el canal criptográfico esté establecido.

---

## 8. Integración con el Thread DTLS

El thread DTLS en `peer.rs` es el consumidor de `SctpTransport`. En cada iteración de su loop principal consulta `has_pending_data()` y si es true llama a `poll_outgoing` para obtener el siguiente chunk. Ese chunk se pasa a `dtls.send_application_data()`, que lo encripta y lo encola internamente en DTLS. Luego el flush de `poll_output` produce los paquetes UDP cifrados que se envían por el socket.
En el sentido contrario, cuando DTLS recibe datos, los envía por `sctp_tx_clone` al `sctp_receiver_thread`, que los deserializa con bincode y los despacha a `handle_incoming_message`.

---

## 9. Integración con el Pipeline de Red
Los datos SCTP comparten el socket UDP con el tráfico RTP y RTCP. En `rtp_sender_thread` los paquetes `NetworkPacket::DataChannel` se desvían a un thread SCTP dedicado con su propia cola de 2000 elementos, separado del pipeline de media. Esto evita que una transferencia de archivo grande bloquee el envío de paquetes de video o audio. En el sentido de recepción, `packet_router_thread` identifica los paquetes `DataChannel` y los entrega al peer correspondiente a través de `dtls_tx`, donde el thread DTLS los desencripta antes de pasarlos al sistema SCTP.