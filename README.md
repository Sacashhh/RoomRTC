# RoomRTC — BogoSoft (Taller de Programación, FIUBA)

Proyecto académico desarrollado en el contexto de **Taller de Programación (FIUBA)** por **BogoSoft**:

- Ariel Salmaso — 111139
- Camilo Ignacio Campos Durán — 109368
- Franco Favotti — 109388
- Lorenzo Greco — 110118

## Descripción del proyecto

**RoomRTC** es un sistema de **comunicación y videoconferencias en tiempo real** para **red local (LAN)**, diseñado con una arquitectura **cliente–servidor** para señalización/gestión de salas y **conexiones P2P** entre clientes para el intercambio de medios. El objetivo es permitir llamadas y colaboración (audio, video y canales de datos) **sin depender de servicios externos** de videollamada: la coordinación ocurre a través del servidor de señalización y el transporte de medios se realiza entre pares una vez establecida la sesión.

En términos del problema que resuelve, RoomRTC aborda la necesidad de:

- **Comunicación en tiempo real** (voz/video) en entornos controlados (por ejemplo, laboratorios o redes de facultad/empresa).
- **Señalización y autenticación básica** centralizadas en un servidor local, con **intercambio de SDP/ICE** entre clientes.
- **Canales de datos** para funcionalidades complementarias (por ejemplo, chat/archivos según los módulos del cliente), apoyándose en el stack de transporte implementado en el proyecto.
- **Ejecución reproducible** mediante archivos de configuración y certificados de ejemplo incluidos en el repositorio.

> Nota: este README documenta la **estructura y el flujo actual del repositorio** (binaries, módulos y configuración). La lógica de red, concurrencia y protocolos existentes se mantiene sin cambios.

## Stack tecnológico y crates principales

**Lenguaje y tooling**

- **Rust** (edición 2021), gestionado con **Cargo**.
- Crate principal definido en `Cargo.toml` como **`room_rtc`** (lib + binaries).

**Binaries (según `Cargo.toml`)**

- `servidor` → `src/main_servidor.rs` (arranque del servidor de señalización).
- `cliente` → `src/main.rs` (aplicación de escritorio/cliente).

**Dependencias destacadas (de `Cargo.toml`)**

- **Interfaz gráfica (cliente):** `eframe` (egui/eframe) para la UI.
- **Medios / captura y códecs:** `nokhwa` (captura de cámara, con features para V4L en Linux y threading de salida), `vpx-rs` (VP8/VPX), `image`, `yuv`, `cpal` (audio), `opus` (audio Opus).
- **Red y transporte:** `local-ip-address` (detección de IP local), `sctp-proto`, `bytes`.
- **Seguridad / criptografía:** `dimpl` (DTLS/SRTP según integración del proyecto), `sha2`, `aes-gcm`, `native-tls` (TLS para el canal de señalización/servidor según módulos).
- **Utilidades:** `mime_guess`, `rfd` (diálogos de archivos).

La lista completa y versiones exactas están en `Cargo.toml`.

## Arquitectura del sistema

La arquitectura se organiza en torno a dos procesos: **servidor de señalización** y **clientes**. El código fuente está bajo `src/` con módulos separados para servidor y cliente.

### Componentes principales (módulos reales)

- **Entrada y composición**
  - `src/main_servidor.rs`: punto de entrada del binario `servidor`. Carga configuración desde `config/server.config`, inicializa `Logger`, muestra información de arranque y levanta `Server`.
  - `src/main.rs`: punto de entrada del binario `cliente`. Carga `Config` desde `config/client.config`, inicializa `Logger`, prepara `Connection` y `CameraController`, y lanza la UI con `eframe` (`GuiApp`).
  - `src/lib.rs`: expone módulos públicos (`client`, `config_loader`, `errors`, `logger`, `server`, `sync_utils`).

- **Servidor (`src/server/`)**
  - `servidor.rs`: implementación del servidor de señalización (aceptación de conexiones, orquestación del servicio).
  - `protocol.rs`: definición/soporte del protocolo de mensajes entre cliente y servidor.
  - `storage.rs`: persistencia/almacenamiento en memoria o en archivos según la implementación del módulo (por ejemplo, datos de usuarios/estado de salas si aplica).
  - `tls_config.rs`: configuración TLS para el servidor (uso de certificados en `certs/`).
  - `mod.rs`: exporta los submódulos del servidor.

- **Cliente (`src/client/`)**
  - `connection.rs`: creación y gestión de la conexión de alto nivel del cliente (incluye integración con configuración y logger).
  - `server_client.rs` y `server_listener.rs`: comunicación con el servidor de señalización y escucha de eventos/mensajes del servidor.
  - `interfaz.rs` / `ui/`: interfaz gráfica y pantallas (flujo de registro/inicio de sesión y vistas de llamada según la UI).
  - `sdp/`, `ice/`, `stun.rs`: manejo de descripción de sesión (SDP), ICE y STUN para establecimiento de conectividad P2P.
  - `peer.rs`, `call/`, `threads/`, `thread.rs`: lógica de pares, estado de llamada y coordinación de trabajo concurrente/hilos.
  - `camera.rs`: control de cámara/dispositivo de video.
  - `rtcp/`, `packets/`: manejo de paquetes RTP/RTCP y estructuras relacionadas.
  - `crypto/`, `rand.rs`: utilidades criptográficas y aleatorización usadas por el stack seguro.
  - `sctp_transport.rs`, `sctp_channel.rs`, `dcep.rs`: transporte/canales de datos (SCTP/DataChannel según diseño del proyecto).
  - `mod.rs`: exporta los submódulos del cliente.

- **Transversales**
  - `src/config_loader.rs`: carga de archivos de configuración tipo clave/valor (`Config::load`, getters tipados) usados por cliente y servidor.
  - `src/logger.rs`: logger con salida a archivo en `logs/` y control de impresión por consola según configuración.
  - `src/errors.rs`: tipos de error del dominio (I/O, SDP, candidatos ICE, bind/conexión, codec, etc.).
  - `src/sync_utils.rs`: utilidades de sincronización (por ejemplo, bloqueo seguro de mutex).

### Flujo de interacción (alto nivel)

1. **Servidor de señalización** (`servidor`) se inicia y escucha en la dirección/puerto definidos en `config/server.config` (por defecto `0.0.0.0:8080`, según `src/main_servidor.rs`). Informa la IP local detectada cuando es posible.
2. **Clientes** (`cliente`) cargan `config/client.config`. Pueden recibir la dirección del servidor por argumento de línea de comandos o usar `server_address` del archivo de configuración.
3. A través del canal de señalización (TLS/servidor según implementación en `server_client`/`tls_config`), los clientes realizan **registro e inicio de sesión** en la UI y coordinan sesiones/salas.
4. Para establecer comunicación **P2P** de medios/datos, se utilizan componentes de **SDP/ICE/STUN** y el transporte asociado en `client/` (RTP/RTCP, SCTP/canales de datos y módulos de llamada), manteniendo la **señalización** fuera del camino de datos una vez negociado el enlace.

### Concurrencia y sincronización

- El proyecto usa **hilos del sistema** y estructuras de concurrencia de la biblioteca estándar de Rust (por ejemplo, primitivas en `std::sync` y módulos como `client::threads`, `client::thread`, `sync_utils`). El diseño busca separar responsabilidades (UI, red, captura de medios, señalización) mediante hilos/tareas coordinadas.
- El **`Logger`** está pensado para escritura asíncrona/centralizada desde distintos hilos (canal interno), reduciendo bloqueo directo en la E/S desde el hilo principal de trabajo.
- La sincronización compartida se apoya en utilidades del repositorio (por ejemplo, `secure_lock`) y patrones habituales de Rust para estado compartido entre hilos.

### Seguridad y certificados

- El servidor utiliza configuración TLS definida en `src/server/tls_config.rs` y material criptográfico de apoyo en `certs/` (por ejemplo, `certs/cert.pem`, `certs/key.pem` incluidos en el repositorio para **entornos de desarrollo/pruebas locales**).
- Además existen módulos de criptografía en `src/client/crypto/` y dependencias como `dimpl`, `sha2`, `aes-gcm`, `native-tls` según el flujo implementado (DTLS/SRTP y protección de canales, según el código existente).

## Configuración (`config/`)

Archivos versionados para facilitar pruebas locales:

- `config/server.config`
  - `port` (entero, por defecto en código: `8080`)
  - `max_users` (entero, por defecto: `10`)
  - `log_enabled` (`true`/`false`)
- `config/client.config` (ejemplo actual): incluye `server_address`, `stun_server`, parámetros de video, `socket_timeout_ms`, `jitter_buffer_ms`, `log_enabled`, entre otros campos presentes en el archivo.

Ajuste estos valores según su red local antes de ejecutar múltiples clientes o cambiar el puerto del servidor.

## Guía de compilación y ejecución

### Requisitos

- **Rust** y **Cargo** instalados (toolchain compatible con la edición del proyecto).
- **CMake** instalado (recomendado para builds que compilan dependencias nativas). En entornos con **CMake 4+**, algunos proyectos C antiguos pueden requerir permitir políticas antiguas.
- En **Linux (Debian/Ubuntu)**, instale dependencias de sistema típicas para audio/video/UI y TLS (ajuste según su distro). Ejemplo usado en CI:

```bash
sudo apt-get update
sudo apt-get install -y \
  libvpx-dev \
  libopus-dev \
  libasound2-dev \
  libssl-dev \
  libudev-dev \
  pkg-config \
  cmake \
  clang \
  libclang-dev \
  libgtk-3-dev \
  libxcb-render0-dev \
  libxcb-shape0-dev \
  libxcb-xfixes0-dev \
  libxkbcommon-dev
```

- En Windows/macOS, verifique los requisitos nativos de `cpal`, `nokhwa` y captura de cámara/audio de su plataforma.

### Solución de problemas (Linux / CMake)

- Si la compilación falla en dependencias nativas como `audiopus_sys` con errores relacionados a **CMake ≥ 4.0** (políticas antiguas rechazadas), defina:

```bash
export CMAKE_POLICY_VERSION_MINIMUM=3.5
```

antes de ejecutar `cargo build` / `cargo test` (o equivalentes en su shell). En CI esto se configura mediante la variable de entorno `CMAKE_POLICY_VERSION_MINIMUM=3.5`.

### Compilar

Desde la raíz del repositorio:

```bash
cargo build
```

Para una compilación optimizada:

```bash
cargo build --release
```

### Ejecutar tests

```bash
cargo test
```

### Levantar el servidor (señalización)

En una terminal:

```bash
cargo run --bin servidor
```

El servidor leerá `config/server.config`. Por defecto escucha en `0.0.0.0:8080` (salvo que cambie `port`). Revise la salida en consola y los archivos generados en `logs/` si `log_enabled` está activo.

### Conectar clientes (red local o `localhost`)

En **terminales separadas** (o máquinas distintas en la misma LAN):

```bash
cargo run --bin cliente
```

Comportamiento relevante (ver `src/main.rs`):

- Si pasa un argumento, se usa como dirección del servidor:  
  `cargo run --bin cliente -- 192.168.x.y:8080`
- Si no pasa argumentos, se usa `server_address` de `config/client.config`.

Recomendaciones:

- Para pruebas en la misma máquina, use `127.0.0.1:8080` (y asegúrese de que `config/client.config` apunte a esa dirección o pase el argumento).
- Para pruebas en **red local**, use la IP LAN del equipo donde corre el `servidor` (el servidor imprime la IP local detectada al iniciar, cuando está disponible). Todos los clientes deben poder alcanzar esa IP y puerto.
- Para una experiencia completa de llamada entre pares, inicie **al menos dos clientes** conectados al mismo servidor.

### Flujo de uso en la aplicación (resumen)

1. Inicie el **servidor**.
2. Inicie uno o más **clientes**.
3. En la UI del cliente, utilice las opciones de **registro** o **inicio de sesión** según el flujo implementado.
4. Una vez autenticado, utilice las funciones de la aplicación para iniciar/gestionar llamadas con otros usuarios registrados (según la UI disponible).

### Script auxiliar: `test_network.sh`

El repositorio incluye `test_network.sh` (Bash) para **simular condiciones de red** con `tc` (Linux), útil para pruebas de robustez (pérdida, latencia, jitter). Ejemplos de uso (requiere permisos adecuados y `iproute2`):

```bash
./test_network.sh status
./test_network.sh clean
./test_network.sh light
```

> Este script está orientado a entornos Linux con `tc`. No modifica la lógica de la aplicación; solo condiciona la red del sistema.

## Pruebas locales con certificados y configuración

- **`certs/`**: contiene material para TLS de desarrollo (`cert.pem`, `key.pem`). Manténgalos para pruebas locales salvo que su entorno exija otros certificados; no modifique la lógica de seguridad del proyecto, solo la configuración de despliegue local si es necesario.
- **`config/`**: versionado intencionalmente para facilitar la ejecución de pruebas. Ajuste IPs/puertos según su red.
- **Logs**: cuando están habilitados, se escriben en el directorio `logs/` (gestionado por `src/logger.rs`).

## Estructura del repositorio (referencia rápida)

- `Cargo.toml` — definición del crate, binaries y dependencias.
- `src/main.rs` — binario `cliente`.
- `src/main_servidor.rs` — binario `servidor`.
- `src/lib.rs`, `src/client/`, `src/server/`, módulos transversales.
- `config/` — `client.config`, `server.config`.
- `certs/` — certificados/clave para pruebas locales.
- `docs/` — documentación técnica adicional del proyecto (por ejemplo, notas sobre audio, cámara, SDP, RTP, ICE, UI, transferencia de archivos).
- `test_network.sh` — utilidades de simulación de red (Linux).
- `test_credentials.csv` — datos de apoyo para pruebas (si aplica a su flujo local).

## Capturas de pantalla

A continuación se reserva un espacio para material visual del proyecto (interfaz, flujo de llamada, paneles, etc.). Agregue imágenes en `docs/screenshots/` y referéncielas aquí.

<!-- Placeholder: reemplazar por imágenes reales cuando estén disponibles -->

- **Pantalla de inicio / autenticación**
  - `![Inicio de sesión](docs/screenshots/login.png)`

- **Vista principal / lobby**
  - `![Lobby](docs/screenshots/lobby.png)`

- **En llamada (video/audio)**
  - `![Llamada](docs/screenshots/call.png)`

- **Configuración o información adicional**
  - `![Configuración](docs/screenshots/settings.png)`

> Sugerencia: use nombres de archivo descriptivos y mantenga las capturas actualizadas con la versión presentada en el portfolio.
