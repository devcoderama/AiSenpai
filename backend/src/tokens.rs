// Estimasi token — 1 token per karakter CJK, 1 token per 4 karakter lain.
// Sama dengan estimasi MUSE2API_ESTIMATE_USAGE=1.
// Ini ESTIMASI, bukan token asli: upstream `usage` selalu 0, jadi
// satu-satunya angka jujur yang bisa kita tampilkan adalah estimasi
// karakter. Jangan pernah klaim angka ini token resmi dari Meta/Muse.

/// Hitung estimasi token dari sebuah teks.
/// CJK = karakter dalam rentang umum CJK (Hiragana, Katakana, Kanji,
/// Hangul, dan blok CJK Unified). Sisanya dihitung 1 token / 4 karakter
/// (pembulatan ke atas, minimal 1 untuk teks tidak kosong).
pub fn estimate_tokens(text: &str) -> i64 {
    if text.is_empty() {
        return 0;
    }
    let mut tokens: i64 = 0;
    let mut other_chars: i64 = 0;
    for ch in text.chars() {
        if is_cjk(ch) {
            tokens += 1;
        } else {
            other_chars += 1;
        }
    }
    // 4 karakter non-CJK = 1 token, dibulatkan ke atas.
    tokens += (other_chars + 3) / 4; // ceil bagi 4 (div_ceil belum stabil di toolchain ini)
    tokens
}

fn is_cjk(ch: char) -> bool {
    matches!(ch,
        '\u{2E80}'..='\u{303F}' // CJK Radicals, punctuation
        | '\u{3040}'..='\u{309F}' // Hiragana
        | '\u{30A0}'..='\u{30FF}' // Katakana
        | '\u{3400}'..='\u{4DBF}' // CJK Ext A
        | '\u{4E00}'..='\u{9FFF}' // CJK Unified
        | '\u{AC00}'..='\u{D7AF}' // Hangul Syllables
        | '\u{F900}'..='\u{FAFF}' // CJK Compatibility
        | '\u{FF00}'..='\u{FFEF}' // Halfwidth/fullwidth forms
    )
}

#[cfg(test)]
mod tests {
    use super::estimate_tokens;

    #[test]
    fn english_counts_four_chars_per_token() {
        assert_eq!(estimate_tokens("halo"), 1); // 4 karakter = 1
        assert_eq!(estimate_tokens("halo, apa kabar?"), 4); // 16 karakter = 4
        assert_eq!(estimate_tokens(""), 0);
    }

    #[test]
    fn cjk_counts_one_per_char() {
        assert_eq!(estimate_tokens("你好"), 2);
        assert_eq!(estimate_tokens("a你"), 2); // 1 CJK + 1 karakter lain (ceil 1/4 = 1)
    }
}
