//! Three ways to search the web.
//!
//! | | Who has the Bing resource | Settings | Models |
//! | --- | --- | --- | --- |
//! | [`WebSearch`] | Microsoft | place, size | of Azure `OpenAI` |
//! | [`BingGrounding`] | you | also count, freshness, market | all |
//! | [`BingCustomSearch`] | you | the same, only for the sites that you chose | all |
//!
//! In each case the search leaves the compliance boundary of Azure.

use agent_framework_core::Tool;
use agent_framework_core::types::JsonMap;

use super::{Fields, UserLocation};

/// Searches the web without any setup. Start with this one.
#[derive(Debug, Clone, Default)]
pub struct WebSearch {
    /// Where the person is.
    pub user_location: Option<UserLocation>,
    /// How much of the pages the model reads: `low`, `medium` or `high`.
    pub search_context_size: Option<String>,
    /// Only results of these sites. An empty list allows all.
    pub allowed_domains: Vec<String>,
    /// A custom search of Bing with its connection.
    pub custom_search_configuration: Option<JsonMap>,
    /// More settings.
    pub more: JsonMap,
}

impl From<WebSearch> for Tool {
    fn from(tool: WebSearch) -> Self {
        let location = tool.user_location.map(|place| {
            Fields::new(JsonMap::new())
                .with("type", "approximate")
                .text("city", place.city)
                .text("country", place.country)
                .text("region", place.region)
                .text("timezone", place.timezone)
                .0
        });
        let domains = tool.allowed_domains;
        let filters = (!domains.is_empty()).then(|| {
            Fields::new(JsonMap::new())
                .with("allowed_domains", domains)
                .0
        });
        let custom = tool.custom_search_configuration;
        Fields::new(tool.more)
            .maybe("user_location", location)
            .text("search_context_size", tool.search_context_size)
            .maybe("filters", filters)
            .maybe(
                "custom_search_configuration",
                custom.filter(|it| !it.is_empty()),
            )
            .tool("web_search")
    }
}

/// How Bing searches.
#[derive(Debug, Clone, Default)]
pub struct BingSettings {
    /// The market, for example `de-CH`.
    pub market: Option<String>,
    /// The language of the texts of Bing.
    pub set_lang: Option<String>,
    /// How many results.
    pub count: Option<u32>,
    /// How old a result can be, for example `Day` or `2026-01-01..2026-02-01`.
    pub freshness: Option<String>,
    /// More settings.
    pub more: JsonMap,
}

impl BingSettings {
    fn fields(self, connection: String) -> Fields {
        Fields::new(self.more)
            .with("project_connection_id", connection)
            .maybe("market", self.market)
            .maybe("set_lang", self.set_lang)
            .maybe("count", self.count)
            .maybe("freshness", self.freshness)
    }
}

fn search(kind: &str, configuration: Fields) -> Tool {
    let configurations = vec![configuration.0];
    Fields::new(JsonMap::new())
        .with("search_configurations", configurations)
        .nested(kind)
}

/// Searches the web with your own resource "Grounding with Bing Search".
#[derive(Debug, Clone, Default)]
pub struct BingGrounding {
    /// The connection of the project to the resource.
    pub connection_id: String,
    /// How Bing searches.
    pub settings: BingSettings,
}

impl From<BingGrounding> for Tool {
    fn from(tool: BingGrounding) -> Self {
        search("bing_grounding", tool.settings.fields(tool.connection_id))
    }
}

/// Searches only the sites of a list in Bing Custom Search. The tool is a preview.
#[derive(Debug, Clone, Default)]
pub struct BingCustomSearch {
    /// The connection of the project to the resource.
    pub connection_id: String,
    /// The name of the list in the resource.
    pub instance_name: String,
    /// How Bing searches.
    pub settings: BingSettings,
}

impl From<BingCustomSearch> for Tool {
    fn from(tool: BingCustomSearch) -> Self {
        let settings = tool.settings.fields(tool.connection_id);
        let settings = settings.with("instance_name", tool.instance_name);
        search("bing_custom_search_preview", settings)
    }
}
