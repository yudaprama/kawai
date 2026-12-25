//! CI gate for the on-device LiteRT embedder — catalog-seed's Linux proof.
//! The model must load, embed, and produce stable, sane vectors through BOTH
//! call shapes the pipeline uses: the catalog seeder embeds rows through one
//! shared provider, plan-time queries embed through fresh ones. If the shapes
//! ever disagree, seeded rows stop matching device queries and retrieval
//! silently degrades — so the probe exits non-zero on it. Role asymmetry and
//! the tenant-less path stay diagnostic prints.
//!
//! Usage: cargo run --example embedder_determinism_probe --features litert

#[path = "common/mod.rs"]
mod common;

fn main() {
    common::run_async("embedder_determinism", run());
}

#[cfg(feature = "litert")]
async fn run() -> Result<(), String> {
    let goal = "buatkan deck presentasi penjualan dari data analytics";

    // A: fresh provider per call (the shape every plan-time query embeds
    // through). B: one shared provider, repeated embeds (the shape the
    // catalog seeder embeds rows through).
    let mut fresh = Vec::new();
    for i in 0..5 {
        let model = kawai_embedding::build_litert_embedder();
        let v = model
            .embed_strings(kawai_embedding::EmbedRole::Query, vec![goal.to_string()])
            .await
            .map_err(|e| format!("fresh {i}: {e}"))?
            .into_iter()
            .next()
            .ok_or("empty")?;
        fresh.push(snap("fresh", i, &v));
    }

    let model = kawai_embedding::build_litert_embedder();
    let mut shared = Vec::new();
    for i in 0..5 {
        let v = model
            .embed_strings(kawai_embedding::EmbedRole::Query, vec![goal.to_string()])
            .await
            .map_err(|e| format!("shared {i}: {e}"))?
            .into_iter()
            .next()
            .ok_or("empty")?;
        shared.push(snap("shared", i, &v));
    }

    // C/D are diagnostic-only: role asymmetry and the tenant-less path.
    let v = model
        .embed_strings(kawai_embedding::EmbedRole::Document, vec![goal.to_string()])
        .await
        .map_err(|e| format!("doc: {e}"))?
        .into_iter()
        .next()
        .ok_or("empty")?;
    snap("doc-role", 0, &v);
    let v = model
        .embed_for_tenant(None, kawai_embedding::EmbedRole::Query, vec![goal.to_string()])
        .await
        .map_err(|e| format!("raw: {e}"))?
        .into_iter()
        .next()
        .ok_or("empty")?;
    snap("embed_for_tenant(None)", 0, &v);

    // ── The gate: sane vectors, and provider-stability between the seeder's
    // shared-provider shape and the query path's fresh-provider shape. ──
    let dim = kawai_embedding::LITERT_EMBED_DIM;
    for (label, set) in [("fresh", &fresh), ("shared", &shared)] {
        for (i, (_, norm, len)) in set.iter().enumerate() {
            if *len != dim {
                return Err(format!("{label} {i}: reported dim {len}, expected {dim}"));
            }
            if !norm.is_finite() || *norm <= 0.0 {
                return Err(format!("{label} {i}: degenerate vector (norm {norm})"));
            }
        }
    }
    let base = fresh[0].0.clone();
    for (i, (d, _, _)) in fresh.iter().enumerate().skip(1) {
        if *d != base {
            return Err(format!(
                "fresh {i}: digest {d} disagrees with fresh 0 ({base}) — embeddings are not provider-stable"
            ));
        }
    }
    for (i, (d, _, _)) in shared.iter().enumerate() {
        if *d != base {
            return Err(format!(
                "shared {i}: digest {d} disagrees with the fresh-provider vector ({base}) — seeded rows would not match plan-time queries"
            ));
        }
    }
    println!(
        "[embedder] OK: {} fresh + {} shared embeds agree (digest {base})",
        fresh.len(),
        shared.len()
    );
    Ok(())
}

#[cfg(not(feature = "litert"))]
async fn run() -> Result<(), String> {
    Err("rebuild with --features litert".into())
}

/// Print one embed's vitals and return (digest, norm, dim).
#[cfg(feature = "litert")]
fn snap(label: &str, i: usize, v: &[f64]) -> (String, f64, usize) {
    let norm: f64 = v.iter().map(|x| x * x).sum::<f64>().sqrt();
    let d = digest(v);
    println!("[embedder] {label} {i}: digest={d} norm={norm:.6} dim={}", v.len());
    (d, norm, v.len())
}

fn digest(v: &[f64]) -> String {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    for x in v {
        h.update(x.to_bits().to_le_bytes());
    }
    hex::encode(&h.finalize()[..8])
}
