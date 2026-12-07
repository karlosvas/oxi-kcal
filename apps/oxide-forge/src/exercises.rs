//! Ejercicios de serie y búsqueda en la lista. Cada uno tiene una clave única y estable:
//! `store::sync_builtin` inserta los que falten sin tocar los que el usuario haya editado u ocultado.

use crate::model::BodyPart::{self, *};
use crate::model::{Exercise, Split};

pub struct Builtin {
    pub key: &'static str,
    pub name: &'static str,
    pub part: BodyPart,
    pub split: Split,
    /// Décimas de kg.
    pub increment: i32,
    pub rep_low: u32,
    pub rep_high: u32,
    pub bodyweight: bool,
}

const fn ex(key: &'static str, name: &'static str, part: BodyPart, increment: i32, reps: (u32, u32)) -> Builtin {
    let split = Split::for_part(part);
    Builtin { key, name, part, split, increment, rep_low: reps.0, rep_high: reps.1, bodyweight: false }
}

const fn bw(key: &'static str, name: &'static str, part: BodyPart, reps: (u32, u32)) -> Builtin {
    let split = Split::for_part(part);
    Builtin { key, name, part, split, increment: 25, rep_low: reps.0, rep_high: reps.1, bodyweight: true }
}

/// Va en el día de tirón aunque su grupo sugiera otro (bíceps, deltoide posterior).
const fn pull(b: Builtin) -> Builtin {
    Builtin { split: Split::Pull, ..b }
}

// Básicos: 6–10 y saltos de 2,5 kg (5 kg en pierna). Accesorios: 8–12.
pub const BUILTIN: &[Builtin] = &[
    ex("bench_press", "Press banca", Chest, 25, (6, 10)),
    ex("incline_bench", "Press inclinado con barra", Chest, 25, (6, 10)),
    ex("db_bench", "Press banca con mancuernas", Chest, 20, (8, 12)),
    ex("db_incline", "Press inclinado con mancuernas", Chest, 20, (8, 12)),
    ex("chest_fly", "Aperturas en máquina", Chest, 25, (10, 15)),
    bw("dips", "Fondos en paralelas", Chest, (6, 12)),
    bw("pull_up", "Dominadas", Back, (5, 10)),
    ex("lat_pulldown", "Jalón al pecho", Back, 25, (8, 12)),
    ex("barbell_row", "Remo con barra", Back, 25, (6, 10)),
    ex("db_row", "Remo con mancuerna", Back, 20, (8, 12)),
    ex("seated_row", "Remo en polea baja", Back, 25, (8, 12)),
    ex("deadlift", "Peso muerto", Back, 50, (3, 6)),
    ex("squat", "Sentadilla", Legs, 50, (5, 8)),
    ex("front_squat", "Sentadilla frontal", Legs, 25, (5, 8)),
    ex("romanian_deadlift", "Peso muerto rumano", Legs, 50, (6, 10)),
    ex("leg_press", "Prensa", Legs, 100, (8, 12)),
    ex("bulgarian_split", "Sentadilla búlgara", Legs, 20, (8, 12)),
    ex("leg_extension", "Extensión de cuádriceps", Legs, 25, (10, 15)),
    ex("leg_curl", "Curl femoral", Legs, 25, (10, 15)),
    ex("hip_thrust", "Hip thrust", Legs, 50, (8, 12)),
    ex("calf_raise", "Elevación de gemelos", Legs, 50, (10, 15)),
    ex("overhead_press", "Press militar", Shoulders, 25, (5, 8)),
    ex("db_shoulder_press", "Press de hombro con mancuernas", Shoulders, 20, (8, 12)),
    ex("lateral_raise", "Elevaciones laterales", Shoulders, 10, (12, 15)),
    pull(ex("face_pull", "Face pull", Shoulders, 25, (12, 15))),
    pull(ex("barbell_curl", "Curl con barra", Arms, 25, (8, 12))),
    pull(ex("db_curl", "Curl con mancuernas", Arms, 10, (8, 12))),
    pull(ex("hammer_curl", "Curl martillo", Arms, 10, (8, 12))),
    ex("triceps_pushdown", "Extensión de tríceps en polea", Arms, 25, (10, 15)),
    ex("skull_crusher", "Press francés", Arms, 25, (8, 12)),
    bw("hanging_leg_raise", "Elevación de piernas colgado", Core, (8, 15)),
    ex("cable_crunch", "Crunch en polea", Core, 25, (10, 15)),
];

/// Minúsculas y sin tildes, para buscar sin preocuparse de cómo se escribe.
pub fn normalize(s: &str) -> String {
    s.chars()
        .flat_map(char::to_lowercase)
        .map(|c| match c {
            'á' | 'à' | 'ä' | 'â' => 'a',
            'é' | 'è' | 'ë' | 'ê' => 'e',
            'í' | 'ì' | 'ï' | 'î' => 'i',
            'ó' | 'ò' | 'ö' | 'ô' => 'o',
            'ú' | 'ù' | 'ü' | 'û' => 'u',
            'ñ' => 'n',
            'ç' => 'c',
            c => c,
        })
        .collect()
}

/// Orden de la lista sin búsqueda: los más usados primero, luego alfabético.
pub fn sort_for_list(items: &mut [Exercise]) {
    items.sort_by(|a, b| b.uses.cmp(&a.uses).then_with(|| normalize(&a.name).cmp(&normalize(&b.name))));
}

/// Filtra los visibles. Todas las palabras de la búsqueda deben aparecer en el nombre
/// (o en el grupo muscular); primero los que empiezan por la búsqueda, luego los que
/// tienen una palabra que empieza por ella y luego el resto, conservando el orden de entrada.
pub fn search<'a>(items: &'a [Exercise], query: &str) -> Vec<&'a Exercise> {
    let q = normalize(query.trim());
    let words: Vec<&str> = q.split_whitespace().collect();
    let mut hits: Vec<(u8, &Exercise)> = items
        .iter()
        .filter(|e| !e.hidden)
        .filter_map(|e| {
            if words.is_empty() {
                return Some((0, e));
            }
            let name = normalize(&e.name);
            let haystack = format!("{name} {}", normalize(e.part.label()));
            if !words.iter().all(|w| haystack.contains(w)) {
                return None;
            }
            let rank = if name.starts_with(&q) {
                0
            } else if name.split(|c: char| !c.is_alphanumeric()).any(|w| w.starts_with(words[0])) {
                1
            } else {
                2
            };
            Some((rank, e))
        })
        .collect();
    hits.sort_by_key(|(rank, _)| *rank);
    hits.into_iter().map(|(_, e)| e).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    fn item(id: i64, name: &str, part: BodyPart, uses: u32) -> Exercise {
        Exercise {
            id,
            name: name.into(),
            part,
            split: Split::for_part(part),
            increment: 25,
            rep_low: 8,
            rep_high: 12,
            bodyweight: false,
            builtin: true,
            hidden: false,
            uses,
        }
    }

    #[test]
    fn search_ignores_accents_and_ranks_prefix_first() {
        let mut items = vec![
            item(1, "Press banca", Chest, 0),
            item(2, "Sentadilla búlgara", Legs, 0),
            item(3, "Sentadilla", Legs, 5),
            item(4, "Press militar", Shoulders, 0),
            item(5, "Elevación de gemelos", Legs, 0),
        ];
        sort_for_list(&mut items);
        let ids = |items: &[Exercise], q| search(items, q).iter().map(|e| e.id).collect::<Vec<_>>();
        assert_eq!(ids(&items, ""), [3, 5, 1, 4, 2]);
        assert_eq!(ids(&items, "bulgara"), [2]);
        assert_eq!(ids(&items, "press mil"), [4]);
        assert_eq!(ids(&items, "gemelos"), [5]);
        assert_eq!(ids(&items, "piernas"), [3, 5, 2]);
        assert!(ids(&items, "xyz").is_empty());
        items[2].hidden = true;
        assert_eq!(ids(&items, "press"), [4]);
    }

    #[test]
    fn push_pull_legs() {
        let split = |key| BUILTIN.iter().find(|b| b.key == key).unwrap().split;
        assert_eq!(split("bench_press"), Split::Push);
        assert_eq!(split("triceps_pushdown"), Split::Push);
        assert_eq!(split("barbell_curl"), Split::Pull);
        assert_eq!(split("face_pull"), Split::Pull);
        assert_eq!(split("deadlift"), Split::Pull);
        assert_eq!(split("squat"), Split::Legs);
        assert_eq!(split("cable_crunch"), Split::Core);
    }

    #[test]
    fn keys_unique_and_ranges_sane() {
        let keys: HashSet<_> = BUILTIN.iter().map(|b| b.key).collect();
        assert_eq!(keys.len(), BUILTIN.len());
        for b in BUILTIN {
            assert!(b.rep_low >= 1 && b.rep_low < b.rep_high, "{}", b.key);
            assert!(b.increment > 0, "{}", b.key);
        }
    }
}
