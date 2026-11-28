//! Single-process, loopback-only seller lab. Synthetic/test data only.
use base64::{engine::general_purpose::STANDARD, Engine};
use nostr::prelude::*;
use peoplemarket_core::{
    prepare_photo, ApprovedPhotos, CatalogWeb, Category, ListingDraft, MirroredMedia,
    PersistentCatalog, SellerDesk, SellerError, WebResponse,
};
use std::{
    collections::HashMap,
    error::Error,
    fmt::Write as _,
    io::Read,
    net::SocketAddr,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tiny_http::{Header, Method, Request, Response, Server, StatusCode};
type Result<T> = std::result::Result<T, Box<dyn Error + Send + Sync>>;
const MAX_FORM: usize = 18 * 1024 * 1024;
const MAX_PHOTO: usize = 1024 * 1024;
const MAX_ACCOUNTS: usize = 8;
const SCRIPT: &str = include_str!("seller.js");

#[path = "support/lab_meta.rs"]
mod lab_meta;
use lab_meta::LabMeta;

struct Session {
    desk: SellerDesk,
    csrf: String,
}
struct Lab {
    db: PersistentCatalog,
    media: MirroredMedia,
    approved: ApprovedPhotos,
    sessions: HashMap<String, Session>,
    accounts: usize,
    meta: Option<LabMeta>,
    login_attempts: usize,
    uploads: usize,
    mutations: usize,
}
struct Reply {
    web: WebResponse,
    cookie: Option<String>,
    location: Option<&'static str>,
}
impl Reply {
    fn web(web: WebResponse) -> Self {
        Self {
            web,
            cookie: None,
            location: None,
        }
    }
    fn text(status: u16, text: &str) -> Self {
        Self::web(WebResponse {
            status,
            content_type: "text/plain; charset=utf-8",
            body: text.as_bytes().to_vec(),
        })
    }
    fn html(s: String) -> Self {
        Self::web(WebResponse {
            status: 200,
            content_type: "text/html; charset=utf-8",
            body: s.into_bytes(),
        })
    }
    fn redirect(cookie: Option<String>) -> Self {
        Self {
            web: WebResponse {
                status: 303,
                content_type: "text/plain; charset=utf-8",
                body: Vec::new(),
            },
            cookie,
            location: Some("/seller"),
        }
    }
}
fn random() -> String {
    Keys::generate().public_key().to_hex()
}
fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}
fn tag<'a>(e: &'a Event, name: &str, index: usize) -> &'a str {
    e.tags
        .iter()
        .find(|t| t.as_slice().first().is_some_and(|s| s == name))
        .and_then(|t| t.as_slice().get(index))
        .map(String::as_str)
        .unwrap_or("")
}
fn page(content: &str) -> String {
    format!(
        r#"<!doctype html><html lang="ru"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><title>Кабинет продавца · PeopleMarket</title><link rel="stylesheet" href="/style.css"><script defer src="/seller.js"></script></head><body><header><div class="top"><a class="brand" href="/">People<span>Market</span></a><a href="/">Каталог</a></div></header><main><div class="notice">Лабораторный режим. Только вымышленные товары и тестовые фото. Не вводите личные данные. Сессии временные; сохраните выданный ключ для восстановления, если включено постоянное хранение.</div>{content}</main><footer>Без платного продвижения · Реальные сделки недоступны</footer></body></html>"#
    )
}
fn form(e: Option<&Event>, csrf: &str) -> String {
    let (action, title, city, price, currency, desc, heading) = match e {
        Some(e) => (
            format!("/seller/edit/{}", e.id.to_hex()),
            tag(e, "title", 1),
            tag(e, "location", 1),
            tag(e, "price", 1),
            tag(e, "price", 2),
            e.content.as_str(),
            "Редактировать объявление",
        ),
        None => (
            "/seller/create".into(),
            "",
            "",
            "",
            "RUB",
            "",
            "Новое объявление",
        ),
    };
    let category = e
        .and_then(|e| Category::parse(tag(e, "pm-category", 1)))
        .unwrap_or_default();
    let mut category_options = String::new();
    for c in Category::ALL {
        let _ = write!(
            category_options,
            "<option value=\"{}\"{}>{}</option>",
            c.code(),
            if category == c { " selected" } else { "" },
            c.label()
        );
    }
    format!(
        r#"<section class="seller-panel"><h2>{heading}</h2><form class="listing-form" action="{action}" method="post"><input type="hidden" name="csrf" value="{csrf}"><label>Название<input name="title" maxlength="120" required value="{}"></label><label>Категория<select name="category">{category_options}</select></label><label>Город<input name="city" maxlength="120" required value="{}"></label><div class="form-row"><label>Цена (целое число)<input name="price" type="number" min="0" max="999999999999" step="1" required value="{}"></label><label>Валюта<input name="currency" maxlength="3" pattern="[A-Z]{{3}}" required value="{}"></label></div><label>Описание<textarea name="description" rows="5" maxlength="4000">{}</textarea></label><label>Тестовые фото (до 8, по 1 МБ, всего 4 МБ)<input type="file" name="picture" multiple accept="image/jpeg,image/png,image/webp"></label><p class="notice">Без новых фото сохраняется прежняя галерея. Выбранные фото полностью заменяют прежнюю галерею.</p><button class="primary" type="submit">Сохранить</button><p role="status" aria-live="polite"></p></form></section>"#,
        esc(title),
        esc(city),
        esc(price),
        esc(currency),
        esc(desc)
    )
}
fn header<'a>(req: &'a Request, name: &'static str) -> Option<&'a str> {
    let mut matching = req.headers().iter().filter(|h| h.field.equiv(name));
    let first = matching.next()?;
    if matching.next().is_some() {
        return None;
    }
    Some(first.value.as_str())
}
fn allowed_post_origin(req: &Request, expected: &str) -> bool {
    let count = req
        .headers()
        .iter()
        .filter(|h| h.field.equiv("Origin"))
        .count();
    let site_count = req
        .headers()
        .iter()
        .filter(|h| h.field.equiv("Sec-Fetch-Site"))
        .count();
    if count > 1 || site_count > 1 {
        return false;
    }
    let site = header(req, "Sec-Fetch-Site");
    if site.is_some_and(|s| s != "same-origin") {
        return false;
    }
    match header(req, "Origin") {
        Some(origin) if origin == expected => true,
        None | Some("null") => site == Some("same-origin"),
        _ => false,
    }
}
fn session_id(req: &Request) -> Option<String> {
    let cookie = header(req, "Cookie")?;
    let mut ids = cookie
        .split(';')
        .filter_map(|s| s.trim().strip_prefix("pm_seller_v2="));
    let id = ids.next()?;
    if ids.next().is_some() || id.len() != 64 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    Some(id.into())
}
fn decode(s: &str) -> Option<String> {
    let mut v = Vec::with_capacity(s.len());
    let mut i = s.bytes();
    while let Some(c) = i.next() {
        match c {
            b'+' => v.push(b' '),
            b'%' => {
                let a = (i.next()? as char).to_digit(16)?;
                let b = (i.next()? as char).to_digit(16)?;
                v.push((a * 16 + b) as u8);
            }
            _ => v.push(c),
        }
    }
    let s = String::from_utf8(v).ok()?;
    if s.contains('\0') {
        return None;
    }
    Some(s)
}
fn fields(req: &mut Request) -> Option<HashMap<String, String>> {
    if header(req, "Content-Type")?.split(';').next()?.trim() != "application/x-www-form-urlencoded"
    {
        return None;
    }
    let length = header(req, "Content-Length")?.parse::<usize>().ok()?;
    if length > MAX_FORM || req.body_length() != Some(length) {
        return None;
    }
    let mut raw = Vec::new();
    req.as_reader()
        .take((MAX_FORM + 1) as u64)
        .read_to_end(&mut raw)
        .ok()?;
    if raw.len() != length {
        return None;
    }
    let raw = String::from_utf8(raw).ok()?;
    let mut map = HashMap::new();
    if raw.is_empty() {
        return Some(map);
    }
    for part in raw.split('&') {
        if map.len() >= 9 {
            return None;
        }
        let (k, v) = part.split_once('=')?;
        let k = decode(k)?;
        let v = decode(v)?;
        if !matches!(
            k.as_str(),
            "csrf"
                | "title"
                | "city"
                | "price"
                | "currency"
                | "description"
                | "photo"
                | "picture"
                | "recovery"
                | "category"
                | "message"
                | "reason"
                | "revision"
        ) || map.insert(k, v).is_some()
        {
            return None;
        }
    }
    Some(map)
}
fn draft(f: &HashMap<String, String>) -> Option<ListingDraft> {
    let price = f.get("price")?;
    if price.is_empty() || price.len() > 12 || !price.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let desc = f.get("description")?;
    if desc.len() > 4000 * 4 {
        return None;
    }
    Some(ListingDraft {
        id: String::new(),
        title: f.get("title")?.clone(),
        city: f.get("city")?.clone(),
        price: price.parse().ok()?,
        currency: f.get("currency")?.clone(),
        description: desc.replace("\r\n", "\n").replace('\r', "\n"),
    })
}
fn seller_error(e: SellerError) -> Reply {
    match e {
        SellerError::NotOwned => Reply::text(404, "Объявление недоступно или уже изменено."),
        SellerError::Conflict | SellerError::Clock => {
            Reply::text(409, "Конфликт версий. Обновите страницу.")
        }
        SellerError::Limit => Reply::text(429, "Достигнут лимит тестового аккаунта."),
        SellerError::Invalid => Reply::text(400, "Проверьте поля объявления."),
        SellerError::Store(_) => Reply::text(500, "Хранилище недоступно."),
    }
}
impl Lab {
    fn open_session(&mut self, desk: SellerDesk, recovery: Option<String>) -> Reply {
        let author = desk.author();
        self.sessions.retain(|_, s| s.desk.author() != author);
        if self.sessions.len() >= MAX_ACCOUNTS {
            return Reply::text(429, "Лимит активных тестовых сессий.");
        }
        let token = random();
        self.sessions.insert(
            token.clone(),
            Session {
                desk,
                csrf: random(),
            },
        );
        let cookie = format!("pm_seller_v2={token}; Path=/seller; HttpOnly; SameSite=Strict");
        if let Some(key) = recovery {
            let mut r = Reply::html(page(&format!(
                r#"<section class="seller-panel"><h1>Сохраните ключ восстановления</h1><p>Это единственный способ войти в свой кабинет после выхода или перезапуска. Ключ даёт полный доступ к объявлениям; никому его не сообщайте. Не используйте ключ от других сервисов.</p><p><code class="recovery-key">{}</code></p><p>Скопируйте ключ в безопасное хранилище. Сервер не сохраняет его на диске.</p><a class="seller-nav" href="/seller">Перейти в кабинет</a></section>"#,
                esc(&key)
            )));
            r.cookie = Some(cookie);
            r
        } else {
            Reply::redirect(Some(cookie))
        }
    }

    fn get(&self, req: &Request) -> Reply {
        let path = req.url();
        if path == "/seller.js" {
            return Reply::web(WebResponse {
                status: 200,
                content_type: "application/javascript; charset=utf-8",
                body: SCRIPT.as_bytes().to_vec(),
            });
        }
        if path != "/seller"
            && !path.starts_with("/seller/edit/")
            && path != "/seller/favorites"
            && !path.starts_with("/seller/favorite/")
            && path != "/seller/messages"
            && path != "/seller/reports"
            && !path.starts_with("/seller/report/")
            && !path.starts_with("/seller/contact/")
            && !path.starts_with("/seller/chat/")
        {
            let hidden = match &self.meta {
                Some(meta) => match meta.hidden() {
                    Ok(v) => v,
                    Err(_) => return Reply::text(500, "Модерация недоступна."),
                },
                None => Default::default(),
            };
            return Reply::web(
                CatalogWeb::new(&self.db, &self.media, &self.approved)
                    .with_seller_nav()
                    .with_replication(self.meta.is_some())
                    .with_favorites(self.meta.is_some())
                    .with_hidden(hidden)
                    .get(path),
            );
        }
        let session = session_id(req).and_then(|id| self.sessions.get(&id));
        let Some(s) = session else {
            if path != "/seller" {
                if path == "/seller/messages"
                    || path.starts_with("/seller/contact/")
                    || path.starts_with("/seller/chat/")
                {
                    return Reply::html(page("<section class=\"seller-panel\"><h1>Сообщения</h1><p>Войдите в постоянный аккаунт.</p><a class=\"seller-nav\" href=\"/seller\">Войти в кабинет</a></section>"));
                }
                if path == "/seller/favorites" || path.starts_with("/seller/favorite/") {
                    return Reply::html(page("<section class=\"seller-panel\"><h1>Избранное</h1><p>Войдите в постоянный аккаунт.</p><a class=\"seller-nav\" href=\"/seller\">Войти в кабинет</a></section>"));
                }
                return Reply::text(403, "Откройте тестовый кабинет.");
            }
            if self.meta.is_some() {
                return Reply::html(page(
                    r#"<section class="seller-panel"><h1>Кабинет продавца</h1><p>Создайте тестовый аккаунт и сохраните выданный ключ восстановления.</p><form action="/seller/new" method="post"><button class="primary">Создать аккаунт</button></form></section><section class="seller-panel"><h2>Восстановить кабинет</h2><form action="/seller/login" method="post"><label>Секретный ключ<input name="recovery" type="password" minlength="64" maxlength="64" required autocomplete="off"></label><button class="primary">Войти</button></form></section>"#,
                ));
            }
            return Reply::html(page(
                r#"<section class="seller-panel"><h1>Кабинет продавца</h1><p>Создайте временный тестовый аккаунт. Он действует только в этом браузере до завершения процесса.</p><form action="/seller/new" method="post"><button class="primary">Создать тестовый аккаунт</button></form></section>"#,
            ));
        };
        if path == "/seller/reports" || path.starts_with("/seller/report/") {
            let Some(meta) = &self.meta else {
                return Reply::text(404, "Жалобы доступны в постоянной версии.");
            };
            let mut html=String::from("<section class=\"seller-panel\"><h1>Жалобы</h1><p><a href=\"/seller\">Мой кабинет</a> · Жалоба не означает доказанного нарушения.</p>");
            if let Some(id) = path.strip_prefix("/seller/report/") {
                let e = match self.db.active_by_id(id) {
                    Ok(Some(e)) => e,
                    Ok(None) => return Reply::text(404, "Объявление недоступно."),
                    Err(_) => return Reply::text(500, "Каталог недоступен."),
                };
                if e.pubkey == s.desk.author() {
                    return Reply::text(400, "Нельзя жаловаться на собственное объявление.");
                }
                match meta.is_hidden(&e) {
                    Ok(false) => {}
                    Ok(true) => return Reply::text(404, "Объявление недоступно."),
                    Err(_) => return Reply::text(500, "Модерация недоступна."),
                }
                let _=write!(html,"<h2>{}</h2><form method=\"post\" action=\"/seller/report/{id}\"><input type=\"hidden\" name=\"csrf\" value=\"{}\"><label>Причина<select name=\"reason\"><option value=\"fraud\">Подозрение на мошенничество</option><option value=\"prohibited\">Запрещённый товар</option><option value=\"spam\">Спам</option><option value=\"other\">Другое</option></select></label><button class=\"primary\">Отправить жалобу</button></form>",esc(tag(&e,"title",1)),s.csrf);
            } else {
                let reports = match meta.my_reports(&s.desk.author().to_hex()) {
                    Ok(v) => v,
                    Err(_) => return Reply::text(500, "Жалобы недоступны."),
                };
                for (id, reason, status) in reports {
                    let reason = match reason.as_str() {
                        "fraud" => "Подозрение на мошенничество",
                        "prohibited" => "Запрещённый товар",
                        "spam" => "Спам",
                        _ => "Другое",
                    };
                    let status = match status.as_str() {
                        "hide" => "Скрыто оператором",
                        "dismiss" => "Отклонено",
                        _ => "На рассмотрении",
                    };
                    let _=write!(html,"<article class=\"seller-item\">Жалоба №{id} · {reason} · {status}</article>");
                }
            }
            html.push_str("</section>");
            return Reply::html(page(&html));
        }

        if path == "/seller/messages"
            || path.starts_with("/seller/contact/")
            || path.starts_with("/seller/chat/")
        {
            let Some(meta) = &self.meta else {
                return Reply::text(404, "Сообщения доступны в постоянной версии.");
            };
            let owner = s.desk.author().to_hex();
            let mut html=String::from("<section class=\"seller-panel\"><h1>Сообщения</h1><p><a href=\"/seller\">Мой кабинет</a> · <a href=\"/seller/messages\">Все диалоги</a></p><p class=\"notice\">Тестовая переписка. Текст зашифрован на диске, но сервер обрабатывает его в открытом виде. Не отправляйте личные данные.</p>");
            if let Some(id) = path.strip_prefix("/seller/contact/") {
                let e = match self.db.active_by_id(id) {
                    Ok(Some(e)) => match meta.is_hidden(&e) {
                        Ok(false) => e,
                        Ok(true) => return Reply::text(404, "Объявление недоступно."),
                        Err(_) => return Reply::text(500, "Модерация недоступна."),
                    },
                    Ok(None) => return Reply::text(404, "Объявление недоступно."),
                    Err(_) => return Reply::text(500, "Каталог недоступен."),
                };
                if e.pubkey == s.desk.author() {
                    return Reply::text(400, "Это ваше объявление.");
                }
                match meta.registered(&e.pubkey.to_hex()) {
                    Ok(true) => {}
                    Ok(false) => {
                        return Reply::text(404, "У демонстрационного товара нет получателя.")
                    }
                    Err(_) => return Reply::text(500, "Аккаунты недоступны."),
                }
                let _=write!(html,"<h2>{}</h2><form method=\"post\" class=\"chat-form\" action=\"/seller/contact/{id}\"><input type=\"hidden\" name=\"csrf\" value=\"{}\"><label>Сообщение<textarea name=\"message\" maxlength=\"1000\" required rows=\"4\"></textarea></label><button class=\"primary\">Отправить</button></form>",esc(tag(&e,"title",1)),s.csrf);
            } else if let Some(id) = path.strip_prefix("/seller/chat/") {
                let Ok(id) = id.parse::<i64>() else {
                    return Reply::text(404, "Диалог недоступен.");
                };
                let thread = match meta.thread(&owner, id) {
                    Ok(Some(t)) => t,
                    Ok(None) => return Reply::text(404, "Диалог недоступен."),
                    Err(_) => return Reply::text(500, "Сообщения недоступны."),
                };
                let (buyer_claim, seller_claim) = match meta.trade_status(&thread) {
                    Ok(v) => v,
                    Err(_) => return Reply::text(500, "Не удалось проверить подтверждения."),
                };
                let complete = buyer_claim.is_some() && buyer_claim == seller_claim;
                html.push_str("<section class=\"trust\"><h3>Подтверждение тестовой сделки</h3><p>Это заявления участников, не подтверждение оплаты или доставки. Рейтинг не начисляется.</p>");
                if complete {
                    html.push_str("<p data-trade=\"both\">Обе стороны подтвердили одну версию объявления.</p>");
                } else {
                    let current = PublicKey::parse(&thread.seller)
                        .ok()
                        .and_then(|k| self.db.active_by_address(k, &thread.ident).ok().flatten())
                        .filter(|e| matches!(meta.is_hidden(e), Ok(false)));
                    if let Some(e) = current {
                        let rev = e.id.to_hex();
                        let mine = if owner == thread.buyer {
                            &buyer_claim
                        } else {
                            &seller_claim
                        };
                        let other = if owner == thread.buyer {
                            &seller_claim
                        } else {
                            &buyer_claim
                        };
                        let _ = write!(
                            html,
                            "<p data-trade=\"pending\">Вы: {} · Собеседник: {}</p>",
                            if mine.as_deref() == Some(rev.as_str()) {
                                "подтвердили"
                            } else {
                                "не подтвердили текущую версию"
                            },
                            if other.as_deref() == Some(rev.as_str()) {
                                "подтвердил"
                            } else {
                                "не подтвердил текущую версию"
                            }
                        );
                        let _=write!(html,"<p>{} · {} {}</p><form method=\"post\" action=\"/seller/confirm/{id}\"><input type=\"hidden\" name=\"csrf\" value=\"{}\"><input type=\"hidden\" name=\"revision\" value=\"{rev}\"><button>Подтвердить тестовую сделку</button></form>",esc(tag(&e,"title",1)),esc(tag(&e,"price",1)),esc(tag(&e,"currency",2)),s.csrf);
                    } else {
                        html.push_str("<p>Нет доступной текущей версии объявления.</p>");
                    }
                }
                html.push_str("</section>");
                let messages = match meta.messages(&s.desk, id) {
                    Ok(Some(v)) => v,
                    Ok(None) => return Reply::text(404, "Диалог недоступен."),
                    Err(_) => return Reply::text(500, "Ошибка проверки сообщений."),
                };
                let _ = write!(
                    html,
                    "<h2>Диалог №{id}</h2><p>Непрочитанных: {}</p><div class=\"chat-messages\">",
                    thread.unread
                );
                for (mine, text) in messages {
                    let _ = write!(
                        html,
                        "<article class=\"chat-bubble {}\"><small>{}</small><p>{}</p></article>",
                        if mine { "mine" } else { "theirs" },
                        if mine { "Вы" } else { "Собеседник" },
                        esc(&text)
                    );
                }
                html.push_str("</div>");
                let _=write!(html,"<form method=\"post\" action=\"/seller/read/{id}\"><input type=\"hidden\" name=\"csrf\" value=\"{}\"><button>Отметить прочитанным</button></form><form method=\"post\" class=\"chat-form\" action=\"/seller/chat/{id}\"><input type=\"hidden\" name=\"csrf\" value=\"{}\"><label>Ответ<textarea name=\"message\" maxlength=\"1000\" required rows=\"4\"></textarea></label><button class=\"primary\">Отправить</button></form>",s.csrf,s.csrf);
            } else {
                let threads = match meta.threads(&owner) {
                    Ok(v) => v,
                    Err(_) => return Reply::text(500, "Диалоги недоступны."),
                };
                if threads.is_empty() {
                    html.push_str(
                        "<p>Нет сообщений. Откройте объявление другого тестового аккаунта.</p>",
                    );
                }
                for t in threads {
                    let title = PublicKey::parse(&t.seller)
                        .ok()
                        .and_then(|k| self.db.active_by_address(k, &t.ident).ok().flatten())
                        .filter(|e| matches!(meta.is_hidden(e), Ok(false)))
                        .map(|e| esc(tag(&e, "title", 1)))
                        .unwrap_or_else(|| "Объявление недоступно".into());
                    let _=write!(html,"<article class=\"seller-item\"><a href=\"/seller/chat/{}\">{title} · Диалог №{}</a><span>Новых: {}</span></article>",t.id,t.id,t.unread);
                }
            }
            html.push_str("</section>");
            return Reply::html(page(&html));
        }
        if path == "/seller/favorites" || path.starts_with("/seller/favorite/") {
            let Some(meta) = &self.meta else {
                return Reply::text(404, "Избранное доступно в постоянной версии.");
            };
            let mut html=String::from("<section class=\"seller-panel\"><h1>Избранное</h1><p><a href=\"/seller\">Мой кабинет</a> · <a href=\"/\">Каталог</a></p>");
            if let Some(id) = path.strip_prefix("/seller/favorite/") {
                let e = match self.db.active_by_id(id) {
                    Ok(Some(e)) => match meta.is_hidden(&e) {
                        Ok(false) => e,
                        Ok(true) => return Reply::text(404, "Объявление недоступно."),
                        Err(_) => return Reply::text(500, "Модерация недоступна."),
                    },
                    Ok(None) => return Reply::text(404, "Объявление недоступно."),
                    Err(_) => return Reply::text(500, "Каталог недоступен."),
                };
                let _=write!(html,"<p>{}</p><form method=\"post\" action=\"/seller/favorite/{id}\"><input type=\"hidden\" name=\"csrf\" value=\"{}\"><button class=\"primary\">Добавить в избранное</button></form>",esc(tag(&e,"title",1)),s.csrf);
            } else {
                let favorites = match meta.favorites(&s.desk.author().to_hex()) {
                    Ok(v) => v,
                    Err(_) => return Reply::text(500, "Избранное недоступно."),
                };
                if favorites.is_empty() {
                    html.push_str("<p>Пока нет избранных объявлений.</p>");
                }
                for (id, author, ident) in favorites {
                    let Ok(author) = PublicKey::parse(&author) else {
                        return Reply::text(500, "Избранное недоступно.");
                    };
                    let event = match self.db.active_by_address(author, &ident) {
                        Ok(v) => v,
                        Err(_) => return Reply::text(500, "Каталог недоступен."),
                    };
                    let title =
                        if let Some(e) = event.filter(|e| matches!(meta.is_hidden(e), Ok(false))) {
                            format!(
                                "<a href=\"/listing/{}\">{}</a><p>{} {}</p>",
                                e.id.to_hex(),
                                esc(tag(&e, "title", 1)),
                                esc(tag(&e, "price", 1)),
                                esc(tag(&e, "price", 2))
                            )
                        } else {
                            "<span>Объявление больше недоступно</span>".into()
                        };
                    let _=write!(html,"<article class=\"seller-item\"><div>{title}</div><form method=\"post\" action=\"/seller/unfavorite/{id}\"><input type=\"hidden\" name=\"csrf\" value=\"{}\"><button>Убрать</button></form></article>",s.csrf);
                }
            }
            html.push_str("</section>");
            return Reply::html(page(&html));
        }
        if let Some(id) = path.strip_prefix("/seller/edit/") {
            return match s.desk.get(&self.db, id) {
                Ok(e) if tag(&e, "status", 1) != "sold" => {
                    Reply::html(page(&form(Some(&e), &s.csrf)))
                }
                Ok(_) => Reply::text(409, "Товар уже отмечен проданным."),
                Err(e) => seller_error(e),
            };
        }
        let events = match s.desk.list(&self.db) {
            Ok(v) => v,
            Err(e) => return seller_error(e),
        };
        let mut html=format!("<section class=\"seller-panel\"><h1>Мои объявления</h1><p class=\"notice\">Тестовый ключ: {}…</p><form action=\"/seller/logout\" method=\"post\"><input type=\"hidden\" name=\"csrf\" value=\"{}\"><button>Завершить тестовую сессию</button></form>",&s.desk.author().to_hex()[..12],s.csrf);
        if let Some(meta) = &self.meta {
            let unread = match meta.unread(&s.desk.author().to_hex()) {
                Ok(n) => n,
                Err(_) => return Reply::text(500, "Сообщения недоступны."),
            };
            let _ = write!(
                html,
                "<p><a class=\"seller-nav\" href=\"/seller/messages\">Сообщения ({unread})</a></p>"
            );
            html.push_str(
                "<p><a class=\"seller-nav\" href=\"/seller/favorites\">Моё избранное</a> · <a class=\"seller-nav\" href=\"/seller/reports\">Мои жалобы</a></p>",
            );
        }
        if events.is_empty() {
            html.push_str("<p>У вас пока нет объявлений.</p>");
        }
        for e in events {
            let id = e.id.to_hex();
            let sold = tag(&e, "status", 1) == "sold";
            let hidden = match &self.meta {
                Some(meta) => match meta.is_hidden(&e) {
                    Ok(v) => v,
                    Err(_) => return Reply::text(500, "Модерация недоступна."),
                },
                None => false,
            };
            let _=write!(html,"<article class=\"seller-item\"><div><strong>{}</strong><p>{} {} · {}</p></div><div class=\"actions\">",esc(tag(&e,"title",1)),esc(tag(&e,"price",1)),esc(tag(&e,"currency",2)),if hidden{"Скрыто оператором"}else if sold{"Продано"}else{"Активно"});
            if hidden {
                let _=write!(html,"<form method=\"post\" action=\"/seller/appeal/{id}\"><input type=\"hidden\" name=\"csrf\" value=\"{}\"><button>Оспорить скрытие</button></form>",s.csrf);
            }
            if !sold {
                let _=write!(html,"<a href=\"/listing/{id}\">Открыть</a><a href=\"/seller/edit/{id}\">Изменить</a><form method=\"post\" action=\"/seller/sold/{id}\"><input type=\"hidden\" name=\"csrf\" value=\"{}\"><button>Продано</button></form>",s.csrf);
            }
            let _=write!(html,"<form method=\"post\" action=\"/seller/delete/{id}\"><input type=\"hidden\" name=\"csrf\" value=\"{}\"><button class=\"danger\">Удалить</button></form></div></article>",s.csrf);
        }
        html.push_str("</section>");
        html.push_str(&form(None, &s.csrf));
        Reply::html(page(&html))
    }
    fn post(&mut self, req: &mut Request, origin: &str) -> Reply {
        if !allowed_post_origin(req, origin) {
            return Reply::text(403, "Недопустимый источник запроса.");
        }
        let path = req.url().to_owned();
        if !path.starts_with("/seller/") {
            return Reply::text(405, "Недоступно.");
        }
        let Some(f) = fields(req) else {
            return Reply::text(400, "Некорректная форма или размер запроса.");
        };
        if path == "/seller/login" {
            if self.meta.is_none() || f.len() != 1 || self.login_attempts >= 128 {
                return Reply::text(429, "Вход временно недоступен.");
            }
            self.login_attempts += 1;
            let Some(secret) = f
                .get("recovery")
                .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
            else {
                return Reply::text(400, "Проверьте ключ восстановления.");
            };
            let Ok(keys) = Keys::parse(secret) else {
                return Reply::text(403, "Неверный ключ восстановления.");
            };
            match self
                .meta
                .as_ref()
                .unwrap()
                .registered(&keys.public_key().to_hex())
            {
                Ok(true) => {}
                Ok(false) => return Reply::text(403, "Неверный ключ восстановления."),
                Err(_) => return Reply::text(500, "Хранилище аккаунтов недоступно."),
            }
            return self.open_session(SellerDesk::from_keys(keys), None);
        }
        if path == "/seller/new" {
            if !f.is_empty() {
                return Reply::text(400, "Некорректная форма.");
            }
            if session_id(req).is_some_and(|id| self.sessions.contains_key(&id)) {
                return Reply::redirect(None);
            }
            if self.meta.is_some() {
                if self.sessions.len() >= MAX_ACCOUNTS {
                    return Reply::text(429, "Лимит активных сессий.");
                }
                let keys = Keys::generate();
                let recovery = keys.secret_key().to_secret_hex();
                match self
                    .meta
                    .as_mut()
                    .unwrap()
                    .register(&keys.public_key().to_hex())
                {
                    Ok(true) => {
                        return self.open_session(SellerDesk::from_keys(keys), Some(recovery))
                    }
                    Ok(false) => return Reply::text(429, "Лимит тестовых аккаунтов."),
                    Err(_) => return Reply::text(500, "Хранилище аккаунтов недоступно."),
                }
            }
            if self.accounts >= MAX_ACCOUNTS {
                return Reply::text(429, "Лимит тестовых аккаунтов.");
            }
            let token = random();
            self.sessions.insert(
                token.clone(),
                Session {
                    desk: SellerDesk::new(),
                    csrf: random(),
                },
            );
            self.accounts += 1;
            return Reply::redirect(Some(format!(
                "pm_seller_v2={token}; Path=/seller; HttpOnly; SameSite=Strict"
            )));
        }
        let Some(token) = session_id(req) else {
            return Reply::text(403, "Нет тестовой сессии.");
        };
        let Some(s) = self.sessions.get_mut(&token) else {
            return Reply::text(403, "Нет тестовой сессии.");
        };
        if f.get("csrf") != Some(&s.csrf) {
            return Reply::text(403, "Проверка формы не пройдена.");
        }
        if path == "/seller/logout" {
            if f.len() != 1 {
                return Reply::text(400, "Некорректная форма.");
            }
            self.sessions.remove(&token);
            return Reply::redirect(Some(
                "pm_seller_v2=; Path=/seller; Max-Age=0; HttpOnly; SameSite=Strict".into(),
            ));
        }
        if let Some(id) = path.strip_prefix("/seller/confirm/") {
            let Some(meta) = self.meta.as_mut() else {
                return Reply::text(404, "Подтверждение недоступно.");
            };
            let Ok(id) = id.parse::<i64>() else {
                return Reply::text(404, "Диалог недоступен.");
            };
            let Some(revision) = f.get("revision").filter(|_| f.len() == 2) else {
                return Reply::text(400, "Некорректная форма.");
            };
            let thread = match meta.thread(&s.desk.author().to_hex(), id) {
                Ok(Some(t)) => t,
                Ok(None) => return Reply::text(404, "Диалог недоступен."),
                Err(_) => return Reply::text(500, "Диалоги недоступны."),
            };
            let Ok(seller) = PublicKey::parse(&thread.seller) else {
                return Reply::text(500, "Диалог повреждён.");
            };
            let e = match self.db.active_by_address(seller, &thread.ident) {
                Ok(Some(e)) => e,
                Ok(None) => return Reply::text(409, "Объявление недоступно."),
                Err(_) => return Reply::text(500, "Каталог недоступен."),
            };
            if e.id.to_hex() != *revision || !matches!(meta.is_hidden(&e), Ok(false)) {
                return Reply::text(409, "Версия объявления изменилась или недоступна.");
            }
            return match meta.confirm_trade(&s.desk, &thread, e.id, now()) {
                Ok(true) => {
                    let mut r = Reply::redirect(None);
                    r.location = Some("/seller/messages");
                    r
                }
                Ok(false) => Reply::text(409, "Подтверждение недоступно."),
                Err(_) => Reply::text(500, "Не удалось сохранить подтверждение."),
            };
        }
        if path.starts_with("/seller/report/") || path.starts_with("/seller/appeal/") {
            let Some(meta) = self.meta.as_mut() else {
                return Reply::text(404, "Модерация недоступна.");
            };
            let owner = s.desk.author().to_hex();
            let result = if let Some(id) = path.strip_prefix("/seller/report/") {
                let Some(reason) = f.get("reason").filter(|_| f.len() == 2) else {
                    return Reply::text(400, "Выберите причину.");
                };
                let e = match self.db.active_by_id(id) {
                    Ok(Some(e)) => e,
                    Ok(None) => return Reply::text(404, "Объявление недоступно."),
                    Err(_) => return Reply::text(500, "Каталог недоступен."),
                };
                meta.report(&owner, &e, reason, now())
            } else {
                if f.len() != 1 {
                    return Reply::text(400, "Некорректная форма.");
                }
                let id = path.strip_prefix("/seller/appeal/").unwrap_or("");
                let e = match s.desk.get(&self.db, id) {
                    Ok(e) => e,
                    Err(e) => return seller_error(e),
                };
                meta.appeal(&owner, &e, now())
            };
            return match result {
                Ok(true) => {
                    let mut r = Reply::redirect(None);
                    if path.starts_with("/seller/report/") {
                        r.location = Some("/seller/reports");
                    }
                    r
                }
                Ok(false) => {
                    Reply::text(409, "Жалоба или обращение уже существует либо недоступно.")
                }
                Err(_) => Reply::text(500, "Модерация недоступна."),
            };
        }

        if path.starts_with("/seller/contact/")
            || path.starts_with("/seller/chat/")
            || path.starts_with("/seller/read/")
        {
            let Some(meta) = self.meta.as_mut() else {
                return Reply::text(404, "Сообщения недоступны.");
            };
            let owner = s.desk.author().to_hex();
            if let Some(id) = path.strip_prefix("/seller/read/") {
                if f.len() != 1 {
                    return Reply::text(400, "Некорректная форма.");
                }
                let Ok(id) = id.parse::<i64>() else {
                    return Reply::text(404, "Диалог недоступен.");
                };
                return match meta.mark_read(&owner, id) {
                    Ok(true) => {
                        let mut r = Reply::redirect(None);
                        r.location = Some("/seller/messages");
                        r
                    }
                    Ok(false) => Reply::text(404, "Диалог недоступен."),
                    Err(_) => Reply::text(500, "Ошибка хранения."),
                };
            }
            let Some(text) = f
                .get("message")
                .filter(|v| peoplemarket_core::validate_chat_text(v))
            else {
                return Reply::text(400, "Введите сообщение до 1000 символов.");
            };
            if f.len() != 2 {
                return Reply::text(400, "Некорректная форма.");
            }
            let sent = if let Some(id) = path.strip_prefix("/seller/contact/") {
                let e = match self.db.active_by_id(id) {
                    Ok(Some(e)) => match meta.is_hidden(&e) {
                        Ok(false) => e,
                        Ok(true) => return Reply::text(404, "Объявление недоступно."),
                        Err(_) => return Reply::text(500, "Модерация недоступна."),
                    },
                    Ok(None) => return Reply::text(404, "Объявление недоступно."),
                    Err(_) => return Reply::text(500, "Каталог недоступен."),
                };
                meta.start_chat(&s.desk, e.pubkey, tag(&e, "d", 1), text, now())
                    .map(|v| v.is_some())
            } else {
                let Ok(id) = path
                    .strip_prefix("/seller/chat/")
                    .unwrap_or("")
                    .parse::<i64>()
                else {
                    return Reply::text(404, "Диалог недоступен.");
                };
                meta.reply_chat(&s.desk, id, text, now())
            };
            return match sent {
                Ok(true) => {
                    let mut r = Reply::redirect(None);
                    r.location = Some("/seller/messages");
                    r
                }
                Ok(false) => Reply::text(404, "Диалог недоступен или достигнут лимит."),
                Err(_) => Reply::text(500, "Не удалось сохранить сообщение."),
            };
        }
        if path.starts_with("/seller/favorite/") || path.starts_with("/seller/unfavorite/") {
            if f.len() != 1 {
                return Reply::text(400, "Некорректная форма.");
            }
            let Some(meta) = self.meta.as_mut() else {
                return Reply::text(404, "Избранное недоступно.");
            };
            let owner = s.desk.author().to_hex();
            let result = if let Some(id) = path.strip_prefix("/seller/favorite/") {
                let e = match self.db.active_by_id(id) {
                    Ok(Some(e)) => match meta.is_hidden(&e) {
                        Ok(false) => e,
                        Ok(true) => return Reply::text(404, "Объявление недоступно."),
                        Err(_) => return Reply::text(500, "Модерация недоступна."),
                    },
                    Ok(None) => return Reply::text(404, "Объявление недоступно."),
                    Err(_) => return Reply::text(500, "Каталог недоступен."),
                };
                meta.add_favorite(&owner, &e.pubkey.to_hex(), tag(&e, "d", 1))
            } else {
                let Some(id) = path
                    .strip_prefix("/seller/unfavorite/")
                    .and_then(|v| v.parse::<i64>().ok())
                    .filter(|v| *v > 0)
                else {
                    return Reply::text(400, "Некорректный идентификатор.");
                };
                meta.remove_favorite(&owner, id)
            };
            return match result {
                Ok(true) => {
                    let mut r = Reply::redirect(None);
                    r.location = Some("/seller/favorites");
                    r
                }
                Ok(false) => Reply::text(409, "Лимит избранного или запись недоступна."),
                Err(_) => Reply::text(500, "Избранное недоступно."),
            };
        }
        if self.mutations >= 160 {
            return Reply::text(429, "Лимит операций тестового сервера.");
        }
        if let Some(id) = path
            .strip_prefix("/seller/sold/")
            .or_else(|| path.strip_prefix("/seller/delete/"))
        {
            if f.len() != 1 {
                return Reply::text(400, "Некорректная форма.");
            }
            let r = if path.starts_with("/seller/sold/") {
                s.desk.mark_sold(&mut self.db, id, now())
            } else {
                s.desk.delete(&mut self.db, id, now())
            };
            return match r {
                Ok(_) => {
                    self.mutations += 1;
                    Reply::redirect(None)
                }
                Err(e) => seller_error(e),
            };
        }
        let edit = path.strip_prefix("/seller/edit/");
        if path != "/seller/create" && edit.is_none() {
            return Reply::text(404, "Не найдено.");
        }
        if let Some(id) = edit {
            if let Err(e) = s.desk.get(&self.db, id) {
                return seller_error(e);
            }
        }
        let Some(d) = draft(&f) else {
            return Reply::text(400, "Проверьте поля объявления.");
        };
        let category = match f.get("category") {
            Some(c) => match Category::parse(c) {
                Some(c) => Some(c),
                None => return Reply::text(400, "Некорректная категория."),
            },
            None => None,
        };
        // "picture" is present only in no-JS form submissions; never accept an arbitrary path.
        if f.get("picture").is_some_and(|v| !v.is_empty()) {
            return Reply::text(400, "Для фото включите JavaScript.");
        }
        let mut prepared = Vec::new();
        if let Some(encoded) = f.get("photo").filter(|v| !v.is_empty()) {
            let pieces: Vec<_> = encoded.split(',').take(9).collect();
            if pieces.len() > 8
                || pieces
                    .iter()
                    .any(|p| p.is_empty() || p.len() > MAX_PHOTO.div_ceil(3) * 4)
            {
                return Reply::text(400, "До восьми фото, не больше 1 МБ каждое.");
            }
            if self.uploads + pieces.len() > 24 {
                return Reply::text(429, "Лимит тестовых фото.");
            }
            self.uploads += pieces.len();
            let mut total = 0;
            let mut seen = std::collections::HashSet::new();
            for piece in pieces {
                let Ok(bytes) = STANDARD.decode(piece) else {
                    return Reply::text(400, "Некорректное фото.");
                };
                total += bytes.len();
                if bytes.len() > MAX_PHOTO || total > 4 * MAX_PHOTO {
                    return Reply::text(400, "Галерея больше 4 МБ.");
                }
                let p = match prepare_photo(&bytes) {
                    Ok(p) => p,
                    Err(_) => return Reply::text(400, "Не удалось обработать фото."),
                };
                if !seen.insert(p.manifest().main.clone()) {
                    return Reply::text(400, "Уберите повторяющиеся фото.");
                }
                prepared.push(p);
            }
        }
        let mut manifests = Vec::new();
        for p in &prepared {
            let m = match self.media.store_photo(p) {
                Ok(m) => m,
                Err(_) => return Reply::text(500, "Хранилище фото недоступно."),
            };
            if let Some(meta) = &mut self.meta {
                if meta.record_photo(&m).is_err() {
                    return Reply::text(500, "Не удалось сохранить разрешение фото.");
                }
            }
            manifests.push(m);
        }
        let r = if let Some(id) = edit {
            s.desk.edit_gallery(
                &mut self.db,
                id,
                d,
                if manifests.is_empty() {
                    None
                } else {
                    Some(manifests.as_slice())
                },
                category,
                now(),
            )
        } else {
            s.desk.create_gallery(
                &mut self.db,
                d,
                &manifests,
                category.unwrap_or_default(),
                now(),
            )
        };
        match r {
            Ok(_) => {
                for p in prepared {
                    self.approved.approve(&p);
                }
                self.mutations += 1;
                Reply::redirect(None)
            }
            Err(e) => seller_error(e),
        }
    }
}
fn send(req: Request, r: Reply) -> Result<()> {
    let mut response = Response::from_data(r.web.body).with_status_code(StatusCode(r.web.status));
    for (n,v) in [("Content-Type",r.web.content_type),("Cache-Control","no-store"),("X-Content-Type-Options","nosniff"),("X-Frame-Options","DENY"),("Referrer-Policy","same-origin"),("Content-Security-Policy","default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self'; connect-src 'self'; form-action 'self'; base-uri 'none'; frame-ancestors 'none'")]{response.add_header(Header::from_bytes(n.as_bytes(),v.as_bytes()).map_err(|_|"header")?);}
    if let Some(c) = r.cookie {
        response.add_header(Header::from_bytes(b"Set-Cookie", c.as_bytes()).map_err(|_| "cookie")?);
    }
    if let Some(l) = r.location {
        response.add_header(Header::from_bytes(b"Location", l.as_bytes()).map_err(|_| "location")?);
    }
    req.respond(response)?;
    Ok(())
}
fn seed(lab: &mut Lab) -> Result<()> {
    use image::{DynamicImage, ImageFormat, Rgb, RgbImage};
    let mut seller = SellerDesk::new();
    for (i, (title, price, city, color)) in [
        ("Горный велосипед", 12500, "Москва", [31u8, 111, 113]),
        ("Ноутбук для работы", 28000, "Казань", [65, 85, 124]),
        ("Кресло для дома", 4500, "Тверь", [167, 117, 77]),
        ("Набор инструментов", 3200, "Москва", [50, 113, 83]),
        ("Фотоаппарат", 16000, "Санкт-Петербург", [102, 91, 134]),
        ("Книжная полка", 1900, "Казань", [126, 96, 75]),
    ]
    .into_iter()
    .enumerate()
    {
        let im = RgbImage::from_fn(640, 480, |x, y| {
            let dx = i64::from(x) - 320;
            let dy = i64::from(y) - 240;
            let inside = match i % 3 {
                0 => dx * dx + dy * dy < 140 * 140,
                1 => dx.abs() < 170 && dy.abs() < 120,
                _ => dx.abs() + dy.abs() < 215,
            };
            Rgb(if inside { color } else { [232, 240, 237] })
        });
        let mut buf = std::io::Cursor::new(Vec::new());
        DynamicImage::ImageRgb8(im).write_to(&mut buf, ImageFormat::Png)?;
        let p = prepare_photo(&buf.into_inner())?;
        let m = lab.media.store_photo(&p)?;
        if let Some(meta) = lab.meta.as_mut() {
            meta.record_photo(&m)?;
        }
        lab.approved.approve(&p);
        seller.create_categorized(
            &mut lab.db,
            ListingDraft {
                id: String::new(),
                title: title.into(),
                description:
                    "Демонстрационное объявление. Условное изображение; реального товара нет."
                        .into(),
                city: city.into(),
                price,
                currency: "RUB".into(),
            },
            Some(&m),
            [
                Category::Sport,
                Category::Electronics,
                Category::Home,
                Category::Home,
                Category::Electronics,
                Category::Home,
            ][i],
            now(),
        )?;
    }
    Ok(())
}
fn main() -> Result<()> {
    if std::env::args().nth(1).as_deref() == Some("--moderate") {
        let args: Vec<_> = std::env::args().skip(2).collect();
        let db = std::env::current_dir()?.join("target/persistent-lab/meta.db");
        if !db.is_file() {
            return Err("existing persistent database required".into());
        }
        let mut meta = LabMeta::open(&db)?;
        match args.as_slice(){
            [a] if a=="list"=>meta.operator_list()?,
            [a,id] if a=="evidence"=>meta.operator_evidence(id.parse()?)?,
            [action,id]=>if !meta.operator_decide(id.parse()?,action,now())?{return Err("invalid or already reviewed decision".into());},
            _=>return Err("usage: --moderate list | evidence ID | hide ID | dismiss ID | restore APPEAL_ID | deny-appeal APPEAL_ID".into()),
        }
        return Ok(());
    }
    let port = std::env::args()
        .nth(1)
        .map(|p| p.parse::<u16>())
        .transpose()?
        .unwrap_or(8788);
    if port == 0 {
        return Err("port must be nonzero".into());
    }
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let local_host = addr.to_string();
    let extra: Vec<String> = std::env::args().skip(2).collect();
    let persistent = extra.iter().any(|a| a == "--persistent");
    let hosts: Vec<&String> = extra
        .iter()
        .filter(|a| a.as_str() != "--persistent")
        .collect();
    if hosts.len() > 1 || extra.len() > 2 {
        return Err("invalid arguments".into());
    }
    let private_host = hosts.first().map(|s| s.to_string());
    let host = private_host.as_deref().unwrap_or(&local_host).to_owned();
    if private_host.is_some()
        && (host.len() > 128
            || !(host.ends_with(":8443") || host.ends_with(":8444"))
            || !host
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b".-:".contains(&b)))
    {
        return Err("invalid private HTTPS host".into());
    }
    let origin = if private_host.is_some() {
        format!("https://{host}")
    } else {
        format!("http://{host}")
    };
    let server = Server::http(addr)?;
    let target = std::env::current_dir()?.join("target");
    std::fs::create_dir_all(&target)?;
    let temp = if persistent {
        None
    } else {
        Some(tempfile::tempdir_in(&target)?)
    };
    let root = if let Some(temp) = &temp {
        temp.path().to_path_buf()
    } else {
        target.join("persistent-lab")
    };
    std::fs::create_dir_all(&root)?;
    let lock = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(root.join("instance.lock"))?;
    lock.try_lock()?;
    let meta = if persistent {
        Some(LabMeta::open(&root.join("meta.db"))?)
    } else {
        None
    };
    let approved = if let Some(meta) = &meta {
        meta.approvals()?
    } else {
        ApprovedPhotos::default()
    };
    let mut lab = Lab {
        db: PersistentCatalog::open(root.join("catalog.db"))?,
        media: MirroredMedia::open(root.join("a"), root.join("b"))?,
        approved,
        meta,
        login_attempts: 0,
        sessions: HashMap::new(),
        accounts: 0,
        uploads: 0,
        mutations: 0,
    };
    if private_host.is_some() {
        let seed_needed = match &lab.meta {
            Some(meta) => !meta.seeded()?,
            None => true,
        };
        if seed_needed {
            if lab.db.active_list(1)?.is_empty() {
                seed(&mut lab)?;
            }
            if let Some(meta) = &lab.meta {
                meta.mark_seeded()?;
            }
        }
    }
    println!("PeopleMarket seller lab ready: {origin}/seller (test only)");
    let mut last = Instant::now();
    loop {
        if !persistent && private_host.is_none() && last.elapsed() >= Duration::from_secs(1800) {
            break;
        }
        let Some(mut req) = server.recv_timeout(Duration::from_secs(5))? else {
            continue;
        };
        let mut r = if header(&req, "Host") != Some(host.as_str())
            && !(req.method() == &Method::Get && header(&req, "Host") == Some(local_host.as_str()))
        {
            Reply::text(400, "Invalid Host")
        } else if req.method() == &Method::Get {
            last = Instant::now();
            lab.get(&req)
        } else if req.method() == &Method::Post {
            last = Instant::now();
            lab.post(&mut req, &origin)
        } else {
            Reply::text(405, "GET or POST only")
        };
        if private_host.is_some() {
            if let Some(c) = r.cookie.as_mut() {
                c.push_str("; Secure");
            }
        }
        if let Err(e) = send(req, r) {
            eprintln!("HTTP response failed: {e}");
        }
    }
    Ok(())
}
