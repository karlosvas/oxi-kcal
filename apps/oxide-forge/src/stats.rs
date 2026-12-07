//! Cálculos de la pantalla Progreso: métrica de cada día, rango, tendencia y geometría de
//! la gráfica. Todas las funciones reciben los días en orden cronológico ascendente.

use chrono::{Duration, NaiveDate};

use crate::model::DayPoint;

/// Rangos de la gráfica en días (`None` = todo el historial).
pub const RANGES: [Option<i64>; 4] = [Some(7), Some(30), Some(90), None];
pub const RANGE_LABELS: [&str; 4] = ["7D", "30D", "90D", "TODO"];

/// Métricas de la gráfica. Con peso: 1RM estimado, peso máximo y volumen (kg).
/// Con peso corporal: mejor serie en reps, lastre máximo (kg) y reps totales.
pub const METRICS: [&str; 3] = ["1RM EST.", "PESO MÁX", "VOLUMEN"];
pub const BODYWEIGHT_METRICS: [&str; 3] = ["REPS MÁX", "LASTRE", "REPS TOTALES"];

pub fn metric_labels(bodyweight: bool) -> [&'static str; 3] {
    if bodyweight { BODYWEIGHT_METRICS } else { METRICS }
}

/// La métrica se mide en kg (si no, en repeticiones).
pub fn metric_in_kg(metric: usize, bodyweight: bool) -> bool {
    !bodyweight || metric == 1
}

/// Valor de un día para la métrica elegida (kg o repeticiones).
pub fn value(p: &DayPoint, metric: usize, bodyweight: bool) -> f64 {
    match (bodyweight, metric) {
        (false, 0) => f64::from(p.e1rm) / 10.0,
        (_, 1) => f64::from(p.top_weight) / 10.0,
        (false, _) => p.volume as f64 / 10.0,
        (true, 0) => f64::from(p.best_reps),
        (true, _) => f64::from(p.total_reps),
    }
}

/// Días dentro de los últimos `days` días contando hoy.
pub fn in_range(points: &[DayPoint], today: NaiveDate, days: Option<i64>) -> &[DayPoint] {
    let Some(days) = days else { return points };
    let first_day = today - Duration::days(days - 1);
    let start = points.partition_point(|p| p.date < first_day);
    &points[start..]
}

/// Pendiente de mínimos cuadrados (unidades/día) × 7; `None` con menos de dos días distintos.
pub fn trend_per_week(series: &[(NaiveDate, f64)]) -> Option<f64> {
    let first = series.first()?.0;
    let pts: Vec<(f64, f64)> = series.iter().map(|(d, v)| ((*d - first).num_days() as f64, *v)).collect();
    let n = pts.len() as f64;
    let mx = pts.iter().map(|p| p.0).sum::<f64>() / n;
    let my = pts.iter().map(|p| p.1).sum::<f64>() / n;
    let sxx: f64 = pts.iter().map(|p| (p.0 - mx).powi(2)).sum();
    if sxx <= f64::EPSILON {
        return None;
    }
    let sxy: f64 = pts.iter().map(|p| (p.0 - mx) * (p.1 - my)).sum();
    Some(sxy / sxx * 7.0)
}

/// Geometría de la gráfica normalizada en una caja de `VIEWBOX`×`VIEWBOX`.
#[derive(Clone, Debug, PartialEq)]
pub struct Chart {
    /// Comandos SVG de la polilínea.
    pub commands: String,
    /// Cada día, normalizado (0..1, origen arriba a la izquierda); el último es el destacado.
    pub points: Vec<(f32, f32)>,
    pub axis_max: f64,
    pub axis_mid: f64,
    pub axis_min: f64,
    pub first_date: NaiveDate,
    pub last_date: NaiveDate,
}

pub const VIEWBOX: f32 = 1000.0;

/// Necesita al menos dos días distintos. El eje X va del primer al último día; el eje Y
/// deja un margen del 10 % para que la línea no toque los bordes.
pub fn chart(series: &[(NaiveDate, f64)]) -> Option<Chart> {
    let &(first_date, _) = series.first()?;
    let &(last_date, _) = series.last()?;
    let span = (last_date - first_date).num_days();
    if span <= 0 {
        return None;
    }
    let lo = series.iter().map(|p| p.1).fold(f64::INFINITY, f64::min);
    let hi = series.iter().map(|p| p.1).fold(f64::NEG_INFINITY, f64::max);
    let margin = ((hi - lo) * 0.1).max(1.0);
    let (lo, hi) = ((lo - margin).max(0.0), hi + margin);

    let points: Vec<(f32, f32)> = series
        .iter()
        .map(|(d, v)| ((*d - first_date).num_days() as f32 / span as f32, ((hi - v) / (hi - lo)) as f32))
        .collect();
    let commands = points
        .iter()
        .enumerate()
        .map(|(i, (x, y))| format!("{}{:.1} {:.1}", if i == 0 { 'M' } else { 'L' }, x * VIEWBOX, y * VIEWBOX))
        .collect::<Vec<_>>()
        .join(" ");

    Some(Chart { commands, points, axis_max: hi, axis_mid: (hi + lo) / 2.0, axis_min: lo, first_date, last_date })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 10, d).unwrap()
    }

    fn point(d: u32, e1rm: i32) -> DayPoint {
        DayPoint { date: day(d), top_weight: 600, e1rm, volume: 9_600, best_reps: 8, total_reps: 24 }
    }

    #[test]
    fn values_by_metric() {
        let p = point(1, 800);
        assert_eq!(value(&p, 0, false), 80.0);
        assert_eq!(value(&p, 1, false), 60.0);
        assert_eq!(value(&p, 2, false), 960.0);
        assert_eq!(value(&p, 0, true), 8.0);
        assert_eq!(value(&p, 1, true), 60.0);
        assert_eq!(value(&p, 2, true), 24.0);
        assert!(metric_in_kg(2, false) && metric_in_kg(1, true) && !metric_in_kg(0, true));
    }

    #[test]
    fn range_keeps_recent_days() {
        let pts = [point(1, 700), point(10, 750), point(20, 800)];
        assert_eq!(in_range(&pts, day(20), Some(11)).len(), 2);
        assert_eq!(in_range(&pts, day(20), Some(1)).len(), 1);
        assert_eq!(in_range(&pts, day(20), None).len(), 3);
    }

    #[test]
    fn trend_and_chart() {
        let s = [(day(1), 70.0), (day(8), 72.5), (day(15), 75.0)];
        assert!((trend_per_week(&s).unwrap() - 2.5).abs() < 1e-9);
        assert_eq!(trend_per_week(&s[..1]), None);

        let c = chart(&s).unwrap();
        assert_eq!(c.points.len(), 3);
        assert_eq!(c.points[0].0, 0.0);
        assert_eq!(c.points[2].0, 1.0);
        assert!(c.points[0].1 > c.points[2].1, "sube hacia arriba");
        assert!(c.axis_min < 70.0 && c.axis_max > 75.0);
        assert!(c.commands.starts_with("M0.0 ") && c.commands.contains(" L1000.0 "));
        assert_eq!(chart(&s[..1]), None);
        assert_eq!(chart(&[(day(1), 70.0), (day(1), 72.0)]), None);
    }
}
