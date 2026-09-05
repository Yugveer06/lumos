//! Diagnostic stats for built-in indexer plugins (host-internal, not in `api`).

#[derive(Debug, Clone)]
pub struct DiagnosticStat {
    pub label: String,
    pub value: String,
}

pub trait DiagnosticProvider {
    fn stats(&self) -> Vec<DiagnosticStat>;
}
