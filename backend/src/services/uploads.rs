// Lampiran chat (foto/video/file) — logika MURNI, tanpa HTTP/DB.
// Dipakai handler upload (routes/uploads.rs) + handler chat (chat.rs).
//
// Keamanan:
// - Tipe file dikenali dari ISI (magic bytes), bukan ekstensi —
//   ekstensi bisa dipalsukan, isi tidak (sejauh magic bytes).
// - Ekstensi executable/script ditolak lapis kedua, apa pun isinya.
// - Nama file yang disimpan acak UUID (tanpa path traversal);
//   nama asli hanya dipakai untuk tampilan/unduhan (disanitasi).
// - SVG + HTML ditolak: keduanya bisa membawa script (XSS) bila
//   tersaji inline; file yang lolos SELALU disajikan inline hanya
//   bila kind image/video, dan SVG tidak pernah jadi kind image.

/// Maks lampiran per pesan (ditegakkan di POST /api/chat).
pub const MAX_ATTACHMENTS_PER_MESSAGE: usize = 5;
/// Gambar ≤10 MB, video ≤100 MB, file lain ≤25 MB.
pub const MAX_IMAGE_BYTES: u64 = 10 * 1024 * 1024;
pub const MAX_VIDEO_BYTES: u64 = 100 * 1024 * 1024;
pub const MAX_FILE_BYTES: u64 = 25 * 1024 * 1024;
/// Batas keras saat streaming body upload (sebelum jenis diketahui):
/// yang terbesar (video). Batas per-jenis ditegakkan sesudah sniffing.
pub const MAX_UPLOAD_BYTES: u64 = MAX_VIDEO_BYTES;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttachmentKind {
    Image,
    Video,
    File,
}

impl AttachmentKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            AttachmentKind::Image => "image",
            AttachmentKind::Video => "video",
            AttachmentKind::File => "file",
        }
    }

    /// Label Indonesia untuk baris deskriptor prompt upstream.
    pub fn label_id(&self) -> &'static str {
        match self {
            AttachmentKind::Image => "foto",
            AttachmentKind::Video => "video",
            AttachmentKind::File => "file",
        }
    }
}

/// Jenis dari MIME (hasil sniffing — MIME deklarasi client TIDAK dipakai).
pub fn kind_for_mime(mime: &str) -> AttachmentKind {
    if mime.starts_with("image/") {
        AttachmentKind::Image
    } else if mime.starts_with("video/") {
        AttachmentKind::Video
    } else {
        AttachmentKind::File
    }
}

/// Batas ukuran per jenis (byte).
pub fn limit_for_kind(kind: AttachmentKind) -> u64 {
    match kind {
        AttachmentKind::Image => MAX_IMAGE_BYTES,
        AttachmentKind::Video => MAX_VIDEO_BYTES,
        AttachmentKind::File => MAX_FILE_BYTES,
    }
}

/// Tebak MIME dari isi file (magic bytes). None = tidak dikenali
/// (upload ditolak — lebih aman menolak daripada menebak).
///
/// Yang dikenali: jpeg/png/gif/webp, mp4/mov/webm (EBML), pdf, zip
/// (termasuk docx/xlsx/pptx — berbasis zip), teks polos UTF-8,
/// mp3/wav/ogg. Yang SENGAJA tidak dikenali: executable (MZ/ELF),
/// script (shebang), HTML, SVG — semuanya ditolak.
pub fn sniff_mime(bytes: &[u8]) -> Option<&'static str> {
    // Butuh minimal beberapa byte untuk magic; teks polos dicek terpisah.
    if bytes.len() >= 3 && bytes.starts_with(b"\xFF\xD8\xFF") {
        return Some("image/jpeg");
    }
    if bytes.len() >= 8 && bytes.starts_with(b"\x89PNG\r\n\x1A\n") {
        return Some("image/png");
    }
    if bytes.len() >= 6 && (bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a")) {
        return Some("image/gif");
    }
    if bytes.len() >= 12 && bytes.starts_with(b"RIFF") && &bytes[8..12] == b"WEBP" {
        return Some("image/webp");
    }
    if bytes.len() >= 12 && bytes.starts_with(b"RIFF") && &bytes[8..12] == b"WAVE" {
        return Some("audio/wav");
    }
    // MP4/MOV: "....ftyp<brand>" — brand menentukan wadah.
    if bytes.len() >= 12 && &bytes[4..8] == b"ftyp" {
        let brand = &bytes[8..12];
        if brand == b"qt  " {
            return Some("video/quicktime");
        }
        return Some("video/mp4");
    }
    // WebM/MKV: header EBML.
    if bytes.len() >= 4 && bytes.starts_with(b"\x1A\x45\xDF\xA3") {
        return Some("video/webm");
    }
    if bytes.len() >= 4 && bytes.starts_with(b"%PDF") {
        return Some("application/pdf");
    }
    if bytes.len() >= 4 && bytes.starts_with(b"PK\x03\x04") {
        return Some("application/zip");
    }
    if bytes.len() >= 3 && bytes.starts_with(b"ID3") {
        return Some("audio/mpeg");
    }
    if bytes.len() >= 2 && bytes[0] == 0xFF && (bytes[1] & 0xE0) == 0xE0 {
        return Some("audio/mpeg");
    }
    if bytes.len() >= 4 && bytes.starts_with(b"OggS") {
        return Some("audio/ogg");
    }
    // Teks polos: UTF-8 valid, tanpa byte kontrol (kecuali tab/LF/CR).
    // File teks kosong (0 byte) tidak diterima — bukan lampiran.
    // Markup/script yang KEBETULAN teks valid tetap ditolak (shebang,
    // doctype/html/svg/script/xml) — lapis pertama sebelum denylist
    // ekstensi di validate_upload.
    if !bytes.is_empty() {
        if let Ok(s) = std::str::from_utf8(bytes) {
            let t = s.trim_start().to_ascii_lowercase();
            if t.starts_with("#!")
                || t.starts_with("<!doctype")
                || t.starts_with("<html")
                || t.starts_with("<head")
                || t.starts_with("<body")
                || t.starts_with("<svg")
                || t.starts_with("<script")
                || t.starts_with("<?xml")
            {
                return None;
            }
            if s.chars()
                .all(|c| !c.is_control() || c == '\t' || c == '\n' || c == '\r')
            {
                return Some("text/plain");
            }
        }
    }
    None
}

/// Ekstensi yang ditolak apa pun isinya (executable/script/web aktif).
/// Dicek dari nama file asli (lapis kedua setelah sniffing isi).
pub fn extension_denied(filename: &str) -> bool {
    let ext = filename
        .rsplit('.')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    // Tanpa titik (rsplit mengembalikan seluruh nama) -> bukan ekstensi.
    if !filename.contains('.') {
        return false;
    }
    matches!(
        ext.as_str(),
        "exe" | "com" | "scr" | "msi" | "apk" | "dmg" | "bat" | "cmd" | "sh" | "bash" | "zsh"
            | "js" | "mjs" | "cjs" | "py" | "rb" | "pl" | "php" | "html" | "htm" | "svg"
            | "jar" | "war" | "ps1" | "vbs"
    )
}

/// Validasi satu upload sesudah sniffing: ukuran + jenis.
/// Ok(kind) bila lolos; Err(pesan user, Indonesia) bila tidak.
pub fn validate_upload(
    filename: &str,
    sniffed_mime: Option<&str>,
    size: u64,
) -> Result<AttachmentKind, String> {
    if extension_denied(filename) {
        return Err("tipe file ini tidak didukung (executable/script ditolak)".to_string());
    }
    let Some(mime) = sniffed_mime else {
        return Err("tipe file tidak dikenali".to_string());
    };
    let kind = kind_for_mime(mime);
    let limit = limit_for_kind(kind);
    if size > limit {
        return Err(format!(
            "file terlalu besar (maks {})",
            format_size_id(limit)
        ));
    }
    Ok(kind)
}

/// Sanitasi nama file untuk tampilan/unduhan: buang direktori,
/// karakter kontrol, dan batasi panjang. Tidak pernah dipakai sebagai
/// path di disk (yang dipakai UUID) — ini hanya label.
pub fn sanitize_filename(name: &str) -> String {
    // Ambil komponen terakhir (buang "a/b/../x" -> "x").
    let base = name
        .replace('\\', "/")
        .split('/')
        .next_back()
        .unwrap_or("")
        .trim()
        .to_string();
    let clean: String = base
        .chars()
        .filter(|c| !c.is_control())
        .collect::<String>()
        .trim()
        .to_string();
    let clean: String = clean.chars().take(200).collect();
    if clean.is_empty() || clean == "." || clean == ".." {
        "file".to_string()
    } else {
        clean
    }
}

/// Format ukuran ala Indonesia (dipakai pesan error + deskriptor):
/// 512 B, 24 KB, 1,2 MB (koma desimal).
pub fn format_size_id(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        let kb = bytes as f64 / 1024.0;
        format!("{} KB", fmt_id_1(kb))
    } else {
        let mb = bytes as f64 / (1024.0 * 1024.0);
        format!("{} MB", fmt_id_1(mb))
    }
}

fn fmt_id_1(v: f64) -> String {
    // Satu desimal, koma Indonesia; buang ",0" (24,0 KB -> 24 KB).
    let s = format!("{v:.1}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    s.replace('.', ",")
}

/// Satu baris deskriptor untuk prompt upstream, mis.
/// `[Lampiran: foto "kucing.jpg" (1,2 MB)]`.
/// Upstream text-only: AI tidak melihat isi file — deskriptor ini
/// satu-satunya yang ia tahu (nama + jenis + ukuran).
pub fn descriptor_line(filename: &str, kind: AttachmentKind, size: u64) -> String {
    format!(
        "[Lampiran: {} \"{}\" ({})]",
        kind.label_id(),
        sanitize_filename(filename),
        format_size_id(size)
    )
}

/// Tempel baris deskriptor ke isi pesan user untuk upstream.
/// Pesan kosong (kirim lampiran saja) -> hanya baris deskriptor.
pub fn with_descriptors(content: &str, attachments: &[(String, AttachmentKind, u64)]) -> String {
    let mut out = content.to_string();
    for (filename, kind, size) in attachments {
        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str(&descriptor_line(filename, *kind, *size));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sniff_gambar_dikenali() {
        assert_eq!(
            sniff_mime(&[0xFF, 0xD8, 0xFF, 0xE0, 0, 0, 0, 0]),
            Some("image/jpeg")
        );
        assert_eq!(
            sniff_mime(b"\x89PNG\r\n\x1A\nxxxx"),
            Some("image/png")
        );
        assert_eq!(sniff_mime(b"GIF89aXXXX"), Some("image/gif"));
        assert_eq!(
            sniff_mime(b"RIFF\x10\x00\x00\x00WEBPxxxx"),
            Some("image/webp")
        );
    }

    #[test]
    fn sniff_video_dan_dokumen_dikenali() {
        // MP4: ....ftypisom
        let mut mp4 = vec![0u8; 12];
        mp4[4..8].copy_from_slice(b"ftyp");
        mp4[8..12].copy_from_slice(b"isom");
        assert_eq!(sniff_mime(&mp4), Some("video/mp4"));
        // MOV: ....ftypqt
        let mut mov = vec![0u8; 12];
        mov[4..8].copy_from_slice(b"ftyp");
        mov[8..12].copy_from_slice(b"qt  ");
        assert_eq!(sniff_mime(&mov), Some("video/quicktime"));
        assert_eq!(
            sniff_mime(&[0x1A, 0x45, 0xDF, 0xA3, 0, 0]),
            Some("video/webm")
        );
        assert_eq!(sniff_mime(b"%PDF-1.7 xxxx"), Some("application/pdf"));
        assert_eq!(sniff_mime(b"PK\x03\x04xxxx"), Some("application/zip"));
        assert_eq!(sniff_mime(b"halo dunia\nbaris dua"), Some("text/plain"));
    }

    #[test]
    fn sniff_tidak_dikenali_ditolak() {
        // Executable MZ, ELF, shebang, HTML, SVG: None (tidak dikenali).
        assert_eq!(sniff_mime(b"MZ\x90\x00xxxx"), None);
        assert_eq!(sniff_mime(b"\x7FELFxxxx"), None);
        assert_eq!(sniff_mime(b"#!/bin/sh\necho hi"), None);
        assert_eq!(sniff_mime(b"<!DOCTYPE html><html>"), None);
        assert_eq!(sniff_mime(b"<svg xmlns=\"x\">"), None);
        assert_eq!(sniff_mime(&[0x00, 0x01, 0x02, 0xFF, 0xFE]), None);
        assert_eq!(sniff_mime(b""), None);
    }

    #[test]
    fn validasi_batas_ukuran() {
        // Gambar 10 MB lolos, 10 MB + 1 byte ditolak.
        assert_eq!(
            validate_upload("a.jpg", Some("image/jpeg"), MAX_IMAGE_BYTES),
            Ok(AttachmentKind::Image)
        );
        assert!(validate_upload("a.jpg", Some("image/jpeg"), MAX_IMAGE_BYTES + 1).is_err());
        // Video 100 MB lolos; file lain 25 MB lolos, 26 MB ditolak.
        assert_eq!(
            validate_upload("v.mp4", Some("video/mp4"), MAX_VIDEO_BYTES),
            Ok(AttachmentKind::Video)
        );
        assert_eq!(
            validate_upload("d.pdf", Some("application/pdf"), MAX_FILE_BYTES),
            Ok(AttachmentKind::File)
        );
        assert!(validate_upload("d.pdf", Some("application/pdf"), MAX_FILE_BYTES + 1).is_err());
        // Tipe tak dikenal + ekstensi script ditolak.
        assert!(validate_upload("x.bin", None, 10).is_err());
        assert!(validate_upload("x.js", Some("text/plain"), 10).is_err());
        assert!(validate_upload("x.html", Some("text/plain"), 10).is_err());
        assert!(validate_upload("x.svg", Some("text/plain"), 10).is_err());
    }

    #[test]
    fn sanitasi_nama_file() {
        assert_eq!(sanitize_filename("../../etc/passwd"), "passwd");
        assert_eq!(sanitize_filename("a\\b\\foto.jpg"), "foto.jpg");
        assert_eq!(sanitize_filename("  kucing.jpg  "), "kucing.jpg");
        assert_eq!(sanitize_filename(""), "file");
        assert_eq!(sanitize_filename(".."), "file");
        assert_eq!(sanitize_filename("a\tb.jpg"), "ab.jpg");
    }

    #[test]
    fn format_ukuran_indonesia() {
        assert_eq!(format_size_id(512), "512 B");
        assert_eq!(format_size_id(24 * 1024), "24 KB");
        assert_eq!(format_size_id(1536), "1,5 KB");
        assert_eq!(format_size_id(1_258_291), "1,2 MB");
        assert_eq!(format_size_id(100 * 1024 * 1024), "100 MB");
    }

    #[test]
    fn deskriptor_ditempel_ke_pesan() {
        let atts = vec![("kucing.jpg".to_string(), AttachmentKind::Image, 1_258_291)];
        assert_eq!(
            with_descriptors("lihat kucing ini", &atts),
            "lihat kucing ini\n[Lampiran: foto \"kucing.jpg\" (1,2 MB)]"
        );
        // Pesan kosong -> hanya deskriptor (kirim lampiran saja).
        assert_eq!(
            with_descriptors("", &atts),
            "[Lampiran: foto \"kucing.jpg\" (1,2 MB)]"
        );
        let two = vec![
            ("a.mp4".to_string(), AttachmentKind::Video, 5_000_000),
            ("b.pdf".to_string(), AttachmentKind::File, 2048),
        ];
        assert_eq!(
            with_descriptors("ini filenya", &two),
            "ini filenya\n[Lampiran: video \"a.mp4\" (4,8 MB)]\n[Lampiran: file \"b.pdf\" (2 KB)]"
        );
    }
}
