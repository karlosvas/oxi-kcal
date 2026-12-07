//! Cámara del escáner: vista previa y lectura de códigos de barras de producto.
//!
//! En Android abre la cámara trasera con Camera2 del NDK y recibe los fotogramas
//! en YUV por un `AImageReader`; solo se usa el canal Y (luminancia), girado como
//! se ve el teléfono en vertical. Lo que se muestra es lo que se analiza.
//! En escritorio no hay cámara: `OXIDE_SCAN_CODE=<código>` pinta ese código y lo lee.

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use rxing::{BarcodeFormat, DecodeHints};

/// Recorte central que se muestra y se analiza (ancho × alto, en vertical).
pub const VIEW_WIDTH: usize = 720;
pub const VIEW_HEIGHT: usize = 540;

#[derive(Debug)]
pub enum StartError {
    /// Falta el permiso de cámara.
    Permission,
    /// No hay cámara utilizable.
    Unavailable(String),
}

/// Fotograma en escala de grises.
pub struct Frame {
    pub luma: Vec<u8>,
    pub width: usize,
    pub height: usize,
}

/// Lo que comparten el hilo de la cámara y la UI.
#[derive(Default)]
struct Shared {
    frame: Mutex<Option<Frame>>,
    code: Mutex<Option<String>>,
    error: Mutex<Option<String>>,
    stop: AtomicBool,
}

impl Shared {
    /// Intenta leer el código (hasta encontrar uno) y deja el fotograma para la UI.
    fn process(&self, frame: Frame) {
        let pending = self.code.lock().is_ok_and(|c| c.is_none());
        if pending && let Some(code) = decode(&frame.luma, frame.width, frame.height) {
            log::info!("código leído: {code}");
            if let Ok(mut c) = self.code.lock() {
                *c = Some(code);
            }
        }
        if let Ok(mut f) = self.frame.lock() {
            *f = Some(frame);
        }
    }

    #[cfg(target_os = "android")]
    fn fail(&self, error: String) {
        log::warn!("cámara: {error}");
        if let Ok(mut e) = self.error.lock() {
            e.get_or_insert(error);
        }
    }
}

/// Cámara abierta; se cierra al soltarla.
pub struct Scanner {
    shared: Arc<Shared>,
    worker: Option<JoinHandle<()>>,
}

impl Scanner {
    pub fn start() -> Result<Scanner, StartError> {
        let shared = Arc::new(Shared::default());
        let worker = start_camera(&shared)?;
        Ok(Scanner { shared, worker: Some(worker) })
    }

    /// Último fotograma, si hay uno nuevo desde la vez anterior.
    pub fn take_frame(&self) -> Option<Frame> {
        self.shared.frame.lock().ok()?.take()
    }

    pub fn code(&self) -> Option<String> {
        self.shared.code.lock().ok()?.clone()
    }

    /// La cámara ha dejado de funcionar (otra app la ha cogido, error del dispositivo…).
    pub fn error(&self) -> Option<String> {
        self.shared.error.lock().ok()?.clone()
    }
}

impl Drop for Scanner {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Relaxed);
        // Esperar al cierre: si no, volver a abrirla enseguida falla porque sigue en uso.
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

// ───────────────────────── Lectura ─────────────────────────

/// Lee un código de producto (EAN-13, EAN-8, UPC-A, UPC-E) en una imagen en gris.
pub fn decode(luma: &[u8], width: usize, height: usize) -> Option<String> {
    let formats = [BarcodeFormat::EAN_13, BarcodeFormat::EAN_8, BarcodeFormat::UPC_A, BarcodeFormat::UPC_E];
    let mut hints = DecodeHints {
        PossibleFormats: Some(HashSet::from(formats)),
        // Prueba más filas y también la imagen girada: lee el código aunque esté en vertical.
        TryHarder: Some(true),
        ..Default::default()
    };
    let result =
        rxing::helpers::detect_in_luma_slice_with_hints(luma, width as u32, height as u32, None, &mut hints).ok()?;
    let text = result.getText();
    // Open Food Facts guarda los UPC-A como EAN-13 con un 0 delante.
    Some(if text.len() == 12 { format!("0{text}") } else { text.to_string() })
}

/// Recorte central de `out_w × out_h` (como mucho) del plano Y del sensor, girado
/// `rotation` grados en sentido horario para verlo derecho.
pub fn upright_crop(
    plane: &[u8],
    stride: usize,
    width: usize,
    height: usize,
    rotation: u32,
    out_w: usize,
    out_h: usize,
) -> Frame {
    let (up_w, up_h) = if rotation % 180 == 90 { (height, width) } else { (width, height) };
    let (w, h) = (out_w.min(up_w), out_h.min(up_h));
    let (x0, y0) = ((up_w - w) / 2, (up_h - h) / 2);
    let mut luma = Vec::with_capacity(w * h);
    for y in y0..y0 + h {
        for x in x0..x0 + w {
            let (sx, sy) = match rotation {
                90 => (y, height - 1 - x),
                180 => (width - 1 - x, height - 1 - y),
                270 => (width - 1 - y, x),
                _ => (x, y),
            };
            luma.push(plane.get(sy * stride + sx).copied().unwrap_or(0));
        }
    }
    Frame { luma, width: w, height: h }
}

// ───────────────────────── Android ─────────────────────────

#[cfg(target_os = "android")]
fn start_camera(shared: &Arc<Shared>) -> Result<JoinHandle<()>, StartError> {
    if !crate::platform::has_camera_permission() {
        return Err(StartError::Permission);
    }
    let (ready_tx, ready_rx) = std::sync::mpsc::channel();
    let sink = shared.clone();
    let worker = std::thread::Builder::new()
        .name("cámara".into())
        .spawn(move || match android::Camera::open(&sink) {
            Ok(camera) => {
                let _ = ready_tx.send(Ok(()));
                camera.run(&sink);
            }
            Err(e) => {
                let _ = ready_tx.send(Err(e));
            }
        })
        .map_err(|e| StartError::Unavailable(format!("no se pudo iniciar el hilo de la cámara: {e}")))?;
    match ready_rx.recv_timeout(Duration::from_secs(5)) {
        Ok(Ok(())) => Ok(worker),
        Ok(Err(e)) => {
            let _ = worker.join();
            Err(StartError::Unavailable(e))
        }
        Err(_) => {
            shared.stop.store(true, Ordering::Relaxed);
            Err(StartError::Unavailable("la cámara no responde".into()))
        }
    }
}

#[cfg(target_os = "android")]
mod android {
    use std::ffi::{CStr, CString, c_int, c_void};
    use std::ptr;
    use std::sync::atomic::Ordering;
    use std::time::Duration;

    use ndk::media::image_reader::{AcquireResult, Image, ImageFormat, ImageReader};
    use ndk_sys as ffi;

    use super::{Frame, Shared, VIEW_HEIGHT, VIEW_WIDTH, upright_crop};

    #[link(name = "camera2ndk")]
    unsafe extern "C" {}

    /// Resolución pedida al sensor (horizontal): de sobra para leer el código.
    const WIDTH: i32 = 1280;
    const HEIGHT: i32 = 720;

    /// Cámara trasera emitiendo fotogramas al `ImageReader`. Todo vive en el hilo de la cámara.
    pub struct Camera {
        manager: *mut ffi::ACameraManager,
        device: *mut ffi::ACameraDevice,
        outputs: *mut ffi::ACaptureSessionOutputContainer,
        output: *mut ffi::ACaptureSessionOutput,
        target: *mut ffi::ACameraOutputTarget,
        request: *mut ffi::ACaptureRequest,
        session: *mut ffi::ACameraCaptureSession,
        /// Se suelta después de cerrar la sesión (orden de los campos en `Drop`).
        reader: ImageReader,
        /// Giro horario que pone derecha la imagen del sensor.
        rotation: u32,
    }

    fn check(status: ffi::camera_status_t, what: &str) -> Result<(), String> {
        if status == ffi::camera_status_t::ACAMERA_OK { Ok(()) } else { Err(format!("{what}: error {}", status.0)) }
    }

    unsafe extern "C" fn on_disconnected(context: *mut c_void, _device: *mut ffi::ACameraDevice) {
        // Seguridad: `context` es el `Shared` del hilo, que vive más que la cámara.
        let shared = unsafe { &*(context as *const Shared) };
        shared.fail("desconectada".into());
    }

    unsafe extern "C" fn on_error(context: *mut c_void, _device: *mut ffi::ACameraDevice, error: c_int) {
        let shared = unsafe { &*(context as *const Shared) };
        shared.fail(format!("error del dispositivo {error}"));
    }

    unsafe extern "C" fn on_session(_context: *mut c_void, _session: *mut ffi::ACameraCaptureSession) {}

    impl Camera {
        pub fn open(shared: &Shared) -> Result<Camera, String> {
            let reader = ImageReader::new(WIDTH, HEIGHT, ImageFormat::YUV_420_888, 3)
                .map_err(|e| format!("no se pudo crear el lector de imágenes: {e}"))?;
            // Seguridad: llamadas a la API C de Camera2; cada puntero se comprueba al
            // crearse y `Drop` libera solo los que llegaron a crearse.
            unsafe {
                let mut cam = Camera {
                    manager: ffi::ACameraManager_create(),
                    device: ptr::null_mut(),
                    outputs: ptr::null_mut(),
                    output: ptr::null_mut(),
                    target: ptr::null_mut(),
                    request: ptr::null_mut(),
                    session: ptr::null_mut(),
                    reader,
                    rotation: 90,
                };
                if cam.manager.is_null() {
                    return Err("no hay gestor de cámaras".into());
                }
                let (id, rotation) = back_camera(cam.manager)?;
                cam.rotation = rotation;

                let mut device_callbacks = ffi::ACameraDevice_StateCallbacks {
                    context: shared as *const Shared as *mut c_void,
                    onDisconnected: Some(on_disconnected),
                    onError: Some(on_error),
                };
                check(
                    ffi::ACameraManager_openCamera(cam.manager, id.as_ptr(), &mut device_callbacks, &mut cam.device),
                    "abrir la cámara",
                )?;

                let window = cam.reader.window().map_err(|e| format!("sin superficie del lector: {e}"))?;
                let window = window.ptr().as_ptr() as *mut ffi::ACameraWindowType;
                check(ffi::ACaptureSessionOutputContainer_create(&mut cam.outputs), "salidas")?;
                check(ffi::ACaptureSessionOutput_create(window, &mut cam.output), "salida")?;
                check(ffi::ACaptureSessionOutputContainer_add(cam.outputs, cam.output), "añadir salida")?;
                check(ffi::ACameraOutputTarget_create(window, &mut cam.target), "destino")?;
                check(
                    ffi::ACameraDevice_createCaptureRequest(
                        cam.device,
                        ffi::ACameraDevice_request_template::TEMPLATE_PREVIEW,
                        &mut cam.request,
                    ),
                    "petición",
                )?;
                check(ffi::ACaptureRequest_addTarget(cam.request, cam.target), "destino de la petición")?;
                // Enfoque continuo: el código suele estar cerca.
                let af = ffi::acamera_metadata_enum_acamera_control_af_mode::ACAMERA_CONTROL_AF_MODE_CONTINUOUS_PICTURE.0
                    as u8;
                let _ = ffi::ACaptureRequest_setEntry_u8(
                    cam.request,
                    ffi::acamera_metadata_tag::ACAMERA_CONTROL_AF_MODE.0,
                    1,
                    &af,
                );

                let session_callbacks = ffi::ACameraCaptureSession_stateCallbacks {
                    context: ptr::null_mut(),
                    onClosed: Some(on_session),
                    onReady: Some(on_session),
                    onActive: Some(on_session),
                };
                check(
                    ffi::ACameraDevice_createCaptureSession(cam.device, cam.outputs, &session_callbacks, &mut cam.session),
                    "sesión",
                )?;
                let mut requests = [cam.request];
                check(
                    ffi::ACameraCaptureSession_setRepeatingRequest(
                        cam.session,
                        ptr::null_mut(),
                        1,
                        requests.as_mut_ptr(),
                        ptr::null_mut(),
                    ),
                    "vista previa",
                )?;
                log::info!("cámara abierta (giro {rotation}°)");
                Ok(cam)
            }
        }

        /// Lee fotogramas hasta que la UI suelte el escáner.
        pub fn run(&self, shared: &Shared) {
            while !shared.stop.load(Ordering::Relaxed) {
                match self.reader.acquire_latest_image() {
                    Ok(AcquireResult::Image(image)) => match self.frame(&image) {
                        Some(frame) => {
                            drop(image);
                            shared.process(frame);
                        }
                        None => std::thread::sleep(Duration::from_millis(10)),
                    },
                    Ok(_) => std::thread::sleep(Duration::from_millis(10)),
                    Err(e) => {
                        log::warn!("cámara: fotograma perdido: {e}");
                        std::thread::sleep(Duration::from_millis(50));
                    }
                }
            }
        }

        fn frame(&self, image: &Image) -> Option<Frame> {
            let plane = image.plane_data(0).ok()?;
            let stride = image.plane_row_stride(0).ok()? as usize;
            let (w, h) = (image.width().ok()? as usize, image.height().ok()? as usize);
            Some(upright_crop(plane, stride, w, h, self.rotation, VIEW_WIDTH, VIEW_HEIGHT))
        }
    }

    impl Drop for Camera {
        fn drop(&mut self) {
            // Seguridad: punteros creados en `open` (o nulos), liberados una sola vez.
            unsafe {
                if !self.session.is_null() {
                    ffi::ACameraCaptureSession_stopRepeating(self.session);
                    ffi::ACameraCaptureSession_close(self.session);
                }
                if !self.request.is_null() {
                    ffi::ACaptureRequest_free(self.request);
                }
                if !self.target.is_null() {
                    ffi::ACameraOutputTarget_free(self.target);
                }
                if !self.outputs.is_null() {
                    ffi::ACaptureSessionOutputContainer_free(self.outputs);
                }
                if !self.output.is_null() {
                    ffi::ACaptureSessionOutput_free(self.output);
                }
                if !self.device.is_null() {
                    ffi::ACameraDevice_close(self.device);
                }
                if !self.manager.is_null() {
                    ffi::ACameraManager_delete(self.manager);
                }
            }
        }
    }

    /// Primera cámara trasera y la orientación de su sensor.
    unsafe fn back_camera(manager: *mut ffi::ACameraManager) -> Result<(CString, u32), String> {
        unsafe {
            let mut list: *mut ffi::ACameraIdList = ptr::null_mut();
            check(ffi::ACameraManager_getCameraIdList(manager, &mut list), "lista de cámaras")?;
            let count = usize::try_from((*list).numCameras).unwrap_or(0);
            let ids: Vec<CString> =
                (0..count).map(|i| CStr::from_ptr(*(*list).cameraIds.add(i)).to_owned()).collect();
            ffi::ACameraManager_deleteCameraIdList(list);

            let mut first = None;
            for id in ids {
                let mut meta: *mut ffi::ACameraMetadata = ptr::null_mut();
                if ffi::ACameraManager_getCameraCharacteristics(manager, id.as_ptr(), &mut meta)
                    != ffi::camera_status_t::ACAMERA_OK
                {
                    continue;
                }
                let mut entry: ffi::ACameraMetadata_const_entry = std::mem::zeroed();
                let facing = (ffi::ACameraMetadata_getConstEntry(meta, ffi::acamera_metadata_tag::ACAMERA_LENS_FACING.0, &mut entry)
                    == ffi::camera_status_t::ACAMERA_OK
                    && entry.count > 0)
                    .then(|| *entry.data.u8_);
                let rotation = (ffi::ACameraMetadata_getConstEntry(
                    meta,
                    ffi::acamera_metadata_tag::ACAMERA_SENSOR_ORIENTATION.0,
                    &mut entry,
                ) == ffi::camera_status_t::ACAMERA_OK
                    && entry.count > 0)
                    .then(|| u32::try_from(*entry.data.i32_).unwrap_or(90))
                    .unwrap_or(90);
                ffi::ACameraMetadata_free(meta);
                let back = ffi::acamera_metadata_enum_acamera_lens_facing::ACAMERA_LENS_FACING_BACK.0 as u8;
                if facing == Some(back) {
                    return Ok((id, rotation));
                }
                first.get_or_insert((id, rotation));
            }
            first.ok_or_else(|| "no hay cámaras".into())
        }
    }
}

// ───────────────────────── Escritorio ─────────────────────────

#[cfg(not(target_os = "android"))]
fn start_camera(shared: &Arc<Shared>) -> Result<JoinHandle<()>, StartError> {
    let code = std::env::var("OXIDE_SCAN_CODE")
        .map_err(|_| StartError::Unavailable("no hay cámara en escritorio: usa OXIDE_SCAN_CODE=<código>".into()))?;
    let bars = ean13::bars(&code)
        .ok_or_else(|| StartError::Unavailable(format!("OXIDE_SCAN_CODE no es un EAN-13 válido: {code}")))?;
    let sink = shared.clone();
    Ok(std::thread::spawn(move || {
        let started = std::time::Instant::now();
        while !sink.stop.load(Ordering::Relaxed) {
            // Primero un momento sin código, como al apuntar con el móvil.
            let ready = started.elapsed() > Duration::from_millis(1200);
            let luma = ean13::render(if ready { &bars } else { &[] }, VIEW_WIDTH, VIEW_HEIGHT);
            sink.process(Frame { luma, width: VIEW_WIDTH, height: VIEW_HEIGHT });
            std::thread::sleep(Duration::from_millis(60));
        }
    }))
}

/// Dibuja un EAN-13 (para probar sin cámara y en los tests).
#[cfg(any(test, not(target_os = "android")))]
mod ean13 {
    const L: [u8; 10] = [0x0D, 0x19, 0x13, 0x3D, 0x23, 0x31, 0x2F, 0x3B, 0x37, 0x0B];
    /// Paridad (G = 1) de los 6 dígitos de la izquierda según el primero.
    const PARITY: [u8; 10] = [0x00, 0x0B, 0x0D, 0x0E, 0x13, 0x19, 0x1C, 0x15, 0x16, 0x1A];

    /// Módulos (true = barra) de un EAN-13 con su dígito de control correcto.
    pub fn bars(code: &str) -> Option<Vec<bool>> {
        let d: Vec<u8> = code.bytes().map(|b| b.wrapping_sub(b'0')).collect();
        if d.len() != 13 || d.iter().any(|&x| x > 9) {
            return None;
        }
        let sum: u32 = d[..12].iter().enumerate().map(|(i, &x)| u32::from(x) * if i % 2 == 0 { 1 } else { 3 }).sum();
        if (10 - sum % 10) % 10 != u32::from(d[12]) {
            return None;
        }
        let mut m = Vec::with_capacity(95);
        let mut push = |bits: u8, n: u32| (0..n).rev().for_each(|i| m.push(bits >> i & 1 == 1));
        push(0b101, 3);
        for (i, &x) in d[1..7].iter().enumerate() {
            let code = L[usize::from(x)];
            let g = PARITY[usize::from(d[0])] >> (5 - i) & 1 == 1;
            // G: el R invertido de izquierda a derecha.
            push(if g { (!code & 0x7F).reverse_bits() >> 1 } else { code }, 7);
        }
        push(0b01010, 5);
        for &x in &d[7..] {
            push(!L[usize::from(x)] & 0x7F, 7);
        }
        push(0b101, 3);
        Some(m)
    }

    /// Imagen en gris con el código centrado sobre un fondo claro.
    pub fn render(bars: &[bool], width: usize, height: usize) -> Vec<u8> {
        let module = 5;
        let x0 = width.saturating_sub(bars.len() * module) / 2;
        let (y0, y1) = (height / 4, height * 3 / 4);
        let mut luma = vec![205u8; width * height];
        for y in y0..y1 {
            for (i, _) in bars.iter().enumerate().filter(|(_, b)| **b) {
                let start = y * width + x0 + i * module;
                luma[start..start + module].fill(25);
            }
        }
        luma
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_ean13_upright_and_rotated() {
        let bars = ean13::bars("8480000160164").unwrap();
        assert_eq!(bars.len(), 95);
        let luma = ean13::render(&bars, VIEW_WIDTH, VIEW_HEIGHT);
        assert_eq!(decode(&luma, VIEW_WIDTH, VIEW_HEIGHT).as_deref(), Some("8480000160164"));

        // Como lo entrega el sensor del móvil en vertical (girado 90°): se endereza y se lee.
        let (sw, sh) = (VIEW_HEIGHT, VIEW_WIDTH);
        let mut sensor = vec![0u8; sw * sh];
        for y in 0..VIEW_HEIGHT {
            for x in 0..VIEW_WIDTH {
                sensor[(sh - 1 - x) * sw + y] = luma[y * VIEW_WIDTH + x];
            }
        }
        let frame = upright_crop(&sensor, sw, sw, sh, 90, VIEW_WIDTH, VIEW_HEIGHT);
        assert_eq!((frame.width, frame.height), (VIEW_WIDTH, VIEW_HEIGHT));
        assert_eq!(frame.luma, luma);
        assert_eq!(decode(&frame.luma, frame.width, frame.height).as_deref(), Some("8480000160164"));
    }

    #[test]
    fn nothing_to_read() {
        let blank = ean13::render(&[], VIEW_WIDTH, VIEW_HEIGHT);
        assert_eq!(decode(&blank, VIEW_WIDTH, VIEW_HEIGHT), None);
        assert!(ean13::bars("8480000160165").is_none());
    }

    #[test]
    fn crop_rotations() {
        // 3 × 2:  a b c / d e f
        let plane = [1, 2, 3, 4, 5, 6];
        assert_eq!(upright_crop(&plane, 3, 3, 2, 0, 9, 9).luma, [1, 2, 3, 4, 5, 6]);
        assert_eq!(upright_crop(&plane, 3, 3, 2, 90, 9, 9).luma, [4, 1, 5, 2, 6, 3]);
        assert_eq!(upright_crop(&plane, 3, 3, 2, 180, 9, 9).luma, [6, 5, 4, 3, 2, 1]);
        assert_eq!(upright_crop(&plane, 3, 3, 2, 270, 9, 9).luma, [3, 6, 2, 5, 1, 4]);
        let center = upright_crop(&plane, 3, 3, 2, 0, 1, 2);
        assert_eq!((center.width, center.luma), (1, vec![2, 5]));
    }
}
