//! Escáner en la UI: vista previa de la cámara, lectura del código y búsqueda en
//! Open Food Facts para rellenar el formulario de alimento nuevo. Un código que ya
//! se escaneó va directo a su alimento de la lista.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

use slint::{ComponentHandle, Image, Rgb8Pixel, SharedPixelBuffer, Timer, TimerMode};

use crate::app::State;
use crate::camera::{Frame, Scanner, StartError};
use crate::catalog::find;
use crate::model::quantity_text;
use crate::platform::{self, Haptic};
use crate::products::{self, Lookup, Product};
use crate::ui::*;

/// Refresco de la vista previa y de la consulta del resultado.
const TICK: Duration = Duration::from_millis(40);

// Estados de `Scan.state` en la UI.
const IDLE: i32 = 0;
const SCANNING: i32 = 1;
const SEARCHING: i32 = 2;

// Tipos de `ScanResult.kind`.
const KNOWN: i32 = 0;
const FOUND: i32 = 1;
const MANUAL: i32 = 2;

pub(crate) struct ScanState {
    camera: Option<Scanner>,
    /// Código leído y respuesta pendiente de Open Food Facts.
    lookup: Option<(String, Receiver<Result<Lookup, String>>)>,
    ticker: Timer,
    /// Tras pedir el permiso de cámara, abre la cámara en cuanto se concede.
    permission_watch: Timer,
}

impl ScanState {
    pub(crate) fn new() -> ScanState {
        ScanState { camera: None, lookup: None, ticker: Timer::default(), permission_watch: Timer::default() }
    }
}

pub(crate) fn bind(ui: &AppWindow, state: &Rc<RefCell<State>>) {
    let scan = ui.global::<Scan>();
    let (weak, st) = (ui.as_weak(), state.clone());
    scan.on_start(move || {
        if let Some(ui) = weak.upgrade() {
            start(&ui, &st);
        }
    });
    let (weak, st) = (ui.as_weak(), state.clone());
    scan.on_stop(move || {
        if let Some(ui) = weak.upgrade() {
            stop(&ui, &mut st.borrow_mut());
        }
    });
}

fn start(ui: &AppWindow, state: &Rc<RefCell<State>>) {
    let mut guard = state.borrow_mut();
    let st: &mut State = &mut guard;
    stop(ui, st);
    let scan = ui.global::<Scan>();
    scan.set_frame(Image::default());
    match Scanner::start() {
        Ok(camera) => {
            st.scan.camera = Some(camera);
            scan.set_status("APUNTA AL CÓDIGO DE BARRAS".into());
            scan.set_state(SCANNING);
            start_ticker(ui, state, &st.scan.ticker);
        }
        Err(StartError::Permission) => {
            platform::request_camera_permission();
            watch_permission(ui, state, st);
            scan.set_status("PERMITE LA CÁMARA PARA ESCANEAR".into());
        }
        Err(StartError::Unavailable(e)) => {
            log::error!("{e}");
            scan.set_status("NO SE PUDO ABRIR LA CÁMARA".into());
        }
    }
}

/// Cierra la cámara y olvida la búsqueda en curso.
fn stop(ui: &AppWindow, st: &mut State) {
    st.scan.ticker.stop();
    st.scan.permission_watch.stop();
    st.scan.camera = None;
    st.scan.lookup = None;
    ui.global::<Scan>().set_state(IDLE);
}

fn start_ticker(ui: &AppWindow, state: &Rc<RefCell<State>>, ticker: &Timer) {
    let weak_ui = ui.as_weak();
    let weak_state = Rc::downgrade(state);
    ticker.start(TimerMode::Repeated, TICK, move || {
        let (Some(ui), Some(state)) = (weak_ui.upgrade(), weak_state.upgrade()) else { return };
        let mut guard = state.borrow_mut();
        match ui.global::<Scan>().get_state() {
            SCANNING => tick_camera(&ui, &mut guard),
            SEARCHING => poll_lookup(&ui, &mut guard),
            _ => guard.scan.ticker.stop(),
        }
    });
}

/// Vista previa; al leer un código, cierra la cámara y lo busca.
fn tick_camera(ui: &AppWindow, st: &mut State) {
    let scan = ui.global::<Scan>();
    let Some(camera) = &st.scan.camera else { return };
    if let Some(frame) = camera.take_frame() {
        scan.set_frame(preview(&frame));
    }
    if camera.error().is_some() {
        stop(ui, st);
        scan.set_status("SE HA CERRADO LA CÁMARA".into());
        return;
    }
    let Some(code) = camera.code() else { return };
    st.scan.camera = None;
    platform::haptic(Haptic::Confirm);

    let known = st.store.barcode_item(&code).ok().flatten().and_then(|id| find(&st.catalog, id)).filter(|it| !it.hidden);
    if let Some(item) = known {
        let id = i32::try_from(item.id).unwrap_or(i32::MAX);
        stop(ui, st);
        finish(ui, ScanResult { kind: KNOWN, code: code.into(), item_id: id, ..Default::default() });
        return;
    }

    let (tx, rx) = mpsc::channel();
    let query = code.clone();
    let spawned = std::thread::Builder::new().name("open-food-facts".into()).spawn(move || {
        let t = Instant::now();
        let result = products::fetch(&query);
        log::info!("Open Food Facts {query}: {:?} en {:.1?}", result.as_ref().map(|r| matches!(r, Lookup::Found(_))), t.elapsed());
        let _ = tx.send(result);
    });
    if let Err(e) = spawned {
        log::error!("no se pudo iniciar la búsqueda: {e}");
        stop(ui, st);
        finish(ui, manual(&code, None, "SIN CONEXIÓN"));
        return;
    }
    scan.set_status(format!("BUSCANDO {code}").into());
    scan.set_state(SEARCHING);
    st.scan.lookup = Some((code, rx));
}

fn poll_lookup(ui: &AppWindow, st: &mut State) {
    let Some((code, rx)) = &st.scan.lookup else { return };
    let result = match rx.try_recv() {
        Ok(r) => r,
        Err(TryRecvError::Empty) => return,
        Err(TryRecvError::Disconnected) => Err("la búsqueda se ha detenido".to_string()),
    };
    let code = code.clone();
    stop(ui, st);
    finish(
        ui,
        match result {
            Ok(Lookup::Found(p)) => found(&code, &p),
            Ok(Lookup::NoValues { name }) => manual(&code, name, "SIN VALORES EN OPEN FOOD FACTS"),
            Ok(Lookup::NotFound) => manual(&code, None, "NO ESTÁ EN OPEN FOOD FACTS"),
            Err(e) => {
                log::warn!("{e}");
                manual(&code, None, "SIN CONEXIÓN")
            }
        },
    );
}

/// Entrega el resultado: la hoja pasa a la cantidad o al formulario.
fn finish(ui: &AppWindow, result: ScanResult) {
    let scan = ui.global::<Scan>();
    scan.set_result(result);
    scan.set_results(scan.get_results() + 1);
}

fn found(code: &str, p: &Product) -> ScanResult {
    ScanResult {
        kind: FOUND,
        code: code.into(),
        item_id: -1,
        name: p.name.as_str().into(),
        unit: p.unit.index(),
        kcal: quantity_text(p.kcal).into(),
        protein: quantity_text(p.protein_g).into(),
        carbs: quantity_text(p.carbs_g).into(),
        fat: quantity_text(p.fat_g).into(),
        portion: quantity_text(p.portion.unwrap_or(100.0)).into(),
        note: format!("OPEN FOOD FACTS · {code}").into(),
    }
}

/// Sin datos utilizables: formulario a mano (con el nombre, si lo hay).
fn manual(code: &str, name: Option<String>, reason: &str) -> ScanResult {
    ScanResult {
        kind: MANUAL,
        code: code.into(),
        item_id: -1,
        name: name.unwrap_or_default().into(),
        portion: "100".into(),
        note: format!("{reason} · {code}").into(),
        ..Default::default()
    }
}

/// Fotograma en gris para la vista previa.
fn preview(frame: &Frame) -> Image {
    let mut buffer = SharedPixelBuffer::<Rgb8Pixel>::new(frame.width as u32, frame.height as u32);
    for (px, &l) in buffer.make_mut_slice().iter_mut().zip(&frame.luma) {
        *px = Rgb8Pixel { r: l, g: l, b: l };
    }
    Image::from_rgb8(buffer)
}

fn watch_permission(ui: &AppWindow, state: &Rc<RefCell<State>>, st: &State) {
    let weak_ui = ui.as_weak();
    let weak_state = Rc::downgrade(state);
    let asked = Instant::now();
    st.scan.permission_watch.start(TimerMode::Repeated, Duration::from_millis(500), move || {
        let (Some(ui), Some(state)) = (weak_ui.upgrade(), weak_state.upgrade()) else { return };
        if platform::has_camera_permission() {
            state.borrow().scan.permission_watch.stop();
            start(&ui, &state);
        } else if asked.elapsed() > Duration::from_secs(60) {
            state.borrow().scan.permission_watch.stop();
        }
    });
}
