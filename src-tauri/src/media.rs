use crate::{
    fail,
    net::{Fetch, Network, IMAGE_LIMIT},
    Result,
};
use ::nostr::{EventBuilder, JsonUtil, Keys, Kind, Tag};
use base64::{engine::general_purpose::STANDARD, Engine};
use image::ImageDecoder;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    io::{Cursor, Read, Write},
    path::{Path, PathBuf},
};

const CACHE_LIMIT: u64 = 1024 * 1024 * 1024;
const PREVIEW_LIMIT: u64 = 1024 * 1024;
pub(crate) fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn decode(bytes: &[u8]) -> Result<image::DynamicImage> {
    if bytes.len() > IMAGE_LIMIT {
        return Err(fail("Image exceeds 16 MiB"));
    }
    let format = image::guess_format(bytes)
        .map_err(|_| fail("Unknown image format; only JPEG, PNG and WebP are supported"))?;
    if !matches!(
        format,
        image::ImageFormat::Png | image::ImageFormat::Jpeg | image::ImageFormat::WebP
    ) {
        return Err(fail(
            "Unsupported image format; SVG/animated documents are never uploaded",
        ));
    }
    let mut reader = image::ImageReader::with_format(Cursor::new(bytes), format);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(256 * 1024 * 1024);
    reader.limits(limits);
    let mut decoder = reader
        .into_decoder()
        .map_err(|_| fail("Invalid or oversized image"))?;
    let orientation = decoder
        .orientation()
        .map_err(|_| fail("Invalid image orientation metadata"))?;
    let mut decoded =
        image::DynamicImage::from_decoder(decoder).map_err(|_| fail("Image decode failed"))?;
    decoded.apply_orientation(orientation);
    Ok(decoded)
}
pub(crate) fn sanitize(bytes: &[u8]) -> Result<(Vec<u8>, String)> {
    let image = decode(bytes)?;
    let mut out = Cursor::new(Vec::new());
    let extension = if image.color().has_alpha() {
        "png"
    } else {
        "jpg"
    };
    if extension == "png" {
        image::DynamicImage::ImageRgba8(image.to_rgba8())
            .write_to(&mut out, image::ImageFormat::Png)
            .map_err(|_| fail("Cannot encode sanitized PNG"))?;
    } else {
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 90)
            .encode_image(&image::DynamicImage::ImageRgb8(image.to_rgb8()))
            .map_err(|_| fail("Cannot encode sanitized JPEG"))?;
    }
    if out.get_ref().len() > IMAGE_LIMIT {
        return Err(fail("Sanitized image exceeds 16 MiB"));
    }
    Ok((out.into_inner(), extension.into()))
}
pub(crate) fn thumbnail(bytes: &[u8]) -> Result<String> {
    let image = decode(bytes)?.thumbnail(480, 320);
    let mut out = Cursor::new(Vec::new());
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 75)
        .encode_image(&image::DynamicImage::ImageRgb8(image.to_rgb8()))
        .map_err(|_| fail("Cannot encode thumbnail"))?;
    Ok(format!(
        "data:image/jpeg;base64,{}",
        STANDARD.encode(out.into_inner())
    ))
}
pub(crate) fn fetch_preview<F: Fetch>(
    source: &str,
    network: impl FnOnce(&url::Url) -> Result<F>,
) -> Result<String> {
    let url = crate::net::https_url(source)?;
    let reply = network(&url)?.get(&url, IMAGE_LIMIT)?;
    thumbnail(&reply.body)
}

pub(crate) fn preview_error(error: &crate::Error) -> String {
    let message = error.to_string().to_ascii_lowercase();
    // Never return remote text, URLs, credentials or local filesystem paths to the UI.
    if message.contains("robots") {
        "The source blocks this cover via robots.txt. Choose another cover or ask the website owner to allow access."
    } else if ["image", "decode", "format", "thumbnail"].iter().any(|word| message.contains(word)) {
        "The cover could not be decoded as a supported JPEG, PNG or WebP image within size limits. Replace the cover and retry."
    } else {
        "The cover could not be downloaded safely. Check source access and your connection, then retry or replace the cover."
    }.into()
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct ImageJob {
    pub digest: String,
    pub extension: String,
    pub size: usize,
    pub url: String,
}
impl ImageJob {
    fn file(&self) -> String {
        format!("{}.{}", self.digest, self.extension)
    }
}
pub(crate) struct Cache {
    root: PathBuf,
}
impl Cache {
    pub(crate) fn new(root: impl AsRef<Path>) -> Result<Self> {
        std::fs::create_dir_all(&root)?;
        Ok(Self {
            root: root.as_ref().to_owned(),
        })
    }
    fn save(&self, name: &str, bytes: &[u8]) -> Result<()> {
        let mut file = tempfile::NamedTempFile::new_in(&self.root)?;
        file.write_all(bytes)?;
        file.as_file().sync_all()?;
        file.persist(self.root.join(name))
            .map_err(|_| fail("Cannot atomically cache image"))?;
        Ok(())
    }
    fn space(&self, needed: usize, protected: &HashSet<String>) -> Result<()> {
        let mut entries = Vec::new();
        let mut total = 0;
        for entry in std::fs::read_dir(&self.root)? {
            let entry = entry?;
            let meta = entry.metadata()?;
            if !meta.is_file() {
                continue;
            }
            total += meta.len();
            entries.push((meta.modified().ok(), entry.path(), meta.len()));
        }
        entries.sort_by_key(|e| e.0);
        for (_, path, size) in entries {
            if total + needed as u64 <= CACHE_LIMIT {
                return Ok(());
            }
            let name = path.file_name().unwrap().to_string_lossy();
            if protected.iter().any(|digest| name.starts_with(digest)) {
                continue;
            }
            std::fs::remove_file(path)?;
            total -= size;
        }
        if total + needed as u64 > CACHE_LIMIT {
            return Err(fail("Image cache is full (1 GiB); pending approved images are protected. Finish or resolve pending deliveries first"));
        }
        Ok(())
    }
    pub(crate) fn read(&self, job: &ImageJob) -> Result<Vec<u8>> {
        let bytes = std::fs::read(self.root.join(job.file()))?;
        if bytes.len() != job.size || hash(&bytes) != job.digest {
            return Err(fail("Cached approved image is missing or corrupted"));
        }
        Ok(bytes)
    }
    pub(crate) fn prepare(
        &self,
        source: &str,
        blossom: &str,
        protected: &HashSet<String>,
    ) -> Result<ImageJob> {
        let source_key = format!("source-{}.json", hash(source.as_bytes()));
        if let Ok(bytes) = std::fs::read(self.root.join(&source_key)) {
            if let Ok(mut job) = serde_json::from_slice::<ImageJob>(&bytes) {
                if self.read(&job).is_ok() {
                    job.url = format!("{}/{}", blossom.trim_end_matches('/'), job.file());
                    return Ok(job);
                }
            }
        }
        let url = crate::net::https_url(source)?;
        let reply = Network::for_url(&url)?.get(&url, IMAGE_LIMIT)?;
        let (bytes, extension) = sanitize(&reply.body)?;
        self.store_prepared(&source_key, blossom, bytes, extension, protected)
    }
    #[cfg(any(feature = "desktop", test))]
    pub(crate) fn prepare_picture(
        &self,
        path: &Path,
        blossom: &str,
        protected: &HashSet<String>,
    ) -> Result<(ImageJob, String)> {
        let root = crate::net::https_url(blossom)?;
        if root.path() != "/" || root.query().is_some() {
            return Err(fail("Blossom must be a public HTTPS server root"));
        }
        if !std::fs::symlink_metadata(path)
            .map_err(|_| fail("Cannot inspect the selected profile image"))?
            .file_type()
            .is_file()
        {
            return Err(fail(
                "Choose a regular local image file, not a link or device",
            ));
        }
        let file = std::fs::File::open(path).map_err(|_| {
            fail("Cannot open the selected profile image; choose a readable local file")
        })?;
        let metadata = file
            .metadata()
            .map_err(|_| fail("Cannot inspect the selected profile image"))?;
        if !metadata.is_file() {
            return Err(fail("Choose a regular local image file"));
        }
        if metadata.len() > IMAGE_LIMIT as u64 {
            return Err(fail("Image exceeds 16 MiB"));
        }
        let mut bytes = Vec::new();
        file.take(IMAGE_LIMIT as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| fail("Cannot read the selected profile image"))?;
        let (bytes, extension) = sanitize(&bytes)?;
        let preview = thumbnail(&bytes)?;
        let job = self.store_prepared(
            "source-profile-picture.json",
            root.as_str(),
            bytes,
            extension,
            protected,
        )?;
        Ok((job, preview))
    }
    fn store_prepared(
        &self,
        source_key: &str,
        blossom: &str,
        bytes: Vec<u8>,
        extension: String,
        protected: &HashSet<String>,
    ) -> Result<ImageJob> {
        let mut job = ImageJob {
            digest: hash(&bytes),
            extension,
            size: bytes.len(),
            url: String::new(),
        };
        job.url = format!("{}/{}", blossom.trim_end_matches('/'), job.file());
        self.space(bytes.len() + 4096, protected)?;
        self.save(&job.file(), &bytes)?;
        self.save(source_key, &serde_json::to_vec(&job)?)?;
        Ok(job)
    }
    #[cfg(test)]
    pub(crate) fn test_image(&self, bytes: Vec<u8>) -> ImageJob {
        self.store_prepared(
            "source-test.json",
            "https://blossom.vastgoed.net",
            bytes,
            "jpg".into(),
            &HashSet::new(),
        )
        .unwrap()
    }
    pub(crate) fn cached_preview(&self, source: &str) -> Option<String> {
        let key = format!("thumb-{}.jpg", hash(source.as_bytes()));
        let mut bytes = Vec::new();
        std::fs::File::open(self.root.join(key))
            .ok()?
            .take(PREVIEW_LIMIT + 1)
            .read_to_end(&mut bytes)
            .ok()?;
        if bytes.len() as u64 > PREVIEW_LIMIT {
            return None;
        }
        let mut reader =
            image::ImageReader::with_format(Cursor::new(&bytes), image::ImageFormat::Jpeg);
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(480);
        limits.max_image_height = Some(320);
        limits.max_alloc = Some(8 * 1024 * 1024);
        reader.limits(limits);
        reader.decode().ok()?;
        Some(format!("data:image/jpeg;base64,{}", STANDARD.encode(bytes)))
    }
    pub(crate) fn cached_preview_for(&self, source: &str, rendition: &str) -> Option<String> {
        let provenance = std::fs::read(
            self.root
                .join(format!("thumb-{}.json", hash(source.as_bytes()))),
        );
        match provenance {
            Ok(bytes) => {
                let (stored, digest): (String, String) = serde_json::from_slice(&bytes).ok()?;
                let preview = self.cached_preview(source)?;
                (stored == rendition && digest == hash(preview.as_bytes())).then_some(preview)
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound && source == rendition => {
                self.cached_preview(source)
            }
            _ => None,
        }
    }
    pub(crate) fn store_preview_for(
        &self,
        source: &str,
        rendition: &str,
        preview: &str,
        protected: &HashSet<String>,
    ) -> Result<()> {
        // A thumbnail can never create a publication source-*.json cache entry.
        // Bind the bytes as well as the URL, so an interrupted two-file replacement
        // cannot serve an old rendition with new provenance (or the reverse).
        self.space(preview.len() + 4096, protected)?;
        self.save(
            &format!("thumb-{}.json", hash(source.as_bytes())),
            &serde_json::to_vec(&(rendition, hash(preview.as_bytes())))?,
        )?;
        self.store_preview(source, preview, protected)
    }
    #[cfg(test)]
    pub(crate) fn preview_using<F: Fetch>(
        &self,
        source: &str,
        protected: &HashSet<String>,
        network: impl FnOnce(&url::Url) -> Result<F>,
    ) -> Result<String> {
        if let Some(preview) = self.cached_preview(source) {
            return Ok(preview);
        }
        let preview = fetch_preview(source, network)?;
        self.store_preview(source, &preview, protected)?;
        Ok(preview)
    }
    pub(crate) fn store_preview(
        &self,
        source: &str,
        preview: &str,
        protected: &HashSet<String>,
    ) -> Result<()> {
        let bytes = STANDARD
            .decode(
                preview
                    .strip_prefix("data:image/jpeg;base64,")
                    .ok_or_else(|| fail("Invalid thumbnail"))?,
            )
            .map_err(|_| fail("Invalid thumbnail"))?;
        self.space(bytes.len(), protected)?;
        let key = format!("thumb-{}.jpg", hash(source.as_bytes()));
        self.save(&key, &bytes)
    }
}

pub(crate) trait Uploader: Send {
    fn upload(&mut self, root: &str, job: &ImageJob, bytes: &[u8], keys: &Keys) -> Result<()>;
}
pub(crate) struct LiveUploader;
pub(crate) fn authorization(job: &ImageJob, keys: &Keys) -> Result<String> {
    let tags = [["t", "upload"], ["x", job.digest.as_str()]]
        .into_iter()
        .map(|t| Tag::parse(t).map_err(|_| fail("Invalid upload tag")))
        .collect::<Result<Vec<_>>>()?;
    let expiry = Tag::parse(["expiration", &(crate::now() + 300).to_string()])
        .map_err(|_| fail("Invalid expiration tag"))?;
    let event = EventBuilder::new(Kind::Custom(24242), "Upload approved CC0-1.0 image")
        .tags(tags)
        .tag(expiry)
        .sign_with_keys(keys)
        .map_err(|_| fail("Cannot sign upload authorization"))?;
    Ok(format!("Nostr {}", STANDARD.encode(event.as_json())))
}
trait BlobHttp {
    fn put(
        &mut self,
        url: &url::Url,
        authorization: &str,
        mime: &str,
        bytes: &[u8],
    ) -> Result<Value>;
    fn get(&mut self, url: &url::Url) -> Result<Vec<u8>>;
}
#[derive(Default)]
struct LiveHttp {
    #[cfg(test)]
    mock: Option<std::net::SocketAddr>,
}
impl LiveHttp {
    fn client(&self, url: &url::Url) -> Result<(reqwest::blocking::Client, url::Url)> {
        #[cfg(test)]
        if let Some(address) = self.mock {
            let mut target = url::Url::parse(&format!("http://{address}")).unwrap();
            target.set_path(url.path());
            return Ok((
                reqwest::blocking::Client::builder()
                    .no_proxy()
                    .timeout(std::time::Duration::from_secs(3))
                    .build()
                    .unwrap(),
                target,
            ));
        }
        Ok((crate::net::pinned_client(url)?, url.clone()))
    }
}
fn response_bytes(response: reqwest::blocking::Response, cap: usize) -> Result<Vec<u8>> {
    if !response.status().is_success() {
        return Err(fail(format!("Blossom HTTP {}", response.status().as_u16())));
    }
    let mut bytes = Vec::new();
    response
        .take(cap as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| fail("Incomplete Blossom response"))?;
    if bytes.len() > cap {
        return Err(fail("Blossom response exceeds size limit"));
    }
    Ok(bytes)
}
impl BlobHttp for LiveHttp {
    fn put(
        &mut self,
        url: &url::Url,
        authorization: &str,
        mime: &str,
        bytes: &[u8],
    ) -> Result<Value> {
        let (client, target) = self.client(url)?;
        let response = client
            .put(target)
            .header("Authorization", authorization)
            .header("Content-Type", mime)
            .body(bytes.to_vec())
            .send()
            .map_err(|_| fail("Blossom upload failed"))?;
        serde_json::from_slice(&response_bytes(response, 64 * 1024)?)
            .map_err(|_| fail("Invalid Blossom descriptor"))
    }
    fn get(&mut self, url: &url::Url) -> Result<Vec<u8>> {
        let (client, target) = self.client(url)?;
        let response = client
            .get(target)
            .send()
            .map_err(|_| fail("Cannot retrieve uploaded image"))?;
        response_bytes(response, IMAGE_LIMIT)
    }
}
fn upload(
    http: &mut dyn BlobHttp,
    root: &str,
    job: &ImageJob,
    bytes: &[u8],
    keys: &Keys,
) -> Result<()> {
    if hash(bytes) != job.digest || bytes.len() != job.size {
        return Err(fail("Approved image bytes changed"));
    }
    let root = crate::net::https_url(root)?;
    let expected = format!("{}/{}", root.as_str().trim_end_matches('/'), job.file());
    if job.url != expected {
        return Err(fail("Approved Blossom URL changed; review is required"));
    }
    let mime = if job.extension == "png" {
        "image/png"
    } else {
        "image/jpeg"
    };
    let descriptor = http.put(
        &root
            .join("/upload")
            .map_err(|_| fail("Invalid Blossom root"))?,
        &authorization(job, keys)?,
        mime,
        bytes,
    )?;
    if descriptor["sha256"] != job.digest
        || descriptor["size"].as_u64() != Some(job.size as u64)
        || descriptor["url"] != job.url
    {
        return Err(fail(
            "Blossom digest, size or URL does not match the approved file",
        ));
    }
    let retrieved = http.get(&crate::net::https_url(&job.url)?)?;
    if retrieved != bytes || hash(&retrieved) != job.digest {
        return Err(fail("Blossom retrieval differs from approved bytes"));
    }
    Ok(())
}
impl Uploader for LiveUploader {
    fn upload(&mut self, root: &str, job: &ImageJob, bytes: &[u8], keys: &Keys) -> Result<()> {
        upload(&mut LiveHttp::default(), root, job, bytes, keys)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rendition_provenance_binds_exact_bytes_without_crossing_publication_cache() {
        let directory = tempfile::tempdir().unwrap();
        let cache = Cache::new(directory.path()).unwrap();
        let source = "https://agency.be/original.jpg?signature=original";
        let rendition = "https://cdn.agency.be/small.jpg?signature=small";
        let mut bytes = Cursor::new(Vec::new());
        image::DynamicImage::new_rgb8(5, 3)
            .write_to(&mut bytes, image::ImageFormat::Jpeg)
            .unwrap();
        let publication = cache
            .store_prepared(
                &format!("source-{}.json", hash(source.as_bytes())),
                "https://blossom.agency.be",
                bytes.get_ref().clone(),
                "jpg".into(),
                &HashSet::new(),
            )
            .unwrap();
        let preview = thumbnail(bytes.get_ref()).unwrap();
        cache
            .store_preview_for(source, rendition, &preview, &HashSet::new())
            .unwrap();
        assert_eq!(
            cache.cached_preview_for(source, rendition),
            Some(preview.clone())
        );
        assert!(cache.cached_preview_for(source, source).is_none());
        assert!(cache.cached_preview_for(rendition, rendition).is_none());
        let reused = cache
            .prepare(source, "https://other-blossom.agency.be", &HashSet::new())
            .unwrap();
        assert_eq!(reused.digest, publication.digest);
        assert_eq!(cache.read(&reused).unwrap(), *bytes.get_ref());
        // Simulate interruption between provenance and thumbnail replacement.
        cache
            .save(
                &format!("thumb-{}.json", hash(source.as_bytes())),
                &serde_json::to_vec(&(rendition, "different-digest")).unwrap(),
            )
            .unwrap();
        assert!(cache.cached_preview_for(source, rendition).is_none());
        assert_eq!(cache.read(&publication).unwrap(), *bytes.get_ref());
    }
    #[test]
    fn profile_picture_preparation_uses_real_bytes_sanitized_cache_and_bounded_local_reads() {
        let dir = tempfile::tempdir().unwrap();
        let cache = Cache::new(dir.path().join("cache")).unwrap();
        let path = dir.path().join("misleading.svg");
        for format in [
            image::ImageFormat::Png,
            image::ImageFormat::Jpeg,
            image::ImageFormat::WebP,
        ] {
            let mut input = Cursor::new(Vec::new());
            image::DynamicImage::new_rgb8(5, 3)
                .write_to(&mut input, format)
                .unwrap();
            std::fs::write(&path, input.get_ref()).unwrap();
            let (job, preview) = cache
                .prepare_picture(&path, "https://pictures.agency.be/", &HashSet::new())
                .unwrap();
            let clean = cache.read(&job).unwrap();
            let decoded = image::load_from_memory(&clean).unwrap();
            assert_eq!((decoded.width(), decoded.height()), (5, 3));
            assert_eq!(
                job.url,
                format!("https://pictures.agency.be/{}.jpg", hash(&clean))
            );
            assert!(preview.starts_with("data:image/jpeg;base64,"));
            assert!(!preview.contains(&path.to_string_lossy().to_string()));
        }
        for bytes in [
            b"<svg xmlns='http://www.w3.org/2000/svg'/>".as_slice(),
            b"\x89PNG\r\n\x1a\ntruncated",
            b"GIF89a",
        ] {
            std::fs::write(&path, bytes).unwrap();
            assert!(cache
                .prepare_picture(&path, "https://pictures.agency.be", &HashSet::new())
                .is_err());
        }
        let mut wide = Cursor::new(Vec::new());
        image::DynamicImage::new_rgb8(8193, 1)
            .write_to(&mut wide, image::ImageFormat::Png)
            .unwrap();
        std::fs::write(&path, wide.get_ref()).unwrap();
        assert!(cache
            .prepare_picture(&path, "https://pictures.agency.be", &HashSet::new())
            .is_err());
        std::fs::File::create(&path)
            .unwrap()
            .set_len(IMAGE_LIMIT as u64 + 1)
            .unwrap();
        assert_eq!(
            cache
                .prepare_picture(&path, "https://pictures.agency.be", &HashSet::new())
                .unwrap_err()
                .to_string(),
            "Image exceeds 16 MiB"
        );
        assert!(cache
            .prepare_picture(dir.path(), "https://pictures.agency.be", &HashSet::new())
            .is_err());
        for root in [
            "https://127.0.0.1",
            "https://user:password@pictures.agency.be",
            "http://pictures.agency.be",
            "https://pictures.agency.be/path",
            "https://pictures.agency.be/?token=secret",
        ] {
            assert!(cache.prepare_picture(&path, root, &HashSet::new()).is_err());
        }
        #[cfg(unix)]
        {
            let link = dir.path().join("link.jpg");
            std::os::unix::fs::symlink(&path, &link).unwrap();
            assert!(cache
                .prepare_picture(&link, "https://pictures.agency.be", &HashSet::new())
                .unwrap_err()
                .to_string()
                .contains("not a link"));
        }
    }
    #[test]
    fn cached_previews_validate_bytes_and_corrupt_entries_can_be_replaced() {
        struct ImageFetch(Vec<u8>);
        impl Fetch for ImageFetch {
            fn get(&mut self, url: &url::Url, limit: usize) -> Result<crate::net::Reply> {
                assert_eq!(limit, IMAGE_LIMIT);
                Ok(crate::net::Reply {
                    url: url.clone(),
                    body: self.0.clone(),
                })
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let cache = Cache::new(dir.path()).unwrap();
        let source = "https://agency.be/cover.jpg";
        let key = format!("thumb-{}.jpg", hash(source.as_bytes()));
        assert!(cache.cached_preview(source).is_none());
        for bytes in [
            b"corrupt JPEG".to_vec(),
            vec![0; PREVIEW_LIMIT as usize + 1],
        ] {
            cache.save(&key, &bytes).unwrap();
            assert!(cache.cached_preview(source).is_none());
        }
        let mut oversized = Cursor::new(Vec::new());
        image::DynamicImage::new_rgb8(481, 320)
            .write_to(&mut oversized, image::ImageFormat::Jpeg)
            .unwrap();
        cache.save(&key, oversized.get_ref()).unwrap();
        assert!(cache.cached_preview(source).is_none());
        assert!(cache
            .preview_using(source, &HashSet::new(), |_| -> Result<ImageFetch> {
                Err(fail("Temporary network failure"))
            })
            .is_err());
        assert!(cache.cached_preview(source).is_none());
        let preview = cache
            .preview_using(source, &HashSet::new(), |url| {
                assert_eq!(url.as_str(), source);
                Ok(ImageFetch(oversized.get_ref().clone()))
            })
            .unwrap();
        assert_eq!(cache.cached_preview(source).as_ref(), Some(&preview));
        assert_eq!(
            cache
                .preview_using(source, &HashSet::new(), |_| -> Result<ImageFetch> {
                    panic!("Valid cached previews must not access the network")
                })
                .unwrap(),
            preview
        );
        assert!(cache
            .cached_preview("https://agency.be/other.jpg")
            .is_none());
        assert!(cache
            .preview_using(
                "https://127.0.0.1/cover.jpg",
                &HashSet::new(),
                |_| -> Result<ImageFetch> {
                    panic!("Unsafe URLs must be refused before constructing the network")
                }
            )
            .is_err());
    }
    #[test]
    fn jpeg_orientation_and_metadata_stripping() {
        let mut jpeg = Cursor::new(Vec::new());
        image::DynamicImage::new_rgb8(2, 3)
            .write_to(&mut jpeg, image::ImageFormat::Jpeg)
            .unwrap();
        let exif = b"Exif\0\0II\x2a\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\x06\0\0\0\0\0\0\0";
        let mut oriented = vec![0xff, 0xd8, 0xff, 0xe1];
        oriented.extend_from_slice(&((exif.len() + 2) as u16).to_be_bytes());
        oriented.extend_from_slice(exif);
        oriented.extend_from_slice(&jpeg.get_ref()[2..]);
        let (clean, extension) = sanitize(&oriented).unwrap();
        assert_eq!(extension, "jpg");
        let image = image::load_from_memory(&clean).unwrap();
        assert_eq!((image.width(), image.height()), (3, 2));
        assert!(!clean.windows(6).any(|w| w == b"Exif\0\0"));
        assert!(sanitize(b"<svg/>").is_err());
    }
    #[test]
    fn webp_and_transparency_and_thumbnail() {
        let mut webp = Cursor::new(Vec::new());
        image::DynamicImage::new_rgba8(40, 20)
            .write_to(&mut webp, image::ImageFormat::WebP)
            .unwrap();
        let (clean, ext) = sanitize(webp.get_ref()).unwrap();
        assert_eq!(ext, "png");
        assert!(thumbnail(&clean)
            .unwrap()
            .starts_with("data:image/jpeg;base64,"));
    }
    #[test]
    fn upload_exact_authorization_and_retrieval() {
        struct Http {
            bytes: Vec<u8>,
            job: ImageJob,
            corrupt: bool,
        }
        impl BlobHttp for Http {
            fn put(&mut self, _: &url::Url, auth: &str, _: &str, bytes: &[u8]) -> Result<Value> {
                let event = ::nostr::Event::from_json(
                    STANDARD
                        .decode(auth.strip_prefix("Nostr ").unwrap())
                        .unwrap(),
                )
                .unwrap();
                event.verify().unwrap();
                assert_eq!(event.kind, Kind::Custom(24242));
                assert!(crate::nostr::tags(&event).contains(&vec!["x".into(), hash(bytes)]));
                assert_eq!(bytes, self.bytes);
                Ok(
                    serde_json::json!({"url":self.job.url,"sha256":self.job.digest,"size":self.job.size}),
                )
            }
            fn get(&mut self, _: &url::Url) -> Result<Vec<u8>> {
                Ok(if self.corrupt {
                    vec![1]
                } else {
                    self.bytes.clone()
                })
            }
        }
        let bytes = vec![1, 2, 3];
        let job = ImageJob {
            digest: hash(&bytes),
            extension: "jpg".into(),
            size: bytes.len(),
            url: format!("https://blossom.vastgoed.net/{}.jpg", hash(&bytes)),
        };
        let mut http = Http {
            bytes: bytes.clone(),
            job: job.clone(),
            corrupt: false,
        };
        upload(
            &mut http,
            "https://blossom.vastgoed.net",
            &job,
            &bytes,
            &Keys::generate(),
        )
        .unwrap();
        http.corrupt = true;
        assert!(upload(
            &mut http,
            "https://blossom.vastgoed.net",
            &job,
            &bytes,
            &Keys::generate()
        )
        .is_err());
    }
    #[test]
    fn native_http_put_authorization_descriptor_and_public_retrieval() {
        use std::{net::TcpListener, time::Duration};
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let bytes = vec![1, 2, 3, 4];
        let job = ImageJob {
            digest: hash(&bytes),
            extension: "jpg".into(),
            size: bytes.len(),
            url: format!("https://blossom.vastgoed.net/{}.jpg", hash(&bytes)),
        };
        let expected = job.clone();
        let approved = bytes.clone();
        let keys = Keys::generate();
        let public = keys.public_key();
        let server = std::thread::spawn(move || {
            for put in [true, false] {
                let (mut stream, _) = listener.accept().unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(3)))
                    .unwrap();
                let mut header = Vec::new();
                let mut b = [0; 1];
                while !header.ends_with(b"\r\n\r\n") {
                    stream.read_exact(&mut b).unwrap();
                    header.push(b[0]);
                }
                let header = String::from_utf8(header).unwrap();
                let response = if put {
                    assert!(header.starts_with("PUT /upload HTTP/1.1"));
                    let auth = header
                        .lines()
                        .find_map(|s| {
                            s.split_once(':')
                                .filter(|(k, _)| k.eq_ignore_ascii_case("authorization"))
                                .map(|(_, v)| v.trim())
                        })
                        .unwrap();
                    let event = ::nostr::Event::from_json(
                        STANDARD
                            .decode(auth.strip_prefix("Nostr ").unwrap())
                            .unwrap(),
                    )
                    .unwrap();
                    event.verify().unwrap();
                    assert_eq!(event.pubkey, public);
                    assert_eq!(event.kind, Kind::Custom(24242));
                    assert!(crate::nostr::tags(&event)
                        .contains(&vec!["x".into(), expected.digest.clone()]));
                    let mut body = vec![0; approved.len()];
                    stream.read_exact(&mut body).unwrap();
                    assert_eq!(body, approved);
                    serde_json::to_vec(&serde_json::json!({"url":expected.url,"size":expected.size,"sha256":expected.digest})).unwrap()
                } else {
                    assert!(header.starts_with(&format!("GET /{}.jpg HTTP/1.1", expected.digest)));
                    approved.clone()
                };
                write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    response.len()
                )
                .unwrap();
                stream.write_all(&response).unwrap();
            }
        });
        upload(
            &mut LiveHttp {
                mock: Some(address),
            },
            "https://blossom.vastgoed.net",
            &job,
            &bytes,
            &keys,
        )
        .unwrap();
        server.join().unwrap();
    }
}
