// Alokasi tetap + konkurensi client native (Modul 10 Fase 2, §5/§9 desain).
//
// Aturan yang dijaga (keputusan Rams, 8 Des 05:42 WIB):
// - VIP = 5 cookie YANG SAMA selamanya; free = 1; admin = semua cookie
//   tanpa assignment. Set TIDAK PERNAH berubah kecuali admin mengubah
//   manual atau top-up MENAMBAH slot kosong (§5.1).
// - Pin per-conversation; fallback BERURUTAN di dalam set (slot 1→5).
// - Tamu: pool unassigned sehat, lalu cookie khusus tamu (is_guest).
// - Satu cookie = max 1 request bersamaan (mutex per cookie, antre max
//   60 dtk); semaphore global = NATIVE_CONCURRENCY (default 4).

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use sqlx::PgPool;
use tokio::sync::{Mutex, OwnedMutexGuard, Semaphore};
use uuid::Uuid;

use crate::models::cookies::{self, AssignmentWithCookie, UpstreamCookie};

/// Ukuran set tetap per role (keputusan Rams).
pub const VIP_SET_SIZE: i32 = 5;
pub const FREE_SET_SIZE: i32 = 1;

/// Antre maksimum untuk cookie yang sedang dipakai request lain (§5.2).
pub const COOKIE_LOCK_TIMEOUT_SECS: u64 = 60;

/// Penampung konkurensi client native (satu instance per proses server).
#[derive(Debug)]
pub struct NativePool {
    semaphore: Arc<Semaphore>,
    locks: Mutex<HashMap<Uuid, Arc<Mutex<()>>>>,
}

impl NativePool {
    pub fn new(concurrency: usize) -> Self {
        Self {
            semaphore: Arc::new(Semaphore::new(concurrency.max(1))),
            locks: Mutex::new(HashMap::new()),
        }
    }

    /// Semaphore global (batasi request native yang berjalan bersamaan).
    pub fn semaphore(&self) -> Arc<Semaphore> {
        Arc::clone(&self.semaphore)
    }

    /// Kunci mutex satu cookie (satu cookie = max 1 request). Antre max
    /// 60 dtk, lalu Err (pemanggil memetakan ke 503 "upstream sibuk").
    pub async fn lock_cookie(&self, cookie_id: Uuid) -> Result<OwnedMutexGuard<()>, String> {
        let mutex = {
            let mut map = self.locks.lock().await;
            map.entry(cookie_id)
                .or_insert_with(|| Arc::new(Mutex::new(())))
                .clone()
        };
        match tokio::time::timeout(
            Duration::from_secs(COOKIE_LOCK_TIMEOUT_SECS),
            mutex.lock_owned(),
        )
        .await
        {
            Ok(guard) => Ok(guard),
            Err(_) => Err(format!(
                "cookie {cookie_id} sibuk (antre > {COOKIE_LOCK_TIMEOUT_SECS} dtk)"
            )),
        }
    }
}

/// Target ukuran set dari role efektif. Admin = 0 (tanpa assignment —
/// admin memakai seluruh pool).
pub fn target_set_size(role: &str) -> i32 {
    match role {
        "admin" => 0,
        "vip" => VIP_SET_SIZE,
        _ => FREE_SET_SIZE,
    }
}

/// Pastikan assignment user ada + top-up sampai target (§5.1, §5.4).
/// - Bila assignment < target dan ada cookie sehat baru -> TAMBAH slot
///   kosong (slot terendah yang belum terisi) dengan cookie sehat
///   non-tamu yang paling sedikit pemakainya.
/// - TIDAK PERNAH mengganti/menghapus assignment yang sudah ada.
/// - Role berubah free->VIP: top-up sampai 5. VIP->free: baris tetap 5,
///   tapi pemakaian dibatasi ke slot 1 oleh `effective_set`.
/// Mengembalikan assignment sesudah top-up (urut slot).
pub async fn ensure_assignments(
    pool: &PgPool,
    user_id: Uuid,
    role: &str,
) -> Result<Vec<AssignmentWithCookie>, sqlx::Error> {
    let target = target_set_size(role);
    if target == 0 {
        return Ok(Vec::new());
    }
    let existing = cookies::list_user_assignments(pool, user_id).await?;
    if existing.len() as i32 >= target {
        return Ok(existing);
    }
    let used_slots: Vec<i32> = existing.iter().map(|a| a.slot).collect();
    let used_ids: Vec<Uuid> = existing.iter().map(|a| a.cookie_id).collect();
    let needed = target - existing.len() as i32;
    let candidates =
        cookies::least_loaded_healthy(pool, &used_ids, false, needed as i64).await?;
    if candidates.is_empty() {
        return Ok(existing);
    }
    let mut tx = pool.begin().await?;
    for cookie in candidates {
        let slot = (1..=VIP_SET_SIZE).find(|s| !used_slots.contains(s));
        let Some(slot) = slot else { break };
        sqlx::query(
            "INSERT INTO user_cookie_assignments (user_id, cookie_id, slot, assigned_by) \
             VALUES ($1, $2, $3, NULL) ON CONFLICT (user_id, cookie_id) DO NOTHING",
        )
        .bind(user_id)
        .bind(cookie.id)
        .bind(slot)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    cookies::list_user_assignments(pool, user_id).await
}

/// Set efektif user saat chat (§5.4): VIP = seluruh set; free = slot 1
/// saja (walau baris 2..5 tersimpan, tidak dipakai selama free).
/// Admin tidak punya assignment — fungsi ini mengembalikan kosong.
pub fn effective_set(assignments: &[AssignmentWithCookie], role: &str) -> Vec<AssignmentWithCookie> {
    match role {
        "vip" => assignments.to_vec(),
        "free" => assignments
            .iter()
            .filter(|a| a.slot == 1)
            .cloned()
            .collect(),
        _ => Vec::new(),
    }
}

/// Pilih pin untuk conversation BARU (§5.2). Tidak menulis pin — pemanggil
/// menyimpannya lewat `cookies::set_conversation_pin`.
/// - user: cookie aktif least-loaded di antara set efektifnya (beban =
///   jumlah conversation yang pin ke cookie itu).
/// - admin: cookie aktif least-loaded di antara SELURUH pool sehat
///   (termasuk cookie tamu).
/// - tamu (user_id None): cookie aktif least-loaded dari pool UNASSIGNED;
///   bila kosong, cookie khusus tamu (is_guest) yang sehat.
/// None bila tidak ada cookie sehat sama sekali.
pub async fn pick_pin_for_new_conversation(
    pool: &PgPool,
    user_id: Option<Uuid>,
    role: &str,
) -> Result<Option<Uuid>, sqlx::Error> {
    match user_id {
        Some(uid) => {
            if role == "admin" {
                let top = cookies::least_loaded_healthy(pool, &[], true, 1).await?;
                return Ok(top.into_iter().next().map(|c| c.id));
            }
            let assignments = ensure_assignments(pool, uid, role).await?;
            let set = effective_set(&assignments, role);
            let mut best: Option<(i64, i32, Uuid)> = None;
            for a in set {
                if a.status != "active" {
                    continue;
                }
                let load = cookies::count_pinned_conversations(pool, a.cookie_id).await?;
                let key = (load, a.slot, a.cookie_id);
                if best.as_ref().is_none_or(|b| key < *b) {
                    best = Some(key);
                }
            }
            Ok(best.map(|(_, _, id)| id))
        }
        None => {
            // Tamu.
            let unassigned = cookies::list_unassigned_healthy(pool).await?;
            if let Some(c) = unassigned.into_iter().next() {
                return Ok(Some(c.id));
            }
            let guests = cookies::least_loaded_healthy(pool, &[], true, 10).await?;
            Ok(guests.into_iter().find(|c| c.is_guest).map(|c| c.id))
        }
    }
}

/// Slot berikutnya untuk fallback berurutan DALAM set (§5.2, jawaban Q1).
/// `tried` = cookie yang sudah dicoba (dan gagal) pada request ini.
/// - user: slot aktif terkecil yang LEBIH BESAR dari slot pin saat ini.
/// - admin: cookie sehat lain dari pool (bukan yang sudah dicoba).
/// - tamu: cookie unassigned sehat lain, lalu cookie tamu lain.
/// None = seluruh set sudah habis (user stuck sampai admin bertindak).
pub async fn next_fallback_cookie(
    pool: &PgPool,
    user_id: Option<Uuid>,
    role: &str,
    current_pin: Uuid,
    tried: &[Uuid],
) -> Result<Option<Uuid>, sqlx::Error> {
    match user_id {
        Some(uid) => {
            if role == "admin" {
                let mut exclude: Vec<Uuid> = tried.to_vec();
                if !exclude.contains(&current_pin) {
                    exclude.push(current_pin);
                }
                let top = cookies::least_loaded_healthy(pool, &exclude, true, 1).await?;
                return Ok(top.into_iter().next().map(|c| c.id));
            }
            let assignments = cookies::list_user_assignments(pool, uid).await?;
            let current_slot = assignments
                .iter()
                .find(|a| a.cookie_id == current_pin)
                .map(|a| a.slot);
            let Some(current_slot) = current_slot else {
                return Ok(None);
            };
            let set = effective_set(&assignments, role);
            let next = set
                .iter()
                .filter(|a| a.slot > current_slot && a.status == "active")
                .filter(|a| !tried.contains(&a.cookie_id))
                .min_by_key(|a| a.slot);
            Ok(next.map(|a| a.cookie_id))
        }
        None => {
            // Tamu: unassigned lain dulu, lalu cookie tamu lain.
            let unassigned = cookies::list_unassigned_healthy(pool).await?;
            if let Some(c) = unassigned
                .into_iter()
                .find(|c| c.id != current_pin && !tried.contains(&c.id))
            {
                return Ok(Some(c.id));
            }
            let guests = cookies::least_loaded_healthy(pool, tried, true, 10).await?;
            Ok(guests
                .into_iter()
                .find(|c| c.is_guest && c.id != current_pin)
                .map(|c| c.id))
        }
    }
}

/// Ambil metadata satu cookie (untuk session probe + dekripsi).
pub async fn get_cookie_meta(pool: &PgPool, id: Uuid) -> Option<UpstreamCookie> {
    cookies::get_cookie(pool, id).await
}
