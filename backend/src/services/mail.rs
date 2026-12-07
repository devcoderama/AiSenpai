// Kirim email OTP via SMTP (Gmail di produksi, dummy lokal saat tes).
// JANGAN log isi kode OTP di sini — yang dikirim hanya ke alamat tujuan.

use lettre::message::header::ContentType;
use lettre::transport::smtp::authentication::Credentials;
use lettre::{AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor};

use crate::config::SmtpConfig;

/// Kirim email berisi kode OTP 6 digit.
/// - use_tls=true (Gmail): STARTTLS ke smtp.gmail.com:587.
/// - use_tls=false (dummy tes lokal): plaintext, tanpa auth bila
///   username kosong.
pub async fn send_otp_email(cfg: &SmtpConfig, to_email: &str, code: &str) -> Result<(), String> {
    let from = if cfg.username.is_empty() {
        "AiSenpai <noreply@aisenpai.local>".to_string()
    } else {
        format!("AiSenpai <{}>", cfg.username)
    };
    let email = Message::builder()
        .from(from.parse().map_err(|e| format!("alamat pengirim salah: {e}"))?)
        .to(to_email
            .parse()
            .map_err(|e| format!("alamat tujuan salah: {e}"))?)
        .subject("Kode login AiSenpai")
        .header(ContentType::TEXT_PLAIN)
        .body(format!(
            "Kode login AiSenpai kamu:\n\n{code}\n\nKode berlaku 10 menit. Jangan berikan kode ini ke siapa pun."
        ))
        .map_err(|e| format!("gagal membuat email: {e}"))?;

    if cfg.use_tls {
        let creds = Credentials::new(cfg.username.clone(), cfg.password.clone());
        let mailer: AsyncSmtpTransport<Tokio1Executor> =
            AsyncSmtpTransport::<Tokio1Executor>::relay(&cfg.host)
                .map_err(|e| format!("gagal siapkan SMTP TLS: {e}"))?
                .port(cfg.port)
                .credentials(creds)
                .build();
        mailer
            .send(email)
            .await
            .map_err(|e| format!("gagal kirim email: {e}"))?;
    } else {
        // Plaintext (hanya untuk server dummy lokal / tes). JANGAN dipakai
        // untuk Gmail / produksi — password + kode lewat tanpa enkripsi.
        let mut builder =
            AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous(&cfg.host).port(cfg.port);
        if !cfg.username.is_empty() {
            builder =
                builder.credentials(Credentials::new(cfg.username.clone(), cfg.password.clone()));
        }
        let mailer = builder.build();
        mailer
            .send(email)
            .await
            .map_err(|e| format!("gagal kirim email: {e}"))?;
    }
    Ok(())
}
