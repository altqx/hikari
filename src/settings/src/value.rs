use serde_json::Value as JsonValue;

/// The type a setting is stored as.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SettingType {
    Bool,
    Int,
    String,
    StringList,
}

/// One setting's value.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum SettingValue {
    Bool(bool),
    Int(i64),
    Text(String),
    List(Vec<String>),
}

impl SettingValue {
    pub fn to_json(&self) -> JsonValue {
        match self {
            Self::Bool(b) => JsonValue::Bool(*b),
            Self::Int(i) => JsonValue::from(*i),
            Self::Text(s) => JsonValue::String(s.clone()),
            Self::List(list) => {
                JsonValue::Array(list.iter().cloned().map(JsonValue::String).collect())
            }
        }
    }

    pub fn from_json(ty: SettingType, json: &JsonValue) -> Option<Self> {
        match ty {
            SettingType::Bool => json.as_bool().map(Self::Bool),
            SettingType::Int => json.as_i64().map(Self::Int),
            SettingType::String => json.as_str().map(|s| Self::Text(s.to_owned())),
            SettingType::StringList => json
                .as_array()?
                .iter()
                .map(|v| v.as_str().map(str::to_owned))
                .collect::<Option<Vec<_>>>()
                .map(Self::List),
        }
    }
}

impl From<bool> for SettingValue {
    fn from(value: bool) -> Self {
        Self::Bool(value)
    }
}

impl From<i64> for SettingValue {
    fn from(value: i64) -> Self {
        Self::Int(value)
    }
}

impl From<&str> for SettingValue {
    fn from(value: &str) -> Self {
        Self::Text(value.to_owned())
    }
}

impl From<String> for SettingValue {
    fn from(value: String) -> Self {
        Self::Text(value)
    }
}

impl From<Vec<String>> for SettingValue {
    fn from(value: Vec<String>) -> Self {
        Self::List(value)
    }
}
