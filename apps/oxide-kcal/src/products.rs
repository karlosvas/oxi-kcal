//! Productos envasados por código de barras: consulta a Open Food Facts.
//!
//! API v2: `GET /api/v2/product/<código>.json`. Los valores van por 100 g (o por
//! 100 ml en bebidas, aunque el campo diga `100g`). Si el producto no existe
//! responde 404 con `status: 0`.

use std::time::Duration;

use serde_json::Value;

use crate::catalog::clean_name;
use crate::model::{MAX_KCAL, MAX_MACRO_G, MAX_QUANTITY, Unit};

const API: &str = "https://world.openfoodfacts.org/api/v2/product/";
const FIELDS: &str = "product_name,product_name_es,brands,quantity,product_quantity_unit,serving_quantity,nutriments";
/// Open Food Facts pide identificar la app en el User-Agent.
const USER_AGENT: &str = "oxide-kcal/0.1 (app personal)";
const TIMEOUT: Duration = Duration::from_secs(10);
const KJ_PER_KCAL: f64 = 4.184;

/// Producto con sus valores por 100 g / 100 ml, listo para la lista de alimentos.
#[derive(Clone, Debug, PartialEq)]
pub struct Product {
    pub name: String,
    pub unit: Unit,
    pub kcal: f32,
    pub protein_g: f32,
    pub carbs_g: f32,
    pub fat_g: f32,
    /// Ración que indica el envase, si la trae.
    pub portion: Option<f32>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Lookup {
    Found(Product),
    /// Está en la base, pero sin calorías: solo se aprovecha el nombre.
    NoValues { name: Option<String> },
    NotFound,
}

/// Busca el código en Open Food Facts (bloquea: llamar fuera del hilo de la UI).
pub fn fetch(code: &str) -> Result<Lookup, String> {
    if !is_barcode(code) {
        return Ok(Lookup::NotFound);
    }
    let agent = ureq::Agent::config_builder()
        .timeout_global(Some(TIMEOUT))
        .user_agent(USER_AGENT)
        .http_status_as_error(false)
        .build()
        .new_agent();
    let url = format!("{API}{code}.json?fields={FIELDS}");
    let mut response = agent.get(&url).call().map_err(|e| format!("Open Food Facts: {e}"))?;
    let status = response.status().as_u16();
    if status == 404 {
        return Ok(Lookup::NotFound);
    }
    if status != 200 {
        return Err(format!("Open Food Facts respondió {status}"));
    }
    let body = response.body_mut().read_to_string().map_err(|e| format!("Open Food Facts: {e}"))?;
    parse(&body)
}

/// Solo dígitos, con la longitud de EAN-8, UPC-A, EAN-13 o GTIN-14.
pub fn is_barcode(code: &str) -> bool {
    matches!(code.len(), 8 | 12 | 13 | 14) && code.bytes().all(|b| b.is_ascii_digit())
}

/// Interpreta la respuesta JSON de la API.
pub fn parse(body: &str) -> Result<Lookup, String> {
    let json: Value = serde_json::from_str(body).map_err(|e| format!("respuesta no válida: {e}"))?;
    if json.get("status").and_then(Value::as_i64) != Some(1) {
        return Ok(Lookup::NotFound);
    }
    let Some(p) = json.get("product") else { return Ok(Lookup::NotFound) };
    let name = product_name(p);
    let n = p.get("nutriments").unwrap_or(&Value::Null);
    let kcal = number(n, "energy-kcal_100g")
        .or_else(|| number(n, "energy-kj_100g").map(|kj| kj / KJ_PER_KCAL))
        .or_else(|| number(n, "energy_100g").map(|kj| kj / KJ_PER_KCAL))
        .filter(|v| (0.0..=MAX_KCAL).contains(v));
    let (Some(kcal), Some(name)) = (kcal, name.clone()) else {
        return Ok(Lookup::NoValues { name });
    };
    let grams = |key: &str| number(n, key).map_or(0.0, |v| round1(v.clamp(0.0, MAX_MACRO_G)));
    let portion = number(p, "serving_quantity")
        .filter(|v| *v > 0.0 && *v <= MAX_QUANTITY)
        .map(|v| round1(v));
    Ok(Lookup::Found(Product {
        name,
        unit: if is_liquid(p) { Unit::Milliliter } else { Unit::Gram },
        kcal: round1(kcal),
        protein_g: grams("proteins_100g"),
        carbs_g: grams("carbohydrates_100g"),
        fat_g: grams("fat_100g"),
        portion,
    }))
}

/// «Tomate triturado (Hacendado)»: nombre en español si lo hay, con la primera marca.
fn product_name(p: &Value) -> Option<String> {
    let text = |key: &str| p.get(key).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty());
    let name = text("product_name_es").or_else(|| text("product_name"))?;
    let brand = text("brands").and_then(|b| b.split(',').next()).map(str::trim).filter(|b| {
        !b.is_empty() && !name.to_lowercase().contains(&b.to_lowercase())
    });
    clean_name(&match brand {
        Some(b) => format!("{name} ({b})"),
        None => name.to_string(),
    })
}

/// Bebidas: el envase se mide en ml, cl o l.
fn is_liquid(p: &Value) -> bool {
    if let Some(unit) = p.get("product_quantity_unit").and_then(Value::as_str) {
        return unit.eq_ignore_ascii_case("ml");
    }
    let quantity = p.get("quantity").and_then(Value::as_str).unwrap_or("").to_lowercase();
    let first = quantity.split(',').next().unwrap_or("");
    let unit: String = first.chars().filter(|c| c.is_ascii_alphabetic()).collect();
    matches!(unit.as_str(), "ml" | "cl" | "dl" | "l")
}

/// Los números llegan a veces como texto («12.5»).
fn number(v: &Value, key: &str) -> Option<f64> {
    match v.get(key)? {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().replace(',', ".").parse().ok(),
        _ => None,
    }
    .filter(|x: &f64| x.is_finite())
}

fn round1(v: f64) -> f32 {
    ((v * 10.0).round() / 10.0) as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn found_product() {
        let body = r#"{"code":"8480000160164","product":{"brands":"Hacendado","nutriments":{
            "carbohydrates_100g":5.8,"energy-kcal_100g":29,"fat_100g":0.1,"proteins_100g":0.8},
            "product_name":"Tomate triturado","product_name_es":"Tomate triturado",
            "product_quantity_unit":"g","quantity":"400 g, 425 ml"},"status":1}"#;
        let Lookup::Found(p) = parse(body).unwrap() else { panic!() };
        assert_eq!(p.name, "Tomate triturado (Hacendado)");
        assert_eq!(p.unit, Unit::Gram);
        assert_eq!((p.kcal, p.protein_g, p.carbs_g, p.fat_g), (29.0, 0.8, 5.8, 0.1));
        assert_eq!(p.portion, None);
    }

    #[test]
    fn drinks_kilojoules_and_text_numbers() {
        let body = r#"{"status":1,"product":{"product_name":"Coca-Cola Original",
            "brands":"Coca-Cola, The Coca-Cola Company","quantity":"330 ml","serving_quantity":"330",
            "nutriments":{"energy-kj_100g":180,"carbohydrates_100g":"10.6","fat_100g":0}}}"#;
        let Lookup::Found(p) = parse(body).unwrap() else { panic!() };
        assert_eq!(p.name, "Coca-Cola Original");
        assert_eq!(p.unit, Unit::Milliliter);
        assert_eq!(p.kcal, 43.0);
        assert_eq!((p.protein_g, p.carbs_g), (0.0, 10.6));
        assert_eq!(p.portion, Some(330.0));
    }

    #[test]
    fn missing_or_incomplete() {
        assert_eq!(parse(r#"{"code":"2999999999992","status":0,"status_verbose":"product not found"}"#), Ok(Lookup::NotFound));
        assert_eq!(
            parse(r#"{"status":1,"product":{"product_name":"Diagnostic Test Product"}}"#),
            Ok(Lookup::NoValues { name: Some("Diagnostic Test Product".into()) })
        );
        assert_eq!(
            parse(r#"{"status":1,"product":{"nutriments":{"energy-kcal_100g":424}}}"#),
            Ok(Lookup::NoValues { name: None })
        );
        assert!(parse("<html>").is_err());
    }

    /// Consulta real (necesita red): `cargo test -p oxide-kcal products:: -- --ignored`.
    #[test]
    #[ignore]
    fn fetch_from_open_food_facts() {
        let Ok(Lookup::Found(p)) = fetch("8480000160164") else { panic!() };
        assert_eq!((p.unit, p.kcal), (Unit::Gram, 29.0));
        assert_eq!(fetch("2999999999992"), Ok(Lookup::NotFound));
    }

    #[test]
    fn barcode_shape() {
        assert!(is_barcode("8480000160164"));
        assert!(is_barcode("96385074"));
        assert!(!is_barcode("12345"));
        assert!(!is_barcode("84800001601a4"));
    }
}
