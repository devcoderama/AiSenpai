// Deteksi niat generate media (gambar/video) dari pesan user + teks
// balasan/error lokal per bahasa (v1 media muse2api, 8 Des 2026).
//
// Jalur media: pesan user yang MEMINTA dibuatkan gambar/video dialihkan
// dari chat teks ke task API media muse2api (POST /v1/images/tasks,
// POST /v1/videos) — hasilnya diunduh backend, disimpan sebagai upload,
// dan dilampirkan ke pesan asisten (web sudah merender galeri lampiran).
// Deteksi KONSERVATIF: ambigu -> chat biasa. v1 hanya text-to-image +
// text-to-video; edit dari lampiran TIDAK dibangun (follow-up).
//
// Keputusan agen (bisa dikoreksi Rams):
// - Gambar default 1:1, video default 5 detik 9:16.
// - Kata ukuran/durasi di pesan ("16:9", "5 detik") dipakai sebagai
//   opsi DAN dibuang dari prompt yang dikirim ke muse2api.
// - Sisa prompt kosong sesudah pemotongan trigger -> chat biasa
//   (model bisa bertanya mau gambar apa).

/// Jenis media yang diminta user.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaKind {
    Image,
    Video,
}

impl MediaKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            MediaKind::Image => "image",
            MediaKind::Video => "video",
        }
    }
}

/// Hasil deteksi niat media dari satu pesan user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaIntent {
    pub kind: MediaKind,
    /// Prompt bersih untuk muse2api (tanpa kata perintah/ukuran/durasi).
    pub prompt: String,
    /// Rasio aspek muse2api: "1:1" | "16:9" | "9:16" | "4:3" | "3:4".
    pub size: String,
    /// Durasi video (detik) — hanya untuk video.
    pub duration_secs: Option<u32>,
}

/// Kategori kegagalan generate (untuk teks error lokal).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaFailure {
    /// Antrean generate muse2api penuh (HTTP 429 saat buat task).
    QueueFull,
    /// Task gagal / balasan tak terduga / file tidak valid.
    Failed,
    /// Polling melewati batas waktu.
    Timeout,
    /// Layanan media tidak tersedia (mis. kredensial upstream bermasalah).
    Unavailable,
    /// Model menolak generate (balasan teks, bukan media) — mis.
    /// video tidak tersedia untuk akun/wilayah ini; retry tidak membantu.
    NotAvailable,
}

/// Kata yang membatalkan deteksi: pesan MEMBAHAS media, bukan MEMINTA
/// dibuatkan ("jelaskan cara buat gambar" tetap chat biasa).
const NEGATIVES: &[&str] = &[
    "jelaskan",
    "deskripsikan",
    "analisis",
    "analisa",
    "apa itu",
    "apa yang ada",
    "ceritakan",
    "tolong jelaskan",
    "maksudnya",
    "artinya",
    "apa maksud",
    "bedanya",
    "perbedaan",
    "bagaimana cara",
    "gimana cara",
];

/// Pemicu video — dicek DULU (lebih spesifik daripada gambar).
/// (frasa, kata benda yang dipertahankan di prompt). Kata benda desain
/// dipertahankan karena membawa makna gaya; kata generik (video/klip)
/// dibuang karena jenis media sudah ditangkap `kind`.
const VIDEO_TRIGGERS: &[(&str, Option<&str>)] = &[
    ("buatkan video", None),
    ("buat video", None),
    ("buatin video", None),
    ("bikinkan video", None),
    ("bikin video", None),
    ("buatkan klip", None),
    ("buat klip", None),
    ("buatin klip", None),
    ("generate video", None),
    ("generate a video", None),
    ("create a video", None),
    ("make a video", None),
    ("buatkan film", None),
    ("buat film", None),
];

/// Pemicu gambar. Kata benda desain (logo/poster/kartun/ilustrasi/
/// lukisan/sketsa) dipertahankan di prompt — "buatkan logo kopi" harus
/// tetap menghasilkan logo, bukan sekadar gambar kopi.
const IMAGE_TRIGGERS: &[(&str, Option<&str>)] = &[
    ("buatkan gambar", None),
    ("buat gambar", None),
    ("buatin gambar", None),
    ("bikinkan gambar", None),
    ("bikin gambar", None),
    ("gambarkan", None),
    ("buatkan foto", None),
    ("buat foto", None),
    ("buatin foto", None),
    ("buatkan ilustrasi", Some("ilustrasi")),
    ("buat ilustrasi", Some("ilustrasi")),
    ("buatkan lukisan", Some("lukisan")),
    ("buat lukisan", Some("lukisan")),
    ("buatkan kartun", Some("kartun")),
    ("buatkan poster", Some("poster")),
    ("buatkan logo", Some("logo")),
    ("buat logo", Some("logo")),
    ("buatkan sketsa", Some("sketsa")),
    ("buat sketsa", Some("sketsa")),
    ("generate image", None),
    ("generate an image", None),
    ("generate a picture", None),
    ("create an image", None),
    ("create a picture", None),
    ("draw a", None),
    ("draw an", None),
    ("draw me", None),
];

/// Cari frasa dengan batas kata (bukan subkata): "buat gambar" tidak
/// boleh cocok di dalam "memBUAT GAMBARan". Batas = awal/akhir string
/// atau karakter non-alphanumeric.
fn find_phrase(hay: &str, phrase: &str) -> Option<usize> {
    let bytes = hay.as_bytes();
    let mut start = 0;
    while let Some(pos) = hay[start..].find(phrase) {
        let i = start + pos;
        let before_ok = i == 0 || !bytes[i - 1].is_ascii_alphanumeric();
        let after = i + phrase.len();
        let after_ok = after >= bytes.len() || !bytes[after].is_ascii_alphanumeric();
        if before_ok && after_ok {
            return Some(i);
        }
        start = i + 1;
    }
    None
}

/// Hapus semua kemunculan frasa (batas kata) — diganti satu spasi.
fn remove_phrase(s: &str, phrase: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(pos) = find_phrase(rest, phrase) {
        out.push_str(&rest[..pos]);
        out.push(' ');
        rest = &rest[pos + phrase.len()..];
    }
    out.push_str(rest);
    out
}

const ASPECT_WORDS: &[&str] = &[
    "16:9", "16/9", "landscape", "lanskap", "9:16", "9/16", "portrait", "potret", "vertikal",
    "vertical", "1:1", "square", "kotak", "4:3", "4/3", "3:4", "3/4",
];

const DURATION_PHRASES: &[&str] = &[
    "10 detik", "8 detik", "6 detik", "5 detik", "10 seconds", "8 seconds", "6 seconds",
    "5 seconds", "10s", "8s", "6s", "5s",
];

/// Bersihkan sisa prompt: buang frasa durasi + kata aspek, buang
/// pengisi awal ("of", "tentang", ...), rapikan spasi/tanda baca.
fn clean_prompt(raw: &str) -> String {
    let mut s = raw.to_string();
    for phrase in DURATION_PHRASES {
        s = remove_phrase(&s, phrase);
    }
    let words: Vec<&str> = s
        .split_whitespace()
        .filter(|w| {
            let w2 = w.trim_matches(|c: char| c.is_ascii_punctuation());
            !ASPECT_WORDS.contains(&w2)
        })
        .collect();
    let mut out = words.join(" ");
    // Buang pengisi awal berulang ("generate image of a cat" -> "cat").
    loop {
        let t = out.trim_start();
        let mut stripped = false;
        for f in [
            "of ", "a ", "an ", "the ", "tentang ", "dengan ", "yang ", "untuk ", "bertema ",
            "tema ",
        ] {
            if let Some(rest) = t.strip_prefix(f) {
                out = rest.trim_start().to_string();
                stripped = true;
                break;
            }
        }
        if !stripped {
            break;
        }
    }
    out.trim()
        .trim_matches(|c| c == ',' || c == '.')
        .trim()
        .to_string()
}

/// Rasio aspek dari teks (posisi paling awal menang; None = default).
fn detect_size(text: &str) -> Option<&'static str> {
    const OPTS: &[(&str, &str)] = &[
        ("16:9", "16:9"),
        ("16/9", "16:9"),
        ("landscape", "16:9"),
        ("lanskap", "16:9"),
        ("9:16", "9:16"),
        ("9/16", "9:16"),
        ("portrait", "9:16"),
        ("potret", "9:16"),
        ("vertikal", "9:16"),
        ("vertical", "9:16"),
        ("4:3", "4:3"),
        ("4/3", "4:3"),
        ("3:4", "3:4"),
        ("3/4", "3:4"),
        ("1:1", "1:1"),
        ("square", "1:1"),
        ("kotak", "1:1"),
    ];
    let mut best: Option<(usize, &'static str)> = None;
    for (needle, size) in OPTS {
        if let Some(pos) = find_phrase(text, needle) {
            if best.map_or(true, |(p, _)| pos < p) {
                best = Some((pos, size));
            }
        }
    }
    best.map(|(_, size)| size)
}

/// Durasi video dari teks (posisi paling awal menang; None = default).
fn detect_duration(text: &str) -> Option<u32> {
    const OPTS: &[(&str, u32)] = &[
        ("10 detik", 10),
        ("10 seconds", 10),
        ("10s", 10),
        ("8 detik", 8),
        ("8 seconds", 8),
        ("8s", 8),
        ("6 detik", 6),
        ("6 seconds", 6),
        ("6s", 6),
        ("5 detik", 5),
        ("5 seconds", 5),
        ("5s", 5),
    ];
    let mut best: Option<(usize, u32)> = None;
    for (needle, secs) in OPTS {
        if let Some(pos) = find_phrase(text, needle) {
            if best.map_or(true, |(p, _)| pos < p) {
                best = Some((pos, *secs));
            }
        }
    }
    best.map(|(_, secs)| secs)
}

/// Deteksi niat generate media dari satu pesan user.
/// `has_attachments` = pesan membawa lampiran (v1: edit dari lampiran
/// tidak dibangun -> bukan media). None = chat biasa.
pub fn detect_media_intent(text: &str, has_attachments: bool) -> Option<MediaIntent> {
    if has_attachments {
        return None;
    }
    let norm = text
        .to_lowercase()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    // Kata pengisi di antara kata kerja dan kata benda ("buatkan LAGI
    // gambar kuda") — "lagi"/"dong" hanya penanda, bukan subjek, jadi
    // dibuang sebelum pencocokan pemicu (8 Des 2026: "buatkan lagi
    // gambar kuda" lolos dari deteksi karena "lagi" memutus frasa).
    const FILLER_WORDS: &[&str] = &["lagi", "dong"];
    let norm = norm
        .split_whitespace()
        .filter(|w| !FILLER_WORDS.contains(w))
        .collect::<Vec<_>>()
        .join(" ");
    if norm.is_empty() {
        return None;
    }
    if NEGATIVES.iter().any(|n| find_phrase(&norm, n).is_some()) {
        return None;
    }
    for (trig, keep) in VIDEO_TRIGGERS {
        if let Some(pos) = find_phrase(&norm, trig) {
            let prompt = clean_prompt(&norm[pos + trig.len()..]);
            if prompt.is_empty() {
                return None;
            }
            let prompt = match keep {
                Some(k) => format!("{k} {prompt}"),
                None => prompt,
            };
            return Some(MediaIntent {
                kind: MediaKind::Video,
                prompt,
                size: detect_size(&norm).unwrap_or("9:16").to_string(),
                duration_secs: Some(detect_duration(&norm).unwrap_or(5)),
            });
        }
    }
    for (trig, keep) in IMAGE_TRIGGERS {
        if let Some(pos) = find_phrase(&norm, trig) {
            let prompt = clean_prompt(&norm[pos + trig.len()..]);
            if prompt.is_empty() {
                return None;
            }
            let prompt = match keep {
                Some(k) => format!("{k} {prompt}"),
                None => prompt,
            };
            return Some(MediaIntent {
                kind: MediaKind::Image,
                prompt,
                size: detect_size(&norm).unwrap_or("1:1").to_string(),
                duration_secs: None,
            });
        }
    }
    None
}

/// Normalisasi locale client ke salah satu dari 6 bahasa web
/// ("id-ID" -> "id"); tidak dikenal/kosong -> "id".
fn locale2(locale: &str) -> &'static str {
    let l = locale.trim().to_ascii_lowercase();
    match l.get(..2).unwrap_or("id") {
        "id" => "id",
        "en" => "en",
        "ja" => "ja",
        "ko" => "ko",
        "zh" => "zh",
        "es" => "es",
        _ => "id",
    }
}

/// Teks balasan asisten saat media berhasil (pesan singkat + lampiran).
/// Terjemahan ditulis agen (bukan penutur asli) — sama seperti kamus
/// web (butir 23): wajar dan konsisten, nuansa belum direview native.
pub fn reply_text(kind: &MediaKind, locale: &str) -> &'static str {
    match (kind, locale2(locale)) {
        (MediaKind::Image, "id") => "Ini gambarnya.",
        (MediaKind::Image, "en") => "Here's your image.",
        (MediaKind::Image, "ja") => "画像はこちらです。",
        (MediaKind::Image, "ko") => "이미지입니다.",
        (MediaKind::Image, "zh") => "这是你要的图片。",
        (MediaKind::Image, "es") => "Aquí tienes la imagen.",
        (MediaKind::Video, "id") => "Ini videonya.",
        (MediaKind::Video, "en") => "Here's your video.",
        (MediaKind::Video, "ja") => "動画はこちらです。",
        (MediaKind::Video, "ko") => "동영상입니다.",
        (MediaKind::Video, "zh") => "这是你要的视频。",
        (MediaKind::Video, "es") => "Aquí tienes el video.",
        _ => "Ini gambarnya.",
    }
}

/// Teks error ramah (pesan asisten) saat generate gagal — tanpa
/// detail teknis upstream, tanpa lampiran.
pub fn failure_text(failure: MediaFailure, kind: &MediaKind, locale: &str) -> &'static str {
    match (failure, kind, locale2(locale)) {
        (MediaFailure::QueueFull, MediaKind::Image, "id") => {
            "Antrean pembuatan gambar sedang penuh. Coba lagi sebentar lagi."
        }
        (MediaFailure::QueueFull, MediaKind::Image, "en") => {
            "The image generation queue is full. Please try again shortly."
        }
        (MediaFailure::QueueFull, MediaKind::Image, "ja") => {
            "画像生成の待ち行列がいっぱいです。しばらくしてからもう一度お試しください。"
        }
        (MediaFailure::QueueFull, MediaKind::Image, "ko") => {
            "이미지 생성 대기열이 가득 찼습니다. 잠시 후 다시 시도해 주세요."
        }
        (MediaFailure::QueueFull, MediaKind::Image, "zh") => "图片生成队列已满，请稍后再试。",
        (MediaFailure::QueueFull, MediaKind::Image, "es") => {
            "La cola de generación de imágenes está llena. Inténtalo de nuevo en un momento."
        }
        (MediaFailure::QueueFull, MediaKind::Video, "id") => {
            "Antrean pembuatan video sedang penuh. Coba lagi sebentar lagi."
        }
        (MediaFailure::QueueFull, MediaKind::Video, "en") => {
            "The video generation queue is full. Please try again shortly."
        }
        (MediaFailure::QueueFull, MediaKind::Video, "ja") => {
            "動画生成の待ち行列がいっぱいです。しばらくしてからもう一度お試しください。"
        }
        (MediaFailure::QueueFull, MediaKind::Video, "ko") => {
            "동영상 생성 대기열이 가득 찼습니다. 잠시 후 다시 시도해 주세요."
        }
        (MediaFailure::QueueFull, MediaKind::Video, "zh") => "视频生成队列已满，请稍后再试。",
        (MediaFailure::QueueFull, MediaKind::Video, "es") => {
            "La cola de generación de vídeos está llena. Inténtalo de nuevo en un momento."
        }
        (MediaFailure::Timeout, MediaKind::Image, "id") => {
            "Pembuatan gambar memakan waktu terlalu lama. Coba lagi."
        }
        (MediaFailure::Timeout, MediaKind::Image, "en") => {
            "Image generation took too long. Please try again."
        }
        (MediaFailure::Timeout, MediaKind::Image, "ja") => {
            "画像生成に時間がかかりすぎました。もう一度お試しください。"
        }
        (MediaFailure::Timeout, MediaKind::Image, "ko") => {
            "이미지 생성 시간이 너무 오래 걸렸습니다. 다시 시도해 주세요."
        }
        (MediaFailure::Timeout, MediaKind::Image, "zh") => "图片生成耗时过长，请重试。",
        (MediaFailure::Timeout, MediaKind::Image, "es") => {
            "La generación de la imagen tardó demasiado. Inténtalo de nuevo."
        }
        (MediaFailure::Timeout, MediaKind::Video, "id") => {
            "Pembuatan video memakan waktu terlalu lama. Coba lagi."
        }
        (MediaFailure::Timeout, MediaKind::Video, "en") => {
            "Video generation took too long. Please try again."
        }
        (MediaFailure::Timeout, MediaKind::Video, "ja") => {
            "動画生成に時間がかかりすぎました。もう一度お試しください。"
        }
        (MediaFailure::Timeout, MediaKind::Video, "ko") => {
            "동영상 생성 시간이 너무 오래 걸렸습니다. 다시 시도해 주세요."
        }
        (MediaFailure::Timeout, MediaKind::Video, "zh") => "视频生成耗时过长，请重试。",
        (MediaFailure::Timeout, MediaKind::Video, "es") => {
            "La generación del vídeo tardó demasiado. Inténtalo de nuevo."
        }
        (MediaFailure::Unavailable, _, "id") => {
            "Layanan media sedang bermasalah, admin sedang memperbaikinya."
        }
        (MediaFailure::Unavailable, _, "en") => {
            "The media service is having issues; the admin is looking into it."
        }
        (MediaFailure::Unavailable, _, "ja") => {
            "メディアサービスに問題が発生しています。管理者が対応中です。"
        }
        (MediaFailure::Unavailable, _, "ko") => {
            "미디어 서비스에 문제가 발생했습니다. 관리자가 확인 중입니다."
        }
        (MediaFailure::Unavailable, _, "zh") => "媒体服务出现问题，管理员正在处理。",
        (MediaFailure::Unavailable, _, "es") => {
            "El servicio de medios tiene problemas; el administrador lo está revisando."
        }
        (MediaFailure::NotAvailable, MediaKind::Video, "id") => {
            "Pembuatan video belum tersedia untuk akun ini. Gambar tetap bisa dibuat."
        }
        (MediaFailure::NotAvailable, MediaKind::Video, "en") => {
            "Video generation isn't available for this account. Images still work."
        }
        (MediaFailure::NotAvailable, MediaKind::Video, "ja") => {
            "このアカウントでは動画生成を利用できません。画像は作れます。"
        }
        (MediaFailure::NotAvailable, MediaKind::Video, "ko") => {
            "이 계정에서는 동영상 생성을 사용할 수 없습니다. 이미지는 만들 수 있습니다."
        }
        (MediaFailure::NotAvailable, MediaKind::Video, "zh") => {
            "此账号暂不支持视频生成，但可以生成图片。"
        }
        (MediaFailure::NotAvailable, MediaKind::Video, "es") => {
            "La generación de vídeos no está disponible para esta cuenta. Las imágenes sí se pueden crear."
        }
        (MediaFailure::NotAvailable, MediaKind::Image, "id") => {
            "Pembuatan gambar tidak tersedia untuk akun ini saat ini."
        }
        (MediaFailure::NotAvailable, MediaKind::Image, "en") => {
            "Image generation isn't available for this account right now."
        }
        (MediaFailure::NotAvailable, MediaKind::Image, "ja") => {
            "このアカウントでは現在画像生成を利用できません。"
        }
        (MediaFailure::NotAvailable, MediaKind::Image, "ko") => {
            "이 계정에서는 현재 이미지 생성을 사용할 수 없습니다."
        }
        (MediaFailure::NotAvailable, MediaKind::Image, "zh") => "此账号目前暂不支持图片生成。",
        (MediaFailure::NotAvailable, MediaKind::Image, "es") => {
            "La generación de imágenes no está disponible para esta cuenta por ahora."
        }
        (MediaFailure::Failed, MediaKind::Image, "id") => {
            "Maaf, gambar tidak bisa dibuat. Coba lagi."
        }
        (MediaFailure::Failed, MediaKind::Image, "en") => {
            "Sorry, the image couldn't be generated. Please try again."
        }
        (MediaFailure::Failed, MediaKind::Image, "ja") => {
            "すみません、画像を生成できませんでした。もう一度お試しください。"
        }
        (MediaFailure::Failed, MediaKind::Image, "ko") => {
            "죄송합니다. 이미지를 생성하지 못했습니다. 다시 시도해 주세요."
        }
        (MediaFailure::Failed, MediaKind::Image, "zh") => "抱歉，图片生成失败，请重试。",
        (MediaFailure::Failed, MediaKind::Image, "es") => {
            "Lo siento, no se pudo generar la imagen. Inténtalo de nuevo."
        }
        (MediaFailure::Failed, MediaKind::Video, "id") => {
            "Maaf, video tidak bisa dibuat. Coba lagi."
        }
        (MediaFailure::Failed, MediaKind::Video, "en") => {
            "Sorry, the video couldn't be generated. Please try again."
        }
        (MediaFailure::Failed, MediaKind::Video, "ja") => {
            "すみません、動画を生成できませんでした。もう一度お試しください。"
        }
        (MediaFailure::Failed, MediaKind::Video, "ko") => {
            "죄송합니다. 동영상을 생성하지 못했습니다. 다시 시도해 주세요."
        }
        (MediaFailure::Failed, MediaKind::Video, "zh") => "抱歉，视频生成失败，请重试。",
        (MediaFailure::Failed, MediaKind::Video, "es") => {
            "Lo siento, no se pudo generar el vídeo. Inténtalo de nuevo."
        }
        _ => "Maaf, media tidak bisa dibuat. Coba lagi.",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image(prompt: &str) -> MediaIntent {
        MediaIntent {
            kind: MediaKind::Image,
            prompt: prompt.to_string(),
            size: "1:1".to_string(),
            duration_secs: None,
        }
    }

    fn video(prompt: &str, size: &str, secs: u32) -> MediaIntent {
        MediaIntent {
            kind: MediaKind::Video,
            prompt: prompt.to_string(),
            size: size.to_string(),
            duration_secs: Some(secs),
        }
    }

    #[test]
    fn deteksi_gambar_indonesia() {
        assert_eq!(
            detect_media_intent("buatkan gambar kucing 2d", false),
            Some(image("kucing 2d"))
        );
        assert_eq!(
            detect_media_intent("Tolong buatkan gambar kucing oren yang lucu", false),
            Some(image("kucing oren yang lucu"))
        );
        assert_eq!(
            detect_media_intent("gambarkan pemandangan gunung", false),
            Some(image("pemandangan gunung"))
        );
        assert_eq!(
            detect_media_intent("buatkan logo kopi sederhana", false),
            Some(image("logo kopi sederhana"))
        );
    }

    #[test]
    fn deteksi_kata_pengisi_lagi_dong() {
        // "lagi"/"dong" di antara kata kerja dan kata benda (8 Des 2026:
        // "buatkan lagi gambar kuda" lolos dari deteksi).
        assert_eq!(
            detect_media_intent("buatkan lagi gambar kuda", false),
            Some(image("kuda"))
        );
        assert_eq!(
            detect_media_intent("buatkan lagi video kucing menari", false),
            Some(video("kucing menari", "9:16", 5))
        );
        assert_eq!(
            detect_media_intent("tolong buatkan lagi gambar kucing oren", false),
            Some(image("kucing oren"))
        );
        assert_eq!(
            detect_media_intent("buatkan dong gambar kucing", false),
            Some(image("kucing"))
        );
        // "lagi" di akhir tetap jalan (sudah jalan sebelum perbaikan).
        assert_eq!(
            detect_media_intent("buatkan gambar kuda lagi", false),
            Some(image("kuda"))
        );
        // Tanpa subjek tetap chat biasa.
        assert_eq!(detect_media_intent("buatkan lagi gambar", false), None);
    }

    #[test]
    fn deteksi_gambar_inggris() {
        assert_eq!(
            detect_media_intent("generate image of a cat", false),
            Some(image("cat"))
        );
        assert_eq!(
            detect_media_intent("draw a cyberpunk city", false),
            Some(image("cyberpunk city"))
        );
        assert_eq!(
            detect_media_intent("create an image of a shiba inu astronaut", false),
            Some(image("shiba inu astronaut"))
        );
    }

    #[test]
    fn deteksi_video_dan_opsi() {
        assert_eq!(
            detect_media_intent("buatkan video kucing menari", false),
            Some(video("kucing menari", "9:16", 5))
        );
        assert_eq!(
            detect_media_intent("buatkan video pantai 16:9 10 detik", false),
            Some(video("pantai", "16:9", 10))
        );
        assert_eq!(
            detect_media_intent("generate video of a dog running, 8 seconds", false),
            Some(video("dog running", "9:16", 8))
        );
    }

    #[test]
    fn deteksi_ukuran_gambar() {
        assert_eq!(
            detect_media_intent("buatkan gambar kota 16:9", false),
            Some(MediaIntent {
                kind: MediaKind::Image,
                prompt: "kota".to_string(),
                size: "16:9".to_string(),
                duration_secs: None,
            })
        );
        assert_eq!(
            detect_media_intent("buatkan gambar poster vertikal", false),
            Some(MediaIntent {
                kind: MediaKind::Image,
                prompt: "poster".to_string(),
                size: "9:16".to_string(),
                duration_secs: None,
            })
        );
    }

    #[test]
    fn negatif_bukan_media() {
        // Membahas gambar, bukan meminta dibuatkan.
        assert_eq!(detect_media_intent("jelaskan gambar ini", false), None);
        assert_eq!(
            detect_media_intent("jelaskan cara buat gambar yang bagus", false),
            None
        );
        assert_eq!(detect_media_intent("apa kabar", false), None);
        assert_eq!(detect_media_intent("gambar apa ini?", false), None);
        assert_eq!(
            detect_media_intent("ceritakan tentang gambar kucing itu", false),
            None
        );
        // Subkata "membuat gambaran" bukan pemicu.
        assert_eq!(
            detect_media_intent("membuat gambaran besar soal itu", false),
            None
        );
        // Pemicu tanpa subjek -> chat biasa (model bisa bertanya).
        assert_eq!(detect_media_intent("buatkan gambar", false), None);
        assert_eq!(detect_media_intent("buatkan video", false), None);
        // Lampiran -> bukan media v1 (edit = follow-up).
        assert_eq!(
            detect_media_intent("buatkan gambar kucing", true),
            None
        );
        // Teks kosong.
        assert_eq!(detect_media_intent("   ", false), None);
    }

    #[test]
    fn teks_balasan_semua_bahasa() {
        for loc in ["id", "en", "ja", "ko", "zh", "es", "id-ID", "xx", ""] {
            assert!(!reply_text(&MediaKind::Image, loc).is_empty());
            assert!(!reply_text(&MediaKind::Video, loc).is_empty());
            for f in [
                MediaFailure::QueueFull,
                MediaFailure::Failed,
                MediaFailure::Timeout,
                MediaFailure::Unavailable,
                MediaFailure::NotAvailable,
            ] {
                assert!(!failure_text(f, &MediaKind::Image, loc).is_empty());
                assert!(!failure_text(f, &MediaKind::Video, loc).is_empty());
            }
        }
        assert_eq!(reply_text(&MediaKind::Image, "id"), "Ini gambarnya.");
        assert_eq!(reply_text(&MediaKind::Video, "id"), "Ini videonya.");
        assert_eq!(
            failure_text(MediaFailure::NotAvailable, &MediaKind::Video, "id"),
            "Pembuatan video belum tersedia untuk akun ini. Gambar tetap bisa dibuat."
        );
        assert_eq!(
            failure_text(MediaFailure::NotAvailable, &MediaKind::Image, "id"),
            "Pembuatan gambar tidak tersedia untuk akun ini saat ini."
        );
        assert_eq!(locale2("en-US"), "en");
        assert_eq!(locale2("xx"), "id");
    }
}
