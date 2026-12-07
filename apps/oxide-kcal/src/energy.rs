//! Calculadora de energía: gasto diario, calorías para cada fase y macros recomendadas.

use chrono::{Datelike, Duration, NaiveDate};
use oxide_theme::fmt::parse_decimal;

use crate::model::WeightEntry;
use crate::stats;

pub const KCAL_PER_KG: f64 = 7700.0;
pub const MIN_HEIGHT_CM: f64 = 120.0;
pub const MAX_HEIGHT_CM: f64 = 230.0;
pub const MIN_BODY_FAT: f64 = 3.0;
pub const MAX_BODY_FAT: f64 = 60.0;
pub const MIN_AGE: i32 = 14;
pub const MAX_AGE: i32 = 100;
pub const MAX_PHASE_DAYS: i64 = 365;
pub const SETTLE_DAYS: i64 = 14;
pub const OBSERVED_WINDOW_DAYS: i64 = 28;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sex {
    Male,
    Female,
}

impl Sex {
    pub fn index(self) -> i32 {
        match self {
            Sex::Male => 0,
            Sex::Female => 1,
        }
    }

    pub fn from_index(i: i32) -> Option<Sex> {
        match i {
            0 => Some(Sex::Male),
            1 => Some(Sex::Female),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Activity {
    Sedentary,
    Light,
    Moderate,
    High,
    VeryHigh,
}

impl Activity {
    pub const ALL: [Activity; 5] =
        [Activity::Sedentary, Activity::Light, Activity::Moderate, Activity::High, Activity::VeryHigh];

    pub fn index(self) -> i32 {
        match self {
            Activity::Sedentary => 0,
            Activity::Light => 1,
            Activity::Moderate => 2,
            Activity::High => 3,
            Activity::VeryHigh => 4,
        }
    }

    pub fn from_index(i: i32) -> Option<Activity> {
        Activity::ALL.get(usize::try_from(i).ok()?).copied()
    }

    pub fn factor(self) -> f64 {
        match self {
            Activity::Sedentary => 1.2,
            Activity::Light => 1.375,
            Activity::Moderate => 1.55,
            Activity::High => 1.725,
            Activity::VeryHigh => 1.9,
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Activity::Sedentary => "Sin entrenar, trabajo sentado",
            Activity::Light => "1–3 entrenos por semana",
            Activity::Moderate => "3–5 entrenos por semana",
            Activity::High => "6–7 entrenos por semana",
            Activity::VeryHigh => "Entreno diario y trabajo físico",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Profile {
    pub sex: Sex,
    pub birth_year: i32,
    pub height_cm: f32,
    pub body_fat_pct: Option<f32>,
    pub activity: Activity,
}

impl Profile {
    pub fn parse(
        sex: i32,
        birth_year: &str,
        height: &str,
        body_fat: &str,
        activity: i32,
        this_year: i32,
    ) -> Option<Profile> {
        let birth_year = birth_year.trim().parse::<i32>().ok()?;
        let age = this_year - birth_year;
        if !(MIN_AGE..=MAX_AGE).contains(&age) {
            return None;
        }
        let height = parse_decimal(height).filter(|h| (MIN_HEIGHT_CM..=MAX_HEIGHT_CM).contains(h))?;
        let body_fat = if body_fat.trim().is_empty() {
            None
        } else {
            Some(parse_decimal(body_fat).filter(|b| (MIN_BODY_FAT..=MAX_BODY_FAT).contains(b))? as f32)
        };
        Some(Profile {
            sex: Sex::from_index(sex)?,
            birth_year,
            height_cm: height as f32,
            body_fat_pct: body_fat,
            activity: Activity::from_index(activity)?,
        })
    }

    pub fn age(&self, today: NaiveDate) -> i32 {
        today.year() - self.birth_year
    }

    pub fn lean_mass(&self, weight_kg: f64) -> Option<f64> {
        self.body_fat_pct.map(|bf| weight_kg * (1.0 - f64::from(bf) / 100.0))
    }

    pub fn bmr(&self, weight_kg: f64, today: NaiveDate) -> f64 {
        match self.lean_mass(weight_kg) {
            Some(lean) => 370.0 + 21.6 * lean,
            None => {
                let base = 10.0 * weight_kg + 6.25 * f64::from(self.height_cm)
                    - 5.0 * f64::from(self.age(today));
                match self.sex {
                    Sex::Male => base + 5.0,
                    Sex::Female => base - 161.0,
                }
            }
        }
    }

    fn is_lean(&self) -> bool {
        let limit = match self.sex {
            Sex::Male => 12.0,
            Sex::Female => 20.0,
        };
        self.body_fat_pct.is_some_and(|bf| bf < limit)
    }

    fn kcal_floor(&self) -> f64 {
        match self.sex {
            Sex::Male => 1500.0,
            Sex::Female => 1200.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PhaseKind {
    Maintain,
    Cut,
    Bulk,
}

impl PhaseKind {
    pub const ALL: [PhaseKind; 3] = [PhaseKind::Maintain, PhaseKind::Cut, PhaseKind::Bulk];

    pub fn index(self) -> i32 {
        match self {
            PhaseKind::Maintain => 0,
            PhaseKind::Cut => 1,
            PhaseKind::Bulk => 2,
        }
    }

    pub fn from_index(i: i32) -> Option<PhaseKind> {
        PhaseKind::ALL.get(usize::try_from(i).ok()?).copied()
    }

    pub fn label(self) -> &'static str {
        match self {
            PhaseKind::Maintain => "MANTENIMIENTO",
            PhaseKind::Cut => "DÉFICIT",
            PhaseKind::Bulk => "SUPERÁVIT",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Phase {
    pub kind: PhaseKind,
    pub start: NaiveDate,
}

impl Phase {
    pub fn days_in(&self, today: NaiveDate) -> i64 {
        (today - self.start).num_days().max(0)
    }

    pub fn week(&self, today: NaiveDate) -> i64 {
        self.days_in(today) / 7 + 1
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TargetKind {
    CutHard,
    CutMild,
    Maintain,
    BulkMild,
    BulkHard,
}

impl TargetKind {
    pub const ALL: [TargetKind; 5] = [
        TargetKind::CutHard,
        TargetKind::CutMild,
        TargetKind::Maintain,
        TargetKind::BulkMild,
        TargetKind::BulkHard,
    ];

    pub fn label(self) -> &'static str {
        match self {
            TargetKind::CutHard => "Déficit agresivo",
            TargetKind::CutMild => "Déficit suave",
            TargetKind::Maintain => "Mantenimiento",
            TargetKind::BulkMild => "Superávit suave",
            TargetKind::BulkHard => "Superávit agresivo",
        }
    }

    fn weekly_rate(self) -> f64 {
        match self {
            TargetKind::CutHard => -0.010,
            TargetKind::CutMild => -0.005,
            TargetKind::Maintain => 0.0,
            TargetKind::BulkMild => 0.0025,
            TargetKind::BulkHard => 0.005,
        }
    }

    fn max_deficit(self) -> f64 {
        match self {
            TargetKind::CutHard => 0.25,
            TargetKind::CutMild => 0.15,
            _ => 0.0,
        }
    }

    fn is_cut(self) -> bool {
        matches!(self, TargetKind::CutHard | TargetKind::CutMild)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Target {
    pub kind: TargetKind,
    pub kcal: u32,
    pub kg_per_week: f32,
    pub protein_g: u32,
    pub carbs_g: u32,
    pub fat_g: u32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Observed {
    pub tdee: f64,
    pub logged_days: usize,
}

pub fn reference_weight(weights: &[WeightEntry]) -> Option<f64> {
    let latest = weights.last()?;
    let from = latest.date - Duration::days(6);
    let recent: Vec<f64> =
        weights.iter().filter(|w| w.date >= from).map(|w| f64::from(w.kg)).collect();
    Some(recent.iter().sum::<f64>() / recent.len() as f64)
}

pub fn observed_tdee(
    intake: &[(NaiveDate, u32)],
    weights: &[WeightEntry],
    from: NaiveDate,
    to: NaiveDate,
) -> Option<Observed> {
    let window = (to - from).num_days() + 1;
    if window < SETTLE_DAYS {
        return None;
    }
    let logged: Vec<f64> = intake
        .iter()
        .filter(|(d, kcal)| *d >= from && *d <= to && *kcal > 0)
        .map(|(_, kcal)| f64::from(*kcal))
        .collect();
    let needed = (window as f64 * 0.7).ceil().max(10.0) as usize;
    if logged.len() < needed {
        return None;
    }
    let in_window: Vec<WeightEntry> =
        weights.iter().filter(|w| w.date >= from && w.date <= to).copied().collect();
    let span = match (in_window.first(), in_window.last()) {
        (Some(a), Some(b)) => (b.date - a.date).num_days(),
        _ => 0,
    };
    if in_window.len() < 4 || span < 10 {
        return None;
    }
    let per_day = f64::from(stats::trend_per_week(&in_window)?) / 7.0;
    let mean = logged.iter().sum::<f64>() / logged.len() as f64;
    Some(Observed { tdee: mean - per_day * KCAL_PER_KG, logged_days: logged.len() })
}

#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    pub weight_kg: f64,
    pub lean_kg: Option<f64>,
    pub bmr: f64,
    pub formula_tdee: f64,
    pub adaptation: f64,
    pub observed: Option<Observed>,
    pub tdee: f64,
    pub targets: Vec<Target>,
    pub recommended: Option<TargetKind>,
}

pub fn plan(
    profile: &Profile,
    phase: Option<&Phase>,
    weights: &[WeightEntry],
    intake: &[(NaiveDate, u32)],
    today: NaiveDate,
) -> Option<Plan> {
    let weight = reference_weight(weights)?;
    let lean = profile.lean_mass(weight);
    let bmr = profile.bmr(weight, today);
    let formula = bmr * profile.activity.factor();

    let cut_days = phase.filter(|p| p.kind == PhaseKind::Cut).map(|p| p.days_in(today));
    let adaptation = cut_days.map_or(0.0, |d| (d as f64 / 7.0).min(12.0) / 12.0 * 0.05);
    let formula_adj = formula * (1.0 - adaptation);

    let to = today - Duration::days(1);
    let mut from = to - Duration::days(OBSERVED_WINDOW_DAYS - 1);
    if let Some(p) = phase.filter(|p| p.kind != PhaseKind::Maintain) {
        from = from.max(p.start + Duration::days(SETTLE_DAYS));
    }
    let observed = observed_tdee(intake, weights, from, to);
    let tdee = match observed {
        Some(o) => {
            let w = (o.logged_days as f64 / 21.0).min(1.0);
            let obs = o.tdee.clamp(formula_adj * 0.75, formula_adj * 1.25);
            formula_adj * (1.0 - w) + obs * w
        }
        None => formula_adj,
    };

    let targets =
        TargetKind::ALL.iter().map(|&k| target(k, profile, weight, lean, tdee)).collect();
    let recommended = phase.map(|p| match p.kind {
        PhaseKind::Maintain => TargetKind::Maintain,
        PhaseKind::Bulk => TargetKind::BulkMild,
        PhaseKind::Cut => {
            let weeks = p.days_in(today) / 7;
            if weeks >= 12 {
                TargetKind::Maintain
            } else if weeks < 4 && !profile.is_lean() {
                TargetKind::CutHard
            } else {
                TargetKind::CutMild
            }
        }
    });

    Some(Plan {
        weight_kg: weight,
        lean_kg: lean,
        bmr,
        formula_tdee: formula,
        adaptation,
        observed,
        tdee,
        targets,
        recommended,
    })
}

fn target(kind: TargetKind, profile: &Profile, weight: f64, lean: Option<f64>, tdee: f64) -> Target {
    let mut delta = kind.weekly_rate() * weight * KCAL_PER_KG / 7.0;
    if kind.is_cut() {
        let mut max = kind.max_deficit() * tdee;
        if let Some(lean) = lean {
            max = max.min(69.0 * (weight - lean));
        }
        delta = delta.max(-max);
    }
    let kcal = (tdee + delta).max(if kind.is_cut() { profile.kcal_floor() } else { 0.0 });
    let kcal = round_to(kcal, 10.0);
    let kg_per_week = (kcal - tdee) * 7.0 / KCAL_PER_KG;

    let protein = match (kind.is_cut(), lean) {
        (true, Some(l)) => 2.6 * l,
        (true, None) => 2.0 * weight,
        (false, Some(l)) => 2.2 * l,
        (false, None) => 1.8 * weight,
    };
    let protein = round_to(protein, 5.0);
    let fat = round_to((kcal * 0.25 / 9.0).max(0.6 * weight), 5.0);
    let carbs = round_to(((kcal - 4.0 * protein - 9.0 * fat) / 4.0).max(0.0), 5.0);
    Target {
        kind,
        kcal: kcal as u32,
        kg_per_week: kg_per_week as f32,
        protein_g: protein as u32,
        carbs_g: carbs as u32,
        fat_g: fat as u32,
    }
}

fn round_to(v: f64, step: f64) -> f64 {
    (v / step).round() * step
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).unwrap()
    }

    fn today() -> NaiveDate {
        d(2026, 10, 24)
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

    fn steady(kg: f32, days: i64) -> Vec<WeightEntry> {
        (0..days).rev().map(|b| WeightEntry { date: today() - Duration::days(b + 1), kg }).collect()
    }

    #[test]
    fn profile_parsing() {
        let p = Profile::parse(0, "1996", "180", "15,5", 2, 2026).unwrap();
        assert_eq!(p.age(today()), 30);
        assert_eq!(p.body_fat_pct, Some(15.5));
        assert_eq!(Profile::parse(0, "1996", "180", "", 2, 2026).unwrap().body_fat_pct, None);
        assert_eq!(Profile::parse(0, "2020", "180", "", 2, 2026), None);
        assert_eq!(Profile::parse(0, "1996", "80", "", 2, 2026), None);
        assert_eq!(Profile::parse(0, "1996", "180", "80", 2, 2026), None);
        assert_eq!(Profile::parse(2, "1996", "180", "", 2, 2026), None);
        assert_eq!(Profile::parse(0, "1996", "180", "", 5, 2026), None);
    }

    #[test]
    fn bmr_formulas() {
        assert!((profile(None).bmr(90.0, today()) - 1880.0).abs() < 1e-6);
        assert!((profile(Some(15.0)).bmr(90.0, today()) - 2022.4).abs() < 1e-6);
        let mut f = profile(None);
        f.sex = Sex::Female;
        assert!((f.bmr(60.0, today()) - (600.0 + 1125.0 - 150.0 - 161.0)).abs() < 1e-6);
    }

    #[test]
    fn muscle_raises_expenditure_at_same_weight() {
        let lean = plan(&profile(Some(12.0)), None, &steady(95.0, 7), &[], today()).unwrap();
        let soft = plan(&profile(Some(30.0)), None, &steady(95.0, 7), &[], today()).unwrap();
        assert!(lean.tdee > soft.tdee + 400.0);
    }

    #[test]
    fn reference_weight_averages_last_week() {
        let w = [
            WeightEntry { date: d(2026, 10, 1), kg: 100.0 },
            WeightEntry { date: d(2026, 10, 18), kg: 90.0 },
            WeightEntry { date: d(2026, 10, 23), kg: 89.0 },
        ];
        assert_eq!(reference_weight(&w), Some(89.5));
        assert_eq!(reference_weight(&[]), None);
    }

    #[test]
    fn five_ordered_targets() {
        let p = plan(&profile(Some(15.0)), None, &steady(90.0, 7), &[], today()).unwrap();
        assert!((p.tdee - 2022.4 * 1.55).abs() < 1e-6);
        let kcal: Vec<u32> = p.targets.iter().map(|t| t.kcal).collect();
        assert!(kcal.windows(2).all(|w| w[0] < w[1]), "{kcal:?}");
        let maint = p.targets[2];
        assert_eq!(maint.kcal, 3130);
        assert!(maint.kg_per_week.abs() < 0.01);
        assert_eq!(p.recommended, None);
        for t in &p.targets {
            let total = t.protein_g * 4 + t.carbs_g * 4 + t.fat_g * 9;
            assert!((i64::from(total) - i64::from(t.kcal)).abs() <= 40, "{t:?}");
        }
        let hard = p.targets[0];
        assert_eq!(hard.kcal, 2350);
        assert!((hard.kg_per_week - -0.713).abs() < 0.01, "{hard:?}");
        assert_eq!(hard.protein_g, 200);
    }

    #[test]
    fn deficit_is_capped_by_fat_mass() {
        let p = plan(&profile(Some(8.0)), None, &steady(80.0, 7), &[], today()).unwrap();
        assert!(p.tdee - f64::from(p.targets[0].kcal) <= 69.0 * 6.4 + 5.0);
    }

    #[test]
    fn cut_recommendation_moves_with_time() {
        let pr = profile(Some(20.0));
        let w = steady(90.0, 7);
        let phase = |days| Phase { kind: PhaseKind::Cut, start: today() - Duration::days(days) };
        let rec = |days| plan(&pr, Some(&phase(days)), &w, &[], today()).unwrap().recommended;
        assert_eq!(rec(3), Some(TargetKind::CutHard));
        assert_eq!(rec(40), Some(TargetKind::CutMild));
        assert_eq!(rec(90), Some(TargetKind::Maintain));
        let lean = profile(Some(10.0));
        let p = plan(&lean, Some(&phase(3)), &w, &[], today()).unwrap();
        assert_eq!(p.recommended, Some(TargetKind::CutMild));
    }

    #[test]
    fn long_cut_lowers_expenditure() {
        let pr = profile(Some(20.0));
        let w = steady(90.0, 7);
        let start = Phase { kind: PhaseKind::Cut, start: today() };
        let later = Phase { kind: PhaseKind::Cut, start: today() - Duration::days(84) };
        let a = plan(&pr, Some(&start), &w, &[], today()).unwrap();
        let b = plan(&pr, Some(&later), &w, &[], today()).unwrap();
        assert!((b.adaptation - 0.05).abs() < 1e-9);
        assert!(b.tdee < a.tdee);
    }

    #[test]
    fn observed_tdee_from_logs() {
        let to = today() - Duration::days(1);
        let from = to - Duration::days(27);
        let intake: Vec<(NaiveDate, u32)> =
            (0..28).map(|i| (from + Duration::days(i), 2500)).collect();
        let weights: Vec<WeightEntry> = (0..28)
            .step_by(2)
            .map(|i| WeightEntry { date: from + Duration::days(i), kg: 90.0 - i as f32 * 0.5 / 7.0 })
            .collect();
        let o = observed_tdee(&intake, &weights, from, to).unwrap();
        assert_eq!(o.logged_days, 28);
        assert!((o.tdee - 3050.0).abs() < 1.0, "{o:?}");

        assert_eq!(observed_tdee(&intake[..15], &weights, from, to), None);
        assert_eq!(observed_tdee(&intake, &weights[..3], from, to), None);
        assert_eq!(observed_tdee(&intake, &weights, to - Duration::days(5), to), None);
    }

    #[test]
    fn observed_data_pulls_estimate() {
        let pr = profile(Some(15.0));
        let to = today() - Duration::days(1);
        let from = to - Duration::days(27);
        let intake: Vec<(NaiveDate, u32)> =
            (0..28).map(|i| (from + Duration::days(i), 3400)).collect();
        let weights = steady(90.0, 28);
        let p = plan(&pr, None, &weights, &intake, today()).unwrap();
        assert!(p.observed.is_some());
        assert!((p.tdee - 3400.0).abs() < 1.0, "{}", p.tdee);
    }

    #[test]
    fn settling_period_is_ignored_after_phase_start() {
        let pr = profile(Some(15.0));
        let to = today() - Duration::days(1);
        let from = to - Duration::days(27);
        let intake: Vec<(NaiveDate, u32)> =
            (0..28).map(|i| (from + Duration::days(i), 2600)).collect();
        let weights = steady(90.0, 28);
        let phase = Phase { kind: PhaseKind::Cut, start: today() - Duration::days(10) };
        let p = plan(&pr, Some(&phase), &weights, &intake, today()).unwrap();
        assert_eq!(p.observed, None);
    }

    #[test]
    fn phase_weeks() {
        let p = Phase { kind: PhaseKind::Bulk, start: d(2026, 10, 1) };
        assert_eq!(p.week(d(2026, 10, 1)), 1);
        assert_eq!(p.week(d(2026, 10, 8)), 2);
        assert_eq!(p.days_in(d(2026, 9, 1)), 0);
    }
}
