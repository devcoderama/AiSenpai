// Client Tokopay (Modul 7) — gateway pembayaran VIP.
// Kontrak ini DIVERIFIKASI dari implementasi SubSenpai yang sudah jalan
// (backend/internal/payments/tokopay.go, dites live 22-23 Nov 2026):
// - Buat order: GET {base}/v1/order?merchant&secret&ref_id&nominal&metode
//   (BUKAN POST JSON "Order Advanced" dari docs — POST itu selalu balas
//   {"error_msg":"JSON not valid"} untuk merchant ini, terverifikasi
//   dari VM agen + VPS yang sudah di-whitelist).
// - Cek status: GET {base}/v1/check-order?merchant_id&secret&trx_id|ref_id
// - Signature: md5(merchant_id:secret:reff_id), diverifikasi callback
//   secara waktu-konstan. Status lunas: "Success" atau "Completed".
// - reff_id = id payment kita TANPA tanda hubung (32 karakter hex).
// Harga TIDAK PERNAH dari client — dari tabel plans (lihat billing.rs).

use uuid::Uuid;

/// Channel pembayaran yang divalidasi dari daftar docs Tokopay
/// (dipakai SubSenpai, sama untuk AiSenpai).
pub const CHANNELS: &[&str] = &[
    "BRIVA",
    "BCAVA",
    "BNIVA",
    "MANDIRIVA",
    "PERMATAVA",
    "PERMATAVAA",
    "CIMBVA",
    "DANAMONVA",
    "BSIVA",
    "BNCVA",
    "SHOPEEPAY",
    "GOPAY",
    "DANA",
    "LINKAJA",
    "QRIS",
    "QRISREALTIME",
    "QRIS_REALTIME_NOBU",
    "ALFAMART",
    "INDOMARET",
    "TELKOMSEL",
    "AXIS",
    "XL",
    "TRI",
];

pub fn valid_channel(channel: &str) -> bool {
    CHANNELS.contains(&channel)
}

/// md5 hex dari "merchant_id:secret:reff_id".
pub fn signature(merchant_id: &str, secret: &str, reff_id: &str) -> String {
    let digest = md5::compute(format!("{merchant_id}:{secret}:{reff_id}").as_bytes());
    format!("{digest:x}")
}

/// Bandingkan dua string dalam waktu konstan (anti timing attack).
/// Dipakai untuk signature callback — JANGAN pakai `==` biasa.
pub fn constant_time_eq(a: &str, b: &str) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff: u8 = 0;
    for (x, y) in a.bytes().zip(b.bytes()) {
        diff |= x ^ y;
    }
    diff == 0
}

/// Verifikasi signature callback Tokopay.
pub fn verify_callback(merchant_id: &str, secret: &str, reff_id: &str, given: &str) -> bool {
    constant_time_eq(&signature(merchant_id, secret, reff_id), given)
}

/// Status Tokopay yang dianggap lunas.
pub fn is_paid(status: &str) -> bool {
    status == "Success" || status == "Completed"
}

/// Ubah reff_id (32 hex, tanpa tanda hubung) kembali menjadi UUID.
/// None bila formatnya asing — webhook dengan reff asing diabaikan
/// (tapi tetap dibalas {"status":true} supaya Tokopay berhenti retry).
pub fn reff_to_uuid(reff: &str) -> Option<Uuid> {
    if reff.len() != 32 || !reff.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let dashed = format!(
        "{}-{}-{}-{}-{}",
        &reff[0..8],
        &reff[8..12],
        &reff[12..16],
        &reff[16..20],
        &reff[20..32]
    );
    Uuid::parse_str(&dashed).ok()
}

/// Hasil buat order yang berguna untuk client (QR/VA/link bayar).
#[derive(Debug, Clone, serde::Serialize)]
pub struct OrderResult {
    pub trx_id: String,
    pub pay_url: String,
    pub nomor_va: String,
    pub qr_string: String,
    pub qr_link: String,
    pub checkout_url: String,
    pub panduan: String,
    pub total_bayar: i64,
    pub total_diterima: i64,
}

pub struct TokopayClient {
    pub base_url: String,
    pub merchant_id: String,
    pub secret: String,
}

impl TokopayClient {
    /// None bila merchant/secret belum dikonfigurasi di env.
    pub fn from_config(cfg: &crate::config::TokopayConfig) -> Option<Self> {
        match (&cfg.merchant_id, &cfg.secret) {
            (Some(m), Some(s)) if !m.is_empty() && !s.is_empty() => Some(Self {
                base_url: cfg.api_url.trim_end_matches('/').to_string(),
                merchant_id: m.clone(),
                secret: s.clone(),
            }),
            _ => None,
        }
    }

    fn http(&self) -> Result<reqwest::Client, reqwest::Error> {
        reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(30))
            .build()
    }

    /// Buat order lewat GET /v1/order.
    /// `reff_id`: id payment tanpa tanda hubung. `amount`: rupiah (dari plans).
    pub async fn create_order(
        &self,
        channel: &str,
        reff_id: &str,
        amount: i64,
    ) -> Result<OrderResult, String> {
        let url = format!(
            "{}/v1/order?merchant={}&secret={}&ref_id={}&nominal={}&metode={}",
            self.base_url,
            urlencoding(&self.merchant_id),
            urlencoding(&self.secret),
            urlencoding(reff_id),
            amount,
            urlencoding(channel),
        );
        let resp = self
            .http()
            .map_err(|e| format!("gagal siapkan HTTP client: {e}"))?
            .get(&url)
            .send()
            .await
            .map_err(|e| format!("gagal panggil Tokopay: {e}"))?;
        let raw = resp
            .text()
            .await
            .map_err(|e| format!("gagal baca respons Tokopay: {e}"))?;
        let value: serde_json::Value = serde_json::from_str(&raw)
            .map_err(|_| format!("respons Tokopay tidak terbaca: {raw}"))?;
        let status = value.get("status").and_then(|v| v.as_str()).unwrap_or("");
        let data = value.get("data");
        let trx_id = data
            .and_then(|d| d.get("trx_id"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        if status != "Success" || trx_id.is_empty() {
            let msg = value
                .get("error_msg")
                .and_then(|v| v.as_str())
                .unwrap_or(&raw)
                .to_string();
            return Err(format!("Tokopay menolak order: {msg}"));
        }
        let d = data.unwrap();
        let s = |k: &str| d.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
        let n = |k: &str| d.get(k).and_then(|v| v.as_i64()).unwrap_or(0);
        Ok(OrderResult {
            trx_id,
            pay_url: s("pay_url"),
            nomor_va: s("nomor_va"),
            qr_string: s("qr_string"),
            qr_link: s("qr_link"),
            checkout_url: s("checkout_url"),
            panduan: s("panduan_pembayaran"),
            total_bayar: n("total_bayar"),
            total_diterima: n("total_diterima"),
        })
    }

    /// Cek status order lewat GET /v1/check-order.
    /// Mengembalikan status Tokopay ("Unpaid"/"Success"/"Completed"/...).
    pub async fn check_order(&self, trx_id: &str, ref_id: &str) -> Result<String, String> {
        let mut url = format!(
            "{}/v1/check-order?merchant_id={}&secret={}",
            self.base_url,
            urlencoding(&self.merchant_id),
            urlencoding(&self.secret),
        );
        if !trx_id.is_empty() {
            url.push_str(&format!("&trx_id={}", urlencoding(trx_id)));
        } else {
            url.push_str(&format!("&ref_id={}", urlencoding(ref_id)));
        }
        let resp = self
            .http()
            .map_err(|e| format!("gagal siapkan HTTP client: {e}"))?
            .get(&url)
            .send()
            .await
            .map_err(|e| format!("gagal panggil Tokopay: {e}"))?;
        let raw = resp
            .text()
            .await
            .map_err(|e| format!("gagal baca respons Tokopay: {e}"))?;
        let value: serde_json::Value = serde_json::from_str(&raw)
            .map_err(|_| format!("respons cek status tidak terbaca: {raw}"))?;
        if value.get("status").and_then(|v| v.as_i64()) != Some(1) {
            let msg = value
                .get("error_msg")
                .and_then(|v| v.as_str())
                .unwrap_or(&raw)
                .to_string();
            return Err(format!("cek status Tokopay: {msg}"));
        }
        Ok(value
            .get("data")
            .and_then(|d| d.get("status"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string())
    }
}

/// Percent-encode minimal untuk nilai query (huruf/angka/-/_/. lolos).
fn urlencoding(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}
