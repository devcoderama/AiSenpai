// Probe sisa token/kuota upstream (Modul 10 Fase 2 — temuan Rams,
// 8 Des 07:02 WIB, terverifikasi live lewat Reqable).
//
// Cara kerja: POST https://muse.ai/ dengan header sebuah Server Action
// Next.js (Accept: text/x-component, next-action, x-deployment-id) +
// Cookie utuh tersimpan. Body: [{"includeAgreement":true}]. Respons
// adalah stream RSC (React Server Components); baris "1:{...}" berisi
// objek subscription dengan tier + usage + topup.
//
// PERINGATAN KERAPUHAN (baca sebelum mengandalkan hasil probe ini):
// - `next-action` dan `x-deployment-id` teramati 8 Des 2026 dan BISA
//   BERUBAH tiap kali muse.ai deploy ulang. Bila probe mengembalikan
//   "unknown", tersangka pertama adalah nilai-nilai ini.
// - Observasi Rams memakai referer + next-router-state-tree sebuah
//   thread yang SUDAH ADA. Backend tidak punya konteks thread, jadi
//   probe ini memakai referer generik /thread/new TANPA state tree.
//   Apakah action bekerja dalam bentuk generik itu BELUM teruji live
//   (hanya bisa diuji sesudah deploy dengan cookie asli) — bila tidak,
//   probe mengembalikan "unknown" dan sistem jatuh kembali ke session
//   probe saja (lihat docs/06 §15).
// - Angka topupBalance/topupTotal dan label "1B tokens left" ditampilkan
//   MENTAH apa adanya — JANGAN mengarang semantiknya (tidak diketahui
//   pasti hubungan angka mentah dengan label itu).
//
// Aturan keamanan (MUTLAK): fungsi ini TIDAK PERNAH mencatat nilai
// cookie ke log. Yang dicatat hanya status HTTP + ada/tidaknya baris
// subscription. Cookie hanya dipakai sebagai header request, di memori.

use reqwest::Client;
use serde::Serialize;

/// URL default probe (POST ke root muse.ai — Server Action, bukan API).
pub const TOKEN_PROBE_URL: &str = "https://muse.ai/";
/// ID Server Action yang mengembalikan info langganan (teramati 8 Des
/// 2026 — bisa berubah tiap deploy muse.ai, lihat peringatan di atas).
pub const TOKEN_PROBE_NEXT_ACTION: &str = "406cd44441421b58cea8309747129141947de9f499";
/// ID deployment muse.ai saat observasi (teramati 8 Des 2026 — rapuh).
pub const TOKEN_PROBE_DEPLOYMENT_ID: &str = "dpl_7YPDGj9jaSteMezUq5CcejifZT4i";
/// User-Agent yang teramati saat observasi (Chrome 155, macOS).
pub const TOKEN_PROBE_UA: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/155.0.0.0 Safari/537.36";

/// Status hasil probe.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum BalanceStatus {
    /// Kuota masih ada (quotaStatus SUFFICIENT dan percentUsed < 100).
    Sufficient,
    /// Kuota habis (quotaStatus != SUFFICIENT atau percentUsed >= 100).
    Exhausted,
    /// Respons tidak mengandung info langganan yang dikenal — jangan
    /// jadikan alasan menandai cookie mati atau menggagalkan chat.
    #[default]
    Unknown,
}

/// Info langganan/kuota dari probe. Semua angka MENTAH dari upstream.
#[derive(Debug, Clone, Default, Serialize)]
pub struct TokenBalance {
    pub status: BalanceStatus,
    pub subscription_type: Option<String>,
    pub tier_id: Option<String>,
    pub tier_name: Option<String>,
    pub tier_code: Option<String>,
    pub tier_is_paid: Option<bool>,
    pub tier_rank: Option<i64>,
    pub usage_state: Option<String>,
    pub percent_used: Option<f64>,
    /// Unix timestamp reset kuota (mentah; UI boleh mengubah ke tanggal).
    pub resets_at: Option<i64>,
    pub quota_status: Option<String>,
    pub status_subtitle: Option<String>,
    pub topup_balance: Option<i64>,
    pub topup_total: Option<i64>,
    /// Label mentah dari upstream (mis. "0% used (1B tokens left)").
    pub topup_row_label: Option<String>,
    /// Penjelasan bila status unknown / kenapa tidak bisa dibaca.
    pub note: Option<String>,
}

impl TokenBalance {
    fn unknown(note: impl Into<String>) -> Self {
        Self {
            status: BalanceStatus::Unknown,
            note: Some(note.into()),
            ..Default::default()
        }
    }
}

/// Parse body RSC: cari baris yang payload JSON-nya mengandung objek
/// "subscription", lalu petakan ke TokenBalance. Mengembalikan None
/// bila tidak ada baris seperti itu (bentuk respons tak dikenal).
pub fn parse_subscription_body(body: &str) -> Option<TokenBalance> {
    for line in body.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        // Baris flight RSC berbentuk "N:{json}" — N = id baris.
        let Some(colon) = line.find(':') else {
            continue;
        };
        let (row_id, payload) = (&line[..colon], &line[colon + 1..]);
        if !row_id.bytes().all(|b| b.is_ascii_digit()) || payload.is_empty() {
            continue;
        }
        let Ok(value) = serde_json::from_str::<serde_json::Value>(payload) else {
            continue;
        };
        let Some(sub) = value.get("subscription") else {
            continue;
        };
        let usage = sub.get("usage");
        let tier = sub.get("tier");
        let percent_used = usage.and_then(|u| u.get("percentUsed")).and_then(|v| v.as_f64());
        let quota_status = usage
            .and_then(|u| u.get("quotaStatus"))
            .and_then(|v| v.as_str())
            .map(|s| s.to_string());
        let status = if quota_status
            .as_deref()
            .is_some_and(|q| q != "SUFFICIENT")
            || percent_used.is_some_and(|p| p >= 100.0)
        {
            BalanceStatus::Exhausted
        } else if quota_status.as_deref() == Some("SUFFICIENT") || percent_used.is_some() {
            BalanceStatus::Sufficient
        } else {
            BalanceStatus::Unknown
        };
        let note = if status == BalanceStatus::Unknown {
            Some(
                "info langganan terbaca tapi tanpa quotaStatus/percentUsed — tidak bisa menilai sisa kuota"
                    .to_string(),
            )
        } else {
            None
        };
        return Some(TokenBalance {
            status,
            subscription_type: sub
                .get("subscriptionType")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string()),
            tier_id: tier
                .and_then(|t| t.get("tierId"))
                .and_then(|v| v.as_str())
                .map(|s| s.to_string()),
            tier_name: tier
                .and_then(|t| t.get("name"))
                .and_then(|v| v.as_str())
                .map(|s| s.to_string()),
            tier_code: tier
                .and_then(|t| t.get("tierCode"))
                .and_then(|v| v.as_str())
                .map(|s| s.to_string()),
            tier_is_paid: tier.and_then(|t| t.get("isPaid")).and_then(|v| v.as_bool()),
            tier_rank: tier.and_then(|t| t.get("rank")).and_then(|v| v.as_i64()),
            usage_state: usage
                .and_then(|u| u.get("state"))
                .and_then(|v| v.as_str())
                .map(|s| s.to_string()),
            percent_used,
            resets_at: usage
                .and_then(|u| u.get("resetsAt"))
                .and_then(|v| v.as_i64()),
            quota_status,
            status_subtitle: sub
                .get("statusSubtitle")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string()),
            topup_balance: sub.get("topupBalance").and_then(|v| v.as_i64()),
            topup_total: sub.get("topupTotal").and_then(|v| v.as_i64()),
            topup_row_label: sub
                .get("topupRowValueLabel")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string()),
            note,
        });
    }
    None
}

/// Jalankan probe sisa token untuk satu header cookie (sudah didekripsi,
/// di memori saja). `url_override`: Some(mock URL) hanya untuk tes;
/// None = URL produksi. TIDAK PERNAH mengembalikan error — kegagalan
/// apa pun menjadi status Unknown (jangan gagalkan chat, jangan tandai
/// cookie mati karena probe ini saja).
pub async fn check_token_balance(
    client: &Client,
    url_override: Option<&str>,
    cookie_header: &str,
) -> TokenBalance {
    let url = url_override.unwrap_or(TOKEN_PROBE_URL);
    let resp = match client
        .post(url)
        .header("User-Agent", TOKEN_PROBE_UA)
        .header("Accept", "text/x-component")
        .header("accept-language", "en-US,en;q=0.8")
        .header("content-type", "text/plain;charset=UTF-8")
        .header("next-action", TOKEN_PROBE_NEXT_ACTION)
        .header("origin", "https://muse.ai")
        .header("referer", "https://muse.ai/thread/new")
        .header("priority", "u=1, i")
        .header("sec-ch-ua", "\"Brave\";v=\"155\", \"Chromium\";v=\"155\", \"Not(A:Brand\";v=\"24\"")
        .header("sec-ch-ua-mobile", "?0")
        .header("sec-ch-ua-platform", "\"macOS\"")
        .header("sec-fetch-dest", "empty")
        .header("sec-fetch-mode", "cors")
        .header("sec-fetch-site", "same-origin")
        .header("sec-gpc", "1")
        .header("x-deployment-id", TOKEN_PROBE_DEPLOYMENT_ID)
        .header("Cookie", cookie_header)
        .body("[{\"includeAgreement\":true}]")
        .timeout(std::time::Duration::from_secs(30))
        .send()
        .await
    {
        Ok(r) => r,
        Err(e) => {
            return TokenBalance::unknown(format!("gagal menghubungi muse.ai: {e}"));
        }
    };
    let http_status = resp.status();
    if !http_status.is_success() {
        // 401/403 di sini BUKAN vonis mati — itu tugas session probe.
        return TokenBalance::unknown(format!(
            "muse.ai menjawab HTTP {} (sesi mungkin mati — pastikan lewat uji sesi)",
            http_status.as_u16()
        ));
    }
    let body = match resp.text().await {
        Ok(b) => b,
        Err(e) => {
            return TokenBalance::unknown(format!("gagal membaca respons probe: {e}"));
        }
    };
    match parse_subscription_body(&body) {
        Some(balance) => balance,
        None => TokenBalance::unknown(
            "respons tidak mengandung info langganan (kemungkinan x-deployment-id / next-action \
             sudah berubah, atau action butuh konteks thread — lihat docs/06 §15)",
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Body contoh = respons RSC yang teramati Rams 8 Des 2026 (tanpa
    // header cookie — body ini tidak mengandung rahasia apa pun).
    const SAMPLE_RSC: &str = "0:{\"a\":\"$@1\",\"q\":\"\",\"i\":false}\n\
        1:{\"success\":true,\"subscription\":{\"subscriptionType\":\"FREE\",\"tier\":{\"tierId\":\"hatch_free\",\"name\":\"Muse Free\",\"tierCode\":\"HATCH_FREE\",\"isPaid\":false,\"rank\":0},\"usage\":{\"state\":\"METERED\",\"percentUsed\":0,\"resetsAt\":1797270182,\"quotaStatus\":\"SUFFICIENT\"},\"statusSubtitle\":\"Weekly limit resets on Dec 14\",\"usageRowLabel\":\"Free plan\",\"usageRowValueLabel\":\"0% used\",\"usageRowFooter\":null,\"billingSubtitle\":null,\"topupBalance\":40000000,\"topupTotal\":40000000,\"topupRowLabel\":\"Additional tokens\",\"topupRowValueLabel\":\"0% used (1B tokens left)\",\"topupEligible\":true,\"isEligibleToPurchase\":null,\"entryPointCtaLabel\":\"Upgrade\",\"managementActions\":{\"primaryCta\":null,\"managementRows\":[]},\"complimentaryRedeemPage\":null,\"complimentaryOffer\":null,\"agreement\":null}}";

    #[test]
    fn parse_contoh_rsc_rams() {
        let b = parse_subscription_body(SAMPLE_RSC).expect("baris 1: harus ter-parse");
        assert_eq!(b.status, BalanceStatus::Sufficient);
        assert_eq!(b.subscription_type.as_deref(), Some("FREE"));
        assert_eq!(b.tier_id.as_deref(), Some("hatch_free"));
        assert_eq!(b.tier_name.as_deref(), Some("Muse Free"));
        assert_eq!(b.tier_code.as_deref(), Some("HATCH_FREE"));
        assert_eq!(b.tier_is_paid, Some(false));
        assert_eq!(b.tier_rank, Some(0));
        assert_eq!(b.usage_state.as_deref(), Some("METERED"));
        assert_eq!(b.percent_used, Some(0.0));
        assert_eq!(b.resets_at, Some(1797270182));
        assert_eq!(b.quota_status.as_deref(), Some("SUFFICIENT"));
        assert_eq!(
            b.status_subtitle.as_deref(),
            Some("Weekly limit resets on Dec 14")
        );
        assert_eq!(b.topup_balance, Some(40000000));
        assert_eq!(b.topup_total, Some(40000000));
        assert_eq!(
            b.topup_row_label.as_deref(),
            Some("0% used (1B tokens left)")
        );
    }

    #[test]
    fn habis_bila_percent_100() {
        let body = SAMPLE_RSC.replace("\"percentUsed\":0", "\"percentUsed\":100");
        let b = parse_subscription_body(&body).expect("harus ter-parse");
        assert_eq!(b.status, BalanceStatus::Exhausted);
    }

    #[test]
    fn habis_bila_quota_bukan_sufficient() {
        let body = SAMPLE_RSC.replace("\"quotaStatus\":\"SUFFICIENT\"", "\"quotaStatus\":\"EXHAUSTED\"");
        let b = parse_subscription_body(&body).expect("harus ter-parse");
        assert_eq!(b.status, BalanceStatus::Exhausted);
    }

    #[test]
    fn bentuk_tak_dikenal_none() {
        assert!(parse_subscription_body("").is_none());
        assert!(parse_subscription_body("<html>login</html>").is_none());
        assert!(parse_subscription_body("0:{\"a\":\"$@1\"}\n2:{\"other\":true}").is_none());
    }

    #[test]
    fn baris_bukan_json_dilewati() {
        let body = "bukan-json\n1:{\"success\":true,\"subscription\":{\"usage\":{\"percentUsed\":50,\"quotaStatus\":\"SUFFICIENT\"}}}";
        let b = parse_subscription_body(body).expect("baris 1: harus ketemu");
        assert_eq!(b.status, BalanceStatus::Sufficient);
        assert_eq!(b.percent_used, Some(50.0));
    }
}
