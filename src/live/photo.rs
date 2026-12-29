use super::*;
use syna::core::Bitmap;
use zune_jpeg::{
    JpegDecoder,
    zune_core::{bytestream::ZCursor, colorspace::ColorSpace, options::DecoderOptions},
};

use grammers_client::media::{Document as TgDocument, Media, Photo as TgPhoto, PhotoSize};
use matrix_sdk::ruma::events::room::MediaSource;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PhotoTarget {
    Viewer(u64),
    Avatar { room: u64, serial: u64 },
    Inline { id: u64, serial: u64 },
}

impl PhotoTarget {
    fn inline(self) -> bool {
        !matches!(self, Self::Viewer(_))
    }

    async fn deliver(
        self,
        sink: &Sink,
        cancel: &mut oneshot::Receiver<()>,
        load: impl Future<Output = Result<Bitmap>>,
    ) {
        let limit = Duration::from_secs(if self.inline() { 30 } else { 120 });
        tokio::select! {
            biased;
            _ = cancel => {}
            result = tokio::time::timeout(limit,load) => {
                let result = result.unwrap_or(Err("Photo request timed out"));
                let _ = sink.emit(Notice::Photo(self,result)).await;
            }
        }
    }

    async fn decode(self, data: Vec<u8>) -> Result<Bitmap> {
        tokio::task::spawn_blocking(move || {
            let bitmap = decode(data)?;
            Ok(if matches!(self, Self::Avatar { .. }) {
                avatars::circular(&bitmap)
            } else if self.inline() {
                crate::inline::thumbnail(&bitmap)
            } else {
                bitmap
            })
        })
        .await
        .map_err(|_| FORMAT)?
    }
}

pub struct Photo {
    pub room: u64,
    pub id: u64,
    pub generation: PhotoTarget,
    pub cancel: oneshot::Receiver<()>,
}
const MAX_BYTES: usize = 16 * 1024 * 1024;
const MAX_PIXELS: usize = 5_000_000;
pub(super) const MISSING: &str = "Photo unavailable";
const LARGE: &str = "Photo too large for preview";
const FORMAT: &str = "Cannot decode this photo";

fn decode(data: Vec<u8>) -> Result<Bitmap> {
    if data.len() > MAX_BYTES {
        return Err(LARGE);
    }
    if data.starts_with(b"\x89PNG\r\n\x1a\n") && data.len() >= 24 {
        let w = u32::from_be_bytes(data[16..20].try_into().unwrap()) as usize;
        let h = u32::from_be_bytes(data[20..24].try_into().unwrap()) as usize;
        if w.saturating_mul(h) > MAX_PIXELS {
            return Err(LARGE);
        }
        return syna_assets::decode_png(&data).map_err(|_| FORMAT);
    }
    if data.starts_with(b"RIFF") && data.get(8..12) == Some(b"WEBP") {
        let mut decoder =
            image_webp::WebPDecoder::new(std::io::Cursor::new(data)).map_err(|_| FORMAT)?;
        let (w, h) = decoder.dimensions();
        if w == 0 || h == 0 || w > 8192 || h > 8192 || (w as usize) * (h as usize) > MAX_PIXELS {
            return Err(LARGE);
        }
        decoder.set_memory_limit(MAX_BYTES * 4);
        let mut bytes = vec![0; decoder.output_buffer_size().ok_or(LARGE)?];
        decoder.read_image(&mut bytes).map_err(|_| FORMAT)?;
        let pixels = if decoder.has_alpha() {
            bytes
        } else {
            bytes
                .as_chunks::<3>()
                .0
                .iter()
                .flat_map(|rgb| [rgb[0], rgb[1], rgb[2], 255])
                .collect()
        };
        return Ok(Bitmap {
            width: w as u16,
            height: h as u16,
            pixels: pixels.into(),
        });
    }
    let opts = DecoderOptions::default()
        .set_max_width(8192)
        .set_max_height(8192)
        .jpeg_set_out_colorspace(ColorSpace::RGBA);
    let mut decoder = JpegDecoder::new_with_options(ZCursor::new(data), opts);
    decoder.decode_headers().map_err(|_| FORMAT)?;
    let (w, h) = decoder.dimensions().ok_or(FORMAT)?;
    if w.saturating_mul(h) > MAX_PIXELS {
        return Err(LARGE);
    }
    let pixels = decoder.decode().map_err(|_| FORMAT)?;
    if pixels.len() != w * h * 4 || w * h == 0 {
        return Err(FORMAT);
    }
    Ok(Bitmap {
        width: w as u16,
        height: h as u16,
        pixels: pixels.into(),
    })
}

// Prefer a native thumbnail close to the rendered resolution. A video,
// arbitrary attachment or animated sticker is never downloaded as an image.
fn dimensions_of(s: &PhotoSize) -> Option<(i32, i32)> {
    match s {
        PhotoSize::Size(p) => Some((p.width, p.height)),
        PhotoSize::Progressive(p) => Some((p.width, p.height)),
        PhotoSize::Cached(p) => Some((p.width, p.height)),
        _ => None,
    }
}

pub(super) fn dimensions(sizes: Vec<PhotoSize>) -> Option<(u32, u32)> {
    let (w, h) = dimensions_of(&rendition(sizes, true)?)?;
    Some((w as u32, h as u32))
}

fn rendition(sizes: Vec<PhotoSize>, inline: bool) -> Option<PhotoSize> {
    let desired: i32 = if inline { 640 } else { 1920 };
    sizes
        .into_iter()
        .filter_map(|s| {
            let (w, h) = dimensions_of(&s)?;
            if w <= 0
                || h <= 0
                || i64::from(w) * i64::from(h) > MAX_PIXELS as i64
                || s.size() > MAX_BYTES
            {
                return None;
            }
            Some(((w.max(h) - desired).unsigned_abs(), s))
        })
        .min_by_key(|(distance, _)| *distance)
        .map(|(_, s)| s)
}

fn still(document: &TgDocument) -> bool {
    matches!(
        document.mime_type(),
        Some("image/png" | "image/jpeg" | "image/webp")
    )
}

pub(super) fn document_preview(d: &TgDocument) -> bool {
    !d.is_spoiler()
        && d.raw.ttl_seconds.is_none()
        && (still(d) || rendition(d.thumbs(), true).is_some())
}

pub(super) fn web_photo(page: &grammers_client::media::WebPage) -> Option<TgPhoto> {
    let grammers_client::tl::enums::WebPage::Page(p) = &page.raw.webpage else {
        return None;
    };
    p.photo.clone().map(TgPhoto::from_raw)
}

impl Photo {
    pub(super) async fn telegram(
        self,
        sink: Sink,
        client: grammers_client::Client,
        peer: grammers_session::types::PeerRef,
    ) {
        let Self {
            id,
            generation,
            mut cancel,
            ..
        } = self;
        let load = async {
            if matches!(generation, PhotoTarget::Avatar { .. }) {
                use grammers_client::{
                    media::ChatPhoto,
                    tl::{enums::InputFileLocation, types::InputPeerPhotoFileLocation},
                };
                let picture = ChatPhoto {
                    raw: InputFileLocation::InputPeerPhotoFileLocation(
                        InputPeerPhotoFileLocation {
                            peer: peer.into(),
                            photo_id: id as i64,
                            big: false,
                        },
                    ),
                };
                let mut chunks = client.iter_download(&picture);
                let mut data = Vec::new();
                while let Some(bytes) = chunks.next().await.map_err(|_| MISSING)? {
                    if bytes.len() > MAX_BYTES - data.len() {
                        return Err(LARGE);
                    }
                    data.extend_from_slice(&bytes);
                }
                return generation.decode(data).await;
            }
            let item = client
                .get_messages_by_id(peer, &[id as i32])
                .await
                .map_err(|_| MISSING)?
                .pop()
                .flatten()
                .ok_or(MISSING)?;
            let media = match item.media().ok_or(MISSING)? {
                Media::Sticker(sticker) => Media::Document(sticker.document),
                Media::WebPage(page) => Media::Photo(web_photo(&page).ok_or(MISSING)?),
                media => media,
            };
            let (mut chunks, total) = match media {
                Media::Photo(p) if !p.is_spoiler() && p.ttl_seconds().is_none() => {
                    let image = rendition(p.thumbs(), generation.inline()).ok_or(MISSING)?;
                    (client.iter_download(&image), image.size())
                }
                Media::Document(d) if document_preview(&d) => {
                    let thumb = rendition(d.thumbs(), generation.inline());
                    if let Some(size) = thumb.filter(|_| generation.inline() || !still(&d)) {
                        (client.iter_download(&size), size.size())
                    } else if still(&d) && d.size().is_some_and(|n| n <= MAX_BYTES) {
                        (client.iter_download(&d), d.size().unwrap_or(0))
                    } else {
                        return Err(MISSING);
                    }
                }
                _ => return Err(MISSING),
            };
            let mut data = Vec::new();
            while let Some(bytes) = chunks.next().await.map_err(|_| MISSING)? {
                if bytes.len() > MAX_BYTES - data.len() {
                    return Err(LARGE);
                }
                data.extend_from_slice(&bytes);
                if !generation.inline() {
                    sink.emit(Notice::Download(generation, data.len(), total))
                        .await?;
                }
            }
            generation.decode(data).await
        };
        generation.deliver(&sink, &mut cancel, load).await;
    }

    pub(super) fn matrix(
        self,
        sink: Sink,
        client: matrix_sdk::Client,
        source: MediaSource,
        thumbnail: Option<MediaSource>,
    ) {
        use matrix_sdk::media::{MediaFormat, MediaRequestParameters};
        let Self {
            generation,
            mut cancel,
            ..
        } = self;
        tokio::spawn(async move {
            let load = async {
                let media = client.media();
                let (source, format) = match (generation.inline(), thumbnail) {
                    _ if matches!(generation, PhotoTarget::Avatar { .. }) => (
                        source,
                        MediaFormat::Thumbnail(matrix_sdk::media::MediaThumbnailSettings::new(
                            96u32.into(),
                            96u32.into(),
                        )),
                    ),
                    (true, Some(thumb)) => (thumb, MediaFormat::File),
                    (true, None) if matches!(source, MediaSource::Plain(_)) => (
                        source,
                        MediaFormat::Thumbnail(matrix_sdk::media::MediaThumbnailSettings::new(
                            640u32.into(),
                            480u32.into(),
                        )),
                    ),
                    _ => (source, MediaFormat::File),
                };
                let req = MediaRequestParameters { source, format };
                let progress = eyeball::SharedObservable::new(Default::default());
                let download = async {
                    media
                        .get_media_content(&req, false)
                        .with_recv_progress_observable(progress.clone())
                        .await
                };
                tokio::pin!(download);
                let mut tick = tokio::time::interval(Duration::from_millis(200));
                let data = loop {
                    tokio::select! {
                        result = &mut download => break result.map_err(|_| MISSING)?,
                        _ = tick.tick() => {
                            let p = progress.get();
                            if p.total.max(p.current) > MAX_BYTES {
                                return Err(LARGE);
                            }
                            if !generation.inline() {
                                sink.emit(Notice::Download(generation, p.current, p.total)).await?;
                            }
                        }
                    }
                };
                generation.decode(data).await
            };
            generation.deliver(&sink, &mut cancel, load).await;
        });
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn telegram_chooses_a_smaller_rendition_for_inline_images() {
        use grammers_client::tl::{enums as e, types as t};
        let photo = TgPhoto::from_raw(e::Photo::Photo(t::Photo {
            id: 10,
            has_stickers: false,
            access_hash: 0,
            file_reference: vec![],
            date: 0,
            video_sizes: None,
            dc_id: 1,
            sizes: [
                ("s", 80),
                ("m", 320),
                ("x", 800),
                ("y", 1280),
                ("large", 6000),
            ]
            .into_iter()
            .map(|(kind, length)| {
                e::PhotoSize::Size(t::PhotoSize {
                    r#type: kind.into(),
                    w: length,
                    h: length / 2,
                    size: 100,
                })
            })
            .collect(),
        }));
        assert_eq!(dimensions(photo.thumbs()), Some((800, 400)));
        assert_eq!(rendition(photo.thumbs(), false).unwrap().photo_type(), "y");
        assert!(rendition(vec![], true).is_none());
    }

    #[test]
    fn webp_stickers_decode_to_rgba() {
        let mut encoded = vec![];
        image_webp::WebPEncoder::new(&mut encoded)
            .encode(&[5, 10, 20], 1, 1, image_webp::ColorType::Rgb8)
            .unwrap();
        let bitmap = decode(encoded).unwrap();
        assert_eq!(&*bitmap.pixels, &[5, 10, 20, 255]);
    }

    #[test]
    fn bounded_image_preview() {
        let mut bytes = include_bytes!("../../assets/postcard.png").to_vec();
        assert!(decode(bytes.clone()).is_ok());
        bytes[16..24].fill(255);
        assert!(matches!(decode(bytes), Err(LARGE)));
        assert!(decode(vec![0; 30]).is_err());
    }
}
