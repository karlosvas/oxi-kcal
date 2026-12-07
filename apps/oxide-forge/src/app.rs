//! Conexión entre la UI Slint y el dominio: propiedades, callbacks y refresco.

use std::cell::RefCell;
use std::cmp::Ordering;
use std::collections::HashMap;
use std::rc::{Rc, Weak};
use std::time::Duration;

use chrono::{Datelike, Local, NaiveDate};
use oxide_theme::accents::{self, THEMES};
use oxide_theme::fmt;
use oxide_theme::patina::{self, Palette, Shape};
use slint::{
    Color, ComponentHandle, Image, Model, ModelRc, Rgba8Pixel, SharedPixelBuffer, SharedString, Timer, TimerMode,
    VecModel,
};

use crate::exercises;
use crate::model::{self, BodyPart, Exercise, MAX_REPS, MAX_WEIGHT, Routine, Split, WorkSet};
use crate::store::Store;
use crate::ui::*;

const TOAST_DURATION: Duration = Duration::from_secs(6);

/// Color de tema de oxide::forge mientras no se elija otro en Ajustes.
const DEFAULT_THEME: &str = "cobalt";

/// Peso de partida de un ejercicio sin historial: la barra olímpica (décimas de kg).
const DEFAULT_WEIGHT: i32 = 200;

pub(crate) struct State {
    pub store: Store,
    pub today: NaiveDate,
    /// Todos los ejercicios (incluidos los ocultos), en el orden de la lista.
    pub exercises: Vec<Exercise>,
    /// Ejercicios añadidos hoy que aún no tienen series (solo en memoria).
    pub pending: Vec<i64>,
    /// Lo último borrado, disponible para «Deshacer» mientras se ve el aviso.
    pub undo: Option<Undo>,
    pub toast_timer: Timer,
    /// Búsqueda actual en la lista de ejercicios y filtro por día (`None` = todos).
    pub query: String,
    pub split_filter: Option<Split>,
    /// Última rutina cargada hoy: se propone su nombre al guardar (para actualizarla).
    pub routine_hint: String,
    /// Ejercicio que se ve en Progreso, su rango y su métrica.
    pub progress: Option<i64>,
    pub range: usize,
    pub metric: usize,
}

pub(crate) enum Undo {
    /// Series borradas (una, o todas las de un ejercicio al quitarlo de hoy).
    Sets(Vec<WorkSet>),
    /// Ejercicio propio ocultado desde Ajustes.
    Exercise(i64),
    /// Rutina borrada desde la lista.
    Routine(Routine),
}

impl State {
    pub fn exercise(&self, id: i64) -> Option<&Exercise> {
        self.exercises.iter().find(|e| e.id == id)
    }

    fn reload_exercises(&mut self) {
        let mut all = or_log(self.store.exercises(), "los ejercicios");
        exercises::sort_for_list(&mut all);
        self.exercises = all;
    }

    fn sets_today(&self) -> Vec<WorkSet> {
        or_log(self.store.sets_on(self.today), "las series de hoy")
    }

    /// Ejercicios de hoy en el orden en que se empezaron; luego los añadidos sin series.
    fn session_order(&self, sets: &[WorkSet]) -> Vec<i64> {
        let mut order: Vec<i64> = Vec::new();
        for id in sets.iter().map(|s| s.exercise_id).chain(self.pending.iter().copied()) {
            if !order.contains(&id) {
                order.push(id);
            }
        }
        order
    }
}

/// Valor de la consulta o, si falla, se registra y se sigue con el valor vacío.
pub(crate) fn or_log<T: Default>(r: crate::store::Result<T>, what: &str) -> T {
    r.unwrap_or_else(|e| {
        log::error!("no se pudo leer {what}: {e}");
        T::default()
    })
}

pub fn today() -> NaiveDate {
    Local::now().date_naive()
}

/// Crea la ventana, conecta callbacks y entra en el bucle de eventos.
pub fn run(store: Store) -> Result<(), slint::PlatformError> {
    let ui = AppWindow::new()?;
    let theme = accents::index_of(or_log(store.setting(accents::SETTING_KEY), "el tema").as_deref(), DEFAULT_THEME);
    apply_theme(&ui, theme);

    let progress = or_log(store.last_trained(), "el último ejercicio");
    let state = Rc::new(RefCell::new(State {
        store,
        today: today(),
        exercises: Vec::new(),
        pending: Vec::new(),
        undo: None,
        toast_timer: Timer::default(),
        query: String::new(),
        split_filter: None,
        routine_hint: String::new(),
        progress,
        range: 1,
        metric: 0,
    }));
    state.borrow_mut().reload_exercises();

    bind_today(&ui, &state);
    bind_catalog(&ui, &state);
    bind_routines(&ui, &state);
    bind_settings(&ui, &state);
    crate::progress::bind(&ui, &state);
    refresh_all(&ui, &state.borrow());

    // Cambio de día con la app abierta (o al volver de segundo plano).
    let rollover = Timer::default();
    rollover.start(TimerMode::Repeated, Duration::from_secs(30), {
        let ui = ui.as_weak();
        let state = Rc::downgrade(&state);
        move || {
            let (Some(ui), Some(state)) = (ui.upgrade(), state.upgrade()) else { return };
            let mut st = state.borrow_mut();
            let now = today();
            if now != st.today {
                st.today = now;
                st.pending.clear();
                st.routine_hint.clear();
                st.undo = None;
                ui.set_toast_shown(false);
                refresh_all(&ui, &st);
            }
        }
    });

    start_motion_after_first_frame(&ui);
    ui.run()
}

/// Activa las animaciones de entrada justo después del primer fotograma pintado.
fn start_motion_after_first_frame(ui: &AppWindow) {
    let start = {
        let ui = ui.as_weak();
        move || {
            let ui = ui.clone();
            // Un respiro tras el primer fotograma para que la animación se vea entera.
            Timer::single_shot(Duration::from_millis(80), move || {
                if let Some(ui) = ui.upgrade() {
                    ui.global::<Motion>().set_ready(true);
                }
            });
        }
    };
    let mut pending = Some(start.clone());
    let notifier = ui.window().set_rendering_notifier(move |state, _| {
        if matches!(state, slint::RenderingState::AfterRendering)
            && let Some(start) = pending.take()
        {
            start();
        }
    });
    if notifier.is_err() {
        // Backend sin notificaciones de pintado: arranca con un pequeño retraso.
        Timer::single_shot(Duration::from_millis(300), start);
    }
}

/// Acento y pátina del tema elegido; la lista de colores para Ajustes.
fn apply_theme(ui: &AppWindow, index: usize) {
    let t = &THEMES[index.min(THEMES.len() - 1)];
    let [r, g, b] = t.accent;
    ui.global::<Theme>().set_accent(Color::from_rgb_u8(r, g, b));
    install_patina(ui, t.palette);
    let gym = ui.global::<Gym>();
    gym.set_theme_index(index as i32);
    gym.set_themes(model(
        THEMES
            .iter()
            .map(|t| ThemeOption { name: t.name.into(), color: Color::from_rgb_u8(t.accent[0], t.accent[1], t.accent[2]) })
            .collect(),
    ));
}

/// Texturas de óxido para el «+» y los botones principales.
fn install_patina(ui: &AppWindow, palette: Palette) {
    let image = |w, h, shape, seed| {
        let t = patina::generate_with(w, h, shape, seed, palette);
        Image::from_rgba8(SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(&t.rgba, t.width, t.height))
    };
    let p = ui.global::<Patina>();
    p.set_circle(image(192, 192, Shape::Circle, 0x00F0_26E5));
    p.set_pill(image(1200, 156, Shape::Pill, 0x00F0_26E5));
}

pub(crate) fn refresh_all(ui: &AppWindow, st: &State) {
    let d = st.today;
    ui.set_date_label(fmt::short_date(d.weekday().num_days_from_monday(), d.day(), d.month()).into());
    refresh_today(ui, st);
    refresh_catalog(ui, st);
    crate::progress::refresh(ui, st);
}

/// Tras apuntar, editar o borrar una serie.
fn refresh_after_change(ui: &AppWindow, st: &mut State) {
    st.reload_exercises();
    refresh_today(ui, st);
    refresh_catalog(ui, st);
    crate::progress::refresh(ui, st);
}

// ───────────────────────── Hoy ─────────────────────────

fn bind_today(ui: &AppWindow, state: &Rc<RefCell<State>>) {
    let gym = ui.global::<Gym>();

    gym.on_add_exercise({
        let ui = ui.as_weak();
        let state = state.clone();
        move |id| {
            let Some(ui) = ui.upgrade() else { return };
            let mut st = state.borrow_mut();
            let id = i64::from(id);
            if !st.pending.contains(&id) {
                st.pending.push(id);
            }
            refresh_today(&ui, &st);
        }
    });

    // Quita el ejercicio de hoy; si tenía series, las borra todas (con «Deshacer»).
    gym.on_remove_exercise({
        let ui = ui.as_weak();
        let state = state.clone();
        move |id| {
            let Some(ui) = ui.upgrade() else { return };
            let mut st = state.borrow_mut();
            let id = i64::from(id);
            st.pending.retain(|p| *p != id);
            let done: Vec<WorkSet> = st.sets_today().into_iter().filter(|s| s.exercise_id == id).collect();
            if done.is_empty() {
                refresh_today(&ui, &st);
                return;
            }
            let mut removed = Vec::new();
            for s in &done {
                match st.store.delete_set(s.id) {
                    Ok(Some(gone)) => removed.push(gone),
                    Ok(None) => {}
                    Err(e) => log::error!("no se pudo borrar la serie {}: {e}", s.id),
                }
            }
            let name = st.exercise(id).map(|e| e.name.clone()).unwrap_or_default();
            show_undo(&ui, &state, &mut st, &format!("«{name}» quitado de hoy"), Undo::Sets(removed));
            refresh_after_change(&ui, &mut st);
        }
    });

    gym.on_new_set({
        let state = state.clone();
        move |id| new_draft(&state.borrow(), i64::from(id))
    });

    gym.on_planned_set({
        let state = state.clone();
        move |id, weight, reps| {
            let st = state.borrow();
            let id = i64::from(id);
            let Some(ex) = st.exercise(id) else { return SetDraft::default() };
            let done = st.sets_today().into_iter().filter(|s| s.exercise_id == id).count();
            let reps = u32::try_from(reps).unwrap_or(1);
            draft(ex, -1, format!("SERIE {} · PREVISTA: AJÚSTALA Y APÚNTALA", done + 1), weight, reps)
        }
    });

    gym.on_edit_set({
        let state = state.clone();
        move |id| edit_draft(&state.borrow(), i64::from(id))
    });

    gym.on_save_set({
        let ui = ui.as_weak();
        let state = state.clone();
        move |exercise_id, set_id, weight, reps| {
            let Some(ui) = ui.upgrade() else { return false };
            let mut st = state.borrow_mut();
            save_set(&ui, &state, &mut st, i64::from(exercise_id), i64::from(set_id), weight, reps)
        }
    });

    gym.on_delete_set({
        let ui = ui.as_weak();
        let state = state.clone();
        move |id| {
            let Some(ui) = ui.upgrade() else { return };
            let mut st = state.borrow_mut();
            match st.store.delete_set(i64::from(id)) {
                Ok(Some(set)) => {
                    // La tarjeta se queda aunque fuera su única serie.
                    if !st.pending.contains(&set.exercise_id) {
                        st.pending.push(set.exercise_id);
                    }
                    show_undo(&ui, &state, &mut st, "Serie borrada", Undo::Sets(vec![set]));
                    refresh_after_change(&ui, &mut st);
                }
                Ok(None) => refresh_today(&ui, &st),
                Err(e) => log::error!("no se pudo borrar la serie {id}: {e}"),
            }
        }
    });

    ui.on_toast_action_clicked({
        let ui = ui.as_weak();
        let state = state.clone();
        move || {
            let Some(ui) = ui.upgrade() else { return };
            let mut st = state.borrow_mut();
            ui.set_toast_shown(false);
            st.toast_timer.stop();
            let result = match st.undo.take() {
                Some(Undo::Sets(sets)) => sets.iter().try_for_each(|s| st.store.restore_set(s)),
                Some(Undo::Exercise(id)) => st.store.set_hidden(id, false),
                Some(Undo::Routine(r)) => st.store.restore_routine(&r),
                None => return,
            };
            if let Err(e) = result {
                log::error!("no se pudo deshacer: {e}");
            }
            refresh_after_change(&ui, &mut st);
        }
    });
}

fn save_set(
    ui: &AppWindow,
    state: &Rc<RefCell<State>>,
    st: &mut State,
    exercise_id: i64,
    set_id: i64,
    weight: i32,
    reps: i32,
) -> bool {
    let Some(ex) = st.exercise(exercise_id).cloned() else { return false };
    let weight = weight.clamp(0, MAX_WEIGHT);
    let reps = u32::try_from(reps).unwrap_or(1).clamp(1, MAX_REPS);

    if set_id >= 0 {
        if let Err(e) = st.store.update_set(set_id, weight, reps) {
            log::error!("no se pudo guardar la serie {set_id}: {e}");
            return false;
        }
        refresh_after_change(ui, st);
        return true;
    }

    let previous = or_log(st.store.history(exercise_id), "el historial");
    let date = st.today;
    match st.store.add_set(date, exercise_id, weight, reps) {
        Ok(id) => {
            st.pending.retain(|p| *p != exercise_id);
            let set = WorkSet { id, date, exercise_id, position: 0, weight, reps };
            if model::is_record(&previous, &set, ex.bodyweight) {
                let text = format!("Récord en {}: {}", ex.name, model::set_text(weight, reps, ex.bodyweight));
                notify(ui, state, st, &text);
            }
            refresh_after_change(ui, st);
            true
        }
        Err(e) => {
            log::error!("no se pudo apuntar la serie: {e}");
            false
        }
    }
}

/// Serie nueva: repite la última de hoy; si no hay, lo que toca; si es la primera vez, la barra.
fn new_draft(st: &State, exercise_id: i64) -> SetDraft {
    let Some(ex) = st.exercise(exercise_id) else { return SetDraft::default() };
    let done: Vec<WorkSet> = st.sets_today().into_iter().filter(|s| s.exercise_id == exercise_id).collect();
    let last = or_log(st.store.last_session(exercise_id, st.today), "la última sesión");
    let target = model::suggest(&last, ex);
    let target_text = target.map(|t| format!("HOY TOCA {}", model::set_text(t.weight, t.reps, ex.bodyweight)));
    let (weight, reps) =
        next_values(ex, &last, &done).unwrap_or((if ex.bodyweight { 0 } else { DEFAULT_WEIGHT }, ex.rep_low));
    let hint = match target_text {
        Some(t) => format!("SERIE {} · {t}", done.len() + 1),
        None => format!("SERIE {} · PRIMERA VEZ", done.len() + 1),
    };
    draft(ex, -1, hint, weight, reps)
}

fn edit_draft(st: &State, set_id: i64) -> SetDraft {
    let today: Vec<WorkSet> = st.sets_today();
    let Some(set) = today.iter().find(|s| s.id == set_id) else { return SetDraft::default() };
    let Some(ex) = st.exercise(set.exercise_id) else { return SetDraft::default() };
    let index = today.iter().filter(|s| s.exercise_id == set.exercise_id).position(|s| s.id == set_id).unwrap_or(0);
    draft(ex, set_id, format!("SERIE {}", index + 1), set.weight, set.reps)
}

fn draft(ex: &Exercise, set_id: i64, hint: String, weight: i32, reps: u32) -> SetDraft {
    SetDraft {
        exercise_id: id32(ex.id),
        set_id: id32(set_id),
        name: ex.name.as_str().into(),
        hint: hint.into(),
        weight,
        reps: reps as i32,
        step: ex.increment,
        bodyweight: ex.bodyweight,
    }
}

fn id32(id: i64) -> i32 {
    i32::try_from(id).unwrap_or(i32::MAX)
}

/// Aviso con «DESHACER» durante unos segundos.
fn show_undo(ui: &AppWindow, state: &Rc<RefCell<State>>, st: &mut State, text: &str, undo: Undo) {
    ui.set_toast_text(text.into());
    ui.set_toast_action("DESHACER".into());
    ui.set_toast_shown(true);
    st.undo = Some(undo);
    schedule_toast_hide(ui, state, &st.toast_timer);
}

/// Aviso informativo (sin acción) durante unos segundos.
pub(crate) fn notify(ui: &AppWindow, state: &Rc<RefCell<State>>, st: &mut State, text: &str) {
    st.undo = None;
    ui.set_toast_text(text.into());
    ui.set_toast_action(SharedString::new());
    ui.set_toast_shown(true);
    schedule_toast_hide(ui, state, &st.toast_timer);
}

fn schedule_toast_hide(ui: &AppWindow, state: &Rc<RefCell<State>>, timer: &Timer) {
    let ui = ui.as_weak();
    let state: Weak<RefCell<State>> = Rc::downgrade(state);
    timer.start(TimerMode::SingleShot, TOAST_DURATION, move || {
        if let Some(ui) = ui.upgrade() {
            ui.set_toast_shown(false);
        }
        if let Some(state) = state.upgrade() {
            state.borrow_mut().undo = None;
        }
    });
}

pub(crate) fn refresh_today(ui: &AppWindow, st: &State) {
    let gym = ui.global::<Gym>();
    let sets = st.sets_today();
    let order = st.session_order(&sets);
    gym.set_routine_suggestion(st.routine_hint.as_str().into());

    let old = gym.get_session();
    let mut cards = Vec::new();
    let (mut tally, mut reference_sets, mut records) = (Tally::default(), 0usize, 0i32);
    for id in order {
        let Some(ex) = st.exercise(id) else { continue };
        let done: Vec<WorkSet> = sets.iter().filter(|s| s.exercise_id == id).cloned().collect();
        let last = or_log(st.store.last_session(id, st.today), "la última sesión");
        reference_sets += last.len();
        match model::compare_sessions(&done, &last, ex.bodyweight) {
            Some(Ordering::Greater) => tally.better += 1,
            Some(Ordering::Equal) => tally.same += 1,
            Some(Ordering::Less) => tally.worse += 1,
            None => tally.waiting += 1,
        }

        let mut previous: Vec<WorkSet> =
            or_log(st.store.history(id), "el historial").into_iter().filter(|s| s.date < st.today).collect();
        let mut rows = Vec::new();
        for (i, s) in done.iter().enumerate() {
            let record = model::is_record(&previous, s, ex.bodyweight);
            records += i32::from(record);
            rows.push(SetRow {
                id: id32(s.id),
                index: i as i32 + 1,
                text: model::set_text(s.weight, s.reps, ex.bodyweight).into(),
                detail: set_detail(s, ex).into(),
                record,
                planned: false,
                weight: s.weight,
                reps: s.reps as i32,
            });
            previous.push(s.clone());
        }
        rows.extend(planned_rows(ex, &last, &done));

        // Si la tarjeta ya estaba, se reutiliza su lista de series para no rehacer sus filas.
        let index = cards.len();
        let sets_model = match old.row_data(index).filter(|c| c.id == id32(id)) {
            Some(c) => sync(c.sets, rows),
            None => model(rows),
        };
        cards.push(exercise_card(ex, &last, &done, sets_model));
    }

    let v = ImprovedView::new(tally);
    gym.set_improved(v.value);
    gym.set_improved_goal(v.goal.into());
    gym.set_improved_chip(v.chip.into());
    gym.set_ring_progress(v.ring_progress);
    gym.set_ring_percent(v.ring_percent);
    gym.set_ring_description(v.ring_description.into());

    let tile = |label: &str, value: usize, caption: String| TileInfo {
        label: label.into(),
        value: value as i32,
        caption: caption.into(),
    };
    let tiles = vec![
        tile("EJERCICIOS", cards.len(), "en la sesión".into()),
        tile(
            "SERIES",
            sets.len(),
            if reference_sets > 0 { format!("de {reference_sets} la última") } else { "hoy".into() },
        ),
        tile("RÉCORDS", records as usize, "nuevos hoy".into()),
    ];
    gym.set_tiles(sync(gym.get_tiles(), tiles));
    gym.set_session(sync(old, cards));
}

fn exercise_card(ex: &Exercise, last: &[WorkSet], done: &[WorkSet], sets: ModelRc<SetRow>) -> ExerciseCard {
    let bw = ex.bodyweight;
    let last_label = match last.first() {
        Some(s) => format!("ÚLTIMA · {}", fmt::day_month(s.date.day(), s.date.month()).to_uppercase()),
        None => "ÚLTIMA VEZ".to_string(),
    };
    let last_lines: Vec<SharedString> = if last.is_empty() {
        vec!["—".into()]
    } else {
        model::sets_lines(last, bw).into_iter().map(SharedString::from).collect()
    };
    let suggestion = model::suggest(last, ex);
    let target_met = suggestion.is_some_and(|t| model::target_met(done, &t));
    let (target, note, heavier) = match suggestion {
        Some(t) if t.heavier => (model::set_text(t.weight, t.reps, bw), if bw { "MÁS LASTRE" } else { "SUBE PESO" }, true),
        Some(t) => (model::set_text(t.weight, t.reps, bw), "UNA REP MÁS", false),
        None => ("Primera vez".to_string(), if bw { "LAS QUE PUEDAS" } else { "ELIGE UN PESO CÓMODO" }, false),
    };
    let note = if target_met { "CONSEGUIDO ✓" } else { note };
    ExerciseCard {
        id: id32(ex.id),
        name: ex.name.as_str().into(),
        meta: format!("{} · {}–{} REPS", ex.part.label(), ex.rep_low, ex.rep_high).into(),
        last_label: last_label.into(),
        last_lines: model(last_lines),
        target: target.into(),
        target_note: note.into(),
        heavier,
        target_met,
        sets,
    }
}

/// Series previstas: hasta igualar el número de series de la última vez, con lo que toca
/// hoy (o repitiendo la última apuntada hoy). Sin última vez no hay previstas.
fn planned_rows(ex: &Exercise, last: &[WorkSet], done: &[WorkSet]) -> Vec<SetRow> {
    let Some((weight, reps)) = next_values(ex, last, done) else { return Vec::new() };
    (done.len()..last.len())
        .map(|i| SetRow {
            id: -1,
            index: i as i32 + 1,
            text: model::set_text(weight, reps, ex.bodyweight).into(),
            detail: "PREVISTA".into(),
            record: false,
            planned: true,
            weight,
            reps: reps as i32,
        })
        .collect()
}

/// Peso y reps para la siguiente serie: la última de hoy; si no, lo que toca.
fn next_values(ex: &Exercise, last: &[WorkSet], done: &[WorkSet]) -> Option<(i32, u32)> {
    match done.last() {
        Some(s) => Some((s.weight, s.reps)),
        None => model::suggest(last, ex).map(|t| (t.weight, t.reps)),
    }
}

/// 1RM estimado de la serie en kg enteros; nada en peso corporal.
fn set_detail(s: &WorkSet, ex: &Exercise) -> String {
    if ex.bodyweight { String::new() } else { format!("1RM {}", whole_kg(i64::from(model::e1rm(s.weight, s.reps)))) }
}

/// Décimas de kg a kg enteros con separador de miles.
pub(crate) fn whole_kg(tenths: i64) -> String {
    fmt::thousands((tenths + 5).div_euclid(10))
}

/// Ejercicios de hoy según cómo va su mejor serie frente a la de la última vez.
#[derive(Clone, Copy, Debug, Default)]
struct Tally {
    better: usize,
    same: usize,
    worse: usize,
    /// Sin series hoy o sin sesión anterior: aún no se pueden comparar.
    waiting: usize,
}

/// Héroe de Hoy: cuántos ejercicios superan a la última vez, que es lo que mide la
/// sobrecarga progresiva (separado de la UI para poder probarlo).
#[derive(Debug, PartialEq)]
struct ImprovedView {
    value: i32,
    goal: String,
    chip: String,
    ring_progress: f32,
    ring_percent: i32,
    ring_description: String,
}

impl ImprovedView {
    fn new(t: Tally) -> ImprovedView {
        let n = t.better + t.same + t.worse;
        let plural = |n: usize, one: &str, many: &str| format!("{n} {}", if n == 1 { one } else { many });
        let chip = if n + t.waiting == 0 {
            "Pulsa + para empezar".to_string()
        } else if n == 0 {
            "Apunta series para comparar".to_string()
        } else if t.better == n {
            if n == 1 { "¡Mejora!" } else { "¡Todos mejoran!" }.to_string()
        } else {
            let mut parts = Vec::new();
            if t.same > 0 {
                parts.push(plural(t.same, "igual", "iguales"));
            }
            if t.worse > 0 {
                parts.push(format!("{} por debajo", t.worse));
            }
            parts.join(" · ")
        };
        let r = if n == 0 { 0.0 } else { t.better as f64 / n as f64 };
        let pct = (r * 100.0).round() as i32;
        ImprovedView {
            value: t.better as i32,
            goal: if n == 0 { "sin comparación aún".to_string() } else { format!("de {}", plural(n, "ejercicio", "ejercicios")) },
            chip,
            ring_progress: r as f32,
            ring_percent: pct,
            ring_description: format!("{} de {n} mejoran la última vez", t.better),
        }
    }
}

// ───────────────────────── Lista de ejercicios ─────────────────────────

fn bind_catalog(ui: &AppWindow, state: &Rc<RefCell<State>>) {
    let gym = ui.global::<Gym>();

    gym.on_search({
        let ui = ui.as_weak();
        let state = state.clone();
        move |q| {
            let Some(ui) = ui.upgrade() else { return };
            let mut st = state.borrow_mut();
            st.query = q.to_string();
            refresh_catalog(&ui, &st);
        }
    });

    gym.on_filter({
        let ui = ui.as_weak();
        let state = state.clone();
        move |i| {
            let Some(ui) = ui.upgrade() else { return };
            let mut st = state.borrow_mut();
            st.split_filter = Split::from_index(i - 1);
            refresh_catalog(&ui, &st);
        }
    });

    gym.on_validate_exercise(|name, low, high, inc| {
        Exercise::parse_new(&name, BodyPart::Chest, Split::Push, false, &low, &high, &inc).is_some()
    });

    gym.on_create_exercise({
        let ui = ui.as_weak();
        let state = state.clone();
        move |name, part, split, bodyweight, low, high, inc| {
            let Some(ui) = ui.upgrade() else { return -1 };
            let part = BodyPart::from_index(part).unwrap_or(BodyPart::Chest);
            let split = Split::from_index(split).unwrap_or(Split::for_part(part));
            let Some(ex) = Exercise::parse_new(&name, part, split, bodyweight, &low, &high, &inc) else { return -1 };
            let mut st = state.borrow_mut();
            match st.store.add_exercise(&ex) {
                Ok(id) => {
                    st.reload_exercises();
                    refresh_catalog(&ui, &st);
                    id32(id)
                }
                Err(e) => {
                    log::error!("no se pudo crear el ejercicio: {e}");
                    -1
                }
            }
        }
    });
}

// ───────────────────────── Ajustes ─────────────────────────

fn bind_settings(ui: &AppWindow, state: &Rc<RefCell<State>>) {
    let gym = ui.global::<Gym>();

    gym.on_choose_theme({
        let ui = ui.as_weak();
        let state = state.clone();
        move |i| {
            let Some(ui) = ui.upgrade() else { return };
            let index = usize::try_from(i).unwrap_or(0).min(THEMES.len() - 1);
            apply_theme(&ui, index);
            if let Err(e) = state.borrow().store.set_setting(accents::SETTING_KEY, THEMES[index].key) {
                log::error!("no se pudo guardar el tema: {e}");
            }
        }
    });

    gym.on_hide_exercise({
        let ui = ui.as_weak();
        let state = state.clone();
        move |id| {
            let Some(ui) = ui.upgrade() else { return };
            let mut st = state.borrow_mut();
            let id = i64::from(id);
            if let Err(e) = st.store.set_hidden(id, true) {
                log::error!("no se pudo borrar el ejercicio {id}: {e}");
                return;
            }
            st.pending.retain(|p| *p != id);
            let name = st.exercise(id).map(|e| e.name.clone()).unwrap_or_default();
            show_undo(&ui, &state, &mut st, &format!("«{name}» borrado"), Undo::Exercise(id));
            refresh_after_change(&ui, &mut st);
        }
    });
}

/// Lista filtrada por la búsqueda, con el último día y peso de cada ejercicio.
pub(crate) fn refresh_catalog(ui: &AppWindow, st: &State) {
    let last: HashMap<i64, (NaiveDate, i32)> =
        or_log(st.store.last_days(st.today + chrono::Duration::days(1)), "los últimos días")
            .into_iter()
            .map(|(id, day, weight)| (id, (day, weight)))
            .collect();
    let rows = exercises::search(&st.exercises, &st.query)
        .into_iter()
        .filter(|e| st.split_filter.is_none_or(|f| e.split == f))
        .map(|e| {
            let (subtitle, trailing) = match last.get(&e.id) {
                Some(&(day, weight)) => {
                    let when = if day == st.today {
                        "HOY".to_string()
                    } else {
                        fmt::day_month(day.day(), day.month()).to_uppercase()
                    };
                    (format!("{} · {when}", e.part.label()), model::load_text(weight, e.bodyweight))
                }
                None => (e.part.label().to_string(), String::new()),
            };
            ExerciseRow { id: id32(e.id), name: e.name.as_str().into(), subtitle: subtitle.into(), trailing: trailing.into() }
        })
        .collect();
    let gym = ui.global::<Gym>();
    gym.set_catalog(model(rows));

    // Ajustes: los creados por el usuario que siguen visibles.
    let own = st
        .exercises
        .iter()
        .filter(|e| !e.builtin && !e.hidden)
        .map(|e| ExerciseRow {
            id: id32(e.id),
            name: e.name.as_str().into(),
            subtitle: format!("{} · {}–{} REPS", e.part.label(), e.rep_low, e.rep_high).into(),
            trailing: SharedString::new(),
        })
        .collect();
    gym.set_own_exercises(model(own));
    refresh_routines(ui, st);
}

// ───────────────────────── Rutinas ─────────────────────────

fn bind_routines(ui: &AppWindow, state: &Rc<RefCell<State>>) {
    let gym = ui.global::<Gym>();

    gym.on_valid_routine_name(|name| model::routine_name(&name).is_some());

    gym.on_routine_exists({
        let state = state.clone();
        move |name| {
            let Some(name) = model::routine_name(&name) else { return false };
            state.borrow().store.routine_exists(&name).unwrap_or(false)
        }
    });

    // Guarda los ejercicios de hoy, en orden, con ese nombre (si existe, la actualiza).
    gym.on_save_routine({
        let ui = ui.as_weak();
        let state = state.clone();
        move |name| {
            let Some(ui) = ui.upgrade() else { return false };
            let Some(name) = model::routine_name(&name) else { return false };
            let mut st = state.borrow_mut();
            let order = st.session_order(&st.sets_today());
            if order.is_empty() {
                return false;
            }
            match st.store.save_routine(&name, &order) {
                Ok(_) => {
                    st.routine_hint = name.clone();
                    notify(&ui, &state, &mut st, &format!("Rutina «{name}» guardada"));
                    refresh_routines(&ui, &st);
                    refresh_today(&ui, &st);
                    true
                }
                Err(e) => {
                    log::error!("no se pudo guardar la rutina: {e}");
                    false
                }
            }
        }
    });

    // Añade a hoy los ejercicios de la rutina que aún no estén.
    gym.on_load_routine({
        let ui = ui.as_weak();
        let state = state.clone();
        move |id| {
            let Some(ui) = ui.upgrade() else { return };
            let mut st = state.borrow_mut();
            let routines = or_log(st.store.routines(), "las rutinas");
            let Some(r) = routines.into_iter().find(|r| r.id == i64::from(id)) else { return };
            let current = st.session_order(&st.sets_today());
            for e in &r.exercises {
                if !current.contains(e) && !st.pending.contains(e) {
                    st.pending.push(*e);
                }
            }
            st.routine_hint = r.name.clone();
            let n = r.exercises.len();
            let text = format!("«{}»: {n} {}", r.name, if n == 1 { "ejercicio" } else { "ejercicios" });
            notify(&ui, &state, &mut st, &text);
            refresh_today(&ui, &st);
        }
    });

    gym.on_delete_routine({
        let ui = ui.as_weak();
        let state = state.clone();
        move |id| {
            let Some(ui) = ui.upgrade() else { return };
            let mut st = state.borrow_mut();
            match st.store.delete_routine(i64::from(id)) {
                Ok(Some(r)) => {
                    let text = format!("Rutina «{}» borrada", r.name);
                    show_undo(&ui, &state, &mut st, &text, Undo::Routine(r));
                    refresh_routines(&ui, &st);
                }
                Ok(None) => {}
                Err(e) => log::error!("no se pudo borrar la rutina {id}: {e}"),
            }
        }
    });
}

fn refresh_routines(ui: &AppWindow, st: &State) {
    let rows = or_log(st.store.routines(), "las rutinas")
        .into_iter()
        .map(|r| {
            let names: Vec<&str> =
                r.exercises.iter().filter_map(|id| st.exercise(*id)).map(|e| e.name.as_str()).collect();
            let n = r.exercises.len();
            RoutineRow {
                id: id32(r.id),
                name: r.name.as_str().into(),
                summary: format!("{n} {} · {}", if n == 1 { "ejercicio" } else { "ejercicios" }, names.join(", ")).into(),
            }
        })
        .collect();
    ui.global::<Gym>().set_routines(model(rows));
}

pub(crate) fn model<T: Clone + 'static>(items: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(items))
}

/// Actualiza en su sitio el modelo actual (si es un `VecModel`) para que Slint conserve las
/// filas que no cambian (y no repita sus animaciones de entrada); si no, crea uno nuevo.
pub(crate) fn sync<T: Clone + PartialEq + 'static>(current: ModelRc<T>, items: Vec<T>) -> ModelRc<T> {
    let Some(vec) = current.as_any().downcast_ref::<VecModel<T>>() else { return model(items) };
    for (i, item) in items.iter().enumerate() {
        if i >= vec.row_count() {
            vec.push(item.clone());
        } else if vec.row_data(i).as_ref() != Some(item) {
            vec.set_row_data(i, item.clone());
        }
    }
    while vec.row_count() > items.len() {
        vec.remove(vec.row_count() - 1);
    }
    current
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn improved_against_last_time() {
        let t = |better, same, worse, waiting| ImprovedView::new(Tally { better, same, worse, waiting });
        let v = t(2, 1, 0, 1);
        assert_eq!((v.value, v.goal.as_str(), v.chip.as_str()), (2, "de 3 ejercicios", "1 igual"));
        assert_eq!(v.ring_percent, 67);
        assert_eq!(t(1, 2, 3, 0).chip, "2 iguales · 3 por debajo");
        assert_eq!(t(1, 0, 0, 0).chip, "¡Mejora!");
        assert_eq!(t(3, 0, 0, 0).chip, "¡Todos mejoran!");
        assert_eq!(t(3, 0, 0, 0).ring_progress, 1.0);
    }

    #[test]
    fn improved_without_comparison() {
        let v = ImprovedView::new(Tally::default());
        assert_eq!((v.value, v.chip.as_str(), v.ring_percent), (0, "Pulsa + para empezar", 0));
        let v = ImprovedView::new(Tally { waiting: 2, ..Tally::default() });
        assert_eq!((v.goal.as_str(), v.chip.as_str()), ("sin comparación aún", "Apunta series para comparar"));
    }

    #[test]
    fn planned_sets_fill_up_to_last_time() {
        let day = |d| NaiveDate::from_ymd_opt(2026, 10, d).unwrap();
        let set = |d, weight, reps| WorkSet { id: 0, date: day(d), exercise_id: 1, position: 1, weight, reps };
        let ex = Exercise::parse_new("Press banca", BodyPart::Chest, Split::Push, false, "6", "10", "2,5").unwrap();
        let last = [set(18, 650, 8), set(18, 650, 8), set(18, 650, 7)];

        // Nada hecho hoy: tres previstas con lo que toca (65 × 8).
        let rows = planned_rows(&ex, &last, &[]);
        assert_eq!(rows.len(), 3);
        assert!(rows.iter().all(|r| r.planned && r.id == -1 && (r.weight, r.reps) == (650, 8)));
        assert_eq!((rows[0].index, rows[0].text.as_str()), (1, "65 kg × 8"));

        // Una hecha hoy (67,5 × 6): quedan dos, repitiendo esa.
        let rows = planned_rows(&ex, &last, &[set(20, 675, 6)]);
        assert_eq!(rows.iter().map(|r| (r.index, r.weight, r.reps)).collect::<Vec<_>>(), [(2, 675, 6), (3, 675, 6)]);

        // Sin última vez, o ya igualadas, no hay previstas.
        assert!(planned_rows(&ex, &[], &[]).is_empty());
        assert!(planned_rows(&ex, &last[..1], &[set(20, 650, 9)]).is_empty());
    }

    #[test]
    fn sync_patches_in_place() {
        let m = model(vec![1, 2, 3]);
        let same = sync(m.clone(), vec![1, 5]);
        assert!(same == m);
        assert_eq!(m.iter().collect::<Vec<_>>(), [1, 5]);
        let fresh = sync(ModelRc::default(), vec![7]);
        assert_eq!(fresh.row_count(), 1);
    }
}
