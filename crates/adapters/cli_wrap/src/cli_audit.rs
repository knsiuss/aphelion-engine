use aphelion_telemetry::audit::AuditLedger;
use aphelion_telemetry::ledger::SessionCostSummary;
use std::fs::File;
use std::process::ExitCode;

pub fn run_audit_export(db_path: &str, out_path: &str) -> ExitCode {
    let Ok(ledger) = AuditLedger::open(db_path) else {
        return ExitCode::from(1);
    };
    let Ok(mut file) = File::create(out_path) else {
        return ExitCode::from(1);
    };
    match ledger.export_jsonl(&mut file) {
        Ok(n) => {
            println!("[aphelion] exported {n} trajectories to {out_path}");
            ExitCode::SUCCESS
        }
        Err(_) => ExitCode::from(1),
    }
}

pub fn print_summary(summary: &SessionCostSummary) {
    if summary.turns == 0 {
        return;
    }
    eprintln!(
        "\n[aphelion] session complete | turns={} | raw_tok={} -> opt_tok={} ({:.1}% saved) | cache_read={} | C_eff=${:.4}",
        summary.turns,
        summary.total_raw_tokens,
        summary.total_opt_tokens,
        summary.token_savings_pct(),
        summary.total_cache_read_tokens,
        summary.optimized_cost_usd,
    );
}

pub fn print_usage() {
    use crate::config::{DEFAULT_GATEWAY_PORT, DEFAULT_MAX_BODY_MB, DEFAULT_RPM_LIMIT};
    eprintln!("Usage:");
    eprintln!("  aphelion [--audit] [--port <u16>] [--upstream <url>] <command> [args...]");
    eprintln!("  aphelion serve [--public] [--admin-token <secret>] [--bind <addr>] [--port {DEFAULT_GATEWAY_PORT}] [--rpm {DEFAULT_RPM_LIMIT}] [--max-body-mb {DEFAULT_MAX_BODY_MB}] [--audit]");
    eprintln!("  aphelion ui [--port {DEFAULT_GATEWAY_PORT}]");
    eprintln!("  aphelion top [--interval <secs>] [--db <path>]");
    eprintln!("  aphelion doctor");
    eprintln!("  aphelion --audit-summary [--provider <name>] [--model <sub >] [--last <1h|24h|7d>]");
    eprintln!("  aphelion --audit-export <output.jsonl>");
    eprintln!("  aphelion --version | --help");
}
