pub use hikari_plugin_protocol::schema::{
    SchemaFailure, check_schema, validate_schema as validate,
};
use serde_json::Value;

use crate::ordered_json::OrderedJson;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JsonParseError {
    pub message: String,
}

/// Parses strict JSON matching the API v1 contract (RFC 8259, no duplicate keys, depth cap).
pub fn parse_strict_json(text: &str) -> Result<Value, JsonParseError> {
    OrderedJson::parse(text).map_err(|message| JsonParseError { message })?;
    serde_json::from_str(text).map_err(|err| JsonParseError {
        message: err.to_string(),
    })
}

#[cfg(test)]
mod tests {
    use serde_json::Map;

    use super::*;

    fn j(text: &str) -> Value {
        parse_strict_json(text).unwrap_or_else(|e| panic!("failed to parse {text}: {}", e.message))
    }

    fn defs() -> Map<String, Value> {
        j(r#"{"Id": {"type": "integer", "minimum": 1}}"#)
            .as_object()
            .unwrap()
            .clone()
    }

    fn failure_path(schema: &str, value: &str) -> String {
        validate(&j(schema), &j(value), &defs())
            .map(|f| f.path)
            .unwrap_or_else(|| "none".to_owned())
    }

    #[test]
    fn schema_types() {
        assert_eq!(failure_path(r#"{"type": "integer"}"#, "3"), "none");
        assert_eq!(failure_path(r#"{"type": "integer"}"#, "3.0"), "");
        assert_eq!(failure_path(r#"{"type": "number"}"#, "3"), "none");
        assert_eq!(
            failure_path(r#"{"type": ["string", "null"]}"#, "null"),
            "none"
        );
        assert_eq!(failure_path(r#"{"type": ["string", "null"]}"#, "1"), "");
    }

    #[test]
    fn schema_objects_required_and_additional() {
        let schema = concat!(
            r#"{"type": "object", "properties": {"a": {"type": "string"}, "b/c": {"type": "boolean"}},"#,
            r#" "required": ["a"], "additionalProperties": false}"#,
        );
        assert_eq!(failure_path(schema, r#"{"a": "x"}"#), "none");
        assert_eq!(failure_path(schema, r#"{}"#), "");
        assert_eq!(failure_path(schema, r#"{"a": 1}"#), "/a");
        assert_eq!(failure_path(schema, r#"{"a": "x", "b/c": 1}"#), "/b~1c");
        assert_eq!(failure_path(schema, r#"{"a": "x", "z": 1}"#), "/z");
        assert_eq!(
            failure_path(
                r#"{"additionalProperties": {"type": "integer"}}"#,
                r#"{"k": "v"}"#
            ),
            "/k"
        );
    }

    #[test]
    fn schema_pattern_properties() {
        let schema = concat!(
            r#"{"type": "object", "patternProperties": {"^[1-9][0-9]*$": {"type": "string"}},"#,
            r#" "additionalProperties": false}"#,
        );
        assert_eq!(
            failure_path(schema, r#"{"1": "0.2.0", "12": "1.0.0"}"#),
            "none"
        );
        assert_eq!(failure_path(schema, r#"{"1": 2}"#), "/1");
        assert_eq!(failure_path(schema, r#"{"01": "x"}"#), "/01");
        assert_eq!(check_schema(&j(schema), &defs()), None);
        assert!(check_schema(&j(r#"{"patternProperties": {"(": {}}}"#), &defs()).is_some());
        assert!(check_schema(&j(r#"{"patternProperties": []}"#), &defs()).is_some());
    }

    #[test]
    fn schema_arrays_and_bounds() {
        let schema =
            r##"{"type": "array", "items": {"$ref": "#/$defs/Id"}, "minItems": 1, "maxItems": 2}"##;
        assert_eq!(failure_path(schema, "[1, 2]"), "none");
        assert_eq!(failure_path(schema, "[]"), "");
        assert_eq!(failure_path(schema, "[1, 2, 3]"), "");
        assert_eq!(failure_path(schema, "[1, 0]"), "/1");
        assert_eq!(failure_path(schema, "[9223372036854775808, -5]"), "/1");
        assert_eq!(failure_path(r#"{"maximum": 5}"#, "6"), "");
        assert_eq!(failure_path(r#"{"minLength": 2}"#, "\"\u{3042}\""), "");
        assert_eq!(failure_path(r#"{"maxLength": 1}"#, "\"\u{3042}\""), "none");
    }

    #[test]
    fn schema_pattern_searches_unanchored() {
        assert_eq!(failure_path(r#"{"pattern": "b+"}"#, "\"abbc\""), "none");
        assert_eq!(failure_path(r#"{"pattern": "^b+$"}"#, "\"abbc\""), "");
        assert_eq!(failure_path(r#"{"pattern": "^[a-z]+$"}"#, "3"), "none");
    }

    #[test]
    fn schema_patterns_are_ecmascript() {
        assert_eq!(failure_path(r#"{"pattern": "^\\u0041$"}"#, "\"A\""), "none");
        assert_eq!(
            failure_path(r#"{"pattern": "^\\u{3042}$"}"#, "\"\u{3042}\""),
            "none"
        );
        assert_eq!(failure_path(r#"{"pattern": "^\\x{2}$"}"#, "\"xx\""), "none");
        assert_eq!(
            failure_path(r#"{"pattern": "^\\x{2}$"}"#, "\"\\u0002\""),
            ""
        );
        assert_eq!(failure_path(r#"{"pattern": "^a$"}"#, "\"a\\n\""), "");
        assert_eq!(failure_path(r#"{"pattern": "^[^]$"}"#, "\"\\n\""), "none");
        assert_eq!(
            failure_path(r#"{"pattern": "^.$"}"#, "\"\u{3042}\""),
            "none"
        );
        assert_eq!(failure_path(r#"{"pattern": "^\\w$"}"#, "\"\u{00e9}\""), "");
        assert!(check_schema(&j(r#"{"pattern": "^\\u0041$"}"#), &defs()).is_none());
    }

    #[test]
    fn schema_enum_const_and_combinators() {
        assert_eq!(failure_path(r#"{"enum": ["a", 1]}"#, "1"), "none");
        assert_eq!(failure_path(r#"{"enum": ["a", 1]}"#, "\"b\""), "");
        assert_eq!(
            failure_path(r#"{"const": {"x": 1}}"#, r#"{"x": 1}"#),
            "none"
        );
        assert_eq!(
            failure_path(
                r#"{"anyOf": [{"type": "string"}, {"type": "null"}]}"#,
                "null"
            ),
            "none"
        );
        assert_eq!(
            failure_path(r#"{"anyOf": [{"type": "string"}, {"type": "null"}]}"#, "1"),
            ""
        );
        assert_eq!(
            failure_path(
                r#"{"oneOf": [{"type": "integer"}, {"type": "number"}]}"#,
                "1"
            ),
            ""
        );
        assert_eq!(
            failure_path(
                r#"{"oneOf": [{"type": "integer"}, {"type": "number"}]}"#,
                "1.5"
            ),
            "none"
        );
        assert_eq!(failure_path("false", "1"), "");
        assert_eq!(failure_path("true", "1"), "none");
    }

    #[test]
    fn schema_check_finds_unsupported_or_broken() {
        assert!(
            check_schema(
                &j(concat!(
                    r##"{"type": "object", "properties": {"a": {"$ref": "#/$defs/Id"}},"##,
                    r##" "required": ["a"], "additionalProperties": false, "description": "d"}"##,
                )),
                &defs()
            )
            .is_none()
        );
        assert_eq!(
            check_schema(
                &j(r#"{"properties": {"a": {"uniqueItems": true}}}"#),
                &defs()
            )
            .as_deref(),
            Some("/properties/a/uniqueItems: unsupported keyword")
        );
        assert_eq!(
            check_schema(&j(r#"{"pattern": "("}"#), &defs()).as_deref(),
            Some("/pattern: not a regular expression")
        );
        assert!(check_schema(&j(r##"{"$ref": "#/$defs/Nope"}"##), &defs()).is_some());
        assert!(check_schema(&j(r#"{"type": "text"}"#), &defs()).is_some());
        assert!(check_schema(&j(r#"{"minItems": -1}"#), &defs()).is_some());
        assert!(check_schema(&j(r#"{"required": [1]}"#), &defs()).is_some());
        assert!(check_schema(&j(r#"{"anyOf": []}"#), &defs()).is_some());
        assert!(check_schema(&j("3"), &defs()).is_some());
    }
}
