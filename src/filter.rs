//! Stable laboratory category identifiers; legacy events default to Other.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Category {
    Transport,
    Property,
    Electronics,
    Home,
    Clothing,
    Sport,
    Services,
    Free,
    #[default]
    Other,
}
impl Category {
    pub const ALL: [Self; 9] = [
        Self::Transport,
        Self::Property,
        Self::Electronics,
        Self::Home,
        Self::Clothing,
        Self::Sport,
        Self::Services,
        Self::Free,
        Self::Other,
    ];
    pub fn code(self) -> &'static str {
        match self {
            Self::Transport => "transport",
            Self::Property => "property",
            Self::Electronics => "electronics",
            Self::Home => "home",
            Self::Clothing => "clothing",
            Self::Sport => "sport",
            Self::Services => "services",
            Self::Free => "free",
            Self::Other => "other",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Transport => "Транспорт",
            Self::Property => "Недвижимость",
            Self::Electronics => "Электроника",
            Self::Home => "Дом и сад",
            Self::Clothing => "Одежда",
            Self::Sport => "Спорт и отдых",
            Self::Services => "Услуги",
            Self::Free => "Отдам даром",
            Self::Other => "Прочее",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.code() == s)
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SortOrder {
    #[default]
    Relevance,
    Newest,
    PriceAsc,
    PriceDesc,
}
#[derive(Clone, Debug, Default)]
pub struct CatalogFilter {
    pub query: String,
    pub city: String,
    pub category: Option<Category>,
    pub currency: Option<String>,
    pub min_price: Option<u64>,
    pub max_price: Option<u64>,
    pub sort: SortOrder,
}
