//! Frontend-filer (Trunk-build) indlejret i binæren og forkomprimeret med brotli + gzip ved opstart.
use base64::Engine;
use rust_embed::Embed;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::io::Write;

#[derive(Embed)]
#[folder = "../web/dist"]
#[allow_missing = true]
struct Dist;

pub struct Asset {
    pub body: Vec<u8>,
    pub br: Option<Vec<u8>>,
    pub gz: Option<Vec<u8>>,
    pub etag: String,
    pub mime: &'static str,
    pub immutable: bool,
}

fn mime(path: &str) -> &'static str {
    match path.rsplit('.').next().unwrap_or("") {
        "html" => "text/html; charset=utf-8",
        "js" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "wasm" => "application/wasm",
        "json" => "application/json",
        "webmanifest" => "application/manifest+json",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        _ => "application/octet-stream",
    }
}

pub struct Assets {
    pub files: HashMap<String, Asset>,
    /// CSP-hashes for inline <script> i index.html (Trunk's WASM-loader)
    pub script_hashes: Vec<String>,
}

pub fn load() -> Assets {
    let t = std::time::Instant::now();
    let mut files = HashMap::new();
    let mut script_hashes = Vec::new();
    let mut raw_total = 0;
    let mut br_total = 0;
    for path in Dist::iter() {
        let Some(f) = Dist::get(&path) else { continue };
        let body = f.data.into_owned();
        let m = mime(&path);
        if path == "index.html" {
            script_hashes = inline_script_hashes(&String::from_utf8_lossy(&body));
        }
        let compressible = matches!(m.split(';').next().unwrap(), "text/html" | "text/javascript" | "text/css" | "application/wasm" | "application/json" | "application/manifest+json" | "image/svg+xml");
        let (br, gz) = if compressible && body.len() > 512 {
            let mut br = Vec::new();
            let params = brotli::enc::BrotliEncoderParams { quality: 11, lgwin: 22, ..Default::default() };
            brotli::BrotliCompress(&mut &body[..], &mut br, &params).expect("brotli");
            let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
            gz.write_all(&body).unwrap();
            (Some(br), Some(gz.finish().unwrap()))
        } else {
            (None, None)
        };
        raw_total += body.len();
        br_total += br.as_ref().map_or(body.len(), |b| b.len());
        let hash = Sha256::digest(&body);
        let etag = format!("\"{}\"", base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(&hash[..12]));
        // Trunk sætter hash i filnavne på js/wasm/css -> kan caches for evigt
        let immutable = path.starts_with("vendor/") || path.starts_with("icons/") || (path.contains('-') && (path.ends_with(".wasm") || path.ends_with(".js") || path.ends_with(".css")));
        files.insert(format!("/{path}"), Asset { body, br, gz, etag, mime: m, immutable });
    }
    eprintln!("[assets] {} filer, {} KB -> {} KB brotli, {:.0} ms", files.len(), raw_total / 1024, br_total / 1024, t.elapsed().as_secs_f64() * 1000.0);
    Assets { files, script_hashes }
}

fn inline_script_hashes(html: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = html;
    while let Some(i) = rest.find("<script") {
        let after = &rest[i..];
        let Some(gt) = after.find('>') else { break };
        let tag = &after[..gt];
        let body_start = gt + 1;
        let Some(end) = after[body_start..].find("</script>") else { break };
        if !tag.contains("src=") {
            let body = &after[body_start..body_start + end];
            out.push(format!("'sha256-{}'", base64::engine::general_purpose::STANDARD.encode(Sha256::digest(body.as_bytes()))));
        }
        rest = &after[body_start + end..];
    }
    out
}
