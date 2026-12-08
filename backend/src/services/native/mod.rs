// Client native ke muse.ai (Modul 10).
// Fase 1: probe sesi HTTP + health check observe-only.
// Fase 2: client browser (CDP/Chromium) + alokasi + fallback +
// probe sisa token.

pub mod browser;
pub mod client;
pub mod health;
pub mod pool;
pub mod prompt;
pub mod session;
pub mod token_probe;

#[cfg(test)]
mod e2e_test;
