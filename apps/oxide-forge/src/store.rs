//! Persistencia local en SQLite: un único fichero en el directorio privado de la app.

use std::path::Path;

use chrono::NaiveDate;
use rusqlite::{Connection, OptionalExtension, Row, params};

use crate::exercises::Builtin;
use crate::model::{BodyPart, Exercise, Routine, Split, WorkSet};

pub type Result<T> = rusqlite::Result<T>;

pub const DB_FILE: &str = "forge.sqlite3";

const DATE_FMT: &str = "%Y-%m-%d";

/// Migraciones en orden; `PRAGMA user_version` guarda cuántas se han aplicado.
/// Solo se añaden al final: nunca editar una ya publicada (el móvil tiene datos reales).
const MIGRATIONS: &[&str] = &[
    // v1
    "CREATE TABLE exercise (
        id          INTEGER PRIMARY KEY AUTOINCREMENT,
        builtin_key TEXT    UNIQUE,
        name        TEXT    NOT NULL,
        part        INTEGER NOT NULL,
        increment   INTEGER NOT NULL CHECK (increment > 0),
        rep_low     INTEGER NOT NULL,
        rep_high    INTEGER NOT NULL,
        bodyweight  INTEGER NOT NULL DEFAULT 0,
        hidden      INTEGER NOT NULL DEFAULT 0,
        uses        INTEGER NOT NULL DEFAULT 0
    );
    CREATE TABLE work_set (
        id          INTEGER PRIMARY KEY AUTOINCREMENT,
        day         TEXT    NOT NULL,
        exercise_id INTEGER NOT NULL REFERENCES exercise(id),
        position    INTEGER NOT NULL,
        weight      INTEGER NOT NULL CHECK (weight >= 0),
        reps        INTEGER NOT NULL CHECK (reps > 0)
    );
    CREATE INDEX work_set_by_day ON work_set(day);
    CREATE INDEX work_set_by_exercise ON work_set(exercise_id, day);
    CREATE TABLE settings (
        key   TEXT PRIMARY KEY,
        value TEXT NOT NULL
    );",
    // v2: día push/pull/legs de cada ejercicio (NULL = el de su grupo) y rutinas guardadas.
    "ALTER TABLE exercise ADD COLUMN split INTEGER;
    CREATE TABLE routine (
        id   INTEGER PRIMARY KEY AUTOINCREMENT,
        name TEXT    NOT NULL UNIQUE COLLATE NOCASE
    );
    CREATE TABLE routine_item (
        routine_id  INTEGER NOT NULL REFERENCES routine(id) ON DELETE CASCADE,
        position    INTEGER NOT NULL,
        exercise_id INTEGER NOT NULL REFERENCES exercise(id),
        PRIMARY KEY (routine_id, position)
    );",
];

pub struct Store {
    conn: Connection,
}

impl Store {
    pub fn open(path: &Path) -> Result<Store> {
        let conn = Connection::open(path)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        Store::init(conn)
    }

    pub fn open_in_memory() -> Result<Store> {
        Store::init(Connection::open_in_memory()?)
    }

    fn init(conn: Connection) -> Result<Store> {
        conn.pragma_update(None, "foreign_keys", "ON")?;
        let store = Store { conn };
        store.migrate()?;
        store.sync_builtin(crate::exercises::BUILTIN)?;
        Ok(store)
    }

    fn migrate(&self) -> Result<()> {
        let version: i64 = self.conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        let applied = usize::try_from(version).unwrap_or(0);
        for (i, sql) in MIGRATIONS.iter().enumerate().skip(applied) {
            let tx = self.conn.unchecked_transaction()?;
            tx.execute_batch(sql)?;
            tx.pragma_update(None, "user_version", i as i64 + 1)?;
            tx.commit()?;
        }
        Ok(())
    }

    // ───────────── Ejercicios ─────────────

    /// Inserta los ejercicios de serie que falten (por clave). No toca los editados u ocultos;
    /// solo les pone el día push/pull/legs si aún no lo tienen (los creados antes de v2).
    pub fn sync_builtin(&self, items: &[Builtin]) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        {
            let mut insert = tx.prepare_cached(
                "INSERT OR IGNORE INTO exercise
                    (builtin_key, name, part, increment, rep_low, rep_high, bodyweight, split)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            )?;
            let mut split =
                tx.prepare_cached("UPDATE exercise SET split = ?2 WHERE builtin_key = ?1 AND split IS NULL")?;
            for b in items {
                insert.execute(params![
                    b.key,
                    b.name,
                    b.part.index(),
                    b.increment,
                    b.rep_low,
                    b.rep_high,
                    b.bodyweight,
                    b.split.index()
                ])?;
                split.execute(params![b.key, b.split.index()])?;
            }
        }
        tx.commit()
    }

    /// Todos, incluidos los ocultos (el historial puede referenciarlos).
    pub fn exercises(&self) -> Result<Vec<Exercise>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT id, name, part, increment, rep_low, rep_high, bodyweight, builtin_key IS NOT NULL, hidden, uses,
                    split
             FROM exercise ORDER BY id",
        )?;
        stmt.query_map([], exercise_from_row)?.collect()
    }

    pub fn add_exercise(&self, ex: &Exercise) -> Result<i64> {
        self.conn.execute(
            "INSERT INTO exercise (name, part, increment, rep_low, rep_high, bodyweight, split)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![ex.name, ex.part.index(), ex.increment, ex.rep_low, ex.rep_high, ex.bodyweight, ex.split.index()],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    /// Ocultar no borra: el historial sigue apuntando al ejercicio («Deshacer» lo vuelve a mostrar).
    pub fn set_hidden(&self, id: i64, hidden: bool) -> Result<()> {
        self.conn.execute("UPDATE exercise SET hidden = ?2 WHERE id = ?1", params![id, hidden])?;
        Ok(())
    }

    // ───────────── Rutinas ─────────────

    /// Por nombre (sin distinguir mayúsculas), con sus ejercicios en orden.
    pub fn routines(&self) -> Result<Vec<Routine>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT r.id, r.name, i.exercise_id FROM routine r
             LEFT JOIN routine_item i ON i.routine_id = r.id
             ORDER BY r.name, r.id, i.position",
        )?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, Option<i64>>(2)?)))?;
        let mut out: Vec<Routine> = Vec::new();
        for row in rows {
            let (id, name, exercise) = row?;
            if out.last().is_none_or(|r| r.id != id) {
                out.push(Routine { id, name, exercises: Vec::new() });
            }
            if let (Some(r), Some(e)) = (out.last_mut(), exercise) {
                r.exercises.push(e);
            }
        }
        Ok(out)
    }

    /// Guarda la rutina; si ya hay una con ese nombre (sin distinguir mayúsculas), la
    /// reemplaza conservando su id. Devuelve el id.
    pub fn save_routine(&self, name: &str, exercises: &[i64]) -> Result<i64> {
        let tx = self.conn.unchecked_transaction()?;
        let existing: Option<i64> =
            tx.query_row("SELECT id FROM routine WHERE name = ?1", [name], |r| r.get(0)).optional()?;
        let id = match existing {
            Some(id) => {
                tx.execute("UPDATE routine SET name = ?2 WHERE id = ?1", params![id, name])?;
                tx.execute("DELETE FROM routine_item WHERE routine_id = ?1", [id])?;
                id
            }
            None => {
                tx.execute("INSERT INTO routine (name) VALUES (?1)", [name])?;
                tx.last_insert_rowid()
            }
        };
        insert_items(&tx, id, exercises)?;
        tx.commit()?;
        Ok(id)
    }

    pub fn routine_exists(&self, name: &str) -> Result<bool> {
        self.conn.query_row("SELECT EXISTS(SELECT 1 FROM routine WHERE name = ?1)", [name], |r| r.get(0))
    }

    /// Borra la rutina y la devuelve para «Deshacer».
    pub fn delete_routine(&self, id: i64) -> Result<Option<Routine>> {
        let routine = self.routines()?.into_iter().find(|r| r.id == id);
        self.conn.execute("DELETE FROM routine WHERE id = ?1", [id])?;
        Ok(routine)
    }

    /// Vuelve a insertar una rutina borrada con su id original.
    pub fn restore_routine(&self, r: &Routine) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        tx.execute("INSERT INTO routine (id, name) VALUES (?1, ?2)", params![r.id, r.name])?;
        insert_items(&tx, r.id, &r.exercises)?;
        tx.commit()
    }

    // ───────────── Ajustes ─────────────

    pub fn setting(&self, key: &str) -> Result<Option<String>> {
        self.conn.query_row("SELECT value FROM settings WHERE key = ?1", [key], |r| r.get(0)).optional()
    }

    pub fn set_setting(&self, key: &str, value: &str) -> Result<()> {
        self.conn.execute(
            "INSERT INTO settings (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
        Ok(())
    }

    // ───────────── Series ─────────────

    /// Añade una serie al final del ejercicio ese día y devuelve su id.
    pub fn add_set(&self, date: NaiveDate, exercise_id: i64, weight: i32, reps: u32) -> Result<i64> {
        let day = date.format(DATE_FMT).to_string();
        let tx = self.conn.unchecked_transaction()?;
        let position: u32 = tx.query_row(
            "SELECT COALESCE(MAX(position), 0) + 1 FROM work_set WHERE day = ?1 AND exercise_id = ?2",
            params![day, exercise_id],
            |r| r.get(0),
        )?;
        tx.execute(
            "INSERT INTO work_set (day, exercise_id, position, weight, reps) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![day, exercise_id, position, weight, reps],
        )?;
        let id = tx.last_insert_rowid();
        if sets_that_day(&tx, &WorkSet { id, date, exercise_id, position, weight, reps })? == 1 {
            tx.execute("UPDATE exercise SET uses = uses + 1 WHERE id = ?1", [exercise_id])?;
        }
        tx.commit()?;
        Ok(id)
    }

    pub fn update_set(&self, id: i64, weight: i32, reps: u32) -> Result<()> {
        self.conn.execute("UPDATE work_set SET weight = ?2, reps = ?3 WHERE id = ?1", params![id, weight, reps])?;
        Ok(())
    }

    /// Borra la serie y la devuelve para «Deshacer». Si era la única del ejercicio ese
    /// día, ese día deja de contar en `uses`.
    pub fn delete_set(&self, id: i64) -> Result<Option<WorkSet>> {
        let tx = self.conn.unchecked_transaction()?;
        let set = tx.query_row(&format!("{SET_SELECT} WHERE id = ?1"), [id], set_from_row).optional()?;
        if let Some(s) = &set {
            tx.execute("DELETE FROM work_set WHERE id = ?1", [id])?;
            if sets_that_day(&tx, s)? == 0 {
                tx.execute("UPDATE exercise SET uses = MAX(uses - 1, 0) WHERE id = ?1", [s.exercise_id])?;
            }
        }
        tx.commit()?;
        Ok(set)
    }

    /// Vuelve a insertar una serie borrada con su id original.
    pub fn restore_set(&self, s: &WorkSet) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        tx.execute(
            "INSERT INTO work_set (id, day, exercise_id, position, weight, reps) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![s.id, s.date.format(DATE_FMT).to_string(), s.exercise_id, s.position, s.weight, s.reps],
        )?;
        if sets_that_day(&tx, s)? == 1 {
            tx.execute("UPDATE exercise SET uses = uses + 1 WHERE id = ?1", [s.exercise_id])?;
        }
        tx.commit()
    }

    /// Series de un día, agrupadas por ejercicio en el orden en que se empezaron.
    pub fn sets_on(&self, date: NaiveDate) -> Result<Vec<WorkSet>> {
        let mut stmt = self.conn.prepare_cached(&format!(
            "{SET_SELECT} WHERE day = ?1
             ORDER BY (SELECT MIN(id) FROM work_set f WHERE f.day = work_set.day AND f.exercise_id = work_set.exercise_id),
                      position"
        ))?;
        stmt.query_map([date.format(DATE_FMT).to_string()], set_from_row)?.collect()
    }

    /// Series de la última sesión del ejercicio anterior a `date`.
    pub fn last_session(&self, exercise_id: i64, date: NaiveDate) -> Result<Vec<WorkSet>> {
        let mut stmt = self.conn.prepare_cached(&format!(
            "{SET_SELECT} WHERE exercise_id = ?1 AND day = (
                SELECT MAX(day) FROM work_set WHERE exercise_id = ?1 AND day < ?2)
             ORDER BY position"
        ))?;
        stmt.query_map(params![exercise_id, date.format(DATE_FMT).to_string()], set_from_row)?.collect()
    }

    /// Todo el historial del ejercicio, por fecha y orden.
    pub fn history(&self, exercise_id: i64) -> Result<Vec<WorkSet>> {
        let mut stmt =
            self.conn.prepare_cached(&format!("{SET_SELECT} WHERE exercise_id = ?1 ORDER BY day, position"))?;
        stmt.query_map([exercise_id], set_from_row)?.collect()
    }

    /// Ejercicio de la serie apuntada más reciente.
    pub fn last_trained(&self) -> Result<Option<i64>> {
        self.conn
            .query_row("SELECT exercise_id FROM work_set ORDER BY day DESC, id DESC LIMIT 1", [], |r| r.get(0))
            .optional()
    }

    /// Por ejercicio: último día entrenado antes de `date` y el peso más alto de ese día.
    pub fn last_days(&self, date: NaiveDate) -> Result<Vec<(i64, NaiveDate, i32)>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT w.exercise_id, w.day, MAX(w.weight) FROM work_set w
             JOIN (SELECT exercise_id, MAX(day) AS day FROM work_set WHERE day < ?1 GROUP BY exercise_id) l
               ON l.exercise_id = w.exercise_id AND l.day = w.day
             GROUP BY w.exercise_id",
        )?;
        stmt.query_map([date.format(DATE_FMT).to_string()], |r| {
            let day: String = r.get(1)?;
            Ok((r.get(0)?, parse_day(&day, 1)?, r.get(2)?))
        })?
        .collect()
    }
}

fn insert_items(conn: &Connection, routine_id: i64, exercises: &[i64]) -> Result<()> {
    let mut stmt =
        conn.prepare_cached("INSERT INTO routine_item (routine_id, position, exercise_id) VALUES (?1, ?2, ?3)")?;
    for (i, e) in exercises.iter().enumerate() {
        stmt.execute(params![routine_id, i as i64 + 1, e])?;
    }
    Ok(())
}

fn sets_that_day(conn: &Connection, s: &WorkSet) -> Result<u32> {
    conn.query_row(
        "SELECT COUNT(*) FROM work_set WHERE day = ?1 AND exercise_id = ?2",
        params![s.date.format(DATE_FMT).to_string(), s.exercise_id],
        |r| r.get(0),
    )
}

fn parse_day(day: &str, column: usize) -> Result<NaiveDate> {
    NaiveDate::parse_from_str(day, DATE_FMT).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(column, rusqlite::types::Type::Text, Box::new(e))
    })
}

const SET_SELECT: &str = "SELECT id, day, exercise_id, position, weight, reps FROM work_set";

fn exercise_from_row(r: &Row) -> Result<Exercise> {
    let part = BodyPart::from_index(r.get(2)?).unwrap_or(BodyPart::Core);
    Ok(Exercise {
        id: r.get(0)?,
        name: r.get(1)?,
        part,
        split: r.get::<_, Option<i32>>(10)?.and_then(Split::from_index).unwrap_or(Split::for_part(part)),
        increment: r.get(3)?,
        rep_low: r.get(4)?,
        rep_high: r.get(5)?,
        bodyweight: r.get(6)?,
        builtin: r.get(7)?,
        hidden: r.get(8)?,
        uses: r.get(9)?,
    })
}

fn set_from_row(r: &Row) -> Result<WorkSet> {
    let day: String = r.get(1)?;
    Ok(WorkSet {
        id: r.get(0)?,
        date: parse_day(&day, 1)?,
        exercise_id: r.get(2)?,
        position: r.get(3)?,
        weight: r.get(4)?,
        reps: r.get(5)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::exercises::BUILTIN;

    fn day(d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 10, d).unwrap()
    }

    fn id_of(s: &Store, name: &str) -> i64 {
        s.exercises().unwrap().into_iter().find(|e| e.name == name).unwrap().id
    }

    #[test]
    fn builtin_synced_once() {
        let s = Store::open_in_memory().unwrap();
        s.sync_builtin(BUILTIN).unwrap();
        let all = s.exercises().unwrap();
        assert_eq!(all.len(), BUILTIN.len());
        assert!(all.iter().all(|e| e.builtin && !e.hidden));
    }

    #[test]
    fn upgrades_from_v1_keeping_data() {
        // Base como la del móvil antes de v2: solo la primera migración y una serie apuntada.
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(MIGRATIONS[0]).unwrap();
        conn.pragma_update(None, "user_version", 1).unwrap();
        conn.execute(
            "INSERT INTO exercise (builtin_key, name, part, increment, rep_low, rep_high) VALUES ('bench_press', 'Press banca', 0, 25, 6, 10)",
            [],
        )
        .unwrap();
        conn.execute("INSERT INTO work_set (day, exercise_id, position, weight, reps) VALUES ('2026-10-25', 1, 1, 650, 8)", [])
            .unwrap();

        let s = Store::init(conn).unwrap();
        let version: i64 = s.conn.query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap();
        assert_eq!(version, MIGRATIONS.len() as i64);
        assert_eq!(s.history(1).unwrap().len(), 1);
        assert_eq!(s.exercises().unwrap().iter().find(|e| e.id == 1).unwrap().split, Split::Push);
        assert!(s.routines().unwrap().is_empty());
    }

    #[test]
    fn splits_synced() {
        let s = Store::open_in_memory().unwrap();
        let split = |name: &str| s.exercises().unwrap().into_iter().find(|e| e.name == name).unwrap().split;
        assert_eq!(split("Curl con barra"), Split::Pull);
        assert_eq!(split("Press francés"), Split::Push);
        // Base de v1 (sin día): el siguiente arranque lo rellena.
        s.conn.execute("UPDATE exercise SET split = NULL", []).unwrap();
        assert_eq!(split("Curl con barra"), Split::Push);
        s.sync_builtin(BUILTIN).unwrap();
        assert_eq!(split("Curl con barra"), Split::Pull);
    }

    #[test]
    fn routines_save_replace_and_undo() {
        let s = Store::open_in_memory().unwrap();
        let (bench, squat, ohp) = (id_of(&s, "Press banca"), id_of(&s, "Sentadilla"), id_of(&s, "Press militar"));
        let push = s.save_routine("push v1", &[bench, ohp]).unwrap();
        s.save_routine("Legs", &[squat]).unwrap();
        assert!(s.routine_exists("PUSH V1").unwrap());

        // Mismo nombre (otras mayúsculas): reemplaza y conserva el id.
        assert_eq!(s.save_routine("Push v1", &[ohp, bench, squat]).unwrap(), push);
        let all = s.routines().unwrap();
        assert_eq!(all.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["Legs", "Push v1"]);
        assert_eq!(all[1].exercises, [ohp, bench, squat]);

        let gone = s.delete_routine(push).unwrap().unwrap();
        assert_eq!(s.routines().unwrap().len(), 1);
        s.restore_routine(&gone).unwrap();
        assert_eq!(s.routines().unwrap()[1], gone);
    }

    #[test]
    fn settings_and_hidden() {
        let s = Store::open_in_memory().unwrap();
        assert_eq!(s.setting("theme").unwrap(), None);
        s.set_setting("theme", "rust").unwrap();
        s.set_setting("theme", "brass").unwrap();
        assert_eq!(s.setting("theme").unwrap().as_deref(), Some("brass"));

        let bench = id_of(&s, "Press banca");
        s.set_hidden(bench, true).unwrap();
        assert!(s.exercises().unwrap().iter().find(|e| e.id == bench).unwrap().hidden);
        s.set_hidden(bench, false).unwrap();
        assert!(!s.exercises().unwrap().iter().find(|e| e.id == bench).unwrap().hidden);
    }

    #[test]
    fn sets_sessions_and_undo() {
        let s = Store::open_in_memory().unwrap();
        let bench = id_of(&s, "Press banca");
        let squat = id_of(&s, "Sentadilla");
        s.add_set(day(18), bench, 600, 8).unwrap();
        s.add_set(day(18), bench, 600, 7).unwrap();
        s.add_set(day(20), squat, 1000, 5).unwrap();
        s.add_set(day(20), bench, 600, 9).unwrap();
        let second = s.add_set(day(20), squat, 1000, 5).unwrap();

        let today = s.sets_on(day(20)).unwrap();
        let order: Vec<_> = today.iter().map(|w| (w.exercise_id, w.position)).collect();
        assert_eq!(order, [(squat, 1), (squat, 2), (bench, 1)]);

        let last = s.last_session(bench, day(20)).unwrap();
        assert_eq!(last.iter().map(|w| w.reps).collect::<Vec<_>>(), [8, 7]);
        assert!(s.last_session(bench, day(18)).unwrap().is_empty());
        assert_eq!(s.history(bench).unwrap().len(), 3);
        assert_eq!(s.exercises().unwrap().iter().find(|e| e.id == bench).unwrap().uses, 2);

        let gone = s.delete_set(second).unwrap().unwrap();
        assert_eq!(s.sets_on(day(20)).unwrap().len(), 2);
        s.restore_set(&gone).unwrap();
        assert_eq!(s.sets_on(day(20)).unwrap().len(), 3);

        let uses = |id| s.exercises().unwrap().iter().find(|e| e.id == id).unwrap().uses;
        assert_eq!(uses(squat), 1);
        let first = s.sets_on(day(20)).unwrap()[0].id;
        let a = s.delete_set(first).unwrap().unwrap();
        let b = s.delete_set(second).unwrap().unwrap();
        assert_eq!(uses(squat), 0);
        s.restore_set(&a).unwrap();
        s.restore_set(&b).unwrap();
        assert_eq!(uses(squat), 1);
        assert_eq!(s.last_trained().unwrap(), Some(squat));
        assert_eq!(s.last_days(day(21)).unwrap().len(), 2);
        assert_eq!(s.last_days(day(20)).unwrap(), [(bench, day(18), 600)]);

        s.update_set(second, 1025, 4).unwrap();
        let w = s.sets_on(day(20)).unwrap().into_iter().find(|w| w.id == second).unwrap();
        assert_eq!((w.weight, w.reps), (1025, 4));
    }
}
