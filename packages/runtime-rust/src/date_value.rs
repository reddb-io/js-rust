//! Native Date object identity. Calendar operations continue using the shared
//! TimeClip/calendar primitives, while aliases retain the same internal slot.
use crate::{JsString, JsonValue, JsonWriter, Tracer};
use std::{cell::Cell, rc::Rc};

#[derive(Clone, Debug)]
pub struct JsDate(Rc<Cell<f64>>);

impl PartialEq for JsDate {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}
impl Eq for JsDate {}
impl crate::ArrayElement for JsDate {}
impl crate::JsonDecode for JsDate {
    fn decode_json(_: &crate::JsonNode, path: &str) -> Result<Self, String> {
        Err(format!(
            "expected a Date object at {path}, received JSON data"
        ))
    }
}
impl crate::Trace for JsDate {
    fn trace(&self, _: &mut Tracer<'_>) {}
}
impl crate::HeapValue for JsDate {
    fn trace_value(&self, _: &mut Tracer<'_>) {}
}

pub fn date_value_new(milliseconds: f64) -> JsDate {
    JsDate(Rc::new(Cell::new(crate::date_new_ms(milliseconds))))
}
pub fn date_value_time(value: &JsDate) -> f64 {
    value.0.get()
}

/// Update the shared [[DateValue]] slot. The caller converts only the supplied
/// arguments, so an omitted optional field differs from explicit undefined.
pub fn date_value_set(value: &JsDate, utc: bool, first: usize, args: &[f64]) -> f64 {
    let time = date_value_time(value);
    let next = if first == 7 {
        crate::date_new_ms(args.first().copied().unwrap_or(f64::NAN))
    } else {
        let parts = if first == 0 && time.is_nan() {
            crate::date_parts(0.0, true)
        } else {
            crate::date_parts(time, utc)
        };
        let Some(parts) = parts else { return f64::NAN };
        let mut fields = [
            parts.year as f64,
            parts.month as f64,
            parts.date as f64,
            parts.hours as f64,
            parts.minutes as f64,
            parts.seconds as f64,
            parts.milliseconds as f64,
        ];
        let end = if first < 3 { 3 } else { 7 };
        fields[first] = f64::NAN;
        for (dest, arg) in fields[first..end].iter_mut().zip(args) {
            *dest = *arg;
        }
        let ms = crate::date_calendar_ms(fields);
        if utc {
            crate::date_new_ms(ms)
        } else {
            crate::date_from_local_ms(ms)
        }
    };
    value.0.set(next);
    next
}
pub fn date_value_identity(value: &JsDate) -> usize {
    Rc::as_ptr(&value.0) as usize
}
pub fn date_value_copy(value: &JsDate) -> JsDate {
    date_value_new(date_value_time(value))
}
pub fn date_value_inspect(value: &JsDate) -> JsString {
    let time = date_value_time(value);
    if time.is_nan() {
        crate::string("Invalid Date")
    } else {
        crate::date_to_iso(time)
    }
}
pub fn date_value_to_string(value: &JsDate) -> JsString {
    crate::date_to_local_string(date_value_time(value))
}
impl JsonValue for JsDate {
    fn write_json(&self, writer: &mut JsonWriter) {
        let time = date_value_time(self);
        if time.is_nan() {
            writer.write_null();
        } else {
            crate::date_to_iso(time).write_json(writer);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn setters_preserve_aliases_and_full_years_below_100() {
        let date = date_value_new(0.);
        let alias = date.clone();
        let copy = date_value_copy(&date);
        let ms = date_value_set(&date, true, 0, &[42., 1., 28.]);
        assert_eq!(date_value_time(&alias), ms);
        assert_eq!(date_value_time(&copy), 0.);
        assert_eq!(crate::date_get_full_year(ms, true), 42.);
        let ms = date_value_set(&date, true, 2, &[29.]);
        assert_eq!(crate::date_get_month(ms, true), 2.);
        assert_eq!(crate::date_get_date(ms, true), 1.);
        assert!(date_value_set(&date, true, 6, &[]).is_nan());
        assert!(date_value_set(&date, true, 2, &[1.]).is_nan());
        assert_eq!(date_value_set(&date, true, 0, &[1970.]), 0.);
    }

    #[test]
    fn aliases_share_identity_but_copies_do_not() {
        let date = date_value_new(1.9);
        let alias = date.clone();
        let copy = date_value_copy(&date);
        assert_eq!(date, alias);
        assert_ne!(date, copy);
        assert_eq!(date_value_time(&copy), 1.0);
        assert_eq!(date_value_identity(&date), date_value_identity(&alias));
    }
    #[test]
    fn invalid_objects_still_have_identity_and_serialize_to_null() {
        let date = date_value_new(f64::INFINITY);
        assert_eq!(date, date.clone());
        assert_ne!(date, date_value_copy(&date));
        assert_eq!(crate::json_stringify(&date).as_ref(), "null");
        assert_eq!(date_value_inspect(&date).as_ref(), "Invalid Date");
        assert_eq!(date_value_to_string(&date).as_ref(), "Invalid Date");
    }
}
