//! Hand-rolled multipart/form-data splitter for wrangler's upload. Small and
//! dependency-free; wrangler sends a `metadata` part plus one file part per
//! module (p0/P0H-DEPLOY.md).
pub struct Part {
    pub name: Option<String>,
    pub filename: Option<String>,
    pub content_type: Option<String>,
    pub data: Vec<u8>,
}

pub fn parse(body: &[u8], boundary: &str) -> Vec<Part> {
    let delim = format!("--{boundary}");
    let text = String::from_utf8_lossy(body);
    let mut out = Vec::new();
    for chunk in text.split(&delim) {
        let chunk = chunk.trim_start_matches("\r\n");
        if chunk.is_empty() || chunk.starts_with("--") {
            continue;
        }
        let Some(i) = chunk.find("\r\n\r\n") else { continue };
        let head = &chunk[..i];
        let data = chunk[i + 4..].strip_suffix("\r\n").unwrap_or(&chunk[i + 4..]);
        let mut p = Part { name: None, filename: None, content_type: None, data: data.as_bytes().to_vec() };
        for line in head.lines() {
            let low = line.to_lowercase();
            if low.starts_with("content-disposition") {
                p.name = param(line, "name");
                p.filename = param(line, "filename");
            } else if low.starts_with("content-type") {
                p.content_type = line
                    .split_once(':')
                    .map(|(_, value)| value.trim().to_string());
            }
        }
        out.push(p);
    }
    out
}

fn param(header: &str, key: &str) -> Option<String> {
    header.split(';').find_map(|p| {
        p.trim()
            .strip_prefix(&format!("{key}="))
            .map(|v| v.trim_matches('"').to_string())
    })
}
