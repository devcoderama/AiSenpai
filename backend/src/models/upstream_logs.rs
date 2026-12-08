// Log upstream chat native (migrasi 0010, permintaan Rams 19:56 WIB):
// satu baris per percobaan chat native yang selesai — prompt yang
// dikirim + respons yang dikembalikan + outcome. Untuk halaman
// "Log Upstream" di admin-web.
//
// TIDAK PERNAH menyimpan nilai cookie mentah — hanya cookie_id (UUID);
// label cookie dibaca lewat JOIN saat list/detail.
// Tamu ephemeral TETAP dicatat (conversation_id NULL) — ini log
// operasional admin, bukan penyimpanan konten tamu.

use chrono::{DateTime, Utc};
use sqlx::PgPool;
use uuid::Uuid;

/// Satu baris `upstream_chat_logs` (dipakai list + detail).
#[derive(Debug, Clone, serde::Serialize, sqlx::FromRow)]
pub struct UpstreamChatLog {
    pub id: Uuid,
    pub conversation_id: Option<Uuid>,
    pub user_id: Option<Uuid>,
    pub cookie_id: Option<Uuid>,
    pub thread_id: Option<String>,
    pub prompt_text: String,
    pub response_text: String,
    pub outcome: String,
    pub first_token_ms: Option<i64>,
    pub duration_ms: Option<i64>,
    pub created_at: DateTime<Utc>,
    /// Email pemilik chat (JOIN users) — None untuk tamu.
    pub user_email: Option<String>,
    /// Label cookie upstream (JOIN upstream_cookies).
    pub cookie_label: Option<String>,
}

/// Kolom SELECT yang dipakai list + detail (JOIN email + label).
const LOG_COLUMNS: &str = "l.id, l.conversation_id, l.user_id, l.cookie_id, \
    l.thread_id, l.prompt_text, l.response_text, l.outcome, \
    l.first_token_ms, l.duration_ms, l.created_at, \
    u.email AS user_email, c.label AS cookie_label \
    FROM upstream_chat_logs l \
    LEFT JOIN users u ON u.id = l.user_id \
    LEFT JOIN upstream_cookies c ON c.id = l.cookie_id";

/// Catat satu percobaan chat native yang selesai.
/// Kegagalan di sini tidak boleh menggagalkan chat (pemanggil mengabaikan
/// error-nya dengan warn log) — jejak ini pelengkap diagnosis, bukan inti.
#[allow(clippy::too_many_arguments)]
pub async fn insert_upstream_chat_log(
    pool: &PgPool,
    conversation_id: Option<Uuid>,
    user_id: Option<Uuid>,
    cookie_id: Option<Uuid>,
    thread_id: Option<&str>,
    prompt_text: &str,
    response_text: &str,
    outcome: &str,
    first_token_ms: Option<i64>,
    duration_ms: Option<i64>,
) -> Result<Uuid, sqlx::Error> {
    let id = sqlx::query_scalar(
        "INSERT INTO upstream_chat_logs \
         (conversation_id, user_id, cookie_id, thread_id, prompt_text, \
          response_text, outcome, first_token_ms, duration_ms) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9) RETURNING id",
    )
    .bind(conversation_id)
    .bind(user_id)
    .bind(cookie_id)
    .bind(thread_id)
    .bind(prompt_text)
    .bind(response_text)
    .bind(outcome)
    .bind(first_token_ms)
    .bind(duration_ms)
    .fetch_one(pool)
    .await?;
    Ok(id)
}

/// Filter list (semua opsional): conversation / user / cookie / outcome.
/// Dibangun dengan QueryBuilder supaya jumlah bind tetap benar.
pub struct UpstreamLogFilter {
    pub conversation_id: Option<Uuid>,
    pub user_id: Option<Uuid>,
    pub cookie_id: Option<Uuid>,
    pub outcome: Option<String>,
}

pub async fn list_upstream_logs(
    pool: &PgPool,
    filter: &UpstreamLogFilter,
    limit: i64,
    offset: i64,
) -> Result<Vec<UpstreamChatLog>, sqlx::Error> {
    let mut qb = sqlx::QueryBuilder::new(format!("SELECT {LOG_COLUMNS}"));
    let mut first = true;
    if let Some(cid) = filter.conversation_id {
        qb.push(if first { " WHERE " } else { " AND " });
        first = false;
        qb.push("l.conversation_id = ").push_bind(cid);
    }
    if let Some(uid) = filter.user_id {
        qb.push(if first { " WHERE " } else { " AND " });
        first = false;
        qb.push("l.user_id = ").push_bind(uid);
    }
    if let Some(kid) = filter.cookie_id {
        qb.push(if first { " WHERE " } else { " AND " });
        first = false;
        qb.push("l.cookie_id = ").push_bind(kid);
    }
    if let Some(outcome) = &filter.outcome {
        qb.push(if first { " WHERE " } else { " AND " });
        // Cabang filter terakhir — tidak ada lagi yang membaca `first`.
        qb.push("l.outcome = ").push_bind(outcome.clone());
    }
    qb.push(" ORDER BY l.created_at DESC LIMIT ")
        .push_bind(limit)
        .push(" OFFSET ")
        .push_bind(offset);
    qb.build_query_as::<UpstreamChatLog>()
        .fetch_all(pool)
        .await
}

/// Satu baris log (detail) — None bila id tidak ada.
pub async fn get_upstream_log(
    pool: &PgPool,
    id: Uuid,
) -> Result<Option<UpstreamChatLog>, sqlx::Error> {
    sqlx::query_as::<_, UpstreamChatLog>(&format!(
        "SELECT {LOG_COLUMNS} WHERE l.id = $1"
    ))
    .bind(id)
    .fetch_optional(pool)
    .await
}
