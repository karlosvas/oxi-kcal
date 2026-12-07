//! Pantalla Progreso: gráfica de un ejercicio por métrica y rango, récords, tendencia y
//! últimas sesiones.

use std::cell::RefCell;
use std::rc::Rc;

use chrono::{Datelike, NaiveDate};
use oxide_theme::fmt;
use slint::{ComponentHandle, SharedString};

use crate::app::{State, model, or_log, whole_kg};
use crate::model::{self as domain, DayPoint, WorkSet};
use crate::stats;
use crate::ui::*;

/// Sesiones que se listan bajo la gráfica.
const SESSIONS_SHOWN: usize = 5;

pub(crate) fn bind(ui: &AppWindow, state: &Rc<RefCell<State>>) {
    let gym = ui.global::<Gym>();

    gym.on_show_progress({
        let ui = ui.as_weak();
        let state = state.clone();
        move |id| {
            let Some(ui) = ui.upgrade() else { return };
            let mut st = state.borrow_mut();
            st.progress = Some(i64::from(id));
            refresh(&ui, &st);
        }
    });

    gym.on_metric_changed({
        let ui = ui.as_weak();
        let state = state.clone();
        move |i| {
            let Some(ui) = ui.upgrade() else { return };
            let mut st = state.borrow_mut();
            st.metric = usize::try_from(i).unwrap_or(0).min(stats::METRICS.len() - 1);
            refresh(&ui, &st);
        }
    });

    gym.on_range_changed({
        let ui = ui.as_weak();
        let state = state.clone();
        move |i| {
            let Some(ui) = ui.upgrade() else { return };
            let mut st = state.borrow_mut();
            st.range = usize::try_from(i).unwrap_or(0).min(stats::RANGES.len() - 1);
            refresh(&ui, &st);
        }
    });
}

pub(crate) fn refresh(ui: &AppWindow, st: &State) {
    let gym = ui.global::<Gym>();
    gym.set_range_index(st.range as i32);
    gym.set_metric_index(st.metric as i32);

    let ex = st.progress.and_then(|id| st.exercise(id));
    gym.set_has_exercise(ex.is_some());
    let bw = ex.is_some_and(|e| e.bodyweight);
    gym.set_metrics(model(stats::metric_labels(bw).iter().map(|&m| SharedString::from(m)).collect()));

    let history = ex.map(|e| or_log(st.store.history(e.id), "el historial")).unwrap_or_default();
    let points = domain::progress(&history);
    if let Some(ex) = ex {
        let n = points.len();
        gym.set_exercise_name(ex.name.as_str().into());
        gym.set_exercise_meta(
            format!("{} · {n} {}", ex.part.label(), if n == 1 { "SESIÓN" } else { "SESIONES" }).into(),
        );
    }

    let days = stats::RANGES[st.range.min(stats::RANGES.len() - 1)];
    let in_range = stats::in_range(&points, st.today, days);
    let series: Vec<(NaiveDate, f64)> =
        in_range.iter().map(|p| (p.date, stats::value(p, st.metric, bw))).collect();
    let unit = if stats::metric_in_kg(st.metric, bw) { "kg" } else { "reps" };
    let label = stats::metric_labels(bw)[st.metric.min(2)];

    match stats::chart(&series) {
        Some(c) => {
            let fine = c.axis_max - c.axis_min < 10.0;
            let axis = |v: f64| if fine { fmt::decimal(v, 1) } else { fmt::thousands(v.round() as i64) };
            gym.set_chart_ready(true);
            gym.set_chart_commands(c.commands.into());
            gym.set_chart_points(model(c.points.iter().map(|&(x, y)| ChartPoint { x, y }).collect()));
            gym.set_chart_max(axis(c.axis_max).into());
            gym.set_chart_mid(axis(c.axis_mid).into());
            gym.set_chart_min(axis(c.axis_min).into());
            gym.set_chart_start(day_month(c.first_date).into());
            gym.set_chart_end(day_month(c.last_date).into());
            let (first, last) = (series[0].1, series[series.len() - 1].1);
            gym.set_chart_description(
                format!(
                    "{label} del {} al {}: de {} a {} {unit}",
                    day_month(c.first_date),
                    day_month(c.last_date),
                    number(first),
                    number(last)
                )
                .into(),
            );
        }
        None => {
            let msg = if ex.is_none() {
                "Apunta series para ver tu progreso".to_string()
            } else if points.is_empty() {
                "Sin series de este ejercicio".to_string()
            } else if series.is_empty() {
                format!("Sin sesiones en los últimos {} días", days.unwrap_or(0))
            } else {
                "Entrena dos días para ver la gráfica".to_string()
            };
            gym.set_chart_ready(false);
            gym.set_chart_commands(SharedString::new());
            gym.set_chart_points(model(Vec::new()));
            gym.set_chart_description(msg.clone().into());
            gym.set_chart_empty(msg.into());
        }
    }

    let trend = stats::trend_per_week(&series).map(|t| {
        let t = if t.abs() >= 100.0 { t.round() } else { t };
        fmt::signed_decimal(t, if t.abs() >= 100.0 { 0 } else { 1 })
    });
    gym.set_stats(model(stat_cards(&history, &points, bw, trend, unit)));
    gym.set_sessions(model(session_rows(&history, bw)));
}

/// Récords de todo el historial y tendencia de la métrica en el rango (2×2).
fn stat_cards(history: &[WorkSet], points: &[DayPoint], bw: bool, trend: Option<String>, unit: &str) -> Vec<StatInfo> {
    let stat = |label: &str, value: Option<String>, unit: &str| match value {
        Some(v) => StatInfo { label: label.into(), value: v.into(), unit: unit.into() },
        None => StatInfo { label: label.into(), value: "—".into(), unit: SharedString::new() },
    };
    let any = !history.is_empty();
    let r = domain::records(history);
    let trend_unit = format!("{unit}/sem");
    if bw {
        let best_reps = points.iter().map(|p| p.best_reps).max();
        let best_total = points.iter().map(|p| p.total_reps).max();
        vec![
            stat("REPS MÁX", best_reps.map(|n| n.to_string()), "reps"),
            stat("LASTRE MÁX", any.then(|| domain::weight_text(r.best_weight)), "kg"),
            stat("TOTAL MÁX", best_total.map(|n| n.to_string()), "reps"),
            stat("TENDENCIA", trend, &trend_unit),
        ]
    } else {
        vec![
            stat("PESO MÁX", any.then(|| domain::weight_text(r.best_weight)), "kg"),
            stat("1RM MÁX", any.then(|| domain::weight_text(r.best_e1rm)), "kg"),
            stat("VOLUMEN MÁX", any.then(|| whole_kg(r.best_volume)), "kg"),
            stat("TENDENCIA", trend, &trend_unit),
        ]
    }
}

/// Últimas sesiones, de la más reciente a la más antigua.
fn session_rows(history: &[WorkSet], bw: bool) -> Vec<SessionRow> {
    let days: Vec<&[WorkSet]> = domain::by_day(history).collect();
    days.iter()
        .rev()
        .take(SESSIONS_SHOWN)
        .map(|day| {
            let d = day[0].date;
            let trailing = if bw {
                format!("{} reps", day.iter().map(|s| s.reps).sum::<u32>())
            } else {
                let best = day.iter().map(|s| domain::e1rm(s.weight, s.reps)).max().unwrap_or(0);
                format!("1RM {}", whole_kg(i64::from(best)))
            };
            SessionRow {
                date: fmt::short_date(d.weekday().num_days_from_monday(), d.day(), d.month()).into(),
                text: domain::sets_lines(day, bw).join(" · ").into(),
                trailing: trailing.into(),
            }
        })
        .collect()
}

fn day_month(d: NaiveDate) -> String {
    fmt::day_month(d.day(), d.month())
}

/// Cifra de la descripción accesible: entera si lo es, si no con un decimal.
fn number(v: f64) -> String {
    if (v - v.round()).abs() < 0.05 { fmt::thousands(v.round() as i64) } else { fmt::decimal(v, 1) }
}
