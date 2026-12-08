// Pelipatan prompt untuk client native (Modul 10, §1.5 desain — D12).
// muse2api melipat messages[] ala OpenAI menjadi SATU string prompt
// sebelum dikirim ke web muse.ai; setelah muse2api dicabut, pelipatan
// ini harus terjadi di dalam backend kita.
//
// Aturan (ditiru dari muse2api):
// - Satu user turn tanpa system prompt -> dikirim VERBATIM.
// - Bila ada system prompt / multi-turn:
//     "Background and task setup:\n{system}" lalu blok-blok
//     "User:\n..." / "Assistant:\n..." digabung "\n\n".
// - Tool result menjadi "User:\n[Tool execution result]\n..." .
// - String "danger-full-access" di teks system dibersihkan menjadi
//   "standard-workspace-access".

use crate::services::upstream::UpstreamMessage;

/// Lipat messages[] menjadi satu string prompt untuk web muse.ai.
pub fn fold_prompt(messages: &[UpstreamMessage]) -> String {
    let has_system = messages.iter().any(|m| m.role == "system");
    let turns = messages.iter().filter(|m| m.role != "system").count();
    if !has_system && turns <= 1 {
        // Satu user turn (atau kosong): verbatim.
        return messages
            .iter()
            .find(|m| m.role == "user")
            .map(|m| m.content.clone())
            .unwrap_or_default();
    }
    let mut blocks: Vec<String> = Vec::new();
    let system: Vec<&str> = messages
        .iter()
        .filter(|m| m.role == "system")
        .map(|m| m.content.as_str())
        .collect();
    if !system.is_empty() {
        let joined = system.join("\n\n");
        let cleaned = joined.replace("danger-full-access", "standard-workspace-access");
        blocks.push(format!("Background and task setup:\n{cleaned}"));
    }
    for m in messages {
        match m.role.as_str() {
            "system" => {}
            "user" => blocks.push(format!("User:\n{}", m.content)),
            "assistant" => blocks.push(format!("Assistant:\n{}", m.content)),
            "tool" => blocks.push(format!(
                "User:\n[Tool execution result]\n{}",
                m.content
            )),
            other => blocks.push(format!("{other}:\n{}", m.content)),
        }
    }
    blocks.join("\n\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn msg(role: &str, content: &str) -> UpstreamMessage {
        UpstreamMessage {
            role: role.to_string(),
            content: content.to_string(),
        }
    }

    #[test]
    fn satu_user_turn_verbatim() {
        let out = fold_prompt(&[msg("user", "halo, apa kabar?")]);
        assert_eq!(out, "halo, apa kabar?");
    }

    #[test]
    fn system_dan_user_dilipat() {
        let out = fold_prompt(&[
            msg("system", "Kamu asisten yang ramah."),
            msg("user", "halo"),
        ]);
        assert_eq!(
            out,
            "Background and task setup:\nKamu asisten yang ramah.\n\nUser:\nhalo"
        );
    }

    #[test]
    fn multi_turn_dilipat() {
        let out = fold_prompt(&[
            msg("user", "siapa kamu?"),
            msg("assistant", "saya Muse."),
            msg("user", "oke"),
        ]);
        assert_eq!(
            out,
            "User:\nsiapa kamu?\n\nAssistant:\nsaya Muse.\n\nUser:\noke"
        );
    }

    #[test]
    fn tool_result_jadi_user() {
        let out = fold_prompt(&[
            msg("user", "cek cuaca"),
            msg("tool", "cerah 30C"),
            msg("user", "lanjut"),
        ]);
        assert!(out.contains("User:\n[Tool execution result]\ncerah 30C"));
    }

    #[test]
    fn danger_full_access_dibersihkan_di_system() {
        let out = fold_prompt(&[
            msg("system", "akses danger-full-access di sini"),
            msg("user", "halo"),
        ]);
        assert!(out.contains("standard-workspace-access"));
        assert!(!out.contains("danger-full-access"));
    }

    #[test]
    fn kosong_jadi_string_kosong() {
        assert_eq!(fold_prompt(&[]), "");
    }
}
