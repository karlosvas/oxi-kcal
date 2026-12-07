//! Datos de ejemplo (`--demo` o fichero `demo` en el directorio de datos): tres
//! semanas de torso/pierna con progresión, para ver las pantallas con contenido.

use chrono::{Duration, NaiveDate};

use crate::store::{Result, Store};

pub fn seed(store: &Store, today: NaiveDate) -> Result<()> {
    let ids = store.exercises()?;
    let id = |name: &str| ids.iter().find(|e| e.name == name).map(|e| e.id);
    let upper = [("Press banca", 600, 8), ("Remo con barra", 550, 8), ("Press militar", 350, 6)];
    let lower = [("Sentadilla", 900, 6), ("Peso muerto rumano", 800, 8), ("Curl femoral", 350, 10)];
    for week in 0..3i64 {
        for (offset, plan) in [(19 - week * 7, &upper), (17 - week * 7, &lower)] {
            let date = today - Duration::days(offset);
            for &(name, base, reps) in plan.iter() {
                let Some(ex) = id(name) else { continue };
                let weight = base + week as i32 * 25;
                for drop in [0, 0, 1] {
                    store.add_set(date, ex, weight, reps - drop)?;
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn demo_has_progression() {
        let today = NaiveDate::from_ymd_opt(2026, 10, 25).unwrap();
        let s = Store::open_in_memory().unwrap();
        seed(&s, today).unwrap();
        let bench = s.exercises().unwrap().into_iter().find(|e| e.name == "Press banca").unwrap();
        let p = crate::model::progress(&s.history(bench.id).unwrap());
        assert_eq!(p.len(), 3);
        assert!(p.windows(2).all(|w| w[0].date < w[1].date && w[0].top_weight < w[1].top_weight));
    }
}
