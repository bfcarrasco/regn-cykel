//! Frontend-filer (Trunk-build) indlejret i binæren og forkomprimeret med brotli + gzip ved opstart.
use axum::body::Bytes;
use axum::http::HeaderValue;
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
    pub body: Bytes,
    pub br: Option<Bytes>,
    pub gz: Option<Bytes>,
    pub etag: HeaderValue,
    pub mime: &'static str,
    /// Filnavnet indeholder en hash af indholdet og kan caches for evigt.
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

fn compressible(mime: &str) -> bool {
    matches!(mime.split(';').next().unwrap_or(""), "text/html" | "text/javascript" | "text/css" | "application/wasm" | "application/json" | "application/manifest+json" | "image/svg+xml")
}

/// Har filnavnet en hash af indholdet (Trunk: `navn-<16 hex>.js`, `…_bg.wasm`, `.css`)? Kun de filer må
/// caches for evigt. Alt andet — også `snippets/…/bridge.js` og `vendor/`, hvis stier ikke ændrer sig med
/// indholdet — genvalideres med ETag, så en ny version aldrig møder en forældet fil i browserens cache.
fn content_hashed(path: &str) -> bool {
    if path.contains('/') {
        return false;
    }
    let stem = path.rsplit_once('.').map_or(path, |(stem, _)| stem);
    let stem = stem.strip_suffix("_bg").unwrap_or(stem);
    stem.rsplit_once('-').is_some_and(|(_, hash)| hash.len() == 16 && hash.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// (brotli, gzip) i højeste kvalitet — det sker kun én gang, ved opstart.
fn compress(body: &[u8]) -> (Bytes, Bytes) {
    let mut br = Vec::new();
    let params = brotli::enc::BrotliEncoderParams { quality: 11, lgwin: 22, ..Default::default() };
    brotli::BrotliCompress(&mut &body[..], &mut br, &params).expect("brotli til Vec kan ikke fejle");
    let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
    gz.write_all(body).expect("gzip til Vec kan ikke fejle");
    (br.into(), gz.finish().expect("gzip til Vec kan ikke fejle").into())
}

pub struct Assets {
    pub files: HashMap<String, Asset>,
}

fn asset(path: &str, body: Vec<u8>) -> Asset {
    let mime = mime(path);
    let (br, gz) = if compressible(mime) && body.len() > 512 { Some(compress(&body)).unzip() } else { (None, None) };
    let etag = format!("\"{}\"", base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(&Sha256::digest(&body)[..12]));
    Asset { body: body.into(), br, gz, etag: HeaderValue::from_str(&etag).expect("etag er ascii"), mime, immutable: content_hashed(path) }
}

pub fn load() -> Assets {
    let t = std::time::Instant::now();
    let mut files = HashMap::new();
    for path in Dist::iter() {
        let Some(f) = Dist::get(&path) else { continue };
        let mut body = f.data.into_owned();
        if path == "index.html" {
            // Inline-scripts flyttes ud i egne filer, så CSP kan nøjes med script-src 'self'.
            let (html, scripts) = externalize_scripts(&String::from_utf8_lossy(&body));
            body = html.into_bytes();
            for (name, js) in scripts {
                files.insert(format!("/{name}"), asset(&name, js.into_bytes()));
            }
        }
        files.insert(format!("/{path}"), asset(&path, body));
    }
    let (raw, sent) = files.values().fold((0, 0), |(raw, sent), a| (raw + a.body.len(), sent + a.br.as_ref().map_or(a.body.len(), |b| b.len())));
    eprintln!("[assets] {} filer, {} KB -> {} KB brotli, {:.0} ms", files.len(), raw / 1024, sent / 1024, t.elapsed().as_secs_f64() * 1000.0);
    Assets { files }
}

/// Flyt inline <script>-blokke (Trunks WASM-loader) ud i filer navngivet efter deres indhold.
/// Returnerer den nye HTML og (filnavn, indhold) for hvert script.
fn externalize_scripts(html: &str) -> (String, Vec<(String, String)>) {
    let mut out = String::with_capacity(html.len());
    let mut scripts = Vec::new();
    let mut rest = html;
    while let Some(i) = rest.find("<script") {
        let after = &rest[i..];
        let (Some(gt), Some(end)) = (after.find('>'), after.find("</script>")) else { break };
        out.push_str(&rest[..i]);
        let (tag, body) = (&after[..gt], &after[gt + 1..end.max(gt + 1)]);
        if tag.contains("src=") || body.trim().is_empty() {
            out.push_str(&after[..end]);
        } else {
            let name = format!("boot-{}.js", Sha256::digest(body.as_bytes())[..8].iter().map(|b| format!("{b:02x}")).collect::<String>());
            out.push_str(&format!("{tag} src=\"/{name}\">"));
            scripts.push((name, body.to_string()));
        }
        rest = &after[end..];
    }
    out.push_str(rest);
    (out, scripts)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inline_scripts_are_moved_to_files() {
        let html = r#"<head><script src=/a.js></script><script type=module>let a = 1;</script><title>x</title></head>"#;
        let (out, scripts) = externalize_scripts(html);
        let [(name, js)] = &scripts[..] else { panic!("forventede ét script: {scripts:?}") };
        assert_eq!(js, "let a = 1;");
        assert!(content_hashed(name), "{name} skal kunne caches for evigt");
        assert_eq!(out, format!(r#"<head><script src=/a.js></script><script type=module src="/{name}"></script><title>x</title></head>"#));
        // intet inline-script tilbage, og sider uden scripts er uændrede
        assert!(externalize_scripts(&out).1.is_empty());
        assert_eq!(externalize_scripts("<p>ingen scripts</p>"), ("<p>ingen scripts</p>".to_string(), vec![]));
        assert_eq!(externalize_scripts("<script>ufuldstændig").0, "<script>ufuldstændig");
    }

    #[test]
    fn only_content_hashed_files_are_immutable() {
        assert!(content_hashed("regn-web-2b1019e3216bac47.js"));
        assert!(content_hashed("regn-web-f4e28492bafcc59e_bg.wasm"));
        assert!(content_hashed("style-2ff28a5f2b42c89e.css"));
        // stien skifter ikke når indholdet gør: må ikke caches for evigt
        assert!(!content_hashed("snippets/regn-web-b89f7db6858979ec/bridge.js"));
        assert!(!content_hashed("vendor/leaflet/leaflet.js"));
        assert!(!content_hashed("index.html") && !content_hashed("manifest.webmanifest") && !content_hashed("icons/icon-192.png"));
    }

    #[test]
    fn mime_and_compression() {
        assert_eq!(mime("regn-web-abc_bg.wasm"), "application/wasm");
        assert!(compressible(mime("index.html")) && !compressible(mime("icons/icon-192.png")));
        let (br, gz) = compress(&[b'a'; 4096]);
        assert!(br.len() < 100 && gz.len() < 100);
    }
}
