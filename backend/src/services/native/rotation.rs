// Parse + merge rotasi Set-Cookie (Modul 10, §6.4/§16 desain).
//
// KEPUTUSAN Rams 8 Des 07:58 WIB: aturan lama "header atomik, tanpa
// auto-merge" DIBALIKKAN — backend kini BOLEH mengikuti rotasi
// Set-Cookie dari respons /api/session, seperti yang dilakukan muse2api
// (`renew_session_http` di engine.py: GET /api/session, panen
// Set-Cookie — value + Expires — lalu simpan).
//
// Pola yang diikuti dari muse2api (temuan riset 8 Des 08:03 WIB):
// - TIDAK ADA endpoint /refresh terpisah — renewal-nya adalah
//   GET /api/session itu sendiri.
// - Panen Set-Cookie DULU, sebelum menilai status workspace: respons
//   200 non-"assigned" pun bisa membawa rotasi, dan rotasi itu tetap
//   disimpan. Karena itu merge dilakukan untuk SEMUA respons HTTP 200
//   (apa pun isi body-nya), BUKAN hanya bila sesi "alive".
// - Nilai +48 jam (hatch_vml) / +30 hari (hatch_sess) / +1 tahun
//   (hatch_gw) dari docstring muse2api adalah nilai yang DIKEMBALIKAN
//   server sebagai atribut Expires — BUKAN konstanta untuk di-hardcode.
//   Kode ini hanya membaca atribut yang diterima, tidak pernah
//   mengarang expiry.
// - Throttle: akun yang statusnya OK (active) dan terakhir di-renew
//   <10 menit lalu TIDAK di-renew lagi (keepalive muse2api jalan tiap
//   15 menit, jadi throttle ini praktis hanya menahan ketukan manual
//   "Uji sesi"/"Refresh sesi" yang beruntun).
//
// Batasan keamanan (sengaja menyimpang dari "panen selalu"):
// - Respons NON-2xx (401/403/dll.) TIDAK PERNAH di-merge: sesi mati /
//   diblokir bukan sumber rotasi yang tepercaya — respons 401 bisa
//   membawa Set-Cookie penghapus yang akan merusak header tersimpan
//   (mis. menghapus hatch_sess). Rotasi hanya dari HTTP 200.
// - TIDAK PERNAH menulis nilai cookie ke log: yang dicatat hanya NAMA
//   cookie yang dirotasi + expires_at lama vs baru.
//
// Aturan merge (dipegang teguh):
// - ganti value untuk nama cookie yang sama; tambahkan nama baru bila
//   ada; JANGAN hapus nama lain yang tidak ada di rotasi;
// - penghapusan eksplisit server (value kosong + Expires lampau atau
//   Max-Age <= 0) menghapus nama itu dari header;
// - `expires_at` HANYA digeser oleh expiry `hatch_vml` yang lebih
//   lambat dari yang tersimpan — hatch_vml-lah penentu umur akun
//   (§1.3); expiry cookie lain (mis. hatch_gw +1 tahun) TIDAK BOLEH
//   menggelembungkan estimasi umur sesi. Bila hatch_vml dirotasi
//   TANPA atribut expiry, expires_at tidak bergerak (tetap anchor
//   import + 2 hari) — inilah yang diuji eksperimen Q3;
// - TIDAK PERNAH menulis nilai cookie ke log: yang dicatat hanya NAMA
//   cookie yang dirotasi + expires_at lama vs baru.

use chrono::{DateTime, NaiveDateTime, Utc};
use sqlx::PgPool;
use tracing::{info, warn};
use uuid::Uuid;

use crate::models::cookies::{self, UpstreamCookie};
use crate::services::cookie_crypto;

/// Jendela "segera kedaluwarsa": sisa umur < 6 jam (keputusan 8 Des
/// 07:58 WIB — desain awal §10 memakai 12 jam, diubah jadi 6 jam).
/// Dipakai backend (health check) dan SQL (flag `expires_soon` di
/// COOKIE_COLS) — keduanya harus memakai angka yang sama.
pub const EXPIRY_SOON_WINDOW_SECS: i64 = 6 * 3600;

/// Throttle renewal (pola muse2api): akun yang statusnya OK dan
/// terakhir di-renew <10 menit lalu tidak di-renew lagi. Jam throttle
/// adalah `rotation_noted_at` (terakhir rotasi diamati/diterapkan).
pub const RENEW_THROTTLE_SECS: i64 = 10 * 60;

/// Apakah renewal harus dilewati: status OK (active) DAN terakhir
/// di-renew kurang dari 10 menit lalu. Status lain (rate_limited /
/// blocked / dead) tidak di-throttle — rotasi di sana tetap berarti.
pub fn should_skip_renewal(
    status: &str,
    last_renewed_at: Option<DateTime<Utc>>,
    now: DateTime<Utc>,
) -> bool {
    status == "active"
        && last_renewed_at
            .is_some_and(|t| t > now - chrono::Duration::seconds(RENEW_THROTTLE_SECS))
}

/// Satu baris `Set-Cookie` hasil parse (nilai ADA di memori saja —
/// jangan pernah log/print struct ini).
#[derive(Debug, Clone)]
pub struct RotatedCookie {
    pub name: String,
    pub value: String,
    /// Expiry dari atribut Expires/Max-Age (Max-Age menang, RFC 6265).
    pub expires: Option<DateTime<Utc>>,
    /// Server menghapus cookie ini (value kosong + expiry lampau /
    /// Max-Age <= 0).
    pub delete: bool,
}

/// Parse satu baris `Set-Cookie`. None bila baris tidak bisa diparse
/// (nama kosong/ber-spasi, tanpa '=', nilai kosong tanpa sinyal hapus).
pub fn parse_set_cookie(line: &str) -> Option<RotatedCookie> {
    let line = line.trim();
    if line.is_empty() {
        return None;
    }
    let mut parts = line.split(';');
    let first = parts.next()?.trim();
    let eq = first.find('=')?;
    let name = first[..eq].trim();
    let value = first[eq + 1..].trim();
    if name.is_empty() || name.chars().any(|c| c.is_whitespace() || c == '=') {
        return None;
    }
    let mut expires: Option<DateTime<Utc>> = None;
    let mut max_age: Option<i64> = None;
    for attr in parts {
        let attr = attr.trim();
        if attr.is_empty() {
            continue;
        }
        let (k, v) = match attr.split_once('=') {
            Some((k, v)) => (k.trim().to_ascii_lowercase(), v.trim()),
            None => (attr.to_ascii_lowercase(), ""),
        };
        match k.as_str() {
            "expires" => expires = parse_http_date(v),
            "max-age" => max_age = v.parse::<i64>().ok(),
            _ => {}
        }
    }
    let now = Utc::now();
    let (expires, delete) = match max_age {
        Some(s) if s <= 0 => (None, true),
        Some(s) => (Some(now + chrono::Duration::seconds(s)), false),
        None => (expires, false),
    };
    let delete = delete || (value.is_empty() && expires.is_some_and(|e| e <= now));
    if value.is_empty() && !delete {
        // Nilai kosong tanpa sinyal hapus — baris aneh, abaikan saja.
        return None;
    }
    Some(RotatedCookie {
        name: name.to_string(),
        value: value.to_string(),
        expires,
        delete,
    })
}

/// Parse tanggal HTTP ("Wed, 10 Dec 2026 07:01:00 GMT") — buang nama
/// hari + zona, parse sisanya sebagai UTC. None bila format tak dikenal
/// (expiry tidak terbukti — jangan mengarang tanggal).
fn parse_http_date(s: &str) -> Option<DateTime<Utc>> {
    let mut t = s.trim();
    if let Some(comma) = t.find(',') {
        t = t[comma + 1..].trim_start();
    }
    for tz in [" GMT", " UTC", " UT"] {
        if let Some(rest) = t.strip_suffix(tz) {
            t = rest;
            break;
        }
    }
    let t = t.trim();
    NaiveDateTime::parse_from_str(t, "%d %b %Y %H:%M:%S")
        .or_else(|_| NaiveDateTime::parse_from_str(t, "%e %b %Y %H:%M:%S"))
        .ok()
        .map(|naive| naive.and_utc())
}

/// Gabungkan rotasi ke header tersimpan. Mengembalikan (header hasil
/// merge, nama-nama yang BENAR-BENAR berubah — diganti/ditambah/dihapus).
/// Urutan nama lama dipertahankan; nama baru ditambahkan di akhir.
pub fn merge_header(stored: &str, rotated: &[RotatedCookie]) -> (String, Vec<String>) {
    let mut pairs: Vec<(String, String)> = stored
        .split(';')
        .filter_map(|seg| {
            let seg = seg.trim();
            if seg.is_empty() {
                return None;
            }
            let eq = seg.find('=')?;
            let name = seg[..eq].trim();
            let value = seg[eq + 1..].trim();
            if name.is_empty() || value.is_empty() {
                return None;
            }
            Some((name.to_string(), value.to_string()))
        })
        .collect();
    let mut changed: Vec<String> = Vec::new();
    for r in rotated {
        if let Some(idx) = pairs.iter().position(|(n, _)| n == &r.name) {
            if r.delete {
                pairs.remove(idx);
                changed.push(r.name.clone());
            } else if pairs[idx].1 != r.value {
                pairs[idx].1 = r.value.clone();
                changed.push(r.name.clone());
            }
        } else if !r.delete {
            pairs.push((r.name.clone(), r.value.clone()));
            changed.push(r.name.clone());
        }
    }
    let merged = pairs
        .iter()
        .map(|(n, v)| format!("{n}={v}"))
        .collect::<Vec<_>>()
        .join("; ");
    (merged, changed)
}

/// Nama-nama cookie di satu header kanonis (untuk `cookie_names`).
pub fn header_names(header: &str) -> Vec<String> {
    header
        .split(';')
        .filter_map(|seg| {
            let seg = seg.trim();
            let eq = seg.find('=')?;
            let name = seg[..eq].trim();
            if name.is_empty() {
                None
            } else {
                Some(name.to_string())
            }
        })
        .collect()
}

/// Expiry baru bila ada bukti: hanya expiry `hatch_vml` yang lebih
/// lambat dari yang tersimpan yang menggeser `expires_at`. Mengembalikan
/// Some(expiry baru) bila perlu update, None bila tidak ada perubahan.
/// Expiry cookie lain (mis. hatch_gw) sengaja diabaikan di sini —
/// lihat komentar modul.
pub fn expiry_after_merge(
    current: Option<DateTime<Utc>>,
    rotated: &[RotatedCookie],
) -> Option<DateTime<Utc>> {
    let mut best = current;
    for r in rotated {
        if r.delete || r.name != "hatch_vml" {
            continue;
        }
        if let Some(e) = r.expires {
            if best.is_none_or(|b| e > b) {
                best = Some(e);
            }
        }
    }
    if best != current {
        best
    } else {
        None
    }
}

/// Apakah `expires_at` sudah masuk jendela "segera kedaluwarsa"
/// (< 6 jam dari `now`, termasuk yang sudah lewat).
pub fn is_expires_soon(expires_at: Option<DateTime<Utc>>, now: DateTime<Utc>) -> bool {
    expires_at
        .is_some_and(|e| e < now + chrono::Duration::seconds(EXPIRY_SOON_WINDOW_SECS))
}

/// Terapkan rotasi Set-Cookie ke baris cookie tersimpan (bila ada
/// perubahan): merge header → enkripsi ulang → simpan. Mengembalikan
/// baris cookie yang diperbarui bila merge diterapkan, None bila tidak
/// ada perubahan / tidak ada yang bisa diparse / gagal simpan / kena
/// throttle renewal (<10 menit sejak renew terakhir pada cookie aktif).
/// `status` + `last_renewed_at` adalah status dan `rotation_noted_at`
/// baris cookie SEBELUM probe ini (untuk throttle).
/// Mencatat NAMA yang dirotasi + expires_at lama vs baru ke log
/// (TANPA nilai cookie).
///
/// PANGGIL FUNGSI INI HANYA untuk respons HTTP 200 (apa pun isi
/// body-nya — rotasi dipanen SEBELUM menilai status workspace, §16).
/// Respons non-2xx (401/403/dll.) JANGAN pernah di-merge: sesi mati /
/// diblokir bukan sumber rotasi tepercaya.
pub async fn apply_rotation_if_any(
    pool: &PgPool,
    key: &[u8; 32],
    cookie_id: Uuid,
    stored_header: &str,
    set_cookies: &[String],
    current_expires_at: Option<DateTime<Utc>>,
    status: &str,
    last_renewed_at: Option<DateTime<Utc>>,
) -> Option<UpstreamCookie> {
    if set_cookies.is_empty() {
        return None;
    }
    if should_skip_renewal(status, last_renewed_at, Utc::now()) {
        info!("rotasi cookie {cookie_id}: dilewati throttle (baru di-renew <10 menit lalu)");
        return None;
    }
    let rotated: Vec<RotatedCookie> = set_cookies
        .iter()
        .filter_map(|line| parse_set_cookie(line))
        .collect();
    if rotated.is_empty() {
        warn!("rotasi cookie {cookie_id}: Set-Cookie diterima tapi tidak ada yang bisa diparse");
        return None;
    }
    let (merged, changed) = merge_header(stored_header, &rotated);
    if changed.is_empty() || merged == stored_header {
        return None;
    }
    let new_expires = expiry_after_merge(current_expires_at, &rotated);
    let (ct, nonce) = cookie_crypto::encrypt(key, merged.as_bytes());
    let names = header_names(&merged);
    match cookies::apply_cookie_rotation(
        pool,
        cookie_id,
        &ct,
        nonce.as_slice(),
        &names,
        new_expires,
        &changed,
    )
    .await
    {
        Ok(Some(updated)) => {
            info!(
                "rotasi cookie {cookie_id}: dirotasi {changed:?}; expires_at {current_expires_at:?} -> {:?}",
                updated.expires_at
            );
            Some(updated)
        }
        Ok(None) => {
            warn!("rotasi cookie {cookie_id}: baris cookie tidak ditemukan saat menyimpan rotasi");
            None
        }
        Err(e) => {
            warn!("rotasi cookie {cookie_id}: gagal menyimpan header hasil rotasi: {e}");
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    // Semua nilai di tes ini DUMMY — bukan cookie asli.
    fn dt(y: i32, m: u32, d: u32, h: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(y, m, d, h, 0, 0).unwrap()
    }

    #[test]
    fn parse_set_cookie_lengkap() {
        let r = parse_set_cookie(
            "hatch_gw=dummy-gw2; Expires=Fri, 01 Jan 2027 00:00:00 GMT; Path=/; Secure; HttpOnly",
        )
        .expect("harus ter-parse");
        assert_eq!(r.name, "hatch_gw");
        assert_eq!(r.value, "dummy-gw2");
        assert_eq!(r.expires, Some(dt(2027, 1, 1, 0)));
        assert!(!r.delete);
    }

    #[test]
    fn parse_max_age_menang_atas_expires() {
        // Max-Age 3600 -> expiry ~sekarang+1 jam; Expires 2027 diabaikan.
        let before = Utc::now();
        let r = parse_set_cookie(
            "hatch_vml=dummy-v2; Max-Age=3600; Expires=Fri, 01 Jan 2027 00:00:00 GMT",
        )
        .expect("harus ter-parse");
        let e = r.expires.expect("Max-Age harus menghasilkan expiry");
        assert!(e >= before + chrono::Duration::seconds(3590));
        assert!(e <= Utc::now() + chrono::Duration::seconds(3610));
    }

    #[test]
    fn parse_penghapusan_eksplisit() {
        let r = parse_set_cookie("hatch_gw=; Expires=Thu, 01 Jan 1970 00:00:00 GMT; Path=/")
            .expect("penghapusan harus ter-parse");
        assert!(r.delete);
        let r2 = parse_set_cookie("hatch_gw=; Max-Age=0").expect("Max-Age 0 = hapus");
        assert!(r2.delete);
    }

    #[test]
    fn parse_bentuk_rusak_aman() {
        assert!(parse_set_cookie("").is_none());
        assert!(parse_set_cookie("tanpa-sama-dengan").is_none());
        assert!(parse_set_cookie("=nilai-tanpa-nama").is_none());
        assert!(parse_set_cookie("ha tch=x").is_none(), "nama ber-spasi ditolak");
        assert!(parse_set_cookie("hatch_gw=").is_none(), "nilai kosong tanpa sinyal hapus diabaikan");
        // Expires tak dikenal -> expiry None, tapi value tetap dipakai.
        let r = parse_set_cookie("hatch_gw=dummy-gw2; Expires=bukan-tanggal")
            .expect("value tetap diparse");
        assert_eq!(r.value, "dummy-gw2");
        assert_eq!(r.expires, None);
    }

    #[test]
    fn merge_ganti_nama_sama_tambah_nama_baru_nama_lain_utuh() {
        let stored = "hatch_sess=dummy-s; hatch_vml=dummy-v; hatch_gw=dummy-g; wd=123";
        let rotated = vec![
            parse_set_cookie("hatch_gw=dummy-gw2; Path=/").unwrap(),
            parse_set_cookie("hatch_baru=dummy-n; Path=/").unwrap(),
        ];
        let (merged, changed) = merge_header(stored, &rotated);
        assert_eq!(
            merged,
            "hatch_sess=dummy-s; hatch_vml=dummy-v; hatch_gw=dummy-gw2; wd=123; hatch_baru=dummy-n"
        );
        assert_eq!(changed, vec!["hatch_gw", "hatch_baru"]);
    }

    #[test]
    fn merge_tanpa_perubahan_tidak_mengubah() {
        let stored = "hatch_sess=dummy-s; hatch_gw=dummy-g";
        let rotated = vec![parse_set_cookie("hatch_gw=dummy-g; Path=/").unwrap()];
        let (merged, changed) = merge_header(stored, &rotated);
        assert_eq!(merged, stored);
        assert!(changed.is_empty());
    }

    #[test]
    fn merge_penghapusan_hanya_nama_yang_dihapus() {
        let stored = "hatch_sess=dummy-s; hatch_gw=dummy-g; wd=123";
        let rotated = vec![
            parse_set_cookie("hatch_gw=; Expires=Thu, 01 Jan 1970 00:00:00 GMT").unwrap(),
        ];
        let (merged, changed) = merge_header(stored, &rotated);
        assert_eq!(merged, "hatch_sess=dummy-s; wd=123");
        assert_eq!(changed, vec!["hatch_gw"]);
    }

    #[test]
    fn merge_nilai_boleh_mengandung_sama_dengan() {
        let stored = "hatch_sess=abc==def; hatch_gw=g";
        let rotated = vec![parse_set_cookie("hatch_sess=xyz==123").unwrap()];
        let (merged, changed) = merge_header(stored, &rotated);
        assert_eq!(merged, "hatch_sess=xyz==123; hatch_gw=g");
        assert_eq!(changed, vec!["hatch_sess"]);
    }

    #[test]
    fn expiry_hanya_dari_hatch_vml_yang_lebih_lambat() {
        let current = Some(dt(2026, 12, 10, 7));
        // hatch_vml lebih lambat -> geser.
        let r = vec![parse_set_cookie(
            "hatch_vml=dummy-v2; Expires=Fri, 01 Jan 2027 00:00:00 GMT",
        )
        .unwrap()];
        assert_eq!(expiry_after_merge(current, &r), Some(dt(2027, 1, 1, 0)));
        // hatch_vml lebih awal -> tidak geser (tidak pernah mundur).
        let r = vec![parse_set_cookie(
            "hatch_vml=dummy-v2; Expires=Mon, 01 Dec 2026 00:00:00 GMT",
        )
        .unwrap()];
        assert_eq!(expiry_after_merge(current, &r), None);
        // hatch_vml tanpa expiry -> tidak geser.
        let r = vec![parse_set_cookie("hatch_vml=dummy-v2; Path=/").unwrap()];
        assert_eq!(expiry_after_merge(current, &r), None);
        // hatch_gw +1 tahun -> TIDAK BOLEH menggeser expires_at.
        let r = vec![parse_set_cookie(
            "hatch_gw=dummy-g2; Expires=Fri, 01 Jan 2027 00:00:00 GMT",
        )
        .unwrap()];
        assert_eq!(expiry_after_merge(current, &r), None);
        // current None + hatch_vml ber-expiry -> pakai expiry itu.
        let r = vec![parse_set_cookie(
            "hatch_vml=dummy-v2; Expires=Fri, 01 Jan 2027 00:00:00 GMT",
        )
        .unwrap()];
        assert_eq!(expiry_after_merge(None, &r), Some(dt(2027, 1, 1, 0)));
    }

    #[test]
    fn expires_soon_ambang_6_jam() {
        let now = dt(2026, 12, 8, 8);
        assert!(is_expires_soon(Some(dt(2026, 12, 8, 13)), now), "5 jam lagi = soon");
        assert!(!is_expires_soon(Some(dt(2026, 12, 8, 14)), now), "6 jam tepat = belum soon");
        assert!(!is_expires_soon(Some(dt(2026, 12, 8, 15)), now), "7 jam lagi = belum soon");
        assert!(is_expires_soon(Some(dt(2026, 12, 7, 8)), now), "sudah lewat = soon");
        assert!(!is_expires_soon(None, now), "tanpa expires_at = tidak soon");
    }

    #[test]
    fn throttle_renewal_10_menit() {
        let now = dt(2026, 12, 8, 8);
        // Aktif + baru di-renew 5 menit lalu -> lewati.
        assert!(should_skip_renewal(
            "active",
            Some(now - chrono::Duration::seconds(300)),
            now
        ));
        // Aktif + di-renew 15 menit lalu -> jangan lewati (health check 15 menit).
        assert!(!should_skip_renewal(
            "active",
            Some(now - chrono::Duration::seconds(900)),
            now
        ));
        // Aktif + belum pernah di-renew -> jangan lewati.
        assert!(!should_skip_renewal("active", None, now));
        // Status bukan active -> tidak di-throttle walau baru di-renew.
        assert!(!should_skip_renewal(
            "rate_limited",
            Some(now - chrono::Duration::seconds(60)),
            now
        ));
        assert!(!should_skip_renewal(
            "blocked",
            Some(now - chrono::Duration::seconds(60)),
            now
        ));
    }

    #[test]
    fn header_names_urut() {
        assert_eq!(
            header_names("hatch_sess=s; hatch_vml=v; wd=123"),
            vec!["hatch_sess", "hatch_vml", "wd"]
        );
    }
}
