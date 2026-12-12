//! Serde helpers semantics:
//! - Missing or explicit `null` JSON fields fall back to their domain default.
//! - Numeric fields reject JSON booleans and non-finite numbers.
//! - Integer fields accept integral JSON floats such as `30.0` while rejecting `3.5`.

use serde::de::{self, Deserializer};
use serde::Deserialize;
use serde_json::Value;

use crate::math::Point2;

/// Deserialize `T`, returning `T::default()` if the JSON value is `null`.
pub fn null_as_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de> + Default,
{
    let opt = Option::<T>::deserialize(deserializer)?;
    Ok(opt.unwrap_or_default())
}

/// Parse an `f64` from a JSON `Value`, rejecting booleans and non-finite values.
pub fn value_to_f64<E: de::Error>(v: &Value, field: &str) -> Result<f64, E> {
    match v {
        Value::Number(n) => {
            let f = n
                .as_f64()
                .ok_or_else(|| E::custom(format!("{field}: a finite number is required.")))?;
            if !f.is_finite() {
                return Err(E::custom(format!("{field}: a finite number is required.")));
            }
            Ok(f)
        }
        _ => Err(E::custom(format!(
            "{field}: a number is required (found {v})."
        ))),
    }
}

/// Parse an `i64` from a JSON `Value`, accepting integral floats like `30.0` (matching `_from_dict`).
pub fn value_to_i64<E: de::Error>(v: &Value, field: &str) -> Result<i64, E> {
    match v {
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                return Ok(i);
            }
            if let Some(u) = n.as_u64() {
                return i64::try_from(u)
                    .map_err(|_| E::custom(format!("{field}: integer out of range.")));
            }
            if let Some(f) = n.as_f64() {
                if f.is_finite()
                    && f.fract() == 0.0
                    && f >= (i64::MIN as f64)
                    && f < (i64::MAX as f64)
                {
                    return Ok(f as i64);
                }
            }
            Err(E::custom(format!(
                "{field}: an integer is required (found {v})."
            )))
        }
        _ => Err(E::custom(format!(
            "{field}: an integer is required (found {v})."
        ))),
    }
}

/// Parse a `usize` from a JSON `Value`, accepting non-negative integral floats like `30.0`.
pub fn value_to_usize<E: de::Error>(v: &Value, field: &str) -> Result<usize, E> {
    let i = value_to_i64(v, field)?;
    if i < 0 {
        return Err(E::custom(format!(
            "{field}: a non-negative integer is required (found {i})."
        )));
    }
    Ok(i as usize)
}

/// Deserialize a `usize` that also accepts integral floats like `30.0`, or `default` on `null`.
pub fn deserialize_usize_or<'de, D>(
    deserializer: D,
    default: usize,
    field: &str,
) -> Result<usize, D::Error>
where
    D: Deserializer<'de>,
{
    let v = Value::deserialize(deserializer)?;
    if v.is_null() {
        return Ok(default);
    }
    value_to_usize(&v, field)
}

/// Deserialize an `i64` that also accepts integral floats like `0.0`, or `default` on `null`.
pub fn deserialize_i64_or<'de, D>(
    deserializer: D,
    default: i64,
    field: &str,
) -> Result<i64, D::Error>
where
    D: Deserializer<'de>,
{
    let v = Value::deserialize(deserializer)?;
    if v.is_null() {
        return Ok(default);
    }
    value_to_i64(&v, field)
}

/// Deserialize an `f64` rejecting non-finite numbers, or `default` on `null`.
pub fn deserialize_f64_or<'de, D>(
    deserializer: D,
    default: f64,
    field: &str,
) -> Result<f64, D::Error>
where
    D: Deserializer<'de>,
{
    let v = Value::deserialize(deserializer)?;
    if v.is_null() {
        return Ok(default);
    }
    value_to_f64(&v, field)
}

/// Deserialize an optional polyline where `null` or `[]` becomes `None`.
pub fn optional_nonempty_polyline<'de, D>(deserializer: D) -> Result<Option<Vec<Point2>>, D::Error>
where
    D: Deserializer<'de>,
{
    let opt = Option::<Vec<Point2>>::deserialize(deserializer)?;
    Ok(opt.filter(|pts| !pts.is_empty()))
}
