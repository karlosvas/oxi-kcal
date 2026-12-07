//! Calculadora de Peso: callbacks y textos del global `Calc` de la UI.

use std::cell::RefCell;
use std::rc::Rc;

use chrono::{Datelike, Duration, NaiveDate};
use oxide_theme::fmt;
use slint::ComponentHandle;

use crate::app::{State, model};
use crate::energy::{
    self, Activity, MAX_PHASE_DAYS, OBSERVED_WINDOW_DAYS, Phase, PhaseKind, Plan, Profile,
    SETTLE_DAYS, Target, TargetKind,
};
use crate::model::{WeightEntry, quantity_text};
use crate::ui::*;

pub(crate) fn bind(ui: &AppWindow, state: &Rc<RefCell<State>>) {
    let calc = ui.global::<Calc>();

    calc.on_activity_text(|i| {
        Activity::from_index(i).map(Activity::description).unwrap_or_default().into()
    });

    calc.on_validate_profile({
        let state = state.clone();
        move |sex, year, height, fat, activity| {
            let this_year = state.borrow().today.year();
            Profile::parse(sex, &year, &height, &fat, activity, this_year).is_some()
        }
    });

    calc.on_save_profile({
        let ui = ui.as_weak();
        let state = state.clone();
        move |sex, year, height, fat, activity| {
            let Some(ui) = ui.upgrade() else { return false };
            let st = state.borrow();
            let Some(p) = Profile::parse(sex, &year, &height, &fat, activity, st.today.year())
            else {
                return false;
            };
            match st.store.set_profile(&p) {
                Ok(()) => {
                    refresh(&ui, &st);
                    true
                }
                Err(e) => {
                    log::error!("no se pudieron guardar los datos de la calculadora: {e}");
                    false
                }
            }
        }
    });

    calc.on_phase_date({
        let state = state.clone();
        move |offset| {
            let d = state.borrow().today - Duration::days(i64::from(offset));
            fmt::short_date(d.weekday().num_days_from_monday(), d.day(), d.month()).into()
        }
    });

    calc.on_save_phase({
        let ui = ui.as_weak();
        let state = state.clone();
        move |kind, offset| {
            let Some(ui) = ui.upgrade() else { return };
            let st = state.borrow();
            let Some(kind) = PhaseKind::from_index(kind) else { return };
            let offset = i64::from(offset).clamp(0, MAX_PHASE_DAYS);
            let phase = Phase { kind, start: st.today - Duration::days(offset) };
            if let Err(e) = st.store.set_phase(&phase) {
                log::error!("no se pudo guardar la fase: {e}");
            }
            refresh(&ui, &st);
        }
    });
}

pub(crate) fn refresh(ui: &AppWindow, st: &State) {
    let weights = st.store.weights().unwrap_or_else(|e| {
        log::error!("no se pudo leer el peso: {e}");
        Vec::new()
    });
    refresh_with(ui, st, &weights);
}

pub(crate) fn refresh_with(ui: &AppWindow, st: &State, weights: &[WeightEntry]) {
    let calc = ui.global::<Calc>();
    let profile = st.store.profile().unwrap_or_else(|e| {
        log::error!("no se pudieron leer los datos de la calculadora: {e}");
        None
    });
    let phase = st.store.phase().unwrap_or_else(|e| {
        log::error!("no se pudo leer la fase: {e}");
        None
    });

    calc.set_configured(profile.is_some());
    if let Some(p) = &profile {
        calc.set_sex(p.sex.index());
        calc.set_birth_year(p.birth_year.to_string().into());
        calc.set_height(quantity_text(p.height_cm).into());
        calc.set_body_fat(p.body_fat_pct.map(quantity_text).unwrap_or_default().into());
        calc.set_activity(p.activity.index());
    }
    calc.set_has_phase(phase.is_some());
    calc.set_phase_kind(phase.map_or(PhaseKind::Cut, |p| p.kind).index());
    calc.set_phase_offset(phase.map_or(0, |p| p.days_in(st.today).min(MAX_PHASE_DAYS)) as i32);

    let to = st.today - Duration::days(1);
    let intake = st
        .store
        .daily_kcal(to - Duration::days(OBSERVED_WINDOW_DAYS - 1), to)
        .unwrap_or_else(|e| {
            log::error!("no se pudieron leer las kcal diarias: {e}");
            Vec::new()
        });
    let plan = profile
        .as_ref()
        .and_then(|p| energy::plan(p, phase.as_ref(), weights, &intake, st.today));
    calc.set_ready(plan.is_some());
    let (Some(profile), Some(plan)) = (profile, plan) else {
        calc.set_targets(model(Vec::new()));
        return;
    };
    let v = CalcView::new(&profile, phase.as_ref(), &plan, st.today);
    calc.set_tdee(v.tdee.into());
    calc.set_source(v.source.into());
    calc.set_details(v.details.into());
    calc.set_phase_text(v.phase_text.into());
    calc.set_phase_since(v.phase_since.into());
    calc.set_note(v.note.into());
    calc.set_targets(model(v.targets));
}

#[derive(Debug, PartialEq)]
struct CalcView {
    tdee: String,
    source: String,
    details: String,
    phase_text: String,
    phase_since: String,
    note: String,
    targets: Vec<CalcTarget>,
}

impl CalcView {
    fn new(profile: &Profile, phase: Option<&Phase>, plan: &Plan, today: NaiveDate) -> CalcView {
        let kcal = |v: f64| fmt::thousands(((v / 10.0).round() * 10.0) as i64);
        let kg = |v: f64| fmt::decimal(v, 1);

        let source = match (&plan.observed, plan.lean_kg) {
            (Some(o), _) => format!("AJUSTADO CON {} DÍAS DE TUS REGISTROS", o.logged_days),
            (None, Some(_)) => "FÓRMULA KATCH-MCARDLE · CON TU MASA MAGRA".to_string(),
            (None, None) => "FÓRMULA MIFFLIN-ST JEOR".to_string(),
        };
        let mut details = format!("BASAL {} KCAL · PESO {} KG", kcal(plan.bmr), kg(plan.weight_kg));
        if let Some(lean) = plan.lean_kg {
            details.push_str(&format!(" · MAGRA {} KG", kg(lean)));
        }
        if plan.adaptation > 0.0 {
            details.push_str(&format!(
                "\nADAPTACIÓN METABÓLICA {} %",
                fmt::signed_decimal(-plan.adaptation * 100.0, 1)
            ));
        }

        let (phase_text, phase_since) = match phase {
            Some(p) => {
                let s = p.start;
                (
                    format!("{} · SEMANA {}", p.kind.label(), p.week(today)),
                    format!(
                        "DESDE EL {}",
                        fmt::short_date(s.weekday().num_days_from_monday(), s.day(), s.month())
                            .to_uppercase()
                    ),
                )
            }
            None => (
                "SIN FASE".to_string(),
                "MARCA CUÁNDO EMPIEZAS PARA RECOMENDARTE UNA OPCIÓN".to_string(),
            ),
        };

        CalcView {
            tdee: kcal(plan.tdee),
            source,
            details,
            phase_text,
            phase_since,
            note: note(profile, phase, plan, today),
            targets: plan.targets.iter().map(|t| target_row(t, plan.recommended)).collect(),
        }
    }
}

fn note(profile: &Profile, phase: Option<&Phase>, plan: &Plan, today: NaiveDate) -> String {
    let days = phase.map(|p| p.days_in(today));
    match (phase.map(|p| p.kind), days) {
        (Some(PhaseKind::Cut), Some(d)) if d < SETTLE_DAYS => {
            return "Primeras dos semanas: lo que baja la báscula es sobre todo glucógeno y agua, \
                    no grasa. No lo tengo en cuenta para ajustar tu gasto."
                .to_string();
        }
        (Some(PhaseKind::Bulk), Some(d)) if d < SETTLE_DAYS => {
            return "Primeras dos semanas: la subida inicial es sobre todo glucógeno y agua. \
                    No la tengo en cuenta para ajustar tu gasto."
                .to_string();
        }
        (Some(PhaseKind::Cut), Some(d)) if d / 7 >= 12 => {
            return format!(
                "Llevas {} semanas en déficit: una o dos semanas en mantenimiento ayudan a \
                 recuperar energía y rendimiento. Luego empieza la fase de nuevo.",
                d / 7
            );
        }
        _ => {}
    }
    if profile.body_fat_pct.is_none() {
        return "Añade tu % de grasa en tus datos para que el cálculo tenga en cuenta tu músculo."
            .to_string();
    }
    if plan.observed.is_none() {
        return "Apunta lo que comes y pésate a menudo: con dos semanas de datos ajusto el \
                gasto a lo que de verdad gastas."
            .to_string();
    }
    String::new()
}

fn target_row(t: &Target, recommended: Option<TargetKind>) -> CalcTarget {
    let rate = if t.kind == TargetKind::Maintain {
        "PESO ESTABLE".to_string()
    } else {
        format!("{} KG/SEM", fmt::signed_decimal(f64::from(t.kg_per_week), 2))
    };
    CalcTarget {
        name: t.kind.label().into(),
        detail: format!("{rate} · P {} · C {} · G {} g", t.protein_g, t.carbs_g, t.fat_g).into(),
        kcal: fmt::thousands(i64::from(t.kcal)).into(),
        recommended: recommended == Some(t.kind),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::energy::Sex;

    fn today() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 10, 24).unwrap()
    }

    fn profile(bf: Option<f32>) -> Profile {
        Profile {
            sex: Sex::Male,
            birth_year: 1996,
            height_cm: 180.0,
            body_fat_pct: bf,
            activity: Activity::Moderate,
        }
    }

    fn weights() -> Vec<WeightEntry> {
        (1..8).map(|b| WeightEntry { date: today() - Duration::days(b), kg: 90.0 }).collect()
    }

    #[test]
    fn view_with_cut_phase() {
        let pr = profile(Some(15.0));
        let phase = Phase { kind: PhaseKind::Cut, start: today() - Duration::days(16) };
        let plan = energy::plan(&pr, Some(&phase), &weights(), &[], today()).unwrap();
        let v = CalcView::new(&pr, Some(&phase), &plan, today());
        assert_eq!(v.phase_text, "DÉFICIT · SEMANA 3");
        assert_eq!(v.phase_since, "DESDE EL JUE 8 OCT");
        assert_eq!(v.source, "FÓRMULA KATCH-MCARDLE · CON TU MASA MAGRA");
        assert_eq!(
            v.details,
            "BASAL 2.020 KCAL · PESO 90,0 KG · MAGRA 76,5 KG\nADAPTACIÓN METABÓLICA −1,0 %"
        );
        assert_eq!(v.targets.len(), 5);
        assert!(v.targets[0].recommended);
        assert!(v.targets[0].detail.starts_with("−0,"), "{}", v.targets[0].detail);
        assert!(v.targets[2].detail.starts_with("PESO ESTABLE · P "));
        assert!(v.note.starts_with("Apunta"));
    }

    #[test]
    fn notes_by_situation() {
        let w = weights();
        let cut = |days| Phase { kind: PhaseKind::Cut, start: today() - Duration::days(days) };
        let note_for = |pr: &Profile, ph: Option<&Phase>| {
            let plan = energy::plan(pr, ph, &w, &[], today()).unwrap();
            note(pr, ph, &plan, today())
        };
        assert!(note_for(&profile(Some(15.0)), Some(&cut(3))).starts_with("Primeras dos semanas"));
        assert!(note_for(&profile(Some(15.0)), Some(&cut(90))).starts_with("Llevas 12 semanas"));
        assert!(note_for(&profile(None), None).starts_with("Añade tu % de grasa"));
    }
}
