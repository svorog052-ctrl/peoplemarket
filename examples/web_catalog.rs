//! Local read-only demonstration with synthetic data; never bind to a public address.
use image::{DynamicImage, ImageFormat, Rgb, RgbImage};
use nostr::prelude::*;
use peoplemarket_core::{
    prepare_photo, ApprovedPhotos, CatalogWeb, ListingDraft, MirroredMedia, PersistentCatalog,
    WebResponse,
};
use std::{
    error::Error,
    io::Cursor,
    net::SocketAddr,
    time::{Duration, Instant},
};
use tiny_http::{Header, Method, Response, Server, StatusCode};

type Result<T> = std::result::Result<T, Box<dyn Error + Send + Sync>>;
fn synthetic_photo(color: [u8; 3], index: u32) -> Result<Vec<u8>> {
    // Geometric test image, not a photograph of an actual product.
    let im = RgbImage::from_fn(800, 600, |x, y| {
        let bg = [232u8, 240, 237];
        let (cx, cy) = (400i64, 300i64);
        let dx = i64::from(x) - cx;
        let dy = i64::from(y) - cy;
        let inside = match index % 3 {
            0 => dx * dx + dy * dy < 180 * 180,
            1 => dx.abs() < 215 && dy.abs() < 155,
            _ => dx.abs() + dy.abs() < 275,
        };
        if inside {
            let shade = if (x / 30 + y / 30) % 2 == 0 { 12 } else { 0 };
            Rgb([
                color[0].saturating_add(shade),
                color[1].saturating_add(shade),
                color[2].saturating_add(shade),
            ])
        } else {
            Rgb(bg)
        }
    });
    let mut b = Cursor::new(Vec::new());
    DynamicImage::ImageRgb8(im).write_to(&mut b, ImageFormat::Png)?;
    Ok(b.into_inner())
}
fn send(req: tiny_http::Request, body: WebResponse) -> Result<()> {
    let mut response = Response::from_data(body.body).with_status_code(StatusCode(body.status));
    for (name,value) in [
        ("Content-Type",body.content_type),
        ("Cache-Control","no-store"),
        ("X-Content-Type-Options","nosniff"),
        ("X-Frame-Options","DENY"),
        ("Referrer-Policy","no-referrer"),
        ("Content-Security-Policy","default-src 'none'; style-src 'self'; img-src 'self'; form-action 'self'; base-uri 'none'; frame-ancestors 'none'"),
    ] {response.add_header(Header::from_bytes(name.as_bytes(),value.as_bytes()).map_err(|_|"invalid response header")?);}
    req.respond(response)?;
    Ok(())
}
fn error(status: u16, text: &str) -> WebResponse {
    WebResponse {
        status,
        content_type: "text/plain; charset=utf-8",
        body: text.as_bytes().to_vec(),
    }
}
fn main() -> Result<()> {
    let port = std::env::args()
        .nth(1)
        .map(|p| p.parse::<u16>())
        .transpose()?
        .unwrap_or(8787);
    if port == 0 {
        return Err("port must be nonzero".into());
    }
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let server = Server::http(addr)?;
    // The sample data are isolated in a temporary directory, deleted on normal exit.
    let target = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target");
    std::fs::create_dir_all(&target)?;
    let temp = tempfile::tempdir_in(target)?;
    let media = MirroredMedia::open(temp.path().join("primary"), temp.path().join("mirror"))?;
    let mut db = PersistentCatalog::open(temp.path().join("catalog.db"))?;
    let mut approved = ApprovedPhotos::default();
    let items = [
        ("Горный велосипед", 12500, "Москва", [31, 111, 113]),
        ("Ноутбук для работы", 28000, "Казань", [65, 85, 124]),
        ("Кресло для дома", 4500, "Тверь", [167, 117, 77]),
        ("Набор инструментов", 3200, "Москва", [50, 113, 83]),
        ("Фотоаппарат", 16000, "Санкт-Петербург", [102, 91, 134]),
        ("Книжная полка", 1900, "Казань", [126, 96, 75]),
    ];
    for (i, (title, price, city, color)) in items.into_iter().enumerate() {
        let photo = prepare_photo(&synthetic_photo(color, i as u32)?)?;
        let manifest = media.store_photo(&photo)?;
        approved.approve(&photo);
        let draft=ListingDraft{id:format!("demo-{i}"),title:title.into(),description:"Искусственное тестовое объявление. Изображение является условной иллюстрацией; реального товара и продавца нет.".into(),city:city.into(),price,currency:"RUB".into()};
        let event = draft
            .sign_with_photos(&Keys::generate(), &[manifest])
            .map_err(|e| e.to_string())?;
        db.ingest(&event.as_json(), event.created_at.as_secs())?;
    }
    let web = CatalogWeb::new(&db, &media, &approved);
    let allowed_host = addr.to_string();
    println!("PeopleMarket demo ready: http://{addr}/ (read-only, synthetic data; exits after 30 minutes idle)");
    let mut last = Instant::now();
    loop {
        if last.elapsed() >= Duration::from_secs(1800) {
            break;
        }
        let Some(req) = server.recv_timeout(Duration::from_secs(5))? else {
            continue;
        };
        let hosts: Vec<_> = req
            .headers()
            .iter()
            .filter(|h| h.field.equiv("Host"))
            .collect();
        let host_ok = hosts.len() == 1
            && (hosts[0].value.as_str() == allowed_host
                || hosts[0].value.as_str() == format!("localhost:{port}"));
        let response = if !host_ok {
            error(400, "Invalid Host")
        } else if req.method() != &Method::Get {
            error(405, "GET only")
        } else {
            last = Instant::now();
            web.get(req.url())
        };
        if let Err(e) = send(req, response) {
            eprintln!("HTTP response failed: {e}");
        }
    }
    Ok(())
}
