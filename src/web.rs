//! Read-only, loopback demonstration catalog. No public uploads, accounts or sales.
use crate::{
    validate_received_json, BlobId, MirroredMedia, PersistentCatalog, PhotoRef, PreparedPhoto,
    StoreError,
};
use nostr::prelude::*;
use std::collections::HashSet;
use std::fmt::Write as _;

#[derive(Default)]
pub struct ApprovedPhotos {
    pairs: HashSet<(BlobId, BlobId)>,
}
impl ApprovedPhotos {
    /// Explicit local approval of an already normalized photo. Not a moderation system.
    pub fn approve(&mut self, p: &PreparedPhoto) {
        self.pairs
            .insert((p.manifest().main.clone(), p.manifest().thumbnail.clone()));
    }
    /// Load a previously recorded local approval. Reads still verify blob hashes.
    pub fn restore_approval(&mut self, p: PhotoRef) {
        self.pairs.insert((p.main, p.thumbnail));
    }
    fn contains(&self, p: &PhotoRef) -> bool {
        self.pairs.contains(&(p.main.clone(), p.thumbnail.clone()))
    }
}
pub struct WebResponse {
    pub status: u16,
    pub content_type: &'static str,
    pub body: Vec<u8>,
}
impl WebResponse {
    fn new(status: u16, content_type: &'static str, body: impl Into<Vec<u8>>) -> Self {
        Self {
            status,
            content_type,
            body: body.into(),
        }
    }
    fn error(status: u16, message: &str) -> Self {
        Self::new(
            status,
            "text/plain; charset=utf-8",
            message.as_bytes().to_vec(),
        )
    }
    fn html(s: String) -> Self {
        Self::new(200, "text/html; charset=utf-8", s.into_bytes())
    }
}
pub struct CatalogWeb<'a> {
    db: &'a PersistentCatalog,
    media: &'a MirroredMedia,
    approved: &'a ApprovedPhotos,
    seller_nav: bool,
    replication: bool,
    favorites: bool,
    hidden: HashSet<(String, String)>,
}
fn escape(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(c),
        }
    }
    out
}
fn query_decode(s: &str) -> Option<String> {
    let mut v = Vec::new();
    let mut iter = s.bytes();
    while let Some(c) = iter.next() {
        match c {
            b'+' => v.push(b' '),
            b'%' => {
                let a = (iter.next()? as char).to_digit(16)?;
                let b = (iter.next()? as char).to_digit(16)?;
                v.push((a * 16 + b) as u8);
            }
            _ => v.push(c),
        }
    }
    let s = String::from_utf8(v).ok()?;
    if s.len() > 256 || s.chars().any(char::is_control) {
        return None;
    }
    Some(s)
}
fn tag<'a>(e: &'a Event, name: &str, index: usize) -> &'a str {
    e.tags
        .iter()
        .find(|t| t.as_slice().first().is_some_and(|s| s == name))
        .and_then(|t| t.as_slice().get(index))
        .map(String::as_str)
        .unwrap_or("")
}
fn filter_form(f: &crate::CatalogFilter) -> String {
    use crate::{Category, SortOrder};
    let mut cats = String::from("<option value=\"\">Все категории</option>");
    for cat in Category::ALL {
        let _ = write!(
            cats,
            "<option value=\"{}\"{}>{}</option>",
            cat.code(),
            if f.category == Some(cat) {
                " selected"
            } else {
                ""
            },
            cat.label()
        );
    }
    let mut sorts = String::new();
    for (code, label, sort) in [
        ("relevance", "По релевантности", SortOrder::Relevance),
        ("newest", "Сначала новые", SortOrder::Newest),
        ("price-asc", "Сначала дешевле", SortOrder::PriceAsc),
        ("price-desc", "Сначала дороже", SortOrder::PriceDesc),
    ] {
        let _ = write!(
            sorts,
            "<option value=\"{code}\"{}>{label}</option>",
            if f.sort == sort { " selected" } else { "" }
        );
    }
    let num = |n: Option<u64>| n.map(|v| v.to_string()).unwrap_or_default();
    format!(
        r#"<form action="/" method="get" class="catalog-filter"><div class="search"><label class="sr" for="q">Поиск объявлений</label><input id="q" name="q" value="{}" placeholder="Что вы ищете?" maxlength="256"><button>Найти</button></div><div class="filters"><label>Категория<select name="cat">{cats}</select></label><label>Город<input name="city" value="{}" maxlength="120" placeholder="Любой город"></label><label>Валюта<input name="currency" value="{}" maxlength="3" pattern="[A-Z]{{3}}" placeholder="RUB"></label><label>Цена от<input type="number" min="0" max="999999999999" name="min" value="{}"></label><label>Цена до<input type="number" min="0" max="999999999999" name="max" value="{}"></label><label>Сортировка<select name="sort">{sorts}</select></label></div><p class="filter-hint">Для сортировки и фильтра по цене укажите валюту. <a href="/">Сбросить фильтры</a></p></form>"#,
        escape(&f.query),
        escape(&f.city),
        escape(f.currency.as_deref().unwrap_or("")),
        num(f.min_price),
        num(f.max_price)
    )
}
fn parse_filter(query: &str) -> Option<crate::CatalogFilter> {
    use crate::{CatalogFilter, Category, SortOrder};
    let mut f = CatalogFilter::default();
    let mut seen = HashSet::new();
    if query.is_empty() {
        return Some(f);
    }
    for part in query.split('&') {
        let (key, value) = part.split_once('=')?;
        if !seen.insert(key) {
            return None;
        }
        let v = query_decode(value)?;
        let number = |s: &str| -> Option<Option<u64>> {
            if s.is_empty() {
                Some(None)
            } else if s.len() <= 12 && s.bytes().all(|b| b.is_ascii_digit()) {
                Some(Some(s.parse().ok()?))
            } else {
                None
            }
        };
        match key {
            "q" => f.query = v,
            "city" => f.city = v,
            "cat" => {
                f.category = if v.is_empty() {
                    None
                } else {
                    Some(Category::parse(&v)?)
                }
            }
            "currency" => f.currency = if v.is_empty() { None } else { Some(v) },
            "min" => f.min_price = number(&v)?,
            "max" => f.max_price = number(&v)?,
            "sort" => {
                f.sort = match v.as_str() {
                    "relevance" | "" => SortOrder::Relevance,
                    "newest" => SortOrder::Newest,
                    "price-asc" => SortOrder::PriceAsc,
                    "price-desc" => SortOrder::PriceDesc,
                    _ => return None,
                }
            }
            _ => return None,
        }
    }
    Some(f)
}
fn page(title: &str, filters: &crate::CatalogFilter, content: &str) -> String {
    format!(
        r#"<!doctype html><html lang="ru"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1"><title>{} · PeopleMarket</title><link rel="stylesheet" href="/style.css"></head><body><header><div class="top"><a href="/" class="brand">People<span>Market</span></a><span class="pill">Открытая торговая сеть</span></div></header><main><div class="notice">Локальная демонстрация · Только тестовые объявления · Продажи недоступны</div>{}{}</main><footer>PeopleMarket · Бесплатные объявления, прозрачный поиск. Подпись подтверждает автора события, но не личность продавца.</footer></body></html>"#,
        escape(title),
        filter_form(filters),
        content
    )
}
const CSS: &str = include_str!("catalog.css");
impl<'a> CatalogWeb<'a> {
    pub fn new(
        db: &'a PersistentCatalog,
        media: &'a MirroredMedia,
        approved: &'a ApprovedPhotos,
    ) -> Self {
        Self {
            db,
            media,
            approved,
            seller_nav: false,
            replication: false,
            favorites: false,
            hidden: HashSet::new(),
        }
    }
    pub fn with_replication(mut self, enabled: bool) -> Self {
        self.replication = enabled;
        self
    }
    /// Operator-trusted, bounded snapshot of the visible catalog. No account or chat metadata.
    fn snapshot(&self) -> WebResponse {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        let events = match self.db.public_snapshot() {
            Ok(v) => v,
            Err(_) => return WebResponse::error(503, "Snapshot unavailable"),
        };
        let mut listings = Vec::new();
        for e in events.into_iter().filter(|e| self.visible(e)) {
            let photos: Vec<_> = self
                .refs(&e)
                .into_iter()
                .map(|p| [p.main.as_str().to_owned(), p.thumbnail.as_str().to_owned()])
                .collect();
            listings.push(serde_json::json!({"event":e.as_json(),"photos":photos}));
        }
        let bytes = match serde_json::to_vec(
            &serde_json::json!({"version":1,"created_at":now,"listings":listings}),
        ) {
            Ok(b) if b.len() <= 16 * 1024 * 1024 => b,
            _ => return WebResponse::error(503, "Snapshot exceeds limit"),
        };
        WebResponse::new(200, "application/json", bytes)
    }
    pub fn with_seller_nav(mut self) -> Self {
        self.seller_nav = true;
        self
    }
    pub fn with_favorites(mut self, enabled: bool) -> Self {
        self.favorites = enabled;
        self
    }
    pub fn with_hidden(mut self, hidden: HashSet<(String, String)>) -> Self {
        self.hidden = hidden;
        self
    }
    fn visible(&self, e: &Event) -> bool {
        !self
            .hidden
            .contains(&(e.pubkey.to_hex(), tag(e, "d", 1).to_owned()))
    }
    fn page(&self, title: &str, filters: &crate::CatalogFilter, content: &str) -> String {
        let html = page(title, filters, content);
        if self.seller_nav {
            html.replace("<span class=\"pill\">", "<a class=\"seller-nav\" href=\"/seller\">Кабинет продавца</a><span class=\"pill\">")
        } else {
            html
        }
    }
    pub fn get(&self, target: &str) -> WebResponse {
        if target.len() > 2048
            || !target.starts_with('/')
            || target.contains('#')
            || target.chars().any(char::is_control)
        {
            return WebResponse::error(400, "Некорректный запрос");
        }
        let (path, query) = target.split_once('?').unwrap_or((target, ""));
        match path {
            "/style.css" if query.is_empty() => {
                WebResponse::new(200, "text/css; charset=utf-8", CSS.as_bytes().to_vec())
            }
            "/replication/v1/catalog" if query.is_empty() && self.replication => self.snapshot(),
            "/" => {
                let Some(f) = parse_filter(query) else {
                    return WebResponse::error(400, "Некорректный фильтр");
                };
                self.catalog(&f)
            }
            _ if query.is_empty() && path.starts_with("/listing/") => self.detail(&path[9..]),
            _ if query.is_empty() && path.starts_with("/media/") => {
                let Some((id, hash)) = path[7..].split_once('/') else {
                    return WebResponse::error(404, "Не найдено");
                };
                self.photo(id, hash)
            }
            _ => WebResponse::error(404, "Не найдено"),
        }
    }
    fn refs(&self, e: &Event) -> Vec<PhotoRef> {
        validate_received_json(&e.as_json(), e.created_at.as_secs())
            .map(|v| {
                v.photos()
                    .iter()
                    .filter(|p| self.approved.contains(p))
                    .cloned()
                    .collect()
            })
            .unwrap_or_default()
    }
    fn catalog(&self, f: &crate::CatalogFilter) -> WebResponse {
        let q = &f.query;
        let result = self.db.filtered_visible(f, 60, &self.hidden);
        let events = match result {
            Ok(v) => v,
            Err(StoreError::InvalidSearch) => return WebResponse::error(400, "Некорректный поиск"),
            Err(_) => return WebResponse::error(500, "Каталог недоступен"),
        };
        let events: Vec<_> = events.into_iter().filter(|e| self.visible(e)).collect();
        let mut html = String::new();
        if q.trim().is_empty() {
            html.push_str("<section class=\"hero\"><div><p class=\"eyebrow\">НАРОДНЫЙ РЫНОК</p><h1>Покупайте и продавайте свободно.</h1><p>Открытый протокол. Никакого платного продвижения.</p></div></section>");
        }
        let _=write!(html,"<div class=\"results\"><h2>{}</h2><span>Показано: {}</span></div><section class=\"grid\">",if q.trim().is_empty(){"Свежие объявления"}else{"Результаты поиска"},events.len());
        for e in events {
            let id = e.id.to_hex();
            let title = escape(tag(&e, "title", 1));
            let category = crate::Category::parse(tag(&e, "pm-category", 1))
                .unwrap_or_default()
                .label();
            let photo = self.refs(&e).into_iter().next();
            let visual = if let Some(p) = photo {
                format!(
                    "<img loading=\"lazy\" src=\"/media/{}/{}\" alt=\"Иллюстрация товара\">",
                    id,
                    p.thumbnail.as_str()
                )
            } else {
                "<div class=\"placeholder\">Нет фото</div>".into()
            };
            let _=write!(html,"<article class=\"card\"><a href=\"/listing/{id}\">{visual}<div class=\"info\"><strong class=\"price\">{} {}</strong><h3>{title}</h3><p>{}</p><small>{category} · Подписанное объявление</small></div></a></article>",escape(tag(&e,"price",1)),escape(tag(&e,"price",2)),escape(tag(&e,"location",1)));
        }
        html.push_str("</section>");
        if !html.contains("<article") {
            html.push_str("<p class=\"empty\">Ничего не найдено. Попробуйте другое слово. <a href=\"/\">Все объявления</a></p>");
        }
        WebResponse::html(self.page("Каталог", f, &html))
    }
    fn detail(&self, id: &str) -> WebResponse {
        let e = match self.db.active_by_id(id) {
            Ok(Some(e)) => e,
            Ok(None) => return WebResponse::error(404, "Объявление недоступно"),
            Err(_) => return WebResponse::error(500, "Каталог недоступен"),
        };
        if !self.visible(&e) {
            return WebResponse::error(404, "Объявление недоступно");
        }
        let title = escape(tag(&e, "title", 1));
        let category = crate::Category::parse(tag(&e, "pm-category", 1))
            .unwrap_or_default()
            .label();
        let mut photos = String::new();
        for p in self.refs(&e) {
            let _ = write!(
                photos,
                "<img src=\"/media/{}/{}\" alt=\"Иллюстрация товара\">",
                id,
                p.main.as_str()
            );
        }
        if photos.is_empty() {
            photos.push_str("<div class=\"placeholder\">Нет фото</div>");
        }
        let html=format!("<a class=\"back\" href=\"/\">← Все объявления</a><section class=\"detail\"><div class=\"gallery\">{photos}</div><div><h1>{title}</h1><strong class=\"price\">{} {}</strong><p>{}</p><p class=\"notice\">{category}</p><p class=\"description\">{}</p><p class=\"trust\">Криптографическая подпись проверена. Личность и товар не проверены.</p></div></section>",escape(tag(&e,"price",1)),escape(tag(&e,"price",2)),escape(tag(&e,"location",1)),escape(&e.content));
        let html = if self.favorites {
            format!("{html}<p><a class=\"seller-nav\" href=\"/seller/favorite/{id}\">В избранное</a> · <a class=\"seller-nav\" href=\"/seller/contact/{id}\">Написать продавцу</a> · <a class=\"seller-nav\" href=\"/seller/report/{id}\">Пожаловаться</a> · <a href=\"/seller/favorites\">Моё избранное</a></p>")
        } else {
            html
        };
        WebResponse::html(self.page("Объявление", &crate::CatalogFilter::default(), &html))
    }
    fn photo(&self, id: &str, hash: &str) -> WebResponse {
        let Ok(blob) = BlobId::parse(hash) else {
            return WebResponse::error(404, "Фото недоступно");
        };
        let Ok(Some(e)) = self.db.active_by_id(id) else {
            return WebResponse::error(404, "Фото недоступно");
        };
        if !self.visible(&e) {
            return WebResponse::error(404, "Фото недоступно");
        }
        if !self
            .refs(&e)
            .iter()
            .any(|p| p.main == blob || p.thumbnail == blob)
        {
            return WebResponse::error(404, "Фото недоступно");
        }
        match self.media.fetch(&blob) {
            Ok(bytes) => WebResponse::new(200, "image/jpeg", bytes),
            Err(_) => WebResponse::error(404, "Фото недоступно"),
        }
    }
}
