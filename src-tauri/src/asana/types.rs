use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AsanaUser {
    pub gid: String,
    pub name: String,
    #[serde(default)]
    pub email: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AsanaWorkspace {
    pub gid: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AsanaTask {
    pub gid: String,
    pub name: String,
    #[serde(default)]
    pub permalink_url: Option<String>,
    #[serde(default)]
    pub completed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AsanaRef {
    pub gid: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AsanaEnumOption {
    pub gid: String,
    pub name: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

fn default_true() -> bool {
    true
}

/// `resource_subtype` is the current name of a field's kind, `type` the
/// legacy one; some fields still answer only on the legacy key.
#[derive(Debug, Clone, Deserialize)]
pub struct AsanaCustomField {
    pub gid: String,
    pub name: String,
    #[serde(rename = "type", default)]
    pub legacy_type: Option<String>,
    #[serde(default)]
    pub resource_subtype: Option<String>,
    #[serde(default)]
    pub enum_options: Option<Vec<AsanaEnumOption>>,
}

impl AsanaCustomField {
    pub fn is_enum(&self) -> bool {
        self.resource_subtype.as_deref().or(self.legacy_type.as_deref()) == Some("enum")
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct AsanaCustomFieldSetting {
    pub custom_field: AsanaCustomField,
}

pub const TASK_FIELDS: &str = "name,permalink_url,completed";
