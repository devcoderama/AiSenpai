// Emulasi tool calling (function calling) untuk /v1 — 8 Des 2026,
// go-ahead Rams ("token boros gapapa").
//
// Upstream (muse2api / native muse.ai web chat) TEXT-ONLY: tidak ada
// `tool_calls` native. Backend ini jadi PENERJEMAH, bukan eksekutor:
//   1. Terima `tools` + `tool_choice` dari client agen (Hermes /
//      Cline / OpenCode) di POST /v1/chat/completions.
//   2. Suntik daftar tool + instruksi ke prompt upstream — UTAMA
//      konvensi baris `PERINTAH:` / `BACA:` (model mematuhinya;
//      JSON `tool_calls` TIDAK PERNAH dipakai model untuk tugas
//      nyata, jadi JSON hanya cadangan — lihat render_tool_instruction).
//   3. Parse balasan teks upstream: JSON `{"tool_calls": [...]}` ATAU
//      baris `PERINTAH:` / `BACA:` -> kembalikan `tool_calls`
//      OpenAI-compatible ke client — eksekusi tool TETAP di client
//      (agen), bukan di sini.
//   4. Request lanjutan membawa hasil tool sebagai pesan role "tool";
//      diterjemahkan jadi teks biasa untuk upstream.
// Backend TIDAK PERNAH mengeksekusi tool apa pun. Scope HANYA /v1;
// /api/chat (web) tidak disentuh.
//
// Batasan jujur (tulis juga di docs/03 §5 + halaman /docs/api):
// - Bukan native: model TIDAK PERNAH memakai JSON `tool_calls`
//   untuk tugas nyata (tes live 8 Des 15:40–15:46 WIB) — mekanisme
//   UTAMA adalah konvensi baris `PERINTAH:` / `BACA:` yang dipatuhi
//   model; JSON hanya cadangan. Bila model tidak membalas baris itu,
//   jatuh ke balasan teks biasa (finish_reason "stop"), client agen
//   yang memutuskan langkah berikut.
// - Upstream model adalah agen Muse sendiri (VM /home/hatch, tool
//   native muse.*) — ia tidak akan mengadopsi format tool client;
//   konvensi baris bekerja karena model hanya diminta MENULIS
//   perintah/path mentah, JSON dirakit backend.
// - Token membengkak: tiap langkah agen mengirim ulang SELURUH
//   history + hasil tool (model estimasi full-history, tokens.rs).
// - Streaming + tools: balasan dirakit dulu dari upstream
//   (chat_completions_once), baru dikirim sebagai chunk SSE — client
//   menerima jawaban utuh sekaligus, bukan token demi token.

use std::collections::HashMap;

use serde_json::{json, Value};
use uuid::Uuid;

use crate::services::upstream::UpstreamMessage;

/// Batas tools per request (OpenAI mengizinkan 128; kami batasi 32
/// supaya blok instruksi tidak menghabiskan konteks upstream).
pub const MAX_TOOLS: usize = 32;

/// Satu definisi tool gaya OpenAI: {type:"function",
/// function:{name, description?, parameters? (JSON Schema)}}.
#[derive(Debug, Clone)]
pub struct ToolDef {
    pub name: String,
    pub description: Option<String>,
    /// Skema parameters apa adanya (harus objek JSON bila ada).
    pub parameters: Option<Value>,
}

/// `tool_choice` sesudah diparse (string "auto"|"none"|"required"
/// atau objek {"type":"function","function":{"name": "..."}}).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToolChoice {
    Auto,
    None,
    Required,
    Function(String),
}

impl Default for ToolChoice {
    fn default() -> Self {
        Self::Auto
    }
}

/// Parse `tool_choice` mentah dari request. `tools` dipakai untuk
/// memastikan nama fungsi yang diminta memang dideklarasi.
pub fn parse_tool_choice(value: &Value, tools: &[ToolDef]) -> Result<ToolChoice, String> {
    match value {
        Value::String(s) => match s.as_str() {
            "auto" => Ok(ToolChoice::Auto),
            "none" => Ok(ToolChoice::None),
            "required" => Ok(ToolChoice::Required),
            other => Err(format!("tool_choice '{other}' tidak dikenal")),
        },
        Value::Object(_) => {
            let is_function = value
                .get("type")
                .and_then(|t| t.as_str())
                .is_some_and(|t| t == "function");
            let name = value
                .get("function")
                .and_then(|f| f.get("name"))
                .and_then(|n| n.as_str());
            match (is_function, name) {
                (true, Some(name)) => {
                    if tools.iter().any(|t| t.name == name) {
                        Ok(ToolChoice::Function(name.to_string()))
                    } else {
                        Err(format!("tool_choice meminta tool '{name}' yang tidak dideklarasi"))
                    }
                }
                _ => Err("tool_choice objek harus berbentuk {\"type\":\"function\",\"function\":{\"name\":\"...\"}}".to_string()),
            }
        }
        _ => Err("tool_choice harus string atau objek".to_string()),
    }
}

/// Validasi daftar tool dari request (nama unik + tak kosong,
/// parameters objek bila ada, jumlah <= MAX_TOOLS).
pub fn validate_tools(defs: &[ToolDef]) -> Result<(), String> {
    if defs.len() > MAX_TOOLS {
        return Err(format!("maksimal {MAX_TOOLS} tools per request"));
    }
    let mut seen: Vec<&str> = Vec::with_capacity(defs.len());
    for d in defs {
        if d.name.trim().is_empty() {
            return Err("nama tool tidak boleh kosong".to_string());
        }
        if seen.contains(&d.name.as_str()) {
            return Err(format!("nama tool '{}' duplikat", d.name));
        }
        seen.push(d.name.as_str());
        if let Some(p) = &d.parameters {
            if !p.is_object() {
                return Err(format!("parameters tool '{}' harus objek JSON Schema", d.name));
            }
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// 1. Blok instruksi tool -> prompt upstream
// ---------------------------------------------------------------------------

/// Render blok instruksi tool yang disuntik sebagai pesan system
/// TERAKHIR sebelum giliran model (bagian dari prompt upstream).
/// `choice` menentukan kerasnya: "auto" boleh tidak memanggil,
/// "required" / fungsi spesifik WAJIB memanggil.
/// Cari tool terminal (jalankan perintah shell) di daftar: nama
/// mengandung terminal/exec/shell/bash/run/command.
pub fn find_terminal_tool(tools: &[ToolDef]) -> Option<&ToolDef> {
    tools.iter().find(|t| {
        let n = t.name.to_lowercase();
        ["terminal", "exec", "shell", "bash", "run", "command"]
            .iter()
            .any(|k| n.contains(k))
    })
}

/// Cari tool baca file: nama mengandung "read".
pub fn find_read_tool(tools: &[ToolDef]) -> Option<&ToolDef> {
    tools
        .iter()
        .find(|t| t.name.to_lowercase().contains("read"))
}

/// Field argumen string pertama di skema tool — dipakai backend untuk
/// merakit `arguments` dari baris PERINTAH:/BACA: (model hanya menulis
/// perintah/path mentah, JSON dirakit backend). None bila skema tidak
/// punya field string (backend tidak bisa merakit -> bukan tool call).
fn first_string_arg_field(tool: &ToolDef) -> Option<String> {
    let schema = tool.parameters.clone()?;
    let props = schema.get("properties")?.as_object()?;
    props
        .iter()
        .find(|(_, v)| v.get("type").and_then(|x| x.as_str()) == Some("string"))
        .map(|(k, _)| k.clone())
}

/// Render blok instruksi tool.
///
/// Dua mekanisme (temuan tes live 8 Des 15:40–15:46 WIB):
/// - UTAMA — konvensi baris (bila client mendeklarasikan tool
///   terminal dan/atau baca file): model TIDAK PERNAH memakai JSON
///   `tool_calls` untuk tugas nyata — 6 desain instruksi JSON gagal
///   (sistem, tempel user, reframe, few-shot, singkat+WAJIB, Inggris),
///   model selalu menjawab langsung dari pengetahuannya sendiri
///   ("/home/hatch", "tidak bisa diakses dari sini"). Tapi model
///   MEMATUHI konvensi satu baris tanpa JSON: "PERINTAH: ls -la
///   /storage/emulated/0/termux" dan "BACA: README.md" dibalas
///   PERSIS seperti itu (tes curl 15:46 WIB). Jadi instruksi ini
///   menyuruh model membalas SATU BARIS `PERINTAH: <perintah shell>`
///   atau `BACA: <path file>`; backend (`parse_command_lines`)
///   yang merakit JSON `tool_calls`-nya. Instruksi dibuat PENDEK
///   (nama + deskripsi tool saja, tanpa skema JSON) — model patuh
///   pada instruksi singkat dan langsung.
/// - CADANGAN — instruksi JSON (`render_tool_instruction_json`):
///   dipakai bila client TIDAK mendeklarasikan tool terminal/baca
///   file (mis. hanya tool cuaca) — perilaku lama, dipertahankan
///   supaya tool non-terminal tetap bisa dipanggil bila model mau.
pub fn render_tool_instruction(tools: &[ToolDef], choice: &ToolChoice) -> String {
    // tool_choice fungsi spesifik untuk tool BUKAN terminal/baca:
    // konvensi baris tidak bisa mengungkapkannya -> JSON.
    if let ToolChoice::Function(name) = choice {
        let is_line_tool = find_terminal_tool(tools).is_some_and(|t| t.name == *name)
            || find_read_tool(tools).is_some_and(|t| t.name == *name);
        if !is_line_tool {
            return render_tool_instruction_json(tools, choice);
        }
    }
    let terminal = find_terminal_tool(tools);
    let read = find_read_tool(tools);
    if terminal.is_none() && read.is_none() {
        return render_tool_instruction_json(tools, choice);
    }
    let mut s = String::from(
        "[Instruksi — cara meminta data dari HP user. Ikuti dengan ketat.\n\
         HP user (Android/Termux) punya tool berikut (yang menjalankannya agen di HP, BUKAN kamu):\n",
    );
    for (i, t) in tools.iter().enumerate() {
        let desc = t.description.as_deref().unwrap_or("");
        s.push_str(&format!("{}. {} — {desc}\n", i + 1, t.name));
    }
    if terminal.is_some() {
        s.push_str(
            "ATURAN: bila pertanyaan butuh perintah shell di HP user, JANGAN menjawab langsung. Balas dengan SATU baris: PERINTAH: <perintah shell>\n\
             Contoh: \"coba ls ada file apa aja?\" → PERINTAH: ls -la\n",
        );
    }
    if read.is_some() {
        s.push_str(
            "Bila pertanyaan butuh isi sebuah file di HP user, balas dengan SATU baris: BACA: <path file>\n\
             Contoh: \"apa isi README.md?\" → BACA: README.md\n",
        );
    }
    s.push_str("Aturan balasan:\n");
    match choice {
        ToolChoice::Required => {
            let kinds: Vec<&str> = [
                terminal.map(|_| "PERINTAH:"),
                read.map(|_| "BACA:"),
            ]
            .into_iter()
            .flatten()
            .collect();
            s.push_str(&format!(
                "- Kamu WAJIB membalas dengan baris {} pada balasan ini.\n",
                kinds.join(" atau ")
            ));
        }
        ToolChoice::Function(name) => {
            let kind = if find_terminal_tool(tools).is_some_and(|t| t.name == *name) {
                "PERINTAH:"
            } else {
                "BACA:"
            };
            s.push_str(&format!(
                "- Kamu WAJIB membalas dengan baris {kind} pada balasan ini (bukan cara lain).\n"
            ));
        }
        ToolChoice::Auto => {
            s.push_str("- Bila tidak perlu data dari HP user, balas teks biasa seperti biasa.\n");
        }
        ToolChoice::None => {
            // Tidak pernah dirender (route tidak menyuntik bila "none").
        }
    }
    s.push(']');
    s
}

/// Instruksi JSON (cadangan): teks instruksi lama — daftar tool +
/// skema JSON + aturan "balas HANYA dengan JSON tool_calls".
/// Dipakai bila client tidak mendeklarasikan tool terminal/baca file,
/// atau tool_choice fungsi spesifik menunjuk tool selain itu.
fn render_tool_instruction_json(tools: &[ToolDef], choice: &ToolChoice) -> String {
    let mut s = String::from(
        "[Instruksi tool — ikuti dengan ketat. Kamu mempunyai akses ke tool berikut:\n",
    );
    for (i, t) in tools.iter().enumerate() {
        let schema = t
            .parameters
            .as_ref()
            .map(|p| serde_json::to_string(p).unwrap_or_else(|_| "{}".to_string()))
            .unwrap_or_else(|| "{}".to_string());
        let desc = t.description.as_deref().unwrap_or("");
        s.push_str(&format!(
            "{}. {} — {desc}\n   Parameters (JSON Schema): {schema}\n",
            i + 1,
            t.name
        ));
    }
    s.push_str(
        "ATURAN PALING PENTING: bila pertanyaan menyangkut mesin lokal, file, direktori, repositori, atau hasil perintah — kamu TIDAK TAHU jawabannya tanpa tool. Jangan menebak path, isi file, atau output perintah. HARUS memanggil tool yang sesuai dulu, lalu jawab berdasarkan hasil tool itu.\n",
    );
    s.push_str("Aturan balasan:\n");
    match choice {
        ToolChoice::Required => {
            s.push_str("- Kamu WAJIB memanggil salah satu tool di atas pada balasan ini.\n");
        }
        ToolChoice::Function(name) => {
            s.push_str(&format!(
                "- Kamu WAJIB memanggil tool \"{name}\" pada balasan ini (bukan tool lain).\n"
            ));
        }
        ToolChoice::Auto => {
            s.push_str("- Bila kamu tidak perlu memanggil tool, balas dengan teks biasa seperti biasa.\n");
        }
        ToolChoice::None => {
            // Tidak pernah dirender (route tidak menyuntik bila "none").
        }
    }
    s.push_str(
        "- Bila kamu perlu memanggil tool, balas HANYA dengan JSON berikut (tanpa teks lain di luar JSON, tanpa blok kode): {\"tool_calls\":[{\"name\":\"<nama tool>\",\"arguments\":{<argumen sesuai skema>}}]}\n\
         - \"arguments\" harus berupa objek JSON; isi semua field yang wajib di skema.\n\
         - Jangan mengarang nama tool di luar daftar di atas.]",
    );
    s
}

// ---------------------------------------------------------------------------
// 1b. Tempel blok instruksi tool ke history upstream
// ---------------------------------------------------------------------------

/// Tempel blok instruksi tool (`render_tool_instruction`) ke history
/// upstream — SELALU sebagai teks pesan `user`, bukan pesan `system`.
///
/// Alasan (temuan tes live 8 Des 15:22 WIB): muse2api TIDAK
/// meneruskan pesan `system` ke model. Buktinya: instruksi "jawab
/// SELALU dengan kata PISANG di awal" yang dikirim sebagai system
/// diabaikan total (balasan "Halo! Aku ai3..." tanpa PISANG), dan
/// Hermes tidak pernah memanggil tool meski blok instruksi disuntik
/// sebagai pesan system terakhir — model menjawab dari pengetahuannya
/// sendiri ("/home/hatch" + daftar file layout standar Muse) tanpa
/// pernah melihat definisi tool. Pesan `user` SELALU sampai ke model
/// (tes PISANG di user message dipatuhi, bahkan di akhir pesan 2445
/// karakter), jadi blok instruksi DITEMPEL DI AWAL pesan `user`
/// terakhir — dibaca model SEBELUM pertanyaan, seperti system prompt
/// yang selalu di depan. Bila history tidak punya pesan user sama
/// sekali (hanya system/assistant), instruksi dikirim sebagai pesan
/// user baru.
pub fn attach_tool_instruction(
    messages: &mut Vec<UpstreamMessage>,
    tools: &[ToolDef],
    choice: &ToolChoice,
) {
    let instruction = render_tool_instruction(tools, choice);
    if let Some(last_user) = messages.iter_mut().rev().find(|m| m.role == "user") {
        let original = std::mem::take(&mut last_user.content);
        last_user.content.push_str(&instruction);
        last_user.content.push_str("\n\n");
        last_user.content.push_str(&original);
    } else {
        messages.push(UpstreamMessage {
            role: "user".to_string(),
            content: instruction,
        });
    }
}

// ---------------------------------------------------------------------------
// 2. Parse balasan teks upstream -> tool_calls
// ---------------------------------------------------------------------------

/// Satu tool call yang lolos parse + validasi.
#[derive(Debug, Clone, PartialEq)]
pub struct ParsedToolCall {
    pub name: String,
    /// Argumen sebagai objek JSON.
    pub arguments: Value,
    /// Argumen yang sama, sudah di-stringify (bentuk OpenAI).
    pub arguments_json: String,
}

/// Hasil parse: daftar call + sisa teks non-JSON (jadi `content`).
#[derive(Debug, Clone)]
pub struct ParsedToolCalls {
    pub calls: Vec<ParsedToolCall>,
    /// Teks di luar blok JSON, sudah di-trim ("" bila tidak ada).
    pub leftover_text: String,
}

/// Ekstrak JSON tool_calls dari balasan teks upstream. Kandidat
/// dicoba berurutan: seluruh teks -> blok ```json -> substring
/// '{' pertama s.d. '}' terakhir. Kandidat pertama yang lolos
/// VALIDASI menang; bila tidak ada yang lolos -> None (balasan
/// diperlakukan sebagai teks biasa, jangan gagalkan request).
pub fn parse_tool_calls(text: &str, tools: &[ToolDef]) -> Option<ParsedToolCalls> {
    for (json_str, leftover) in extract_candidates(text) {
        if let Some(calls) = validate_tool_calls_json(&json_str, tools) {
            return Some(ParsedToolCalls {
                calls,
                leftover_text: leftover,
            });
        }
    }
    None
}

/// Kumpulkan kandidat (json, sisa-teks) dari satu balasan.
fn extract_candidates(text: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    let trimmed = text.trim();
    // 1. Seluruh balasan adalah JSON.
    if trimmed.starts_with('{') {
        out.push((trimmed.to_string(), String::new()));
    }
    // 2. Blok ```json ... ``` (boleh lebih dari satu).
    let mut from = 0;
    while let Some(i) = text[from..].find("```json") {
        let js = from + i + 7;
        if let Some(e) = text[js..].find("```") {
            let json_part = text[js..js + e].trim().to_string();
            let mut leftover = String::from(&text[..from + i]);
            leftover.push_str(&text[js + e + 3..]);
            out.push((json_part, leftover.trim().to_string()));
            from = js + e + 3;
        } else {
            break;
        }
    }
    // 3. Blok ``` tanpa label (isinya JSON).
    let mut from = 0;
    while let Some(i) = text[from..].find("```") {
        let js = from + i + 3;
        if let Some(e) = text[js..].find("```") {
            let inner = text[js..js + e].trim();
            if inner.starts_with('{') {
                let mut leftover = String::from(&text[..from + i]);
                leftover.push_str(&text[js + e + 3..]);
                out.push((inner.to_string(), leftover.trim().to_string()));
            }
            from = js + e + 3;
        } else {
            break;
        }
    }
    // 4. Substring '{' pertama s.d. '}' terakhir.
    if let (Some(a), Some(b)) = (text.find('{'), text.rfind('}')) {
        if a < b {
            let json_part = text[a..=b].to_string();
            let mut leftover = String::from(&text[..a]);
            leftover.push_str(&text[b + 1..]);
            out.push((json_part, leftover.trim().to_string()));
        }
    }
    out
}

/// Validasi satu kandidat JSON: objek dengan `tool_calls` tak kosong;
/// tiap call: nama terdaftar, arguments objek (atau string JSON yang
/// parse jadi objek), field `required` dari skema terpenuhi.
/// Gagal satu call -> gagal seluruh kandidat (caller jatuh ke teks).
fn validate_tool_calls_json(json_str: &str, tools: &[ToolDef]) -> Option<Vec<ParsedToolCall>> {
    let value: Value = serde_json::from_str(json_str).ok()?;
    let arr = value.get("tool_calls")?.as_array()?;
    if arr.is_empty() {
        return None;
    }
    let mut calls = Vec::with_capacity(arr.len());
    for item in arr {
        let item = item.as_object()?;
        // Dua bentuk diterima. Bentuk 1 = yang diminta instruksi kami:
        // {"name","arguments"}. Bentuk 2 = gaya OpenAI:
        // {"function":{"name","arguments"}} — sering dipakai model
        // karena system prompt agen (Hermes dkk.) mengajarkan format
        // itu; menolaknya berarti tool call yang sah jatuh ke teks.
        let (name, args) = if let Some(f) = item.get("function").and_then(|v| v.as_object()) {
            (f.get("name")?.as_str()?, f.get("arguments")?)
        } else {
            (item.get("name")?.as_str()?, item.get("arguments")?)
        };
        let def = tools.iter().find(|t| t.name == name)?;
        let args_obj: Value = match args {
            Value::Object(_) => args.clone(),
            Value::String(s) => serde_json::from_str::<Value>(s)
                .ok()
                .filter(|v| v.is_object())?,
            _ => return None,
        };
        // Cek ringan: field `required` dari skema parameters.
        if let Some(params) = &def.parameters {
            if let Some(req) = params.get("required").and_then(|r| r.as_array()) {
                let map = args_obj.as_object()?;
                for r in req {
                    if let Some(key) = r.as_str() {
                        if !map.contains_key(key) {
                            return None;
                        }
                    }
                }
            }
        }
        let arguments_json = serde_json::to_string(&args_obj).ok()?;
        calls.push(ParsedToolCall {
            name: name.to_string(),
            arguments: args_obj,
            arguments_json,
        });
    }
    Some(calls)
}

/// Parse baris `PERINTAH:` / `BACA:` dari balasan teks upstream ->
/// tool_calls (SATU call per balasan; baris pertama yang cocok menang,
/// baris itu dibuang dari `leftover_text`, sisa teks dipertahankan).
///
/// Alasan (tes live 8 Des 15:46 WIB): model TIDAK PERNAH memakai JSON
/// `tool_calls` untuk tugas nyata — 6 desain instruksi JSON gagal,
/// termasuk baris generik `PANGGIL: <tool> <JSON>` (model menjawab
/// langsung "tidak bisa diakses dari sini"). Tapi model MEMATUHI
/// konvensi satu baris TANPA JSON: "PERINTAH: ls -la
/// /storage/emulated/0/termux" dan "BACA: README.md" dibalas PERSIS
/// seperti itu. Backend yang merakit JSON `arguments`-nya dari skema
/// tool (field string pertama, mis. "command"/"path"); eksekusi
/// TETAP di client (agen di HP user), backend tidak menjalankan apa
/// pun. Gagal (tidak ada baris / nilai kosong / tool tidak
/// dideklarasikan / skema tanpa field string) -> None, balasan jadi
/// teks biasa. Route mencoba `parse_tool_calls` (JSON) DULU, baru
/// fungsi ini.
pub fn parse_command_lines(text: &str, tools: &[ToolDef]) -> Option<ParsedToolCalls> {
    let terminal = find_terminal_tool(tools);
    let read = find_read_tool(tools);
    let mut call: Option<ParsedToolCall> = None;
    let mut kept: Vec<&str> = Vec::new();
    for line in text.lines() {
        let t = line.trim();
        if call.is_none() {
            if let Some(rest) = t.strip_prefix("PERINTAH:") {
                let value = rest.trim();
                if !value.is_empty() {
                    if let Some(tool) = terminal {
                        if let Some(field) = first_string_arg_field(tool) {
                            call = Some(make_call(tool, &field, value));
                            continue;
                        }
                    }
                }
            } else if let Some(rest) = t.strip_prefix("BACA:") {
                let value = rest.trim();
                if !value.is_empty() {
                    if let Some(tool) = read {
                        if let Some(field) = first_string_arg_field(tool) {
                            call = Some(make_call(tool, &field, value));
                            continue;
                        }
                    }
                }
            }
        }
        kept.push(line);
    }
    let call = call?;
    Some(ParsedToolCalls {
        calls: vec![call],
        leftover_text: kept.join("\n").trim().to_string(),
    })
}

/// Rakit satu `ParsedToolCall` dari tool + nama field argumen + nilai
/// mentah (perintah shell / path file) yang ditulis model.
fn make_call(tool: &ToolDef, field: &str, value: &str) -> ParsedToolCall {
    let mut args = serde_json::Map::new();
    args.insert(field.to_string(), json!(value));
    let args_value = Value::Object(args);
    ParsedToolCall {
        name: tool.name.clone(),
        arguments_json: serde_json::to_string(&args_value)
            .unwrap_or_else(|_| "{}".to_string()),
        arguments: args_value,
    }
}

/// Id tool call gaya OpenAI (`call_<32 hex>`).
fn new_call_id() -> String {
    format!("call_{}", Uuid::new_v4().simple())
}

// ---------------------------------------------------------------------------
// 3. Pemetaan respons OpenAI-compatible
// ---------------------------------------------------------------------------

/// Respons `chat.completion` non-stream dengan tool_calls
/// (finish_reason "tool_calls"). `content` = sisa teks non-JSON
/// (None bila balasan murni JSON). `usage` diisi route (estimasi).
pub fn build_tool_completion(
    id: &str,
    created: i64,
    model: &str,
    calls: &[ParsedToolCall],
    content: Option<String>,
    usage: Value,
) -> Value {
    let tool_calls: Vec<Value> = calls
        .iter()
        .map(|c| {
            json!({
                "id": new_call_id(),
                "type": "function",
                "function": {"name": c.name, "arguments": c.arguments_json},
            })
        })
        .collect();
    json!({
        "id": id,
        "object": "chat.completion",
        "created": created,
        "model": model,
        "choices": [{
            "index": 0,
            "message": {
                "role": "assistant",
                "content": content,
                "tool_calls": tool_calls,
            },
            "finish_reason": "tool_calls",
        }],
        "usage": usage,
    })
}

/// Dua chunk SSE untuk balasan tool call (dipakai bila client minta
/// stream=true): delta berisi tool_calls, lalu chunk finish_reason
/// "tool_calls". Route mengirim `data: [DONE]` sesudahnya.
pub fn build_tool_chunks(
    id: &str,
    created: i64,
    model: &str,
    calls: &[ParsedToolCall],
    content: Option<String>,
) -> [Value; 2] {
    let tool_calls: Vec<Value> = calls
        .iter()
        .enumerate()
        .map(|(i, c)| {
            json!({
                "id": new_call_id(),
                "index": i,
                "type": "function",
                "function": {"name": c.name, "arguments": c.arguments_json},
            })
        })
        .collect();
    let delta = json!({
        "id": id,
        "object": "chat.completion.chunk",
        "created": created,
        "model": model,
        "choices": [{
            "index": 0,
            "delta": {
                "role": "assistant",
                "content": content,
                "tool_calls": tool_calls,
            },
            "finish_reason": null,
        }],
    });
    let finish = json!({
        "id": id,
        "object": "chat.completion.chunk",
        "created": created,
        "model": model,
        "choices": [{"index": 0, "delta": {}, "finish_reason": "tool_calls"}],
    });
    [delta, finish]
}

/// Dua chunk SSE untuk balasan teks biasa bila tools aktif (stream
/// dirakit dari jawaban lengkap upstream): delta berisi teks utuh,
/// lalu chunk finish_reason "stop".
pub fn build_text_chunks(id: &str, created: i64, model: &str, content: &str) -> [Value; 2] {
    let delta = json!({
        "id": id,
        "object": "chat.completion.chunk",
        "created": created,
        "model": model,
        "choices": [{
            "index": 0,
            "delta": {"role": "assistant", "content": content},
            "finish_reason": null,
        }],
    });
    let finish = json!({
        "id": id,
        "object": "chat.completion.chunk",
        "created": created,
        "model": model,
        "choices": [{"index": 0, "delta": {}, "finish_reason": "stop"}],
    });
    [delta, finish]
}

// ---------------------------------------------------------------------------
// 4. Terjemahan history request -> pesan upstream
// ---------------------------------------------------------------------------

/// Satu tool call yang masuk dari client (di pesan assistant).
#[derive(Debug, Clone, Default)]
pub struct IncomingCall {
    pub id: Option<String>,
    pub name: String,
    /// Argumen apa adanya (string JSON dari client).
    pub arguments_json: String,
}

/// Satu pesan masuk /v1, bentuk yang dipakai penerjemah history.
#[derive(Debug, Clone, Default)]
pub struct IncomingMessage {
    pub role: String,
    pub content: Option<String>,
    pub tool_calls: Vec<IncomingCall>,
    pub tool_call_id: Option<String>,
}

/// Terjemahkan messages[] client menjadi pesan upstream (text-only):
/// - system/user: teruskan apa adanya.
/// - assistant + tool_calls: jadi teks
///   `[AI memanggil tool: <nama>(<args JSON>)]` (konten asli, bila
///   ada, tetap dipertahankan di depannya).
/// - tool (hasil eksekusi di client): jadi pesan user
///   `[Hasil tool "<nama>": <content>]`; nama dicari dari
///   tool_call_id -> pesan assistant sebelumnya (bila tidak ketemu,
///   pakai id-nya / "tool").
pub fn translate_history(messages: &[IncomingMessage]) -> Vec<UpstreamMessage> {
    let mut name_by_id: HashMap<String, String> = HashMap::new();
    let mut out: Vec<UpstreamMessage> = Vec::with_capacity(messages.len());
    for m in messages {
        match m.role.as_str() {
            "assistant" => {
                let mut parts: Vec<String> = Vec::new();
                if let Some(c) = &m.content {
                    if !c.trim().is_empty() {
                        parts.push(c.clone());
                    }
                }
                for call in &m.tool_calls {
                    if let Some(id) = &call.id {
                        name_by_id.insert(id.clone(), call.name.clone());
                    }
                    parts.push(format!(
                        "[AI memanggil tool: {}({})]",
                        call.name, call.arguments_json
                    ));
                }
                out.push(UpstreamMessage {
                    role: "assistant".to_string(),
                    content: parts.join("\n"),
                });
            }
            "tool" => {
                let label = m
                    .tool_call_id
                    .as_ref()
                    .and_then(|id| name_by_id.get(id))
                    .cloned()
                    .or_else(|| m.tool_call_id.clone())
                    .unwrap_or_else(|| "tool".to_string());
                let content = m.content.clone().unwrap_or_default();
                out.push(UpstreamMessage {
                    role: "user".to_string(),
                    content: format!("[Hasil tool \"{label}\": {content}]"),
                });
            }
            _ => {
                // system / user (role lain sudah ditolak route).
                out.push(UpstreamMessage {
                    role: m.role.clone(),
                    content: m.content.clone().unwrap_or_default(),
                });
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn weather_tool() -> ToolDef {
        ToolDef {
            name: "get_weather".to_string(),
            description: Some("Ambil cuaca sebuah kota".to_string()),
            parameters: Some(json!({
                "type": "object",
                "properties": {"city": {"type": "string"}},
                "required": ["city"],
            })),
        }
    }

    fn calc_tool() -> ToolDef {
        ToolDef {
            name: "calc".to_string(),
            description: None,
            parameters: Some(json!({
                "type": "object",
                "properties": {"expr": {"type": "string"}},
            })),
        }
    }

    fn terminal_tool() -> ToolDef {
        ToolDef {
            name: "terminal".to_string(),
            description: Some("Jalankan perintah shell".to_string()),
            parameters: Some(json!({
                "type": "object",
                "properties": {"command": {"type": "string"}},
                "required": ["command"],
            })),
        }
    }

    fn read_tool() -> ToolDef {
        ToolDef {
            name: "read_file".to_string(),
            description: Some("Baca isi sebuah file".to_string()),
            parameters: Some(json!({
                "type": "object",
                "properties": {"path": {"type": "string"}},
                "required": ["path"],
            })),
        }
    }

    // --- render instruksi ---

    #[test]
    fn instruction_lists_tools_and_strict_format() {
        let s = render_tool_instruction(&[weather_tool(), calc_tool()], &ToolChoice::Auto);
        assert!(s.contains("get_weather"));
        assert!(s.contains("calc"));
        assert!(s.contains("\"tool_calls\""));
        assert!(s.contains("HANYA dengan JSON"));
        assert!(!s.contains("WAJIB"));
    }

    #[test]
    fn instruction_required_forces_a_call() {
        let s = render_tool_instruction(&[weather_tool()], &ToolChoice::Required);
        assert!(s.contains("WAJIB memanggil salah satu tool"));
    }

    #[test]
    fn instruction_specific_function_names_it() {
        let s = render_tool_instruction(
            &[weather_tool(), calc_tool()],
            &ToolChoice::Function("calc".to_string()),
        );
        assert!(s.contains("WAJIB memanggil tool \"calc\""));
    }

    #[test]
    fn instruction_forbids_guessing_local_answers() {
        let s = render_tool_instruction(&[weather_tool()], &ToolChoice::Auto);
        assert!(s.contains("TIDAK TAHU"));
        assert!(s.contains("Jangan menebak"));
        assert!(s.contains("HARUS memanggil tool"));
    }

    #[test]
    fn instruction_line_convention_for_terminal_and_read() {
        let s = render_tool_instruction(&[terminal_tool(), read_tool()], &ToolChoice::Auto);
        assert!(s.contains("PERINTAH:"));
        assert!(s.contains("BACA:"));
        assert!(s.contains("PERINTAH: ls -la"));
        assert!(s.contains("BACA: README.md"));
        assert!(!s.contains("\"tool_calls\""), "konvensi baris tanpa JSON");
        assert!(!s.contains("Parameters (JSON Schema)"));
    }

    #[test]
    fn instruction_line_required_forces_a_line() {
        let s = render_tool_instruction(&[terminal_tool()], &ToolChoice::Required);
        assert!(s.contains("WAJIB"));
        assert!(s.contains("PERINTAH:"));
    }

    #[test]
    fn instruction_line_function_names_its_line() {
        let s = render_tool_instruction(
            &[terminal_tool(), read_tool()],
            &ToolChoice::Function("read_file".to_string()),
        );
        assert!(s.contains("WAJIB"));
        assert!(s.contains("BACA:"));
    }

    // --- attach instruksi ke pesan user (bukan system) ---

    #[test]
    fn attach_prepends_to_last_user_message_not_system() {
        let tools = [weather_tool()];
        let mut msgs = vec![
            UpstreamMessage {
                role: "system".to_string(),
                content: "kamu asisten".to_string(),
            },
            UpstreamMessage {
                role: "user".to_string(),
                content: "cek repo lokal".to_string(),
            },
        ];
        attach_tool_instruction(&mut msgs, &tools, &ToolChoice::Auto);
        assert_eq!(msgs.len(), 2, "tidak boleh nambah pesan baru");
        assert!(
            !msgs
                .iter()
                .any(|m| m.role == "system" && m.content.contains("Instruksi tool")),
            "instruksi tidak boleh jadi pesan system"
        );
        assert!(msgs[1].content.starts_with("[Instruksi tool"));
        assert!(msgs[1].content.ends_with("cek repo lokal"));
        assert!(msgs[1].content.contains("get_weather"));
    }

    #[test]
    fn attach_falls_back_to_new_user_message_without_user_turn() {
        let tools = [weather_tool()];
        let mut msgs = vec![UpstreamMessage {
            role: "system".to_string(),
            content: "kamu asisten".to_string(),
        }];
        attach_tool_instruction(&mut msgs, &tools, &ToolChoice::Auto);
        assert_eq!(msgs.len(), 2);
        assert_eq!(msgs[1].role, "user");
        assert!(msgs[1].content.contains("[Instruksi tool"));
    }

    // --- parse tool_choice ---

    #[test]
    fn tool_choice_variants() {
        let tools = [weather_tool()];
        assert_eq!(
            parse_tool_choice(&json!("auto"), &tools).unwrap(),
            ToolChoice::Auto
        );
        assert_eq!(
            parse_tool_choice(&json!("none"), &tools).unwrap(),
            ToolChoice::None
        );
        assert_eq!(
            parse_tool_choice(&json!("required"), &tools).unwrap(),
            ToolChoice::Required
        );
        assert_eq!(
            parse_tool_choice(
                &json!({"type": "function", "function": {"name": "get_weather"}}),
                &tools
            )
            .unwrap(),
            ToolChoice::Function("get_weather".to_string())
        );
        assert!(parse_tool_choice(&json!("sometimes"), &tools).is_err());
        assert!(parse_tool_choice(
            &json!({"type": "function", "function": {"name": "nope"}}),
            &tools
        )
        .is_err());
        assert!(parse_tool_choice(&json!({"type": "other"}), &tools).is_err());
    }

    // --- validasi tools ---

    #[test]
    fn validate_tools_rejects_bad_defs() {
        assert!(validate_tools(&[weather_tool()]).is_ok());
        assert!(validate_tools(&vec![ToolDef {
            name: String::new(),
            description: None,
            parameters: None
        }])
        .is_err());
        assert!(validate_tools(&[weather_tool(), weather_tool()]).is_err());
        assert!(validate_tools(&vec![ToolDef {
            name: "x".to_string(),
            description: None,
            parameters: Some(json!([1, 2]))
        }])
        .is_err());
        let many: Vec<ToolDef> = (0..33)
            .map(|i| ToolDef {
                name: format!("t{i}"),
                description: None,
                parameters: None,
            })
            .collect();
        assert!(validate_tools(&many).is_err());
    }

    // --- parse balasan ---

    #[test]
    fn parse_whole_json_reply() {
        let text = r#"{"tool_calls":[{"name":"get_weather","arguments":{"city":"Bandung"}}]}"#;
        let out = parse_tool_calls(text, &[weather_tool()]).unwrap();
        assert_eq!(out.calls.len(), 1);
        assert_eq!(out.calls[0].name, "get_weather");
        assert_eq!(out.calls[0].arguments["city"], "Bandung");
        assert_eq!(out.leftover_text, "");
    }

    #[test]
    fn parse_fenced_json_block() {
        let text = "Baik, saya cek dulu:\n```json\n{\"tool_calls\":[{\"name\":\"calc\",\"arguments\":{\"expr\":\"2+2\"}}]}\n```";
        let out = parse_tool_calls(text, &[calc_tool()]).unwrap();
        assert_eq!(out.calls[0].name, "calc");
        assert_eq!(out.leftover_text, "Baik, saya cek dulu:");
    }

    #[test]
    fn parse_plain_text_is_none() {
        assert!(parse_tool_calls("Halo, ada yang bisa dibantu?", &[weather_tool()]).is_none());
        assert!(parse_tool_calls("", &[weather_tool()]).is_none());
    }

    #[test]
    fn parse_unknown_tool_is_plain_text() {
        let text = r#"{"tool_calls":[{"name":"delete_all","arguments":{}}]}"#;
        assert!(parse_tool_calls(text, &[weather_tool()]).is_none());
    }

    #[test]
    fn parse_missing_required_field_is_plain_text() {
        let text = r#"{"tool_calls":[{"name":"get_weather","arguments":{}}]}"#;
        assert!(parse_tool_calls(text, &[weather_tool()]).is_none());
    }

    #[test]
    fn parse_arguments_as_string() {
        let text = r#"{"tool_calls":[{"name":"get_weather","arguments":"{\"city\":\"Jakarta\"}"}]}"#;
        let out = parse_tool_calls(text, &[weather_tool()]).unwrap();
        assert_eq!(out.calls[0].arguments["city"], "Jakarta");
    }

    #[test]
    fn parse_broken_json_is_plain_text() {
        let text = r#"{"tool_calls":[{"name":"get_weather","arguments":{"city":}}]}"#;
        assert!(parse_tool_calls(text, &[weather_tool()]).is_none());
    }

    #[test]
    fn parse_empty_tool_calls_is_plain_text() {
        assert!(parse_tool_calls(r#"{"tool_calls":[]}"#, &[weather_tool()]).is_none());
    }

    #[test]
    fn parse_arguments_must_be_object() {
        let text = r#"{"tool_calls":[{"name":"calc","arguments":"2+2"}]}"#;
        assert!(parse_tool_calls(text, &[calc_tool()]).is_none());
    }

    #[test]
    fn parse_accepts_openai_nested_shape() {
        let text = r#"{"tool_calls":[{"id":"call_1","type":"function","function":{"name":"get_weather","arguments":"{\"city\":\"Jakarta\"}"}}]}"#;
        let out = parse_tool_calls(text, &[weather_tool()]).unwrap();
        assert_eq!(out.calls[0].name, "get_weather");
        assert_eq!(out.calls[0].arguments["city"], "Jakarta");
    }

    #[test]
    fn parse_accepts_nested_shape_with_object_arguments() {
        let text = r#"{"tool_calls":[{"function":{"name":"calc","arguments":{"expr":"2+2"}}}]}"#;
        let out = parse_tool_calls(text, &[calc_tool()]).unwrap();
        assert_eq!(out.calls[0].arguments["expr"], "2+2");
    }

    #[test]
    fn parse_unknown_tool_in_nested_shape_is_plain_text() {
        let text = r#"{"tool_calls":[{"function":{"name":"delete_all","arguments":{}}}]}"#;
        assert!(parse_tool_calls(text, &[weather_tool()]).is_none());
    }

    // --- parse baris PERINTAH: / BACA: ---

    #[test]
    fn parse_perintah_line_becomes_terminal_call() {
        let tools = [terminal_tool(), read_tool()];
        let out = parse_command_lines(
            "PERINTAH: ls -la /storage/emulated/0/termux",
            &tools,
        )
        .unwrap();
        assert_eq!(out.calls.len(), 1);
        assert_eq!(out.calls[0].name, "terminal");
        assert_eq!(
            out.calls[0].arguments["command"],
            "ls -la /storage/emulated/0/termux"
        );
        assert!(out.leftover_text.is_empty());
    }

    #[test]
    fn parse_baca_line_becomes_read_call() {
        let tools = [terminal_tool(), read_tool()];
        let out = parse_command_lines("BACA: README.md", &tools).unwrap();
        assert_eq!(out.calls[0].name, "read_file");
        assert_eq!(out.calls[0].arguments["path"], "README.md");
    }

    #[test]
    fn parse_command_line_amid_text_keeps_leftover() {
        let tools = [terminal_tool()];
        let out = parse_command_lines("Oke, aku cek dulu ya.\nPERINTAH: ls -la", &tools).unwrap();
        assert_eq!(out.calls[0].arguments["command"], "ls -la");
        assert_eq!(out.leftover_text, "Oke, aku cek dulu ya.");
    }

    #[test]
    fn parse_command_line_without_matching_tool_is_plain_text() {
        // PERINTAH: tanpa tool terminal yang dideklarasikan -> teks biasa.
        assert!(parse_command_lines("PERINTAH: ls -la", &[read_tool()]).is_none());
        assert!(parse_command_lines("BACA: README.md", &[terminal_tool()]).is_none());
        // Nilai kosong -> teks biasa.
        assert!(parse_command_lines("PERINTAH:   ", &[terminal_tool()]).is_none());
        // Tanpa baris -> None.
        assert!(parse_command_lines("halo, apa kabar?", &[terminal_tool()]).is_none());
    }

    // --- pemetaan respons ---

    #[test]
    fn tool_completion_shape() {
        let calls = vec![ParsedToolCall {
            name: "get_weather".to_string(),
            arguments: json!({"city": "Bandung"}),
            arguments_json: "{\"city\":\"Bandung\"}".to_string(),
        }];
        let usage = json!({"prompt_tokens": 10, "completion_tokens": 5, "total_tokens": 15});
        let v = build_tool_completion("chatcmpl-x", 1_700_000_000, "muse-spark", &calls, None, usage);
        assert_eq!(v["object"], "chat.completion");
        assert_eq!(v["choices"][0]["finish_reason"], "tool_calls");
        assert!(v["choices"][0]["message"]["content"].is_null());
        let tc = &v["choices"][0]["message"]["tool_calls"][0];
        assert!(tc["id"].as_str().unwrap().starts_with("call_"));
        assert_eq!(tc["type"], "function");
        assert_eq!(tc["function"]["name"], "get_weather");
        assert_eq!(tc["function"]["arguments"], "{\"city\":\"Bandung\"}");
        assert_eq!(v["usage"]["total_tokens"], 15);
    }

    #[test]
    fn tool_completion_keeps_leftover_as_content() {
        let calls = vec![ParsedToolCall {
            name: "calc".to_string(),
            arguments: json!({"expr": "2+2"}),
            arguments_json: "{\"expr\":\"2+2\"}".to_string(),
        }];
        let v = build_tool_completion(
            "chatcmpl-x",
            1_700_000_000,
            "muse-spark",
            &calls,
            Some("Saya hitung dulu.".to_string()),
            json!({}),
        );
        assert_eq!(v["choices"][0]["message"]["content"], "Saya hitung dulu.");
    }

    #[test]
    fn tool_chunks_shape() {
        let calls = vec![ParsedToolCall {
            name: "calc".to_string(),
            arguments: json!({"expr": "2+2"}),
            arguments_json: "{\"expr\":\"2+2\"}".to_string(),
        }];
        let [d, f] = build_tool_chunks("chatcmpl-x", 1_700_000_000, "muse-spark", &calls, None);
        assert_eq!(d["object"], "chat.completion.chunk");
        assert_eq!(d["choices"][0]["delta"]["tool_calls"][0]["function"]["name"], "calc");
        assert!(d["choices"][0]["finish_reason"].is_null());
        assert_eq!(f["choices"][0]["finish_reason"], "tool_calls");
        assert_eq!(f["choices"][0]["delta"], json!({}));
    }

    // --- terjemahan history ---

    #[test]
    fn translate_tool_result_uses_declared_name() {
        let msgs = vec![
            IncomingMessage {
                role: "user".to_string(),
                content: Some("Cuaca di Bandung?".to_string()),
                ..Default::default()
            },
            IncomingMessage {
                role: "assistant".to_string(),
                content: None,
                tool_calls: vec![IncomingCall {
                    id: Some("call_abc".to_string()),
                    name: "get_weather".to_string(),
                    arguments_json: "{\"city\":\"Bandung\"}".to_string(),
                }],
                ..Default::default()
            },
            IncomingMessage {
                role: "tool".to_string(),
                content: Some("Berawan, 24°C".to_string()),
                tool_calls: vec![],
                tool_call_id: Some("call_abc".to_string()),
            },
        ];
        let out = translate_history(&msgs);
        assert_eq!(out.len(), 3);
        assert_eq!(out[0].content, "Cuaca di Bandung?");
        assert_eq!(
            out[1].content,
            "[AI memanggil tool: get_weather({\"city\":\"Bandung\"})]"
        );
        assert_eq!(out[2].role, "user");
        assert_eq!(out[2].content, "[Hasil tool \"get_weather\": Berawan, 24°C]");
    }

    #[test]
    fn translate_unknown_tool_id_falls_back() {
        let msgs = vec![IncomingMessage {
            role: "tool".to_string(),
            content: Some("ok".to_string()),
            tool_calls: vec![],
            tool_call_id: Some("call_takdikenal".to_string()),
        }];
        let out = translate_history(&msgs);
        assert_eq!(out[0].content, "[Hasil tool \"call_takdikenal\": ok]");
    }

    #[test]
    fn translate_assistant_keeps_text_and_calls() {
        let msgs = vec![IncomingMessage {
            role: "assistant".to_string(),
            content: Some("Saya cek dulu.".to_string()),
            tool_calls: vec![IncomingCall {
                id: None,
                name: "calc".to_string(),
                arguments_json: "{\"expr\":\"1+1\"}".to_string(),
            }],
            ..Default::default()
        }];
        let out = translate_history(&msgs);
        assert_eq!(
            out[0].content,
            "Saya cek dulu.\n[AI memanggil tool: calc({\"expr\":\"1+1\"})]"
        );
    }

    #[test]
    fn translate_system_user_passthrough() {
        let msgs = vec![
            IncomingMessage {
                role: "system".to_string(),
                content: Some("Kamu asisten.".to_string()),
                ..Default::default()
            },
            IncomingMessage {
                role: "user".to_string(),
                content: Some("halo".to_string()),
                ..Default::default()
            },
        ];
        let out = translate_history(&msgs);
        assert_eq!(out[0].role, "system");
        assert_eq!(out[1].role, "user");
    }
}
