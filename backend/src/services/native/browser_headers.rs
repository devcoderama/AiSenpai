// Fingerprint header browser bersama untuk SEMUA panggilan HTTP
// langsung backend → muse.ai (Modul 10, §1.2 desain).
//
// Sumber: tangkapan request browser asli Rams — Brave di macOS,
// 8 Des 2026. Sebelum modul ini, probe sesi memakai UA Chrome 135
// Linux + sebagian header saja, sementara probe token sudah memakai
// sebagian fingerprint Brave — tidak konsisten, dan header yang kurang
// lengkap rawan dicurigai bot. Semua panggilan HTTP langsung ke
// muse.ai WAJIB memakai `browser_headers()` di bawah, supaya
// fingerprint-nya satu dan sama dengan browser asli.
//
// Yang diseragamkan di sini HANYA fingerprint umum. Header yang
// spesifik per endpoint TETAP di endpoint masing-masing:
// - `Accept`, `Content-Type` (probe token: RSC Server Action),
// - `Origin`, `Referer` (per endpoint),
// - `Cookie` (header sesi yang diprobe — per cookie),
// - header spesifik lain (`next-action`, `x-deployment-id`).
// Yang SENGAJA tidak ada di sini:
// - `Authorization` — backend ke muse.ai memakai Cookie, bukan Bearer.
// - `x-device-id` — itu header kita sendiri ke API kita sendiri,
//   bukan ke muse.ai.
// Alur CDP/browser TIDAK memakai modul ini — browser mengirim
// header-nya sendiri.

/// User-Agent browser asli dari tangkapan Rams (Brave di macOS;
/// UA-nya identik dengan Chrome 155 macOS — brand "Brave" hanya
/// muncul di `sec-ch-ua`).
pub const BROWSER_UA: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/155.0.0.0 Safari/537.36";

/// Fingerprint browser umum (10 field, sesuai tangkapan Rams).
/// Urutan mengikuti urutan header di tangkapan; urutan tidak
/// memengaruhi fungsi, tapi dipertahankan agar mudah dibandingkan
/// dengan tangkapan asli saat debugging.
pub fn browser_headers() -> Vec<(&'static str, &'static str)> {
    vec![
        ("User-Agent", BROWSER_UA),
        ("accept-language", "en-US,en;q=0.9"),
        (
            "sec-ch-ua",
            "\"Brave\";v=\"155\", \"Chromium\";v=\"155\", \"Not(A:Brand\";v=\"24\"",
        ),
        ("sec-ch-ua-mobile", "?0"),
        ("sec-ch-ua-platform", "\"macOS\""),
        ("sec-fetch-dest", "empty"),
        ("sec-fetch-mode", "cors"),
        ("sec-fetch-site", "same-origin"),
        ("sec-gpc", "1"),
        ("priority", "u=1, i"),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn get<'a>(headers: &'a [(&'static str, &'static str)], name: &str) -> Option<&'a str> {
        headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| *v)
    }

    #[test]
    fn fingerprint_lengkap_sesuai_tangkapan_rams() {
        let h = browser_headers();
        assert_eq!(h.len(), 10, "fingerprint harus tepat 10 field");
        assert_eq!(
            get(&h, "user-agent"),
            Some("Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/155.0.0.0 Safari/537.36")
        );
        assert_eq!(get(&h, "accept-language"), Some("en-US,en;q=0.9"));
        assert_eq!(
            get(&h, "sec-ch-ua"),
            Some("\"Brave\";v=\"155\", \"Chromium\";v=\"155\", \"Not(A:Brand\";v=\"24\"")
        );
        assert_eq!(get(&h, "sec-ch-ua-mobile"), Some("?0"));
        assert_eq!(get(&h, "sec-ch-ua-platform"), Some("\"macOS\""));
        assert_eq!(get(&h, "sec-fetch-dest"), Some("empty"));
        assert_eq!(get(&h, "sec-fetch-mode"), Some("cors"));
        assert_eq!(get(&h, "sec-fetch-site"), Some("same-origin"));
        assert_eq!(get(&h, "sec-gpc"), Some("1"));
        assert_eq!(get(&h, "priority"), Some("u=1, i"));
    }

    #[test]
    fn tanpa_authorization_dan_x_device_id() {
        let h = browser_headers();
        assert!(get(&h, "authorization").is_none(), "jangan kirim Authorization ke muse.ai");
        assert!(get(&h, "x-device-id").is_none(), "x-device-id bukan header ke muse.ai");
        assert!(get(&h, "cookie").is_none(), "Cookie per-endpoint, bukan fingerprint umum");
        assert!(get(&h, "origin").is_none(), "Origin per-endpoint, bukan fingerprint umum");
        assert!(get(&h, "referer").is_none(), "Referer per-endpoint, bukan fingerprint umum");
    }
}
