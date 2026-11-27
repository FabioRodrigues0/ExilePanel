pub mod focus;
pub mod parser;
pub mod stats_db;
pub mod trade;

#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct ActiveBuild {
    pub character: String,
    pub weapon_set: i64,
    pub skill_group: Option<i64>,
    pub skill_name: Option<String>,
    pub skill_part: Option<String>,
}
