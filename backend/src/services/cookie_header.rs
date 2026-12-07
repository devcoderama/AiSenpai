// Parse + validasi header Cookie utuh (Modul 10, §6.3 desain).
// Parsing dilakukan HANYA untuk dua keperluan: validasi saat tambah,
// dan tampilan NAMA cookie di dashboard. Nilai cookie tidak pernah
// disimpan terpisah dari string header utuh, dan tidak pernah ditulis
// ke log — pesan error di sini hanya menyebut NAMA cookie, bukan nilai.

/// Batas panjang header yang diterima (64 KB — header Cookie yang wajar
/// jauh di bawah ini).
pub const MAX_HEADER_LEN: usize = 64 * 1024;

/// Hasil parse header yang valid.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedHeader {
    /// Bentuk kanonis: `nama=nilai; nama=nilai` (satu baris).
    pub canonical: String,
    /// Nama-nama cookie, urutan seperti di header (untuk tampilan).
    pub names: Vec<String>,
    /// Peringatan non-fatal (mis. hatch_vml/hatch_gw tidak ada).
    pub warnings: Vec<String>,
}

/// Normalisasi + validasi string header Cookie utuh.
/// Menerima tempelan DevTools: boleh diawali prefix `Cookie:` dan boleh
/// mengandung baris baru. Menolak: header kosong, segmen tanpa `=`,
/// nama kosong/ber-spasi, header > 64 KB, dan — yang paling penting —
/// tidak adanya `hatch_sess` (kredensial login, wajib).
pub fn parse_header(raw: &str) -> Result<ParsedHeader, String> {
    // Normalisasi: buang prefix "Cookie:" bila ada, gabungkan baris baru.
    let mut text = raw.trim().to_string();
    if let Some(rest) = text.strip_prefix("Cookie:") {
        text = rest.trim().to_string();
    } else if let Some(rest) = text.strip_prefix("cookie:") {
        text = rest.trim().to_string();
    }
    let text = text.replace(['\r', '\n'], " ");
    if text.trim().is_empty() {
        return Err("header cookie kosong — tempel string header Cookie dari DevTools".to_string());
    }
    if text.len() > MAX_HEADER_LEN {
        return Err(format!(
            "header cookie terlalu panjang ({} byte, maks {} KB)",
            text.len(),
            MAX_HEADER_LEN / 1024
        ));
    }
    let mut parts: Vec<String> = Vec::new();
    let mut names: Vec<String> = Vec::new();
    for seg in text.split(';') {
        let seg = seg.trim();
        if seg.is_empty() {
            continue;
        }
        let Some(eq) = seg.find('=') else {
            return Err(format!(
                "segmen cookie tidak valid (tanpa '='): {:?}",
                seg.chars().take(40).collect::<String>()
            ));
        };
        let name = seg[..eq].trim();
        let value = seg[eq + 1..].trim();
        if name.is_empty() || name.chars().any(|c| c.is_whitespace() || c == '=') {
            return Err("nama cookie tidak valid (kosong atau mengandung spasi/'=')".to_string());
        }
        if value.is_empty() {
            return Err(format!("cookie {name} nilainya kosong"));
        }
        names.push(name.to_string());
        parts.push(format!("{name}={value}"));
    }
    if parts.is_empty() {
        return Err("header cookie kosong — tempel string header Cookie dari DevTools".to_string());
    }
    if !names.iter().any(|n| n == "hatch_sess") {
        return Err(
            "Header tidak mengandung cookie sesi hatch_sess. Pastikan Anda menyalin header \
             Cookie dari request ke muse.ai setelah login."
                .to_string(),
        );
    }
    let mut warnings = Vec::new();
    if !names.iter().any(|n| n == "hatch_vml") {
        warnings.push(
            "hatch_vml tidak ditemukan — cookie tetap disimpan, tapi umur sesi tidak bisa diestimasi."
                .to_string(),
        );
    }
    if !names.iter().any(|n| n == "hatch_gw") {
        warnings.push(
            "hatch_gw tidak ditemukan — cookie tetap disimpan, tapi sesi mungkin tidak stabil."
                .to_string(),
        );
    }
    Ok(ParsedHeader {
        canonical: parts.join("; "),
        names,
        warnings,
    })
}

/// Ubah JSON daftar cookie `[{"name": ..., "value": ...}, ...]` menjadi
/// string header kanonis, lalu validasi seperti `parse_header`.
/// Jalan alternatif dari §6.2 desain (bukan jalan utama).
pub fn parse_json_cookies(json: &serde_json::Value) -> Result<ParsedHeader, String> {
    let arr = json
        .as_array()
        .ok_or_else(|| "cookies_json harus berupa array [{name, value}]".to_string())?;
    if arr.is_empty() {
        return Err("cookies_json kosong".to_string());
    }
    let mut parts: Vec<String> = Vec::new();
    for item in arr {
        let name = item
            .get("name")
            .and_then(|v| v.as_str())
            .ok_or_else(|| "setiap item cookies_json wajib punya \"name\" string".to_string())?;
        let value = item
            .get("value")
            .and_then(|v| v.as_str())
            .ok_or_else(|| "setiap item cookies_json wajib punya \"value\" string".to_string())?;
        parts.push(format!("{name}={value}"));
    }
    parse_header(&parts.join("; "))
}

#[cfg(test)]
mod tests {
    use super::*;

    // Semua nilai di tes ini DUMMY — bukan cookie asli.

    #[test]
    fn parse_header_utuh_ok() {
        let p = parse_header("hatch_sess=dummy-s; hatch_vml=dummy-v; hatch_gw=dummy-g; _fbp=x")
            .expect("header lengkap harus lolos");
        assert_eq!(p.names, vec!["hatch_sess", "hatch_vml", "hatch_gw", "_fbp"]);
        assert_eq!(p.canonical, "hatch_sess=dummy-s; hatch_vml=dummy-v; hatch_gw=dummy-g; _fbp=x");
        assert!(p.warnings.is_empty());
    }

    #[test]
    fn parse_terima_prefix_dan_baris_baru() {
        let p = parse_header("Cookie: hatch_sess=dummy-s;\n hatch_vml=dummy-v").expect("harus lolos");
        assert_eq!(p.canonical, "hatch_sess=dummy-s; hatch_vml=dummy-v");
    }

    #[test]
    fn tolak_tanpa_hatch_sess() {
        let e = parse_header("hatch_vml=dummy-v; other=x").unwrap_err();
        assert!(e.contains("hatch_sess"), "pesan harus menyebut hatch_sess: {e}");
    }

    #[test]
    fn peringatan_tanpa_vml_gw() {
        let p = parse_header("hatch_sess=dummy-s").expect("hanya hatch_sess tetap disimpan");
        assert_eq!(p.warnings.len(), 2);
    }

    #[test]
    fn tolak_kosong_dan_rusak() {
        assert!(parse_header("").is_err());
        assert!(parse_header("   ").is_err());
        assert!(parse_header("hatch_sess").is_err(), "segmen tanpa '=' ditolak");
        assert!(parse_header("hatch_sess=").is_err(), "nilai kosong ditolak");
        assert!(parse_header("ha tch=dummy; hatch_sess=x").is_err(), "nama ber-spasi ditolak");
    }

    #[test]
    fn nilai_boleh_mengandung_sama_dengan() {
        let p = parse_header("hatch_sess=abc==def; hatch_vml=v").expect("harus lolos");
        assert_eq!(p.canonical, "hatch_sess=abc==def; hatch_vml=v");
    }

    #[test]
    fn parse_json_ok_dan_gagal() {
        let v = serde_json::json!([{"name": "hatch_sess", "value": "dummy-s"}, {"name": "hatch_vml", "value": "dummy-v"}]);
        let p = parse_json_cookies(&v).expect("JSON valid harus lolos");
        assert_eq!(p.names, vec!["hatch_sess", "hatch_vml"]);
        assert!(parse_json_cookies(&serde_json::json!({"name": "x"})).is_err());
        assert!(parse_json_cookies(&serde_json::json!([])).is_err());
    }
}
