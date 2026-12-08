// Struct yang dipetakan ke tabel database (serde <-> SQLx).
// Modul 1 baru butuh Model; struct lain (User, Conversation, ...) menyusul
// di modul berikutnya — satu struct per tabel, namanya sama dengan tabel.

pub mod cookies;

use sqlx::PgPool;

/// Satu baris dari tabel `models`.
/// Field `status`: "available" | "coming_soon" | "disabled".
#[derive(Debug, Clone, serde::Serialize, sqlx::FromRow)]
pub struct Model {
    pub slug: String,
    pub display_name: String,
    pub provider: String,
    pub status: String,
    pub sort_order: i32,
}

/// Ambil semua model, urutkan seperti di seed (muse-spark dulu).
/// Termasuk yang `coming_soon` — client BOLEH melihatnya, tapi TIDAK
/// BOLEH memilihnya (validasi itu ada di route chat, modul berikutnya).
pub async fn list_models(pool: &PgPool) -> Result<Vec<Model>, sqlx::Error> {
    sqlx::query_as::<_, Model>(
        // `status::text` wajib — kolomnya enum Postgres (`model_status`),
        // dan sqlx tidak bisa decode enum langsung ke String Rust.
        "SELECT slug, display_name, provider, status::text AS status, sort_order \
         FROM models ORDER BY sort_order ASC, slug ASC",
    )
    .fetch_all(pool)
    .await
}

// ---------------------------------------------------------------------------
// Modul 2: User, Identity, OTP, Session.
// `role::text` di SELECT — alasannya sama seperti `status::text` di atas:
// enum Postgres tidak bisa di-decode sqlx langsung ke String Rust.
// ---------------------------------------------------------------------------

/// Satu baris dari tabel `users`.
#[derive(Debug, Clone, serde::Serialize, sqlx::FromRow)]
pub struct User {
    pub id: Uuid,
    pub email: String,
    pub name: Option<String>,
    pub role: String,
    pub is_banned: bool,
}

use uuid::Uuid;

/// Cari user berdasarkan email (tanpa peduli huruf besar/kecil).
pub async fn find_user_by_email(pool: &PgPool, email: &str) -> Result<Option<User>, sqlx::Error> {
    sqlx::query_as::<_, User>(
        "SELECT id, email, name, role::text AS role, is_banned \
         FROM users WHERE lower(email) = lower($1)",
    )
    .bind(email)
    .fetch_optional(pool)
    .await
}

/// Cari user berdasarkan id.
pub async fn find_user_by_id(pool: &PgPool, id: Uuid) -> Result<Option<User>, sqlx::Error> {
    sqlx::query_as::<_, User>(
        "SELECT id, email, name, role::text AS role, is_banned FROM users WHERE id = $1",
    )
    .bind(id)
    .fetch_optional(pool)
    .await
}

/// Cari user berdasarkan email; bila belum ada, buat baru (role free).
/// INSERT memakai ON CONFLICT DO NOTHING pada index lower(email) supaya
/// dua request bersamaan tidak membuat user ganda.
pub async fn find_or_create_user_by_email(pool: &PgPool, email: &str) -> Result<User, sqlx::Error> {
    if let Some(user) = find_user_by_email(pool, email).await? {
        return Ok(user);
    }
    sqlx::query(
        "INSERT INTO users (email, role) VALUES (lower($1), 'free') \
         ON CONFLICT (lower(email)) DO NOTHING",
    )
    .bind(email)
    .execute(pool)
    .await?;
    find_user_by_email(pool, email)
        .await?
        .ok_or(sqlx::Error::RowNotFound)
}

/// Pastikan ada baris identities (provider='email', provider_sub=email).
/// Idempotent — dipanggil setiap login sukses.
pub async fn ensure_email_identity(
    pool: &PgPool,
    user_id: Uuid,
    email: &str,
) -> Result<(), sqlx::Error> {
    ensure_identity(pool, user_id, "email", &email.to_lowercase(), email).await
}

/// Pastikan ada baris identities untuk provider ini.
/// Idempotent — dipanggil setiap login sukses. Satu email = satu user
/// lintas provider: Google + GitHub + email-OTP dengan email yang sama
/// menempel ke user yang sama.
pub async fn ensure_identity(
    pool: &PgPool,
    user_id: Uuid,
    provider: &str,
    provider_sub: &str,
    email: &str,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO identities (user_id, provider, provider_sub, email) \
         VALUES ($1, $2::auth_provider, $3, lower($4)) \
         ON CONFLICT (provider, provider_sub) DO NOTHING",
    )
    .bind(user_id)
    .bind(provider)
    .bind(provider_sub)
    .bind(email)
    .execute(pool)
    .await?;
    Ok(())
}

/// Satu baris OTP yang masih bisa dipakai (belum dipakai, belum
/// kedaluwarsa, percobaan < 5). Ambil yang terbaru.
#[derive(Debug, sqlx::FromRow)]
pub struct EmailOtp {
    pub id: Uuid,
    pub code_hash: String,
}

/// Batas percobaan dicek di SQL (`attempts < 5`) dan dinaikkan oleh
/// `increment_otp_attempts` — nilainya tidak pernah dibaca ke Rust,
/// jadi field `attempts` sengaja tidak ada di struct ini (dulu ada,
/// warning dead-code, dihapus 8 Des 2026).
pub async fn find_usable_otp(pool: &PgPool, email: &str) -> Result<Option<EmailOtp>, sqlx::Error> {
    sqlx::query_as::<_, EmailOtp>(
        "SELECT id, code_hash FROM email_otps \
         WHERE lower(email) = lower($1) AND used_at IS NULL \
         AND expires_at > now() AND attempts < 5 \
         ORDER BY created_at DESC LIMIT 1",
    )
    .bind(email)
    .fetch_optional(pool)
    .await
}

/// Simpan OTP baru (hanya hash-nya). Berlaku 10 menit.
pub async fn create_otp(pool: &PgPool, email: &str, code_hash: &str) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO email_otps (email, code_hash, expires_at) \
         VALUES (lower($1), $2, now() + interval '10 minutes')",
    )
    .bind(email)
    .bind(code_hash)
    .execute(pool)
    .await?;
    Ok(())
}

/// Hitung OTP yang dibuat untuk email ini dalam 1 jam terakhir.
/// Dipakai untuk rate-limit: max 5 OTP/jam per email.
pub async fn count_recent_otps(pool: &PgPool, email: &str) -> Result<i64, sqlx::Error> {
    let (n,): (i64,) = sqlx::query_as(
        "SELECT COUNT(*) FROM email_otps \
         WHERE lower(email) = lower($1) AND created_at > now() - interval '1 hour'",
    )
    .bind(email)
    .fetch_one(pool)
    .await?;
    Ok(n)
}

pub async fn increment_otp_attempts(pool: &PgPool, otp_id: Uuid) -> Result<(), sqlx::Error> {
    sqlx::query("UPDATE email_otps SET attempts = attempts + 1 WHERE id = $1")
        .bind(otp_id)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn mark_otp_used(pool: &PgPool, otp_id: Uuid) -> Result<(), sqlx::Error> {
    sqlx::query("UPDATE email_otps SET used_at = now() WHERE id = $1")
        .bind(otp_id)
        .execute(pool)
        .await?;
    Ok(())
}

/// Simpan session refresh token (hanya hash-nya). Berlaku 30 hari.
pub async fn create_session(
    pool: &PgPool,
    user_id: Uuid,
    refresh_hash: &str,
    device_id: Option<&str>,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO sessions (user_id, refresh_token_hash, device_id, expires_at) \
         VALUES ($1, $2, $3, now() + interval '30 days')",
    )
    .bind(user_id)
    .bind(refresh_hash)
    .bind(device_id)
    .execute(pool)
    .await?;
    Ok(())
}

/// Cari session aktif berdasarkan hash refresh token.
#[derive(Debug, sqlx::FromRow)]
pub struct Session {
    pub id: Uuid,
    pub user_id: Uuid,
}

pub async fn find_active_session(
    pool: &PgPool,
    refresh_hash: &str,
) -> Result<Option<Session>, sqlx::Error> {
    sqlx::query_as::<_, Session>(
        "SELECT id, user_id FROM sessions \
         WHERE refresh_token_hash = $1 AND revoked_at IS NULL AND expires_at > now()",
    )
    .bind(refresh_hash)
    .fetch_optional(pool)
    .await
}

pub async fn revoke_session(pool: &PgPool, session_id: Uuid) -> Result<(), sqlx::Error> {
    sqlx::query("UPDATE sessions SET revoked_at = now() WHERE id = $1")
        .bind(session_id)
        .execute(pool)
        .await?;
    Ok(())
}

/// Pindahkan conversation tamu ke user yang login.
/// Mengembalikan jumlah conversation yang dipindahkan.
pub async fn migrate_guest_conversations(
    pool: &PgPool,
    user_id: Uuid,
    device_id: &str,
) -> Result<u64, sqlx::Error> {
    let result = sqlx::query(
        "UPDATE conversations \
         SET user_id = $1, guest_device_id = NULL, guest_ip_hash = NULL \
         WHERE guest_device_id = $2 AND user_id IS NULL",
    )
    .bind(user_id)
    .bind(device_id)
    .execute(pool)
    .await?;
    Ok(result.rows_affected())
}

// ---------------------------------------------------------------------------
// Modul 3: Model, Conversation, Message, kuota.
// ---------------------------------------------------------------------------

/// Satu baris model lengkap (dipakai validasi chat). Field `slug`
/// sengaja tidak ada — pemanggil sudah tahu slug-nya (itu argumen
/// `find_model`), nilainya tidak pernah dibaca (dulu ada, warning
/// dead-code, dihapus 8 Des 2026).
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct ModelRow {
    pub upstream_model: String,
    pub status: String,
}

/// Cari model berdasarkan slug. `status::text` — alasan yang sama:
/// enum Postgres tidak bisa di-decode sqlx ke String.
pub async fn find_model(pool: &PgPool, slug: &str) -> Result<Option<ModelRow>, sqlx::Error> {
    sqlx::query_as::<_, ModelRow>(
        "SELECT upstream_model, status::text AS status FROM models WHERE slug = $1",
    )
    .bind(slug)
    .fetch_optional(pool)
    .await
}

/// Cari SATU model lengkap (untuk GET /v1/models/{id}) — bentuk sama
/// seperti item `list_models`. Dipakai router/client yang mem-probe
/// satu model sebelum chat.
pub async fn find_model_full(pool: &PgPool, slug: &str) -> Result<Option<Model>, sqlx::Error> {
    sqlx::query_as::<_, Model>(
        "SELECT slug, display_name, provider, status::text AS status, sort_order \
         FROM models WHERE slug = $1",
    )
    .bind(slug)
    .fetch_optional(pool)
    .await
}

/// Satu conversation (tanpa pesan).
#[derive(Debug, Clone, serde::Serialize, sqlx::FromRow)]
pub struct Conversation {
    pub id: Uuid,
    pub user_id: Option<Uuid>,
    pub title: Option<String>,
    pub model_slug: String,
    pub created_at: chrono::DateTime<chrono::Utc>,
    pub updated_at: chrono::DateTime<chrono::Utc>,
}

/// Satu pesan dalam conversation.
#[derive(Debug, Clone, serde::Serialize, sqlx::FromRow)]
pub struct Message {
    pub id: Uuid,
    pub conversation_id: Uuid,
    pub role: String,
    pub content: String,
    pub created_at: chrono::DateTime<chrono::Utc>,
}

/// Buat conversation baru (login atau tamu).
pub async fn create_conversation(
    pool: &PgPool,
    user_id: Option<Uuid>,
    guest_device_id: Option<&str>,
    guest_ip_hash: Option<&str>,
    title: &str,
    model_slug: &str,
) -> Result<Conversation, sqlx::Error> {
    sqlx::query_as::<_, Conversation>(
        "INSERT INTO conversations (user_id, guest_device_id, guest_ip_hash, title, model_slug) \
         VALUES ($1, $2, $3, $4, $5) \
         RETURNING id, user_id, title, model_slug, created_at, updated_at",
    )
    .bind(user_id)
    .bind(guest_device_id)
    .bind(guest_ip_hash)
    .bind(title)
    .bind(model_slug)
    .fetch_one(pool)
    .await
}

/// Cari conversation milik user login (bukan tamu, belum dihapus).
pub async fn find_conversation_for_user(
    pool: &PgPool,
    conversation_id: Uuid,
    user_id: Uuid,
) -> Result<Option<Conversation>, sqlx::Error> {
    sqlx::query_as::<_, Conversation>(
        "SELECT id, user_id, title, model_slug, created_at, updated_at \
         FROM conversations WHERE id = $1 AND user_id = $2 AND deleted_at IS NULL",
    )
    .bind(conversation_id)
    .bind(user_id)
    .fetch_optional(pool)
    .await
}

/// Cari conversation milik tamu (user_id NULL, device cocok, belum dihapus).
pub async fn find_conversation_for_guest(
    pool: &PgPool,
    conversation_id: Uuid,
    device_id: &str,
) -> Result<Option<Conversation>, sqlx::Error> {
    sqlx::query_as::<_, Conversation>(
        "SELECT id, user_id, title, model_slug, created_at, updated_at \
         FROM conversations WHERE id = $1 AND user_id IS NULL \
         AND guest_device_id = $2 AND deleted_at IS NULL",
    )
    .bind(conversation_id)
    .bind(device_id)
    .fetch_optional(pool)
    .await
}

/// Id thread muse.ai yang dikunci ke conversation ini (D14, migrasi
/// 0005). None = belum ada pesan yang terkirim pasca-migrasi (atau
/// thread belum sempat tersimpan).
pub async fn get_conversation_thread_id(
    pool: &PgPool,
    conversation_id: Uuid,
) -> Result<Option<String>, sqlx::Error> {
    sqlx::query_scalar::<_, Option<String>>(
        "SELECT upstream_thread_id FROM conversations WHERE id = $1",
    )
    .bind(conversation_id)
    .fetch_optional(pool)
    .await
    .map(|row| row.flatten())
}

/// Kunci / perbarui id thread muse.ai untuk conversation ini. Dipakai
/// saat browser menyelesaikan navigasi ke thread (baru atau lanjutan);
/// bila thread tersimpan ternyata hilang (redirect ke /thread/new),
/// id baru menimpa yang lama.
pub async fn set_conversation_thread_id(
    pool: &PgPool,
    conversation_id: Uuid,
    thread_id: &str,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "UPDATE conversations SET upstream_thread_id = $2, updated_at = now() WHERE id = $1",
    )
    .bind(conversation_id)
    .bind(thread_id)
    .execute(pool)
    .await?;
    Ok(())
}

/// Daftar conversation user login (terbaru dulu, max 50).
pub async fn list_conversations_for_user(
    pool: &PgPool,
    user_id: Uuid,
) -> Result<Vec<Conversation>, sqlx::Error> {
    sqlx::query_as::<_, Conversation>(
        "SELECT id, user_id, title, model_slug, created_at, updated_at \
         FROM conversations WHERE user_id = $1 AND deleted_at IS NULL \
         ORDER BY updated_at DESC LIMIT 50",
    )
    .bind(user_id)
    .fetch_all(pool)
    .await
}

/// Daftar conversation tamu (device ini, terbaru dulu, max 50).
pub async fn list_conversations_for_guest(
    pool: &PgPool,
    device_id: &str,
) -> Result<Vec<Conversation>, sqlx::Error> {
    sqlx::query_as::<_, Conversation>(
        "SELECT id, user_id, title, model_slug, created_at, updated_at \
         FROM conversations WHERE user_id IS NULL AND guest_device_id = $1 \
         AND deleted_at IS NULL ORDER BY updated_at DESC LIMIT 50",
    )
    .bind(device_id)
    .fetch_all(pool)
    .await
}

/// Semua pesan satu conversation (terlama dulu). Dibatasi 100 pesan
/// terakhir supaya context upstream tidak membengkak.
pub async fn list_messages(
    pool: &PgPool,
    conversation_id: Uuid,
) -> Result<Vec<Message>, sqlx::Error> {
    sqlx::query_as::<_, Message>(
        "SELECT id, conversation_id, role, content, created_at FROM ( \
           SELECT id, conversation_id, role, content, created_at FROM messages \
           WHERE conversation_id = $1 ORDER BY created_at DESC LIMIT 100 \
         ) sub ORDER BY created_at ASC",
    )
    .bind(conversation_id)
    .fetch_all(pool)
    .await
}

/// Simpan satu pesan. Dipakai di dalam transaksi pemakaian (lihat chat.rs).
/// Mengembalikan id pesan (dipakai mengaitkan lampiran ke pesan user).
pub async fn insert_message(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    conversation_id: Uuid,
    role: &str,
    content: &str,
    model_slug: &str,
    prompt_tokens: i64,
    completion_tokens: i64,
) -> Result<Uuid, sqlx::Error> {
    let id: Uuid = sqlx::query_scalar(
        "INSERT INTO messages (conversation_id, role, content, model_slug, \
         prompt_tokens_estimated, completion_tokens_estimated) \
         VALUES ($1, $2, $3, $4, $5, $6) RETURNING id",
    )
    .bind(conversation_id)
    .bind(role)
    .bind(content)
    .bind(model_slug)
    .bind(prompt_tokens)
    .bind(completion_tokens)
    .fetch_one(&mut **tx)
    .await?;
    sqlx::query("UPDATE conversations SET updated_at = now() WHERE id = $1")
        .bind(conversation_id)
        .execute(&mut **tx)
        .await?;
    Ok(id)
}

// ---------------------------------------------------------------------------
// Lampiran chat (foto/video/file) — 8 Des 2026.
// ---------------------------------------------------------------------------

/// Satu lampiran seperti dikembalikan API (dipakai GET conversation +
/// respons upload). `url` selalu `/api/uploads/<id>` (id UPLOAD, bukan
/// id baris message_attachments).
#[derive(Debug, Clone, serde::Serialize)]
pub struct AttachmentMeta {
    pub id: Uuid,
    pub filename: String,
    pub mime: String,
    pub size: i64,
    pub kind: String,
    pub url: String,
}

impl AttachmentMeta {
    pub fn from_upload_parts(
        upload_id: Uuid,
        filename: &str,
        mime: &str,
        size: i64,
        kind: &str,
    ) -> Self {
        Self {
            id: upload_id,
            filename: filename.to_string(),
            mime: mime.to_string(),
            size,
            kind: kind.to_string(),
            url: format!("/api/uploads/{upload_id}"),
        }
    }
}

/// Baris tabel `uploads` (jejak pemilik file).
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct UploadRow {
    pub id: Uuid,
    pub user_id: Option<Uuid>,
    pub guest_device_id: Option<String>,
    pub filename: String,
    pub mime: String,
    pub size: i64,
    pub kind: String,
}

/// Simpan jejak upload (file SUDAH lolos validasi + tersimpan di disk).
/// `id` dibuat handler (nama file di disk = id ini) lalu dimasukkan
/// eksplisit — bukan DEFAULT gen_random_uuid().
pub async fn create_upload(
    pool: &PgPool,
    id: Uuid,
    user_id: Option<Uuid>,
    guest_device_id: Option<&str>,
    filename: &str,
    mime: &str,
    size: i64,
    kind: &str,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO uploads (id, user_id, guest_device_id, filename, mime, size, kind) \
         VALUES ($1, $2, $3, $4, $5, $6, $7)",
    )
    .bind(id)
    .bind(user_id)
    .bind(guest_device_id)
    .bind(filename)
    .bind(mime)
    .bind(size)
    .bind(kind)
    .execute(pool)
    .await?;
    Ok(())
}

/// Cari satu upload (untuk serve + validasi kepemilikan).
pub async fn find_upload(pool: &PgPool, id: Uuid) -> Result<Option<UploadRow>, sqlx::Error> {
    sqlx::query_as::<_, UploadRow>(
        "SELECT id, user_id, guest_device_id, filename, mime, size, kind \
         FROM uploads WHERE id = $1",
    )
    .bind(id)
    .fetch_optional(pool)
    .await
}

/// Muat upload-upload untuk dikaitkan ke pesan chat: harus ADA SEMUA,
/// milik pemanggil (user_id ATAU guest_device_id cocok), dan BELUM
/// dikaitkan ke pesan manapun. Err(String) = pesan user (Indonesia).
/// Dipanggil SEBELUM conversation dibuat — id tidak valid tidak boleh
/// membuat conversation kosong.
pub async fn load_uploads_for_chat(
    pool: &PgPool,
    ids: &[Uuid],
    user_id: Option<Uuid>,
    guest_device_id: Option<&str>,
) -> Result<Vec<UploadRow>, String> {
    let rows: Vec<UploadRow> = sqlx::query_as::<_, UploadRow>(
        "SELECT id, user_id, guest_device_id, filename, mime, size, kind \
         FROM uploads WHERE id = ANY($1)",
    )
    .bind(ids)
    .fetch_all(pool)
    .await
    .map_err(|e| format!("database error: {e}"))?;
    if rows.len() != ids.len() {
        return Err("salah satu lampiran tidak ditemukan".to_string());
    }
    for r in &rows {
        let owned = match (user_id, r.user_id) {
            (Some(uid), Some(ruid)) => uid == ruid,
            _ => false,
        } || match (guest_device_id, r.guest_device_id.as_deref()) {
            (Some(d), Some(rd)) => d == rd,
            _ => false,
        };
        if !owned {
            return Err("salah satu lampiran bukan milik Anda".to_string());
        }
    }
    let used: Vec<Uuid> = sqlx::query_scalar(
        "SELECT upload_id FROM message_attachments WHERE upload_id = ANY($1)",
    )
    .bind(ids)
    .fetch_all(pool)
    .await
    .map_err(|e| format!("database error: {e}"))?;
    if !used.is_empty() {
        return Err("salah satu lampiran sudah dipakai di pesan lain".to_string());
    }
    Ok(rows)
}

/// Kaitkan upload-upload ke satu pesan (dalam transaksi yang sama dengan
/// INSERT pesan). Metadata didenormalisasi dari uploads.
pub async fn link_attachments(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    message_id: Uuid,
    uploads: &[UploadRow],
) -> Result<(), sqlx::Error> {
    for u in uploads {
        sqlx::query(
            "INSERT INTO message_attachments (message_id, upload_id, filename, mime, size, kind) \
             VALUES ($1, $2, $3, $4, $5, $6)",
        )
        .bind(message_id)
        .bind(u.id)
        .bind(&u.filename)
        .bind(&u.mime)
        .bind(u.size)
        .bind(&u.kind)
        .execute(&mut **tx)
        .await?;
    }
    Ok(())
}

/// Lampiran per pesan (untuk GET conversation + deskriptor upstream).
/// Kunci = message_id.
pub async fn list_attachments_for_messages(
    pool: &PgPool,
    message_ids: &[Uuid],
) -> Result<std::collections::HashMap<Uuid, Vec<AttachmentMeta>>, sqlx::Error> {
    #[derive(sqlx::FromRow)]
    struct Row {
        message_id: Uuid,
        upload_id: Uuid,
        filename: String,
        mime: String,
        size: i64,
        kind: String,
    }
    if message_ids.is_empty() {
        return Ok(std::collections::HashMap::new());
    }
    let rows: Vec<Row> = sqlx::query_as::<_, Row>(
        "SELECT message_id, upload_id, filename, mime, size, kind \
         FROM message_attachments WHERE message_id = ANY($1) ORDER BY created_at ASC",
    )
    .bind(message_ids)
    .fetch_all(pool)
    .await?;
    let mut map: std::collections::HashMap<Uuid, Vec<AttachmentMeta>> =
        std::collections::HashMap::new();
    for r in rows {
        map.entry(r.message_id).or_default().push(
            AttachmentMeta::from_upload_parts(r.upload_id, &r.filename, &r.mime, r.size, &r.kind),
        );
    }
    Ok(map)
}

/// Soft-delete conversation. Mengembalikan true bila ada baris yang diubah.
pub async fn soft_delete_conversation(
    pool: &PgPool,
    conversation_id: Uuid,
    user_id: Option<Uuid>,
    guest_device_id: Option<&str>,
) -> Result<bool, sqlx::Error> {
    let result = if let Some(uid) = user_id {
        sqlx::query(
            "UPDATE conversations SET deleted_at = now() \
             WHERE id = $1 AND user_id = $2 AND deleted_at IS NULL",
        )
        .bind(conversation_id)
        .bind(uid)
        .execute(pool)
        .await?
    } else {
        sqlx::query(
            "UPDATE conversations SET deleted_at = now() \
             WHERE id = $1 AND user_id IS NULL AND guest_device_id = $2 AND deleted_at IS NULL",
        )
        .bind(conversation_id)
        .bind(guest_device_id)
        .execute(pool)
        .await?
    };
    Ok(result.rows_affected() > 0)
}

// ---------------------------------------------------------------------------
// Modul 5: API keys (akses OpenAI-compatible /v1/*).
// Yang disimpan: key_prefix (12 char pertama bagian acak) + key_hash
// SHA-256. Key lengkap TIDAK PERNAH disimpan / di-log — hanya tampil
// sekali di response pembuatan.
// ---------------------------------------------------------------------------

/// Satu API key (tanpa nilai aslinya — yang asli tidak ada di DB).
#[derive(Debug, Clone, serde::Serialize, sqlx::FromRow)]
pub struct ApiKey {
    pub id: Uuid,
    pub name: String,
    pub key_prefix: String,
    pub is_active: bool,
    pub last_used_at: Option<chrono::DateTime<chrono::Utc>>,
    pub created_at: chrono::DateTime<chrono::Utc>,
}

/// Simpan key baru. `key_hash` harus sudah SHA-256 dari key lengkap.
pub async fn create_api_key(
    pool: &PgPool,
    user_id: Uuid,
    name: &str,
    key_prefix: &str,
    key_hash: &str,
) -> Result<ApiKey, sqlx::Error> {
    sqlx::query_as::<_, ApiKey>(
        "INSERT INTO api_keys (user_id, name, key_prefix, key_hash) \
         VALUES ($1, $2, $3, $4) \
         RETURNING id, name, key_prefix, is_active, last_used_at, created_at",
    )
    .bind(user_id)
    .bind(name)
    .bind(key_prefix)
    .bind(key_hash)
    .fetch_one(pool)
    .await
}

/// Daftar key milik user (terbaru dulu). Key lengkap tidak ada di sini.
pub async fn list_api_keys(pool: &PgPool, user_id: Uuid) -> Result<Vec<ApiKey>, sqlx::Error> {
    sqlx::query_as::<_, ApiKey>(
        "SELECT id, name, key_prefix, is_active, last_used_at, created_at \
         FROM api_keys WHERE user_id = $1 ORDER BY created_at DESC",
    )
    .bind(user_id)
    .fetch_all(pool)
    .await
}

/// Cabut key (is_active=false). Mengembalikan true bila ada yang diubah.
pub async fn revoke_api_key(
    pool: &PgPool,
    key_id: Uuid,
    user_id: Uuid,
) -> Result<bool, sqlx::Error> {
    let result = sqlx::query(
        "UPDATE api_keys SET is_active = false WHERE id = $1 AND user_id = $2 AND is_active = true",
    )
    .bind(key_id)
    .bind(user_id)
    .execute(pool)
    .await?;
    Ok(result.rows_affected() > 0)
}

/// Cari key AKTIF berdasarkan hash — dipakai auth /v1/*.
/// Mengembalikan pemilik key supaya limit mengikuti role pemilik.
#[derive(Debug, sqlx::FromRow)]
pub struct ApiKeyOwner {
    pub key_id: Uuid,
    pub user_id: Uuid,
}

pub async fn find_active_api_key(
    pool: &PgPool,
    key_hash: &str,
) -> Result<Option<ApiKeyOwner>, sqlx::Error> {
    sqlx::query_as::<_, ApiKeyOwner>(
        "SELECT id AS key_id, user_id FROM api_keys \
         WHERE key_hash = $1 AND is_active = true",
    )
    .bind(key_hash)
    .fetch_optional(pool)
    .await
}

/// Catat pemakaian terakhir key (dipanggil tiap /v1/chat/completions sukses).
pub async fn touch_api_key(pool: &PgPool, key_id: Uuid) -> Result<(), sqlx::Error> {
    sqlx::query("UPDATE api_keys SET last_used_at = now() WHERE id = $1")
        .bind(key_id)
        .execute(pool)
        .await?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Modul 8: Admin — daftar user, ubah role, daftar payment, agregat
// pemakaian, audit log. Semua query di sini HANYA dipanggil handler
// admin (role dicek extractor AdminUser).
// ---------------------------------------------------------------------------

/// Satu baris daftar user admin (dengan pemakaian minggu ini).
#[derive(Debug, Clone, serde::Serialize, sqlx::FromRow)]
pub struct AdminUserRow {
    pub id: Uuid,
    pub email: String,
    pub role: String,
    pub is_banned: bool,
    pub tokens_this_week: i64,
    pub created_at: chrono::DateTime<chrono::Utc>,
}

pub async fn list_users_admin(
    pool: &PgPool,
    limit: i64,
    offset: i64,
    search: Option<&str>,
) -> Result<Vec<AdminUserRow>, sqlx::Error> {
    let week = crate::services::limits::current_week_start();
    match search {
        Some(q) => {
            let pattern = format!("%{q}%");
            sqlx::query_as::<_, AdminUserRow>(
                "SELECT u.id, u.email, u.role::text AS role, u.is_banned, \
                 COALESCE(w.total_tokens, 0) AS tokens_this_week, u.created_at \
                 FROM users u \
                 LEFT JOIN user_token_usage_weekly w \
                   ON w.user_id = u.id AND w.week_start = $4 \
                 WHERE u.email ILIKE $3 \
                 ORDER BY u.created_at DESC LIMIT $1 OFFSET $2",
            )
            .bind(limit)
            .bind(offset)
            .bind(pattern)
            .bind(week)
            .fetch_all(pool)
            .await
        }
        None => {
            sqlx::query_as::<_, AdminUserRow>(
                "SELECT u.id, u.email, u.role::text AS role, u.is_banned, \
                 COALESCE(w.total_tokens, 0) AS tokens_this_week, u.created_at \
                 FROM users u \
                 LEFT JOIN user_token_usage_weekly w \
                   ON w.user_id = u.id AND w.week_start = $3 \
                 ORDER BY u.created_at DESC LIMIT $1 OFFSET $2",
            )
            .bind(limit)
            .bind(offset)
            .bind(week)
            .fetch_all(pool)
            .await
        }
    }
}

/// Ubah role user. Mengembalikan (id, email, role_lama) bila user ada.
/// Role ditulis sebagai enum (cast ::user_role) — lihat pola enum di
/// ensure_identity.
pub async fn update_user_role(
    pool: &PgPool,
    user_id: Uuid,
    new_role: &str,
) -> Result<Option<(Uuid, String, String)>, sqlx::Error> {
    let old: Option<(String,)> = sqlx::query_as("SELECT role::text FROM users WHERE id = $1")
        .bind(user_id)
        .fetch_optional(pool)
        .await?;
    let Some((old_role,)) = old else {
        return Ok(None);
    };
    sqlx::query("UPDATE users SET role = $2::user_role WHERE id = $1")
        .bind(user_id)
        .bind(new_role)
        .execute(pool)
        .await?;
    let (email,): (String,) = sqlx::query_as("SELECT email FROM users WHERE id = $1")
        .bind(user_id)
        .fetch_one(pool)
        .await?;
    Ok(Some((user_id, email, old_role)))
}

/// Satu baris daftar payment admin (dengan email pemilik).
#[derive(Debug, Clone, serde::Serialize, sqlx::FromRow)]
pub struct AdminPaymentRow {
    pub id: Uuid,
    pub user_email: String,
    pub reference: String,
    pub tokopay_trx_id: Option<String>,
    pub channel: String,
    pub amount_idr: i64,
    pub plan_slug: String,
    pub status: String,
    pub paid_at: Option<chrono::DateTime<chrono::Utc>>,
    pub created_at: chrono::DateTime<chrono::Utc>,
}

pub async fn list_payments_admin(
    pool: &PgPool,
    limit: i64,
    offset: i64,
) -> Result<Vec<AdminPaymentRow>, sqlx::Error> {
    sqlx::query_as::<_, AdminPaymentRow>(
        "SELECT p.id, u.email AS user_email, p.reference, p.tokopay_trx_id, \
         p.channel, p.amount_idr, p.plan_slug, p.status::text AS status, \
         p.paid_at, p.created_at \
         FROM payments p JOIN users u ON u.id = p.user_id \
         ORDER BY p.created_at DESC LIMIT $1 OFFSET $2",
    )
    .bind(limit)
    .bind(offset)
    .fetch_all(pool)
    .await
}

/// Agregat pemakaian minggu ini, dikelompokkan per role.
#[derive(Debug, Clone, serde::Serialize, sqlx::FromRow)]
pub struct UsageByRole {
    pub role: String,
    pub users: i64,
    pub total_tokens: i64,
}

pub async fn weekly_usage_by_role(pool: &PgPool) -> Result<Vec<UsageByRole>, sqlx::Error> {
    let week = crate::services::limits::current_week_start();
    sqlx::query_as::<_, UsageByRole>(
        "SELECT u.role::text AS role, COUNT(*) AS users, \
         COALESCE(SUM(w.total_tokens), 0)::bigint AS total_tokens \
         FROM users u \
         LEFT JOIN user_token_usage_weekly w \
           ON w.user_id = u.id AND w.week_start = $1 \
         GROUP BY u.role ORDER BY u.role",
    )
    .bind(week)
    .fetch_all(pool)
    .await
}

/// Ringkasan angka minggu ini untuk dashboard admin.
#[derive(Debug, Clone, serde::Serialize, sqlx::FromRow)]
pub struct AdminUsageSummary {
    pub total_users: i64,
    pub active_subscriptions: i64,
    pub payments_paid_count: i64,
    pub payments_paid_total_idr: i64,
}

pub async fn admin_usage_summary(pool: &PgPool) -> Result<AdminUsageSummary, sqlx::Error> {
    let week = crate::services::limits::current_week_start();
    sqlx::query_as::<_, AdminUsageSummary>(
        "SELECT \
         (SELECT COUNT(*) FROM users) AS total_users, \
         (SELECT COUNT(*) FROM subscriptions WHERE status = 'active' AND ends_at > now()) AS active_subscriptions, \
         (SELECT COUNT(*) FROM payments WHERE status = 'paid' AND paid_at >= $1) AS payments_paid_count, \
         (SELECT COALESCE(SUM(amount_idr), 0)::bigint FROM payments WHERE status = 'paid' AND paid_at >= $1) AS payments_paid_total_idr",
    )
    .bind(week)
    .fetch_one(pool)
    .await
}

/// Catat satu aksi admin ke audit_logs.
pub async fn record_audit_log(
    pool: &PgPool,
    actor_id: Uuid,
    action: &str,
    target_type: &str,
    target_id: &str,
    detail: &serde_json::Value,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO audit_logs (actor_id, action, target_type, target_id, detail) \
         VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(actor_id)
    .bind(action)
    .bind(target_type)
    .bind(target_id)
    .bind(detail)
    .execute(pool)
    .await?;
    Ok(())
}

/// Catat satu kejadian SISTEM ke audit_logs (tanpa aktor manusia —
/// actor_id NULL, mis. health check otomatis). Dipakai pengingat expiry
/// (§16) dan transisi cookie mati: hanya label + status/expiry, TANPA
/// nilai cookie apa pun.
pub async fn record_system_audit_log(
    pool: &PgPool,
    action: &str,
    target_type: &str,
    target_id: &str,
    detail: &serde_json::Value,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO audit_logs (actor_id, action, target_type, target_id, detail) \
         VALUES (NULL, $1, $2, $3, $4)",
    )
    .bind(action)
    .bind(target_type)
    .bind(target_id)
    .bind(detail)
    .execute(pool)
    .await?;
    Ok(())
}

/// Satu baris audit log untuk daftar admin.
#[derive(Debug, Clone, serde::Serialize, sqlx::FromRow)]
pub struct AuditLogRow {
    pub id: Uuid,
    pub actor_email: Option<String>,
    pub action: String,
    pub target_type: Option<String>,
    pub target_id: Option<String>,
    pub detail: Option<serde_json::Value>,
    pub created_at: chrono::DateTime<chrono::Utc>,
}

pub async fn list_audit_logs(
    pool: &PgPool,
    limit: i64,
    offset: i64,
) -> Result<Vec<AuditLogRow>, sqlx::Error> {
    sqlx::query_as::<_, AuditLogRow>(
        "SELECT a.id, u.email AS actor_email, a.action, a.target_type, \
         a.target_id, a.detail, a.created_at \
         FROM audit_logs a LEFT JOIN users u ON u.id = a.actor_id \
         ORDER BY a.created_at DESC LIMIT $1 OFFSET $2",
    )
    .bind(limit)
    .bind(offset)
    .fetch_all(pool)
    .await
}
