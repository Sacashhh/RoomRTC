# Cámara (Módulo de Captura de Video)

## ¿Qué es el módulo de cámara?

El módulo **Camera** permite capturar y mostrar video en tiempo real desde una cámara conectada al sistema (por ejemplo, una webcam).  
Forma parte del flujo visual de la aplicación, siendo utilizada principalmente por las pantallas gráficas de la interfaz.

---

## ¿Cómo funciona?

El módulo sigue un diseño **no bloqueante**, con un hilo dedicado a la captura y un controlador (`CameraController`) que gestiona el estado de la cámara.

### 1. Controlador (`CameraController`)

El controlador mantiene el estado de la cámara (`ON` / `OFF`) mediante un flag atómico compartido:

```rust
pub struct CameraController {
    running: Arc<AtomicBool>,
}
```

Sus métodos principales son:

- `start_camera()` → inicia la captura y habilita el flujo de video.  
- `stop_camera()` → detiene la captura y libera el recurso.

---

### 2. Captura de Video

La captura utiliza la librería **nokhwa**, que permite acceder a dispositivos de video en **Linux (V4L2)** y otros sistemas.  
El flujo general es:

1. Detectar la cámara disponible (`/dev/video*`).
2. Inicializarla con formato **MJPEG**.
3. Crear un hilo que actualiza los frames en una estructura compartida.

La estructura compartida tiene esta forma:

```rust
pub type SharedFrame = Arc<(Mutex<Option<image::RgbImage>>, Condvar)>;
```

Esta estructura garantiza acceso concurrente y seguro entre el hilo de captura y los componentes gráficos que la utilizan.

---

## Uso en el Proyecto

El módulo **Camera** se integra en las capas gráficas del sistema:

- En `interfaz.rs` se inicializa el controlador y la referencia compartida (`SharedFrame`), que luego se distribuyen al resto de la **UI**.  
- En `video_screen.rs` se utiliza para mostrar la cámara local y las imágenes recibidas desde otros peers.

Su función es **proveer los frames** que las pantallas visualizan, sin involucrarse en la lógica de interfaz.

---

## Dependencias Principales

| Librería | Uso | Descripción |
|-----------|-----|-------------|
| **nokhwa** | Captura | Manejo de dispositivos de video. |
| **image** | Procesamiento | Conversión de buffers RGB. |
| **std::sync (Arc, Mutex, Condvar)** | Sincronización | Compartición del frame actual. |

---

## Rol dentro del Proyecto

El módulo **Camera** cumple con los siguientes objetivos:

1. **Captura de video local** para previsualización y transmisión.  
2. **Independencia de la interfaz**, permitiendo que cualquier pantalla consuma los frames.  

Gracias a esto, la lógica de video se mantiene aislada y reutilizable.

---

## Estructura del Módulo

| Archivo | Descripción |
|----------|--------------|
| **camera.rs** | Control y captura de video (`CameraController`, `SharedFrame`). |
| **video_screen.rs** | Pantalla donde se muestran los frames locales y remotos. |
| **interfaz.rs** | Controlador de flujo entre pantallas y responsable de iniciar el módulo. |

---

## Resumen

| Componente | Rol |
|-------------|-----|
| **CameraController** | Controla el estado ON/OFF de la cámara. |
| **SharedFrame** | Contenedor compartido del último frame capturado. |
| **nokhwa** | Captura de video desde dispositivos del sistema. |
