use super::write::{apply_vorbis_custom_tags, populate_lofty_tag};
use lofty::ogg::tag::VorbisComments;
use lofty::tag::{Tag, TagType};
use rb_core::TagMap;
use std::fs::OpenOptions;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;

const FLAC_MAGIC: &[u8; 4] = b"fLaC";
const BLOCK_STREAMINFO: u8 = 0;
const BLOCK_PADDING: u8 = 1;
const BLOCK_VORBIS_COMMENT: u8 = 4;
const MAX_BLOCK_PAYLOAD: usize = 0x00FF_FFFF;
const MAX_INPLACE_METADATA_BYTES: u64 = 16 * 1024 * 1024;

struct RawFlacBlock {
    block_type: u8,
    payload: Vec<u8>,
}

/// Attempts an in-place FLAC metadata update when the new VorbisComment block fits inside
/// the existing `4..metadata_end` region (reusing `PADDING` without shifting audio frames).
///
/// Returns `Ok(true)` if the file was updated in-place, or `Ok(false)` to fall back to `lofty`.
pub(super) fn try_write_flac_tags_in_place(
    path: &Path,
    tags: &TagMap,
    parsed_track_num: Option<u32>,
    parsed_disc_num: Option<u32>,
) -> Result<bool, Box<dyn std::error::Error + Send + Sync>> {
    if !path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("flac"))
    {
        return Ok(false);
    }

    let mut file = OpenOptions::new().read(true).write(true).open(path)?;
    let file_len = file.metadata()?.len();
    if file_len < 42 {
        return Ok(false);
    }

    let mut magic = [0_u8; 4];
    file.read_exact(&mut magic)?;
    if &magic != FLAC_MAGIC {
        // Legacy ID3v2-prefixed or non-standard FLAC: let lofty handle it.
        return Ok(false);
    }

    let mut cur: u64 = 4;
    let mut has_padding = false;
    let mut old_vc_len: usize = 0;
    let mut block_index = 0_usize;
    let metadata_end: u64;

    loop {
        if cur + 4 > file_len || cur + 4 > MAX_INPLACE_METADATA_BYTES {
            return Ok(false);
        }
        let mut hdr = [0_u8; 4];
        file.read_exact(&mut hdr)?;
        let is_last = (hdr[0] & 0x80) != 0;
        let block_type = hdr[0] & 0x7F;
        let payload_len = u32::from_be_bytes([0, hdr[1], hdr[2], hdr[3]]) as usize;

        if block_index == 0 && (block_type != BLOCK_STREAMINFO || payload_len != 34) {
            return Ok(false);
        }
        let next = cur + 4 + payload_len as u64;
        if next > file_len || next > MAX_INPLACE_METADATA_BYTES {
            return Ok(false);
        }
        if block_type == BLOCK_PADDING {
            has_padding = true;
        } else if block_type == BLOCK_VORBIS_COMMENT {
            old_vc_len = payload_len;
        }
        cur = next;
        block_index += 1;
        if is_last {
            metadata_end = cur;
            break;
        }
        file.seek(SeekFrom::Start(cur))?;
    }

    // Without an existing PADDING or VORBIS_COMMENT block there is no slack space to reuse.
    if !has_padding && old_vc_len == 0 {
        return Ok(false);
    }

    let old_metadata_len = (metadata_end - 4) as usize;
    let mut raw_meta = vec![0_u8; old_metadata_len];
    file.seek(SeekFrom::Start(4))?;
    file.read_exact(&mut raw_meta)?;

    let mut kept_blocks: Vec<RawFlacBlock> = Vec::with_capacity(block_index);
    let mut orig_vendor: Option<String> = None;
    let mut pos = 0_usize;
    while pos + 4 <= raw_meta.len() {
        let block_type = raw_meta[pos] & 0x7F;
        let payload_len =
            u32::from_be_bytes([0, raw_meta[pos + 1], raw_meta[pos + 2], raw_meta[pos + 3]])
                as usize;
        let payload_start = pos + 4;
        let payload_end = payload_start + payload_len;
        if payload_end > raw_meta.len() {
            return Ok(false);
        }
        let payload = &raw_meta[payload_start..payload_end];
        if block_type == BLOCK_VORBIS_COMMENT {
            if orig_vendor.is_none() {
                let Some(vendor) = parse_vorbis_vendor(payload) else {
                    return Ok(false);
                };
                orig_vendor = Some(vendor);
            }
        } else if block_type != BLOCK_PADDING {
            kept_blocks.push(RawFlacBlock {
                block_type,
                payload: payload.to_vec(),
            });
        }
        pos = payload_end;
    }

    if kept_blocks.is_empty() || kept_blocks[0].block_type != BLOCK_STREAMINFO {
        return Ok(false);
    }

    let mut tag = Tag::new(TagType::VorbisComments);
    let custom_keys = populate_lofty_tag(&mut tag, tags, parsed_track_num, parsed_disc_num);
    let mut vc = VorbisComments::from(tag);
    apply_vorbis_custom_tags(&mut vc, tags, &custom_keys);
    vc.set_vendor(orig_vendor.unwrap_or_default());

    let vc_payload = encode_vorbis_comment_payload(&vc)?;
    let has_comments = vc.items().next().is_some();
    if has_comments && vc_payload.len() > MAX_BLOCK_PAYLOAD {
        return Ok(false);
    }

    let non_pad_len: usize = kept_blocks
        .iter()
        .map(|b| 4 + b.payload.len())
        .sum::<usize>()
        + if has_comments { 4 + vc_payload.len() } else { 0 };

    if non_pad_len > old_metadata_len {
        return Ok(false);
    }
    let spare = old_metadata_len - non_pad_len;
    // A PADDING block requires a 4-byte header; a 1..=3 byte gap cannot form a valid FLAC block.
    if (1..4).contains(&spare) {
        return Ok(false);
    }
    let padding_payload_len = spare.saturating_sub(4);
    if padding_payload_len > MAX_BLOCK_PAYLOAD {
        return Ok(false);
    }

    let mut blocks_to_write = kept_blocks;
    if has_comments {
        blocks_to_write.push(RawFlacBlock {
            block_type: BLOCK_VORBIS_COMMENT,
            payload: vc_payload,
        });
    }
    if spare >= 4 {
        blocks_to_write.push(RawFlacBlock {
            block_type: BLOCK_PADDING,
            payload: vec![0_u8; padding_payload_len],
        });
    }

    let mut out_buf = Vec::with_capacity(old_metadata_len);
    let last_idx = blocks_to_write.len().saturating_sub(1);
    for (idx, b) in blocks_to_write.iter().enumerate() {
        let len_be = (b.payload.len() as u32).to_be_bytes();
        let type_byte = (b.block_type & 0x7F) | if idx == last_idx { 0x80 } else { 0x00 };
        out_buf.push(type_byte);
        out_buf.extend_from_slice(&len_be[1..4]);
        out_buf.extend_from_slice(&b.payload);
    }

    if out_buf.len() != old_metadata_len {
        return Ok(false);
    }

    file.seek(SeekFrom::Start(4))?;
    file.write_all(&out_buf)?;
    file.flush()?;
    Ok(true)
}

fn parse_vorbis_vendor(payload: &[u8]) -> Option<String> {
    if payload.len() < 4 {
        return None;
    }
    let vendor_len = u32::from_le_bytes([payload[0], payload[1], payload[2], payload[3]]) as usize;
    let end = 4_usize.checked_add(vendor_len)?;
    let raw = payload.get(4..end)?;
    std::str::from_utf8(raw).ok().map(str::to_string)
}

fn encode_vorbis_comment_payload(
    vc: &VorbisComments,
) -> Result<Vec<u8>, Box<dyn std::error::Error + Send + Sync>> {
    let vendor_bytes = vc.vendor().as_bytes();
    let vendor_len = u32::try_from(vendor_bytes.len())?;
    let items: Vec<(&str, &str)> = vc.items().collect();
    let item_count = u32::try_from(items.len())?;

    let total_size = 8
        + vendor_bytes.len()
        + items
            .iter()
            .map(|(k, v)| 4 + k.len() + 1 + v.len())
            .sum::<usize>();
    let mut buf = Vec::with_capacity(total_size);
    buf.extend_from_slice(&vendor_len.to_le_bytes());
    buf.extend_from_slice(vendor_bytes);
    buf.extend_from_slice(&item_count.to_le_bytes());
    for (k, v) in items {
        let entry_len = u32::try_from(k.len() + 1 + v.len())?;
        buf.extend_from_slice(&entry_len.to_le_bytes());
        buf.extend_from_slice(k.as_bytes());
        buf.push(b'=');
        buf.extend_from_slice(v.as_bytes());
    }
    Ok(buf)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::metadata::read::read_file_tag_map;
    use crate::metadata::write::write_track_tags;
    use lofty::file::TaggedFileExt;
    use lofty::prelude::Accessor;

    fn build_synthetic_flac(padding_len: usize, with_picture: bool, audio_tail: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(b"fLaC");

        // STREAMINFO (34 zeroed bytes, sufficient for metadata block parsing and lofty read)
        out.push(BLOCK_STREAMINFO);
        out.extend_from_slice(&34_u32.to_be_bytes()[1..4]);
        out.extend_from_slice(&[0_u8; 34]);

        // Initial VORBIS_COMMENT with vendor "SondeTest" and TITLE=Old
        let mut vc = VorbisComments::new();
        vc.set_vendor("SondeTest".into());
        vc.push("TITLE".into(), "Old".into());
        let vc_payload = encode_vorbis_comment_payload(&vc).unwrap();
        out.push(BLOCK_VORBIS_COMMENT);
        out.extend_from_slice(&(vc_payload.len() as u32).to_be_bytes()[1..4]);
        out.extend_from_slice(&vc_payload);

        if with_picture {
            // Minimal valid FLAC PICTURE block payload (type 3 = FrontCover, image/png, 1x1)
            let mut pic = Vec::new();
            pic.extend_from_slice(&3_u32.to_be_bytes());
            pic.extend_from_slice(&9_u32.to_be_bytes());
            pic.extend_from_slice(b"image/png");
            pic.extend_from_slice(&0_u32.to_be_bytes());
            pic.extend_from_slice(&1_u32.to_be_bytes());
            pic.extend_from_slice(&1_u32.to_be_bytes());
            pic.extend_from_slice(&24_u32.to_be_bytes());
            pic.extend_from_slice(&0_u32.to_be_bytes());
            pic.extend_from_slice(&4_u32.to_be_bytes());
            pic.extend_from_slice(&[1, 2, 3, 4]);
            out.push(6);
            out.extend_from_slice(&(pic.len() as u32).to_be_bytes()[1..4]);
            out.extend_from_slice(&pic);
        }

        // Last block: PADDING
        out.push(BLOCK_PADDING | 0x80);
        out.extend_from_slice(&(padding_len as u32).to_be_bytes()[1..4]);
        out.extend_from_slice(&vec![0_u8; padding_len]);

        out.extend_from_slice(audio_tail);
        out
    }

    #[test]
    fn flac_in_place_reuses_padding_preserves_picture_vendor_and_audio_bytes() {
        let dir = std::env::temp_dir().join(format!("sonde_flac_inplace_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let flac_path = dir.join("test.flac");

        let audio_sentinel = b"AUDIO_FRAMES_MUST_STAY_UNTOUCHED_1234567890";
        let initial = build_synthetic_flac(512, true, audio_sentinel);
        let initial_len = initial.len();
        let audio_offset = initial_len - audio_sentinel.len();
        std::fs::write(&flac_path, &initial).unwrap();

        let mut tags = TagMap::new();
        tags.set_single("TITLE", "New In-Place Title");
        tags.set_multi("ARTIST", "Artist A; Artist B");
        tags.set_single("ALBUM ARTIST", "Various");
        tags.set_single("TRACKNUMBER", "04");
        tags.set_single("RATING", "5");
        tags.set_single("GUEST", "Survey");

        let used_inplace = try_write_flac_tags_in_place(&flac_path, &tags, Some(4), None).unwrap();
        assert!(used_inplace, "expected edit to fit inside 512B padding");

        let after = std::fs::read(&flac_path).unwrap();
        assert_eq!(after.len(), initial_len, "in-place edit must not change file size");
        assert_eq!(
            &after[audio_offset..],
            audio_sentinel,
            "audio frames must remain bit-for-bit untouched"
        );

        let read_back = read_file_tag_map(&flac_path).unwrap();
        assert_eq!(read_back.get_first("TITLE"), Some("New In-Place Title"));
        assert_eq!(read_back.get_all("ARTIST").len(), 2);
        assert_eq!(read_back.get_first("ALBUM ARTIST"), Some("Various"));
        assert_eq!(read_back.get_first("RATING"), Some("5"));
        assert_eq!(read_back.get_first("GUEST"), Some("Survey"));

        let lofty_file = lofty::read_from_path(&flac_path).unwrap();
        assert_eq!(lofty_file.primary_tag().unwrap().title().as_deref(), Some("New In-Place Title"));
        assert_eq!(lofty_file.primary_tag().unwrap().pictures().len(), 1);
        let vc = lofty::ogg::tag::VorbisComments::from(lofty_file.primary_tag().unwrap().clone());
        assert_eq!(vc.vendor(), "SondeTest");

        // Oversized tags exceed 512B padding -> gracefully returns Ok(false), and write_track_tags falls back to lofty.
        let mut huge_tags = tags.clone();
        huge_tags.set_single("LYRICS", "line\n".repeat(300));
        assert!(!try_write_flac_tags_in_place(&flac_path, &huge_tags, Some(4), None).unwrap());
        write_track_tags(&flac_path, &huge_tags).unwrap();

        let after_huge = read_file_tag_map(&flac_path).unwrap();
        assert_eq!(after_huge.get_first("GUEST"), Some("Survey"));
        assert!(after_huge.get_first("LYRICS").unwrap().len() >= 1500);

        // Next edit fits in the fresh padding that lofty added.
        let mut shrink_tags = tags.clone();
        shrink_tags.set_single("TITLE", "Shrunk Again");
        assert!(try_write_flac_tags_in_place(&flac_path, &shrink_tags, Some(4), None).unwrap());
        assert_eq!(
            read_file_tag_map(&flac_path).unwrap().get_first("TITLE"),
            Some("Shrunk Again")
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}
