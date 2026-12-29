use std::fs::File;
use std::io::{self, BufReader, Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::Arc;

use crate::port::{
    AttachmentBlob, AttachmentMeta, AttachmentReadLimits, AttachmentReader, MatroskaError,
    MatroskaFailure,
};

const ID_EBML: u32 = 0x1A45_DFA3;
const ID_SEGMENT: u32 = 0x1853_8067;
const ID_SEEK_HEAD: u32 = 0x114D_9B74;
const ID_SEEK: u32 = 0x4DBB;
const ID_SEEK_ID: u32 = 0x53AB;
const ID_SEEK_POSITION: u32 = 0x53AC;
const ID_TRACKS: u32 = 0x1654_AE6B;
const ID_TRACK_ENTRY: u32 = 0xAE;
const ID_ATTACHMENTS: u32 = 0x1941_A469;
const ID_ATTACHED_FILE: u32 = 0x61A7;
const ID_FILE_DESCRIPTION: u32 = 0x467E;
const ID_FILE_NAME: u32 = 0x466E;
const ID_FILE_MIME_TYPE: u32 = 0x4660;
const ID_FILE_DATA: u32 = 0x465C;
const ID_FILE_UID: u32 = 0x46AE;
const ID_CLUSTER: u32 = 0x1F43_B675;

const MAX_ELEMENTS: u32 = 1 << 20;
const MAX_FIELD_BYTES: u64 = 64 << 10;

/// Reads the attachments of a Matroska file, never its video, however large the file is.
#[derive(Debug, Default, Clone, Copy)]
pub struct EbmlAttachmentReader;

impl AttachmentReader for EbmlAttachmentReader {
    fn list(&self, path: &Path) -> Result<Vec<AttachmentMeta>, MatroskaError> {
        let listed = open(path)?.attachments().map_err(|e| e.at(path))?;
        Ok(listed.into_iter().map(|found| found.meta).collect())
    }

    fn read_attachment(
        &self,
        path: &Path,
        uid: u64,
        limits: AttachmentReadLimits,
    ) -> Result<AttachmentBlob, MatroskaError> {
        let mut container = open(path)?;
        let listed = container.attachments().map_err(|e| e.at(path))?;
        let Some(found) = listed.into_iter().find(|a| a.meta.uid == Some(uid)) else {
            return Err(MatroskaError::new(
                MatroskaFailure::NotFound,
                format!("attachment UID {uid} not found"),
            ));
        };
        if found.meta.size > limits.max_attachment_bytes.min(limits.max_total_bytes) as u64 {
            return Err(MatroskaError::new(
                MatroskaFailure::LimitExceeded,
                "attachment exceeds configured read limit",
            ));
        }
        let data = container
            .bytes(found.data, found.meta.size)
            .map_err(|_| cannot_open(path))?;
        Ok(AttachmentBlob {
            meta: found.meta,
            data: Arc::from(data),
        })
    }
}

/// Lists the attachments of the Matroska file in `input`.
pub fn list_attachments<R: Read + Seek>(input: R) -> Result<Vec<AttachmentMeta>, MatroskaError> {
    let path = Path::new("<memory>");
    let mut container = Container::new(input).map_err(|_| cannot_open(path))?;
    let listed = container.attachments().map_err(|e| e.at(path))?;
    Ok(listed.into_iter().map(|found| found.meta).collect())
}

fn open(path: &Path) -> Result<Container<BufReader<File>>, MatroskaError> {
    let file = File::open(path).map_err(|_| cannot_open(path))?;
    Container::new(BufReader::with_capacity(4 << 10, file)).map_err(|_| cannot_open(path))
}

fn cannot_open(path: &Path) -> MatroskaError {
    MatroskaError::new(
        MatroskaFailure::CannotOpen,
        format!("Can't open '{}'", path.display()),
    )
}

fn read_vint_id(data: &[u8], pos: usize) -> Option<(u32, usize)> {
    let first = *data.get(pos)?;
    if first == 0 {
        return None;
    }
    let len = first.leading_zeros() as usize + 1;
    if len > 4 || pos + len > data.len() {
        return None;
    }
    let mut id = 0u32;
    for &b in &data[pos..pos + len] {
        id = (id << 8) | u32::from(b);
    }
    Some((id, pos + len))
}

fn read_vint_size(data: &[u8], pos: usize) -> Option<(Option<usize>, usize)> {
    let first = *data.get(pos)?;
    if first == 0 {
        return None;
    }
    let len = first.leading_zeros() as usize + 1;
    if len > 8 || pos + len > data.len() {
        return None;
    }
    let mask = if len == 8 { 0 } else { (1u8 << (8 - len)) - 1 };
    let mut val = u64::from(first & mask);
    let mut all_ones = (first & mask) == mask;
    for &b in &data[pos + 1..pos + len] {
        val = (val << 8) | u64::from(b);
        if b != 0xFF {
            all_ones = false;
        }
    }
    if all_ones {
        Some((None, pos + len))
    } else {
        let size = usize::try_from(val).ok()?;
        Some((Some(size), pos + len))
    }
}

fn read_uint(bytes: &[u8]) -> u64 {
    let mut v = 0u64;
    for &b in bytes.iter().take(8) {
        v = (v << 8) | u64::from(b);
    }
    v
}

#[derive(Debug)]
enum ListError {
    NotMatroska,
    TooManyElements,
    Io,
}

impl From<io::Error> for ListError {
    fn from(_: io::Error) -> Self {
        Self::Io
    }
}

impl ListError {
    fn at(self, path: &Path) -> MatroskaError {
        match self {
            Self::NotMatroska | Self::Io => cannot_open(path),
            Self::TooManyElements => MatroskaError::new(
                MatroskaFailure::LimitExceeded,
                "the file has too many elements",
            ),
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct Element {
    id: u32,
    start: u64,
    end: u64,
}

struct Listed {
    meta: AttachmentMeta,
    data: u64,
}

struct Container<R> {
    input: R,
    len: u64,
    elements_left: u32,
}

impl<R: Read + Seek> Container<R> {
    fn new(mut input: R) -> io::Result<Self> {
        let len = input.seek(SeekFrom::End(0))?;
        Ok(Self {
            input,
            len,
            elements_left: MAX_ELEMENTS,
        })
    }

    fn bytes(&mut self, at: u64, len: u64) -> io::Result<Vec<u8>> {
        self.input.seek(SeekFrom::Start(at))?;
        let mut out = Vec::new();
        self.input.by_ref().take(len).read_to_end(&mut out)?;
        Ok(out)
    }

    fn field(&mut self, field: Element) -> io::Result<Vec<u8>> {
        self.bytes(field.start, (field.end - field.start).min(MAX_FIELD_BYTES))
    }

    fn element(&mut self, at: u64, limit: u64) -> Result<Option<Element>, ListError> {
        if at >= limit {
            return Ok(None);
        }
        self.elements_left = self
            .elements_left
            .checked_sub(1)
            .ok_or(ListError::TooManyElements)?;
        let head = self.bytes(at, (limit - at).min(12))?;
        let Some((id, after_id)) = read_vint_id(&head, 0) else {
            return Ok(None);
        };
        let Some((size, header_len)) = read_vint_size(&head, after_id) else {
            return Ok(None);
        };
        let start = at + header_len as u64;
        let end = size.map_or(limit, |size| start.saturating_add(size as u64).min(limit));
        Ok(Some(Element { id, start, end }))
    }

    fn children(&mut self, parent: Element) -> Result<Vec<Element>, ListError> {
        let mut out = Vec::new();
        let mut at = parent.start;
        while let Some(child) = self.element(at, parent.end)? {
            at = child.end;
            out.push(child);
        }
        Ok(out)
    }

    fn segment(&mut self) -> Result<Element, ListError> {
        let mut at = 0;
        let mut first = true;
        while let Some(element) = self.element(at, self.len)? {
            match (first, element.id) {
                (true, ID_EBML) => first = false,
                (false, ID_SEGMENT) => return Ok(element),
                (true, _) => break,
                (false, _) => {}
            }
            at = element.end;
        }
        Err(ListError::NotMatroska)
    }

    /// The segment's Tracks and Attachments elements. A file with an index is not searched past its
    /// first cluster, as players don't, because reaching the end takes a seek for every cluster.
    fn tracks_and_attachments(&mut self) -> Result<(Option<Element>, Option<Element>), ListError> {
        let segment = self.segment()?;
        let mut indexed = Vec::new();
        let (mut tracks, mut attachments) = (None, None);
        let mut at = segment.start;
        while let Some(element) = self.element(at, segment.end)? {
            match element.id {
                ID_SEEK_HEAD => self.read_index(element, segment, &mut indexed)?,
                ID_TRACKS => tracks = Some(element),
                ID_ATTACHMENTS => attachments = Some(element),
                ID_CLUSTER if !indexed.is_empty() => break,
                _ => {}
            }
            if tracks.is_some() && attachments.is_some() {
                return Ok((tracks, attachments));
            }
            at = element.end;
        }
        let mut next = 0;
        while let Some(&(id, at)) = indexed.get(next) {
            next += 1;
            let known = match id {
                ID_SEEK_HEAD => false,
                ID_TRACKS => tracks.is_some(),
                ID_ATTACHMENTS => attachments.is_some(),
                _ => true,
            };
            if known {
                continue;
            }
            let Some(element) = self.element(at, segment.end)?.filter(|e| e.id == id) else {
                continue;
            };
            match id {
                ID_SEEK_HEAD => self.read_index(element, segment, &mut indexed)?,
                ID_TRACKS => tracks = Some(element),
                _ => attachments = Some(element),
            }
        }
        Ok((tracks, attachments))
    }

    fn read_index(
        &mut self,
        seek_head: Element,
        segment: Element,
        indexed: &mut Vec<(u32, u64)>,
    ) -> Result<(), ListError> {
        for seek in self.children(seek_head)? {
            if seek.id != ID_SEEK {
                continue;
            }
            let (mut id, mut position) = (None, None);
            for field in self.children(seek)? {
                match field.id {
                    ID_SEEK_ID => id = read_vint_id(&self.field(field)?, 0).map(|(id, _)| id),
                    ID_SEEK_POSITION => position = Some(read_uint(&self.field(field)?)),
                    _ => {}
                }
            }
            if let (Some(id), Some(position)) = (id, position) {
                let entry = (id, segment.start.saturating_add(position));
                if !indexed.contains(&entry) {
                    indexed.push(entry);
                }
            }
        }
        Ok(())
    }

    fn attachments(&mut self) -> Result<Vec<Listed>, ListError> {
        let (tracks, attachments) = self.tracks_and_attachments()?;
        let Some(attachments) = attachments else {
            return Ok(Vec::new());
        };
        let tracks = match tracks {
            Some(tracks) => self.children(tracks)?,
            None => Vec::new(),
        };
        let mut stream = tracks.iter().filter(|t| t.id == ID_TRACK_ENTRY).count() as i32;
        let mut out = Vec::new();
        for file in self.children(attachments)? {
            if file.id == ID_ATTACHED_FILE {
                out.push(self.attached_file(file, stream)?);
                stream += 1;
            }
        }
        Ok(out)
    }

    fn attached_file(&mut self, file: Element, track: i32) -> Result<Listed, ListError> {
        let mut listed = Listed {
            meta: AttachmentMeta {
                track,
                uid: None,
                has_filename: false,
                filename: Vec::new(),
                mimetype: Vec::new(),
                size: 0,
                description: None,
            },
            data: file.start,
        };
        for field in self.children(file)? {
            let meta = &mut listed.meta;
            match field.id {
                ID_FILE_UID => meta.uid = Some(read_uint(&self.field(field)?)),
                ID_FILE_NAME => {
                    meta.has_filename = true;
                    meta.filename = self.field(field)?;
                }
                ID_FILE_MIME_TYPE => meta.mimetype = self.field(field)?,
                ID_FILE_DESCRIPTION => {
                    meta.description = String::from_utf8(self.field(field)?).ok();
                }
                ID_FILE_DATA => {
                    meta.size = field.end - field.start;
                    listed.data = field.start;
                }
                _ => {}
            }
        }
        Ok(listed)
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;

    struct Counted {
        input: Cursor<Vec<u8>>,
        read: usize,
    }

    impl Read for Counted {
        fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
            let n = self.input.read(out)?;
            self.read += n;
            Ok(n)
        }
    }

    impl Seek for Counted {
        fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
            self.input.seek(to)
        }
    }

    fn element(id: u32, payload: &[u8]) -> Vec<u8> {
        let id = id.to_be_bytes();
        let mut out = id[id.iter().position(|&b| b != 0).unwrap()..].to_vec();
        out.extend((payload.len() as u64 | 1 << 56).to_be_bytes());
        out.extend(payload);
        out
    }

    fn font(uid: u8, data: &[u8]) -> Vec<u8> {
        let fields = [
            element(ID_FILE_NAME, format!("{uid}.ttf").as_bytes()),
            element(ID_FILE_MIME_TYPE, b"font/ttf"),
            element(ID_FILE_DATA, data),
            element(ID_FILE_UID, &[uid]),
        ];
        element(ID_ATTACHED_FILE, &fields.concat())
    }

    fn movie(with_index: bool) -> Vec<u8> {
        let tracks = element(ID_TRACKS, &element(ID_TRACK_ENTRY, &[]));
        let clusters = element(ID_CLUSTER, &vec![0; 1 << 20]).repeat(4);
        let index = |position: usize| {
            let seek = [
                element(ID_SEEK_ID, &ID_ATTACHMENTS.to_be_bytes()),
                element(ID_SEEK_POSITION, &(position as u64).to_be_bytes()),
            ];
            element(ID_SEEK_HEAD, &element(ID_SEEK, &seek.concat()))
        };
        let head = if with_index {
            index(index(0).len() + tracks.len() + clusters.len())
        } else {
            Vec::new()
        };
        let fonts = [font(7, &[1; 5000]), font(9, &[2; 6000])].concat();
        let segment = [head, tracks, clusters, element(ID_ATTACHMENTS, &fonts)].concat();
        [element(ID_EBML, &[]), element(ID_SEGMENT, &segment)].concat()
    }

    #[test]
    fn fonts_behind_the_video_are_read_without_reading_the_video() {
        let wanted = [
            (1, 7, "7.ttf", vec![1u8; 5000]),
            (2, 9, "9.ttf", vec![2u8; 6000]),
        ];
        for with_index in [true, false] {
            let mut container = Container::new(Counted {
                input: Cursor::new(movie(with_index)),
                read: 0,
            })
            .unwrap();
            let listed = container.attachments().unwrap();
            assert_eq!(listed.len(), wanted.len());
            for (found, (track, uid, filename, data)) in listed.iter().zip(&wanted) {
                assert_eq!(found.meta.track, *track);
                assert_eq!(found.meta.uid, Some(*uid));
                assert_eq!(found.meta.filename, filename.as_bytes());
                let read = container.bytes(found.data, found.meta.size).unwrap();
                assert_eq!(read, *data);
            }
            assert!(container.input.read < 13_000, "{}", container.input.read);
        }
    }
}
