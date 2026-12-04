# RTP (Real-time Transport Protocol)

## ¿Qué es RTP?
El **RTP (Real-time Transport Protocol)** es un protocolo definido en el [RFC 3550](https://datatracker.ietf.org/doc/html/rfc3550) diseñado para la transmisión de **audio, video o datos en tiempo real** sobre redes IP.

RTP se utiliza junto con otros protocolos como [***SDP***](SDP.md) (para describir la sesión) e [***ICE***](ICE.md) (para establecer conectividad entre los peers).
  
En este proyecto, RTP se encarga de **transportar los mensajes entre peers** una vez que la conexión ya está establecida mediante ICE.

---

## ¿Cómo funciona?
El flujo básico de RTP consta de las siguientes etapas:

1. **Creación de la sesión RTP**
   - Cada peer crea una instancia de `RtpSession`.
   - Se genera un identificador único de 32 bits llamado **SSRC** (Synchronization Source Identifier).
   - Se inicializan los contadores de secuencia (`sequence_number`) y tiempo (`timestamp`).

2. **Envío de paquetes**
   - El mensaje o datos a enviar se convierten en bytes.
   - Se encapsulan en un paquete `RtpPacket`, que incluye un **header RTP** y un **payload** (los datos reales).

3. **Recepción de paquetes**
   - El receptor verifica si el paquete es RTP válido (`is_rtp()`).
   - Extrae los campos del header y el payload.
   - Muestra el mensaje o lo reensambla según la secuencia y timestamp.

4. **Identificación de emisor**
   - Cada SSRC identifica un emisor distinto.
   - Permite distinguir paquetes entre diferentes peers.

---

## Estructura del Paquete RTP

Los paquetes RTP tienen una **cabecera fija de 12 bytes**, seguida del **payload** (los datos que se transmiten).

```
Bytes 0-1:    Header fijo
Bytes 2-3:    Sequence number (incrementa cada paquete)
Bytes 4-7:    Timestamp (momento en que se grabó)
Bytes 8-11:   SSRC (identificador único del emisor)
Bytes 12+:    Datos/Payload (audio, video, etc)
```

### Desglose de los primeros bytes:

```
Byte 0: [V=2][P][X][CC=0]
        ↓    ↓  ↓  ↓
        2bits 1 1 4 bits

Byte 1: [M][PT=96]
        ↓  ↓
        1  7 bits
```

| Campo | Nombre | Descripción |
|--------|---------|-------------|
| **V** | Version | Siempre 2 (RTP v2) |
| **P** | Padding | Indica si hay padding al final del paquete |
| **X** | Extension | Si tiene extensiones adicionales |
| **CC** | CSRC Count | Número de fuentes mezcladas (normalmente 0) |
| **M** | Marker | Marca de evento especial o frame |
| **PT** | Payload Type | Tipo de datos (96 = dinámico/aplicación) |
| **Sequence Number**  | | Contador que incrementa con cada paquete enviado |
| **Timestamp** | | Marca de tiempo usada para sincronización |
| **SSRC** | |Identificador único del emisor |
| **Payload** | | Datos enviados (texto, audio, video, etc.) |

---

## Ejemplo de SSRC entre peers

Cada participante tiene un **SSRC único**, usado para identificar el origen de los paquetes RTP.

```
Usuario A:  SSRC = 3847562912
Usuario B:  SSRC = 2918475632
Usuario C:  SSRC = 1562847932
```

El **SSRC** sirve para:
- Identificar quién envía cada paquete.  
- Detectar si cambió el emisor.  
- Sincronizar múltiples flujos del mismo usuario.

---

## Ejemplo Práctico del Flujo RTP

### Envío

1. Usuario Bob escribe: `"Hola"`  
2. Se convierte a bytes: `[72, 111, 108, 97]`  
3. Se crea un paquete RTP:

```
seq = 1234          // Número incremental
ts = 160            // Marca temporal
ssrc = 3847562912   // Identificador del emisor
payload = "Hola"
```

4. Se codifica a bytes RTP (12 bytes de header + 4 bytes de payload = 16 bytes)  
5. Se envía por UDP a `127.0.0.1:5001`

---

### Recepción

1. Se recibe un paquete UDP (16 bytes).  
2. Se verifica si es RTP válido (mínimo 12 bytes y versión = 2).  
3. Se parsea el header:

```
seq = 1234
ts = 160
ssrc = 3847562912
```

4. Se extrae el payload: `"Hola"`  
5. Se muestra en pantalla: `[user_bob] Hola`  
6. Se detectan pérdidas si el número de secuencia no sigue el orden esperado.

---

## Funciones principales del código (`rtp.rs`)

| Función | Descripción |
|----------|-------------|
| **RtpHeader::new()** | Crea la cabecera RTP con valores iniciales |
| **RtpPacket::to_bytes()** | Convierte el paquete a bytes listos para enviar |
| **RtpPacket::from_bytes()** | Decodifica bytes recibidos a estructura RTP |
| **RtpPacket::is_rtp()** | Verifica si un datagrama corresponde a RTP |
| **RtpSession::new()** | Crea una nueva sesión RTP con SSRC único |
| **RtpSession::create_packet()** | Genera un paquete RTP con los datos a enviar |
| **RtpSession::advance_timestamp()** | Avanza el timestamp según tiempo transcurrido |
| **RtpSession::generate_ssrc()** | Genera SSRC aleatorio único |

---

## Conclusión

El protocolo RTP es la base para el transporte de datos en tiempo real dentro de este sistema P2P (peer to peer).  
Cada paquete incluye información de **identidad, tiempo y tipo de datos**, permitiendo que los peers sincronicen y reconstruyan correctamente los mensajes enviados.
