//! Experimental local media staging. No HTTP, public distribution, or moderation.
use image::{
    codecs::jpeg::JpegEncoder, DynamicImage, GenericImageView, ImageDecoder, ImageFormat,
    ImageReader, Limits,
};
use sha2::{Digest, Sha256};
use std::{
    fmt,
    fs::{self, File},
    io::{self, Cursor, Read, Write},
    path::{Path, PathBuf},
};

const MAX_INPUT: usize = 8 * 1024 * 1024;
const MAX_BLOB: usize = 8 * 1024 * 1024;
const MAX_SIDE: u32 = 4096;
const MAX_PIXELS: u64 = 12_000_000;

#[derive(Debug)]
pub enum MediaError {
    InvalidId,
    InvalidImage,
    Limit,
    SameRoot,
    Corrupt,
    Unavailable,
    Io(io::Error),
    Image(image::ImageError),
}
impl fmt::Display for MediaError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "media: {self:?}")
    }
}
impl std::error::Error for MediaError {}
impl From<io::Error> for MediaError {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}
impl From<image::ImageError> for MediaError {
    fn from(e: image::ImageError) -> Self {
        Self::Image(e)
    }
}

/// Lowercase SHA-256 identifier. No untrusted path fragments.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct BlobId(String);
impl BlobId {
    pub fn parse(s: &str) -> Result<Self, MediaError> {
        if s.len() != 64
            || !s
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return Err(MediaError::InvalidId);
        }
        Ok(Self(s.to_owned()))
    }
    pub fn of(bytes: &[u8]) -> Self {
        Self(format!("{:x}", Sha256::digest(bytes)))
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PhotoManifest {
    pub main: BlobId,
    pub thumbnail: BlobId,
    pub width: u32,
    pub height: u32,
    pub main_bytes: usize,
    pub thumbnail_bytes: usize,
}
pub struct PreparedPhoto {
    main: Vec<u8>,
    thumbnail: Vec<u8>,
    manifest: PhotoManifest,
}
impl PreparedPhoto {
    pub fn main_bytes(&self) -> &[u8] {
        &self.main
    }
    pub fn thumbnail_bytes(&self) -> &[u8] {
        &self.thumbnail
    }
    pub fn manifest(&self) -> &PhotoManifest {
        &self.manifest
    }
}
fn jpeg(im: &DynamicImage, quality: u8) -> Result<Vec<u8>, MediaError> {
    // White background for transparent images. Encode pixels only, never copy metadata.
    let rgba = im.to_rgba8();
    let rgb = image::RgbImage::from_fn(rgba.width(), rgba.height(), |x, y| {
        let p = rgba.get_pixel(x, y).0;
        let a = u16::from(p[3]);
        let blend = |v: u8| ((u16::from(v) * a + 255 * (255 - a) + 127) / 255) as u8;
        image::Rgb([blend(p[0]), blend(p[1]), blend(p[2])])
    });
    let mut out = Vec::new();
    JpegEncoder::new_with_quality(&mut out, quality).encode_image(&rgb)?;
    if out.len() > MAX_BLOB {
        return Err(MediaError::Limit);
    }
    Ok(out)
}
pub fn prepare_photo(input: &[u8]) -> Result<PreparedPhoto, MediaError> {
    if input.is_empty() || input.len() > MAX_INPUT {
        return Err(MediaError::Limit);
    }
    let format = image::guess_format(input).map_err(|_| MediaError::InvalidImage)?;
    if !matches!(
        format,
        ImageFormat::Jpeg | ImageFormat::Png | ImageFormat::WebP
    ) {
        return Err(MediaError::InvalidImage);
    }
    let mut reader = ImageReader::with_format(Cursor::new(input), format);
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(96 * 1024 * 1024);
    reader.limits(limits);
    let mut decoder = reader.into_decoder()?;
    let (w, h) = decoder.dimensions();
    if w == 0 || h == 0 || w > MAX_SIDE || h > MAX_SIDE || u64::from(w) * u64::from(h) > MAX_PIXELS
    {
        return Err(MediaError::Limit);
    }
    let orientation = decoder.orientation()?;
    let mut im = DynamicImage::from_decoder(decoder)?;
    im.apply_orientation(orientation);
    let full = if im.width() > 1600 || im.height() > 1600 {
        im.resize(1600, 1600, image::imageops::FilterType::Triangle)
    } else {
        im
    };
    let small = if full.width() > 320 || full.height() > 320 {
        full.thumbnail(320, 320)
    } else {
        full.clone()
    };
    let main = jpeg(&full, 85)?;
    let thumbnail = jpeg(&small, 75)?;
    let (width, height) = full.dimensions();
    let manifest = PhotoManifest {
        main: BlobId::of(&main),
        thumbnail: BlobId::of(&thumbnail),
        width,
        height,
        main_bytes: main.len(),
        thumbnail_bytes: thumbnail.len(),
    };
    Ok(PreparedPhoto {
        main,
        thumbnail,
        manifest,
    })
}

struct LocalStore {
    root: PathBuf,
}
impl LocalStore {
    fn open(root: &Path) -> Result<Self, MediaError> {
        fs::create_dir_all(root)?;
        Ok(Self {
            root: root.canonicalize()?,
        })
    }
    fn path(&self, id: &BlobId) -> PathBuf {
        self.root.join(id.as_str())
    }
    fn read(&self, id: &BlobId) -> Result<Vec<u8>, MediaError> {
        let path = self.path(id);
        let meta = fs::symlink_metadata(&path)?;
        if !meta.file_type().is_file() || meta.len() > MAX_BLOB as u64 {
            return Err(MediaError::Corrupt);
        }
        let mut bytes = Vec::new();
        File::open(path)?
            .take((MAX_BLOB + 1) as u64)
            .read_to_end(&mut bytes)?;
        if bytes.len() > MAX_BLOB || BlobId::of(&bytes) != *id {
            return Err(MediaError::Corrupt);
        }
        Ok(bytes)
    }
    fn put(&self, id: &BlobId, bytes: &[u8]) -> Result<(), MediaError> {
        if bytes.len() > MAX_BLOB || BlobId::of(bytes) != *id {
            return Err(MediaError::Corrupt);
        }
        match self.read(id) {
            Ok(_) => return Ok(()),
            Err(MediaError::Io(e)) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
        let mut temp = tempfile::NamedTempFile::new_in(&self.root)?;
        temp.write_all(bytes)?;
        temp.as_file().sync_all()?;
        match temp.persist_noclobber(self.path(id)) {
            Ok(_) => {}
            Err(e) if e.error.kind() == io::ErrorKind::AlreadyExists => {
                self.read(id)?;
            }
            Err(e) => return Err(e.error.into()),
        }
        self.read(id)?;
        Ok(())
    }
}
/// Two configured local directories, not two independent internet operators.
/// Files are staged; the caller must moderate and authorize before public serving.
pub struct MirroredMedia {
    primary: LocalStore,
    secondary: LocalStore,
}
impl MirroredMedia {
    pub fn open(a: impl AsRef<Path>, b: impl AsRef<Path>) -> Result<Self, MediaError> {
        let primary = LocalStore::open(a.as_ref())?;
        let secondary = LocalStore::open(b.as_ref())?;
        if primary.root == secondary.root {
            return Err(MediaError::SameRoot);
        }
        Ok(Self { primary, secondary })
    }
    /// Success only when both normalized variants are verified on both stores.
    /// A failed operation may leave a valid staged blob behind for later retry.
    pub fn store_photo(&self, p: &PreparedPhoto) -> Result<PhotoManifest, MediaError> {
        for store in [&self.primary, &self.secondary] {
            store.put(&p.manifest.main, &p.main)?;
            store.put(&p.manifest.thumbnail, &p.thumbnail)?;
        }
        Ok(p.manifest.clone())
    }
    pub fn fetch(&self, id: &BlobId) -> Result<Vec<u8>, MediaError> {
        self.primary
            .read(id)
            .or_else(|_| self.secondary.read(id))
            .map_err(|_| MediaError::Unavailable)
    }
    /// Accept an already signed, content-addressed JPEG into the isolated federation lab.
    /// No public content approval is implied.
    pub fn stage_federated_jpeg(&self, id: &BlobId, bytes: &[u8]) -> Result<(), MediaError> {
        Self::validate_federated_jpeg(id, bytes)?;
        self.primary.put(id, bytes)?;
        self.secondary.put(id, bytes)?;
        Ok(())
    }
    pub fn validate_federated_jpeg(id: &BlobId, bytes: &[u8]) -> Result<(), MediaError> {
        if bytes.is_empty()
            || bytes.len() > MAX_BLOB
            || BlobId::of(bytes) != *id
            || image::guess_format(bytes).ok() != Some(ImageFormat::Jpeg)
        {
            return Err(MediaError::Corrupt);
        }
        let mut reader = ImageReader::with_format(Cursor::new(bytes), ImageFormat::Jpeg);
        let mut limits = Limits::default();
        limits.max_image_width = Some(1600);
        limits.max_image_height = Some(1600);
        limits.max_alloc = Some(32 * 1024 * 1024);
        reader.limits(limits);
        let decoder = reader.into_decoder()?;
        let (w, h) = decoder.dimensions();
        if w == 0 || h == 0 || w > 1600 || h > 1600 {
            return Err(MediaError::Limit);
        }
        let _ = DynamicImage::from_decoder(decoder)?;
        Ok(())
    }
    /// Verify both replica copies and bounded JPEG decoding, not merely the file name.
    pub fn verify_replica_jpeg(&self, id: &BlobId) -> Result<(), MediaError> {
        let a = self.primary.read(id)?;
        let b = self.secondary.read(id)?;
        if a != b {
            return Err(MediaError::Corrupt);
        }
        Self::validate_federated_jpeg(id, &a)
    }
    /// Repair absent copies only; never overwrite a corrupt or unexpected local file.
    pub fn repair_missing(&self, id: &BlobId) -> Result<(), MediaError> {
        let bytes = self.fetch(id)?;
        self.primary.put(id, &bytes)?;
        self.secondary.put(id, &bytes)?;
        Ok(())
    }
}
