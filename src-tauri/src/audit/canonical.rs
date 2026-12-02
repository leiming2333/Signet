//! Canonical JSON for the audit hash chain (`contract.md` §10.3).
//!
//! The payload only ever contains strings, integers, null and arrays of strings,
//! so RFC 8785 reduces to: sort object keys, emit no whitespace, keep numbers as
//! integers and keep non-ASCII text as UTF-8. `serde_json` does exactly that for
//! this subset, and `BTreeMap` supplies the key order.

use std::collections::BTreeMap;

use serde_json::Value;

/// Serializes one audit payload deterministically.
///
/// Callers pass fields in any order; the result is ordered by key so a payload
/// built at append time and the same payload rebuilt during verification produce
/// identical bytes.
pub fn canonical_json(fields: Vec<(&str, Value)>) -> String {
    let mut map: BTreeMap<String, Value> = BTreeMap::new();
    for (key, value) in fields {
        map.insert(key.to_string(), value);
    }
    serde_json::to_string(&map).expect("audit payload is always serializable")
}

/// Optional text field: absent and null are the same thing in the chain.
pub fn text(value: Option<&str>) -> Value {
    match value {
        Some(text) => Value::String(text.to_string()),
        None => Value::Null,
    }
}

/// Optional integer field.
pub fn integer(value: Option<i64>) -> Value {
    match value {
        Some(number) => Value::Number(number.into()),
        None => Value::Null,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_sorted_regardless_of_input_order() {
        let left = canonical_json(vec![
            ("b", Value::from(2)),
            ("a", Value::from("x")),
            ("c", Value::Null),
        ]);
        let right = canonical_json(vec![
            ("a", Value::from("x")),
            ("c", Value::Null),
            ("b", Value::from(2)),
        ]);
        assert_eq!(left, right);
        assert_eq!(left, r#"{"a":"x","b":2,"c":null}"#);
    }

    #[test]
    fn there_is_no_extra_whitespace_and_non_ascii_stays_utf8() {
        let json = canonical_json(vec![("command", Value::from("echo 中文"))]);
        assert_eq!(json, r#"{"command":"echo 中文"}"#);
    }

    #[test]
    fn integers_stay_integers() {
        let json = canonical_json(vec![("exit", integer(Some(-1))), ("ms", integer(None))]);
        assert_eq!(json, r#"{"exit":-1,"ms":null}"#);
    }

    #[test]
    fn quotes_are_escaped_the_json_way() {
        let json = canonical_json(vec![("command", text(Some("echo \"hi\"")))]);
        assert_eq!(json, r#"{"command":"echo \"hi\""}"#);
    }
}
