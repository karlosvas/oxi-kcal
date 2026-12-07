//! Modelo de entrenamiento: ejercicios, series y las cuentas de la sobrecarga
//! progresiva (sugerencia para hoy, 1RM estimado, volumen y récords).
//!
//! Los pesos van en décimas de kg (`725` = 72,5 kg), como el peso corporal de oxide::kcal.

use std::cmp::Ordering;

use chrono::NaiveDate;

/// Grupo muscular principal, para ordenar y filtrar la lista.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BodyPart {
    Chest,
    Back,
    Legs,
    Shoulders,
    Arms,
    Core,
}

impl BodyPart {
    pub const ALL: [BodyPart; 6] =
        [BodyPart::Chest, BodyPart::Back, BodyPart::Legs, BodyPart::Shoulders, BodyPart::Arms, BodyPart::Core];

    pub fn index(self) -> i32 {
        match self {
            BodyPart::Chest => 0,
            BodyPart::Back => 1,
            BodyPart::Legs => 2,
            BodyPart::Shoulders => 3,
            BodyPart::Arms => 4,
            BodyPart::Core => 5,
        }
    }

    pub fn from_index(i: i32) -> Option<BodyPart> {
        BodyPart::ALL.get(usize::try_from(i).ok()?).copied()
    }

    pub fn label(self) -> &'static str {
        match self {
            BodyPart::Chest => "PECHO",
            BodyPart::Back => "ESPALDA",
            BodyPart::Legs => "PIERNAS",
            BodyPart::Shoulders => "HOMBROS",
            BodyPart::Arms => "BRAZOS",
            BodyPart::Core => "CORE",
        }
    }
}

/// Día de una rutina push/pull/legs en el que entra el ejercicio (filtro de la lista).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Split {
    Push,
    Pull,
    Legs,
    Core,
}

impl Split {
    pub const ALL: [Split; 4] = [Split::Push, Split::Pull, Split::Legs, Split::Core];

    pub fn index(self) -> i32 {
        match self {
            Split::Push => 0,
            Split::Pull => 1,
            Split::Legs => 2,
            Split::Core => 3,
        }
    }

    pub fn from_index(i: i32) -> Option<Split> {
        Split::ALL.get(usize::try_from(i).ok()?).copied()
    }

    pub fn label(self) -> &'static str {
        match self {
            Split::Push => "PUSH",
            Split::Pull => "PULL",
            Split::Legs => "LEGS",
            Split::Core => "CORE",
        }
    }

    /// El habitual para un grupo muscular. Los brazos van a push (tríceps); los curls
    /// de bíceps se marcan como pull en la lista de serie.
    pub const fn for_part(part: BodyPart) -> Split {
        match part {
            BodyPart::Chest | BodyPart::Shoulders | BodyPart::Arms => Split::Push,
            BodyPart::Back => Split::Pull,
            BodyPart::Legs => Split::Legs,
            BodyPart::Core => Split::Core,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Exercise {
    pub id: i64,
    pub name: String,
    pub part: BodyPart,
    pub split: Split,
    /// Lo que se sube cuando toca subir peso (décimas de kg).
    pub increment: i32,
    /// Rango de repeticiones de la doble progresión.
    pub rep_low: u32,
    pub rep_high: u32,
    /// Peso corporal: el peso apuntado es lastre extra (0 = sin lastre).
    pub bodyweight: bool,
    pub builtin: bool,
    pub hidden: bool,
    pub uses: u32,
}

/// Rutina guardada: nombre y ejercicios en orden.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Routine {
    pub id: i64,
    pub name: String,
    pub exercises: Vec<i64>,
}

pub const MAX_ROUTINE_NAME: usize = 40;

/// Nombre de rutina limpio («  push v1 » → «push v1»); `None` si está vacío o es muy largo.
pub fn routine_name(name: &str) -> Option<String> {
    let name = name.trim();
    (!name.is_empty() && name.chars().count() <= MAX_ROUTINE_NAME).then(|| name.to_string())
}

/// Serie hecha: `weight × reps` un día concreto.
#[derive(Clone, Debug, PartialEq)]
pub struct WorkSet {
    pub id: i64,
    pub date: NaiveDate,
    pub exercise_id: i64,
    /// Orden dentro del ejercicio ese día (1, 2, 3…).
    pub position: u32,
    pub weight: i32,
    pub reps: u32,
}

pub const MAX_WEIGHT: i32 = 5_000; // 500,0 kg
pub const MAX_REPS: u32 = 100;
/// Subida máxima de un ejercicio propio (20 kg).
pub const MAX_INCREMENT: i32 = 200;

impl Exercise {
    /// Ejercicio propio a partir del formulario: nombre, reps mín./máx. (1 ≤ mín. < máx.)
    /// y subida en kg con coma o punto (0,5–20). `None` si algo no vale.
    pub fn parse_new(
        name: &str,
        part: BodyPart,
        split: Split,
        bodyweight: bool,
        rep_low: &str,
        rep_high: &str,
        increment_kg: &str,
    ) -> Option<Exercise> {
        let name = name.trim();
        if name.is_empty() || name.chars().count() > 60 {
            return None;
        }
        let rep_low: u32 = rep_low.trim().parse().ok()?;
        let rep_high: u32 = rep_high.trim().parse().ok()?;
        if rep_low == 0 || rep_low >= rep_high || rep_high > MAX_REPS {
            return None;
        }
        let increment = (oxide_theme::fmt::parse_decimal(increment_kg)? * 10.0).round();
        if !(5.0..=f64::from(MAX_INCREMENT)).contains(&increment) {
            return None;
        }
        // Primera letra en mayúscula, como los de serie: «pendlay» → «Pendlay».
        let mut chars = name.chars();
        let name: String = chars.next().into_iter().flat_map(char::to_uppercase).chain(chars).collect();
        Some(Exercise {
            id: 0,
            name,
            part,
            split,
            increment: increment as i32,
            rep_low,
            rep_high,
            bodyweight,
            builtin: false,
            hidden: false,
            uses: 0,
        })
    }
}

/// Lo que se propone para la primera serie de hoy.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Target {
    pub weight: i32,
    pub reps: u32,
    /// Toca subir peso respecto a la última vez.
    pub heavier: bool,
}

/// Doble progresión. Se mira la última sesión del ejercicio, solo las series con
/// el peso más alto: si todas llegaron al máximo del rango, se sube `increment` y
/// se vuelve al mínimo; si no, mismo peso y una repetición más que la peor serie.
pub fn suggest(last: &[WorkSet], ex: &Exercise) -> Option<Target> {
    let top = last.iter().map(|s| s.weight).max()?;
    let worst = last.iter().filter(|s| s.weight == top).map(|s| s.reps).min()?;
    if worst >= ex.rep_high {
        Some(Target { weight: (top + ex.increment).min(MAX_WEIGHT), reps: ex.rep_low, heavier: true })
    } else {
        Some(Target { weight: top, reps: (worst + 1).max(ex.rep_low).min(ex.rep_high), heavier: false })
    }
}

/// Hoy hay alguna serie con al menos el peso y las reps propuestos.
pub fn target_met(today: &[WorkSet], target: &Target) -> bool {
    today.iter().any(|s| s.weight >= target.weight && s.reps >= target.reps)
}

/// Mejor serie de una sesión para compararla con otra: 1RM estimado; en peso corporal,
/// el lastre más alto y, con ese lastre, las reps.
fn best_effort(sets: &[WorkSet], bodyweight: bool) -> Option<(i32, u32)> {
    if bodyweight {
        sets.iter().map(|s| (s.weight, s.reps)).max()
    } else {
        sets.iter().map(|s| (e1rm(s.weight, s.reps), 0)).max()
    }
}

/// Hoy frente a la última vez en ese ejercicio (`None` si falta alguna de las dos).
pub fn compare_sessions(today: &[WorkSet], last: &[WorkSet], bodyweight: bool) -> Option<Ordering> {
    Some(best_effort(today, bodyweight)?.cmp(&best_effort(last, bodyweight)?))
}

/// 1RM estimado (Epley), en décimas de kg. Una repetición es el propio peso.
pub fn e1rm(weight: i32, reps: u32) -> i32 {
    if reps <= 1 {
        return weight;
    }
    (f64::from(weight) * (1.0 + f64::from(reps) / 30.0)).round() as i32
}

/// Volumen (Σ peso × reps), en décimas de kg.
pub fn volume(sets: &[WorkSet]) -> i64 {
    sets.iter().map(|s| i64::from(s.weight) * i64::from(s.reps)).sum()
}

/// Mejores marcas de un ejercicio.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Records {
    pub best_weight: i32,
    pub best_e1rm: i32,
    pub best_volume: i64,
}

pub fn records(history: &[WorkSet]) -> Records {
    let mut r = Records::default();
    for s in history {
        r.best_weight = r.best_weight.max(s.weight);
        r.best_e1rm = r.best_e1rm.max(e1rm(s.weight, s.reps));
    }
    for day in by_day(history) {
        r.best_volume = r.best_volume.max(volume(day));
    }
    r
}

/// Punto de la gráfica de progreso: un día con su mejor serie.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DayPoint {
    pub date: NaiveDate,
    pub top_weight: i32,
    pub e1rm: i32,
    pub volume: i64,
    /// Mejor serie en repeticiones y total del día (para los de peso corporal).
    pub best_reps: u32,
    pub total_reps: u32,
}

/// Una entrada por día (en el orden de `history`, que llega ordenado por fecha).
pub fn progress(history: &[WorkSet]) -> Vec<DayPoint> {
    by_day(history)
        .map(|day| DayPoint {
            date: day[0].date,
            top_weight: day.iter().map(|s| s.weight).max().unwrap_or(0),
            e1rm: day.iter().map(|s| e1rm(s.weight, s.reps)).max().unwrap_or(0),
            volume: volume(day),
            best_reps: day.iter().map(|s| s.reps).max().unwrap_or(0),
            total_reps: day.iter().map(|s| s.reps).sum(),
        })
        .collect()
}

/// La serie mejora todas las anteriores (y hay anteriores). Con peso: por 1RM estimado.
/// Con peso corporal: más repeticiones que cualquier serie con el mismo lastre o más.
pub fn is_record(previous: &[WorkSet], set: &WorkSet, bodyweight: bool) -> bool {
    if previous.is_empty() {
        return false;
    }
    if bodyweight {
        previous.iter().filter(|s| s.weight >= set.weight).all(|s| set.reps > s.reps)
    } else {
        previous.iter().all(|s| e1rm(set.weight, set.reps) > e1rm(s.weight, s.reps))
    }
}

pub fn by_day(history: &[WorkSet]) -> impl Iterator<Item = &[WorkSet]> {
    history.chunk_by(|a, b| a.date == b.date)
}

/// `725` → `72,5`, `800` → `80`.
pub fn weight_text(tenths: i32) -> String {
    if tenths % 10 == 0 {
        format!("{}", tenths / 10)
    } else {
        oxide_theme::fmt::decimal(f64::from(tenths) / 10.0, 1)
    }
}

/// Peso de una serie: `62,5 kg`; con peso corporal, `PC` o `PC +10 kg` (lastre).
pub fn load_text(weight: i32, bodyweight: bool) -> String {
    match (bodyweight, weight) {
        (true, 0) => "PC".to_string(),
        (true, w) => format!("PC +{} kg", weight_text(w)),
        (false, w) => format!("{} kg", weight_text(w)),
    }
}

/// `62,5 kg × 6`.
pub fn set_text(weight: i32, reps: u32, bodyweight: bool) -> String {
    format!("{} × {reps}", load_text(weight, bodyweight))
}

/// Una línea por peso seguido: `["60 kg × 8, 8, 7", "55 kg × 10"]`.
pub fn sets_lines(sets: &[WorkSet], bodyweight: bool) -> Vec<String> {
    sets.chunk_by(|a, b| a.weight == b.weight)
        .map(|g| {
            let reps: Vec<String> = g.iter().map(|s| s.reps.to_string()).collect();
            format!("{} × {}", load_text(g[0].weight, bodyweight), reps.join(", "))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 10, d).unwrap()
    }

    fn set(d: u32, weight: i32, reps: u32) -> WorkSet {
        WorkSet { id: 0, date: day(d), exercise_id: 1, position: 1, weight, reps }
    }

    fn bench() -> Exercise {
        Exercise {
            id: 1,
            name: "Press banca".into(),
            part: BodyPart::Chest,
            split: Split::Push,
            increment: 25,
            rep_low: 6,
            rep_high: 10,
            bodyweight: false,
            builtin: true,
            hidden: false,
            uses: 0,
        }
    }

    #[test]
    fn double_progression() {
        let ex = bench();
        assert_eq!(suggest(&[], &ex), None);
        // Todas las series a 60 kg llegaron a 10: sube 2,5 kg y vuelve a 6.
        let done = [set(20, 600, 10), set(20, 600, 10), set(20, 600, 11)];
        assert_eq!(suggest(&done, &ex), Some(Target { weight: 625, reps: 6, heavier: true }));
        // La peor serie se quedó en 7: mismo peso, a por 8.
        let short = [set(20, 600, 9), set(20, 600, 7), set(20, 550, 10)];
        assert_eq!(suggest(&short, &ex), Some(Target { weight: 600, reps: 8, heavier: false }));
        // Por debajo del rango: al menos el mínimo.
        assert_eq!(suggest(&[set(20, 600, 3)], &ex).unwrap().reps, 6);
    }

    #[test]
    fn today_against_last_time() {
        let last = [set(18, 600, 8), set(18, 600, 8), set(18, 600, 7)];
        assert_eq!(compare_sessions(&[set(20, 600, 9)], &last, false), Some(Ordering::Greater));
        assert_eq!(compare_sessions(&[set(20, 600, 8)], &last, false), Some(Ordering::Equal));
        assert_eq!(compare_sessions(&[set(20, 550, 8)], &last, false), Some(Ordering::Less));
        assert_eq!(compare_sessions(&[], &last, false), None);
        assert_eq!(compare_sessions(&[set(20, 600, 8)], &[], false), None);
        // Peso corporal: manda el lastre; con el mismo lastre, las reps.
        let bw = [set(18, 0, 10)];
        assert_eq!(compare_sessions(&[set(20, 50, 6)], &bw, true), Some(Ordering::Greater));
        assert_eq!(compare_sessions(&[set(20, 0, 9)], &bw, true), Some(Ordering::Less));

        let t = Target { weight: 625, reps: 6, heavier: true };
        assert!(target_met(&[set(20, 600, 10), set(20, 625, 6)], &t));
        assert!(!target_met(&[set(20, 625, 5), set(20, 600, 12)], &t));
    }

    #[test]
    fn estimated_max_and_volume() {
        assert_eq!(e1rm(1000, 1), 1000);
        assert_eq!(e1rm(1000, 5), 1167);
        assert_eq!(e1rm(600, 10), 800);
        assert_eq!(volume(&[set(20, 600, 10), set(20, 625, 8)]), 11_000);
    }

    #[test]
    fn records_and_progress_by_day() {
        let h = [set(18, 600, 8), set(18, 600, 8), set(20, 625, 6), set(20, 600, 10)];
        let r = records(&h);
        assert_eq!((r.best_weight, r.best_e1rm, r.best_volume), (625, 800, 9_750));
        let p = progress(&h);
        assert_eq!(p.len(), 2);
        assert_eq!((p[0].best_reps, p[0].total_reps), (8, 16));
        assert_eq!((p[0].date, p[0].top_weight, p[0].volume), (day(18), 600, 9_600));
        assert_eq!((p[1].top_weight, p[1].e1rm), (625, 800));
    }

    #[test]
    fn weights_as_text() {
        assert_eq!(weight_text(725), "72,5");
        assert_eq!(weight_text(800), "80");
        assert_eq!(weight_text(0), "0");
        assert_eq!(set_text(625, 6, false), "62,5 kg × 6");
        assert_eq!(set_text(0, 9, true), "PC × 9");
        assert_eq!(set_text(100, 5, true), "PC +10 kg × 5");
    }

    #[test]
    fn new_exercise_from_form() {
        let e = Exercise::parse_new(" Remo Pendlay ", BodyPart::Back, Split::Pull, false, "6", "10", "2,5").unwrap();
        assert_eq!((e.name.as_str(), e.increment, e.rep_low, e.rep_high), ("Remo Pendlay", 25, 6, 10));
        let e = Exercise::parse_new("élevación x", BodyPart::Legs, Split::Legs, true, "8", "12", "5").unwrap();
        assert!(e.bodyweight);
        assert_eq!(e.name, "Élevación x");
        assert_eq!(Exercise::parse_new("", BodyPart::Back, Split::Pull, false, "6", "10", "2,5"), None);
        assert_eq!(Exercise::parse_new("x", BodyPart::Back, Split::Pull, false, "10", "10", "2,5"), None);
        assert_eq!(Exercise::parse_new("x", BodyPart::Back, Split::Pull, false, "0", "10", "2,5"), None);
        assert_eq!(Exercise::parse_new("x", BodyPart::Back, Split::Pull, false, "6", "10", "0"), None);
        assert_eq!(Exercise::parse_new("x", BodyPart::Back, Split::Pull, false, "6", "10", "25"), None);
        assert_eq!(Exercise::parse_new("x", BodyPart::Back, Split::Pull, false, "6", "", "2"), None);
    }

    #[test]
    fn splits_and_routine_names() {
        assert_eq!(Split::for_part(BodyPart::Shoulders), Split::Push);
        assert_eq!(Split::for_part(BodyPart::Back), Split::Pull);
        assert_eq!(Split::from_index(2), Some(Split::Legs));
        assert_eq!(Split::from_index(9), None);
        assert_eq!(routine_name("  push v1 ").as_deref(), Some("push v1"));
        assert_eq!(routine_name("   "), None);
        assert_eq!(routine_name(&"x".repeat(41)), None);
    }

    #[test]
    fn sets_grouped_by_weight() {
        let s = [set(20, 600, 8), set(20, 600, 8), set(20, 600, 7), set(20, 550, 10)];
        assert_eq!(sets_lines(&s, false), ["60 kg × 8, 8, 7", "55 kg × 10"]);
        assert!(sets_lines(&[], false).is_empty());
    }

    #[test]
    fn record_detection() {
        let prev = [set(18, 600, 8), set(18, 625, 6)];
        assert!(!is_record(&[], &set(20, 600, 8), false));
        assert!(is_record(&prev, &set(20, 600, 10), false));
        assert!(!is_record(&prev, &set(20, 625, 6), false));
        // Peso corporal: más reps que cualquier serie con el mismo lastre o más.
        let bw = [set(18, 0, 10), set(18, 100, 6)];
        assert!(is_record(&bw, &set(20, 0, 11), true));
        assert!(!is_record(&bw, &set(20, 0, 10), true));
        assert!(is_record(&bw, &set(20, 100, 7), true));
        assert!(is_record(&bw, &set(20, 150, 1), true));
    }
}
