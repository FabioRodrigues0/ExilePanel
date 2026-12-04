pub mod character;
pub mod character_link;
pub mod ggg_limit;
pub mod jewel_edit;
pub mod pob_import;
pub mod pricing;
pub mod stash;
pub mod stashsage;
pub mod upgrades;
pub mod valuation;
pub mod wealth;

pub const API_BASE: &str = "https://api.pathofexile.com";
pub const OAUTH_USER_AGENT: &str = "OAuth exilepanel/1.0.0 (contact: fabio.rod@outlook.pt)";

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct AccountProfile {
    pub name: String,
    #[serde(default)]
    pub realm: Option<String>,
}

#[derive(serde::Serialize)]
pub struct PricedStashTabResult {
    pub tab: stash::StashTab,
    pub primary_currency: String,
}
