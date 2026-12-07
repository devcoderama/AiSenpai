// Enkripsi cookie upstream at rest — AES-256-GCM (Modul 10, §4 desain).
// Kunci 32 byte dari env COOKIE_ENC_KEY (base64). Nonce 96-bit acak per
// enkripsi; ciphertext (+ tag GCM 16 byte) disimpan di kolom
// cookie_header_encrypted, nonce di cookie_header_nonce.
// Nilai cookie TIDAK PERNAH ditulis ke log — fungsi di sini hanya
// mengembalikan byte, dan pemanggil DILARANG memformat byte itu ke log
// atau ke respons API (lihat juga: cookie tidak pernah keluar dari
// proses backend kecuali ke upstream lewat header Cookie).

use aes_gcm::{
    aead::{Aead, KeyInit, OsRng},
    AeadCore, Aes256Gcm, Key, Nonce,
};
use base64::{engine::general_purpose::STANDARD as B64, Engine};

pub const NONCE_LEN: usize = 12;

/// Parse COOKIE_ENC_KEY (base64, harus tepat 32 byte) menjadi kunci.
/// Pesan error tidak mengandung nilai kunci.
pub fn parse_key(env_value: &str) -> Result<[u8; 32], String> {
    let raw = B64
        .decode(env_value.trim())
        .map_err(|_| "COOKIE_ENC_KEY bukan base64 yang valid".to_string())?;
    if raw.len() != 32 {
        return Err(format!(
            "COOKIE_ENC_KEY harus 32 byte (dapat {} byte) — buat dengan: openssl rand -base64 32",
            raw.len()
        ));
    }
    let mut key = [0u8; 32];
    key.copy_from_slice(&raw);
    Ok(key)
}

/// Enkripsi plaintext -> (ciphertext + tag GCM, nonce acak).
/// Dua kali enkripsi plaintext yang sama menghasilkan ciphertext yang
/// berbeda (nonce acak) — sengaja.
pub fn encrypt(key: &[u8; 32], plaintext: &[u8]) -> (Vec<u8>, [u8; NONCE_LEN]) {
    let cipher = Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(key));
    let nonce = Aes256Gcm::generate_nonce(&mut OsRng);
    let ciphertext = cipher
        .encrypt(&nonce, plaintext)
        .expect("enkripsi AES-GCM tidak boleh gagal dengan kunci/nonce valid");
    let mut nonce_bytes = [0u8; NONCE_LEN];
    nonce_bytes.copy_from_slice(&nonce);
    (ciphertext, nonce_bytes)
}

/// Dekripsi. Gagal (Err) bila kunci salah, nonce salah, atau ciphertext
/// rusak/dipotong — pesan error tidak mengandung isi apa pun.
pub fn decrypt(key: &[u8; 32], nonce: &[u8], ciphertext: &[u8]) -> Result<Vec<u8>, String> {
    if nonce.len() != NONCE_LEN {
        return Err(format!(
            "nonce cookie harus {NONCE_LEN} byte (dapat {} byte)",
            nonce.len()
        ));
    }
    let cipher = Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(key));
    cipher
        .decrypt(Nonce::from_slice(nonce), ciphertext)
        .map_err(|_| "gagal mendekripsi header cookie (kunci salah atau data rusak)".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_key() -> [u8; 32] {
        // Kunci DUMMY, hanya untuk tes — bukan kunci produksi.
        [7u8; 32]
    }

    #[test]
    fn roundtrip_dummy_header() {
        let key = test_key();
        let plain = b"hatch_sess=dummy-sess; hatch_vml=dummy-vml; hatch_gw=dummy-gw";
        let (ct, nonce) = encrypt(&key, plain);
        assert_ne!(ct, plain.to_vec());
        let back = decrypt(&key, &nonce, &ct).expect("dekripsi harus berhasil");
        assert_eq!(back, plain.to_vec());
    }

    #[test]
    fn ciphertext_berbeda_tiap_enkripsi() {
        let key = test_key();
        let plain = b"hatch_sess=dummy";
        let (ct1, _) = encrypt(&key, plain);
        let (ct2, _) = encrypt(&key, plain);
        assert_ne!(ct1, ct2, "nonce acak harus membuat ciphertext berbeda");
    }

    #[test]
    fn kunci_salah_gagal_dekripsi() {
        let key = test_key();
        let mut wrong = test_key();
        wrong[0] = 8;
        let (ct, nonce) = encrypt(&key, b"hatch_sess=dummy");
        assert!(decrypt(&wrong, &nonce, &ct).is_err());
    }

    #[test]
    fn ciphertext_rusak_gagal_dekripsi() {
        let key = test_key();
        let (mut ct, nonce) = encrypt(&key, b"hatch_sess=dummy");
        ct.truncate(ct.len() - 1);
        assert!(decrypt(&key, &nonce, &ct).is_err());
        let bad_nonce = [0u8; 11];
        assert!(decrypt(&key, &bad_nonce, &ct).is_err());
    }

    #[test]
    fn parse_key_base64_32_byte() {
        // "AA==" x? — pakai base64 dari 32 byte nol.
        let b64 = B64.encode([0u8; 32]);
        let key = parse_key(&b64).expect("base64 32 byte harus lolos");
        assert_eq!(key, [0u8; 32]);
        assert!(parse_key("!!!bukan-base64!!!").is_err());
        assert!(parse_key(&B64.encode([0u8; 16])).is_err(), "16 byte harus ditolak");
        assert!(parse_key(&B64.encode([0u8; 33])).is_err(), "33 byte harus ditolak");
    }
}
