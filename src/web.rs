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
fn page(title: &str, query: &str, content: &str) -> String {
    format!(
        r#"<!doctype html><html lang="ru"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1"><title>{} · PeopleMarket</title><link rel="stylesheet" href="/style.css"></head><body><header><div class="top"><a href="/" class="brand">People<span>Market</span></a><span class="pill">Открытая торговая сеть</span></div></header><main><div class="notice">Локальная демонстрация · Только тестовые объявления · Продажи недоступны</div><form action="/" method="get" class="search"><label class="sr" for="q">Поиск объявлений</label><input id="q" name="q" value="{}" placeholder="Что вы ищете?" maxlength="256"><button>Найти</button></form>{}</main><footer>PeopleMarket · Бесплатные объявления, прозрачный поиск. Подпись подтверждает автора события, но не личность продавца.</footer></body></html>"#,
        escape(title),
        escape(query),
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
        }
    }
    pub fn with_seller_nav(mut self) -> Self {
        self.seller_nav = true;
        self
    }
    fn page(&self, title: &str, query: &str, content: &str) -> String {
        let html = page(title, query, content);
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
            "/" => {
                let q = if query.is_empty() {
                    String::new()
                } else if let Some(q) = query
                    .strip_prefix("q=")
                    .filter(|s| !s.contains('&'))
                    .and_then(query_decode)
                {
                    q
                } else {
                    return WebResponse::error(400, "Некорректный поиск");
                };
                self.catalog(&q)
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
    fn catalog(&self, q: &str) -> WebResponse {
        let result = if q.trim().is_empty() {
            self.db.active_list(60)
        } else {
            self.db.search(q, 60)
        };
        let events = match result {
            Ok(v) => v,
            Err(StoreError::InvalidSearch) => return WebResponse::error(400, "Некорректный поиск"),
            Err(_) => return WebResponse::error(500, "Каталог недоступен"),
        };
        let mut html = String::new();
        if q.trim().is_empty() {
            html.push_str("<section class=\"hero\"><div><p class=\"eyebrow\">НАРОДНЫЙ РЫНОК</p><h1>Покупайте и продавайте свободно.</h1><p>Открытый протокол. Никакого платного продвижения.</p></div></section>");
        }
        let _=write!(html,"<div class=\"results\"><h2>{}</h2><span>Показано: {}</span></div><section class=\"grid\">",if q.trim().is_empty(){"Свежие объявления"}else{"Результаты поиска"},events.len());
        for e in events {
            let id = e.id.to_hex();
            let title = escape(tag(&e, "title", 1));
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
            let _=write!(html,"<article class=\"card\"><a href=\"/listing/{id}\">{visual}<div class=\"info\"><strong class=\"price\">{} {}</strong><h3>{title}</h3><p>{}</p><small>Подписанное объявление</small></div></a></article>",escape(tag(&e,"price",1)),escape(tag(&e,"price",2)),escape(tag(&e,"location",1)));
        }
        html.push_str("</section>");
        if !html.contains("<article") {
            html.push_str("<p class=\"empty\">Ничего не найдено. Попробуйте другое слово. <a href=\"/\">Все объявления</a></p>");
        }
        WebResponse::html(self.page("Каталог", q, &html))
    }
    fn detail(&self, id: &str) -> WebResponse {
        let e = match self.db.active_by_id(id) {
            Ok(Some(e)) => e,
            Ok(None) => return WebResponse::error(404, "Объявление недоступно"),
            Err(_) => return WebResponse::error(500, "Каталог недоступен"),
        };
        let title = escape(tag(&e, "title", 1));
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
        let html=format!("<a class=\"back\" href=\"/\">← Все объявления</a><section class=\"detail\"><div class=\"gallery\">{photos}</div><div><h1>{title}</h1><strong class=\"price\">{} {}</strong><p>{}</p><p class=\"description\">{}</p><p class=\"trust\">Криптографическая подпись проверена. Личность и товар не проверены.</p></div></section>",escape(tag(&e,"price",1)),escape(tag(&e,"price",2)),escape(tag(&e,"location",1)),escape(&e.content));
        WebResponse::html(self.page("Объявление", "", &html))
    }
    fn photo(&self, id: &str, hash: &str) -> WebResponse {
        let Ok(blob) = BlobId::parse(hash) else {
            return WebResponse::error(404, "Фото недоступно");
        };
        let Ok(Some(e)) = self.db.active_by_id(id) else {
            return WebResponse::error(404, "Фото недоступно");
        };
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
