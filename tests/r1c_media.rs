use image::{DynamicImage, GenericImageView, ImageFormat, Rgb, RgbImage};
use peoplemarket_core::{prepare_photo, BlobId, MirroredMedia};
use std::io::Cursor;
fn photo() -> Vec<u8> {
    let im = DynamicImage::ImageRgb8(RgbImage::from_fn(800, 600, |x, y| {
        Rgb([(x % 256) as u8, (y % 256) as u8, 100])
    }));
    let mut buf = Cursor::new(Vec::new());
    im.write_to(&mut buf, ImageFormat::Png).unwrap();
    buf.into_inner()
}
#[test]
fn normalizes_photo_and_creates_thumbnail() {
    let p = prepare_photo(&photo()).unwrap();
    let main = image::load_from_memory(p.main_bytes()).unwrap();
    let thumb = image::load_from_memory(p.thumbnail_bytes()).unwrap();
    assert_eq!(main.dimensions(), (800, 600));
    assert_eq!(thumb.dimensions(), (320, 240));
    assert_eq!(
        image::guess_format(p.main_bytes()).unwrap(),
        ImageFormat::Jpeg
    );
    assert_eq!(p.manifest().main, BlobId::of(p.main_bytes()));
    assert_eq!(p.manifest().thumbnail, BlobId::of(p.thumbnail_bytes()));
}
#[test]
fn rejects_invalid_and_oversize_inputs() {
    assert!(prepare_photo(b"not an image").is_err());
    assert!(prepare_photo(&vec![0; 8 * 1024 * 1024 + 1]).is_err());
    let mut buf = Cursor::new(Vec::new());
    DynamicImage::ImageRgb8(RgbImage::new(4097, 1))
        .write_to(&mut buf, ImageFormat::Png)
        .unwrap();
    assert!(prepare_photo(&buf.into_inner()).is_err());
    assert!(BlobId::parse("../secret").is_err());
}
#[test]
fn two_copies_failover_and_missing_repair() {
    let tmp = tempfile::tempdir().unwrap();
    let a = tmp.path().join("a");
    let b = tmp.path().join("b");
    let pair = MirroredMedia::open(&a, &b).unwrap();
    assert!(MirroredMedia::open(&a, &a).is_err());
    let p = prepare_photo(&photo()).unwrap();
    let m = pair.store_photo(&p).unwrap();
    let path_a = a.join(m.main.as_str());
    let path_b = b.join(m.main.as_str());
    assert_eq!(std::fs::read(&path_a).unwrap(), p.main_bytes());
    assert_eq!(std::fs::read(&path_b).unwrap(), p.main_bytes());
    std::fs::remove_file(&path_a).unwrap();
    let r = pair.fetch(&m.main).unwrap();
    assert_eq!(r, p.main_bytes());
    pair.repair_missing(&m.main).unwrap();
    assert_eq!(std::fs::read(&path_a).unwrap(), p.main_bytes());
    std::fs::write(&path_a, b"corrupt").unwrap();
    assert_eq!(pair.fetch(&m.main).unwrap(), p.main_bytes());
    std::fs::remove_file(&path_b).unwrap();
    assert!(pair.fetch(&m.main).is_err());
}
#[test]
fn reencoding_removes_jpeg_comment() {
    let mut buf = Cursor::new(Vec::new());
    DynamicImage::ImageRgb8(RgbImage::new(40, 40))
        .write_to(&mut buf, ImageFormat::Jpeg)
        .unwrap();
    let src = buf.into_inner();
    let secret = b"PeopleMarket-private-marker";
    let len = (secret.len() + 2) as u16;
    let mut tagged = vec![0xff, 0xd8, 0xff, 0xfe, (len >> 8) as u8, len as u8];
    tagged.extend(secret);
    tagged.extend(&src[2..]);
    let p = prepare_photo(&tagged).unwrap();
    assert!(!p.main_bytes().windows(secret.len()).any(|x| x == secret));
}
