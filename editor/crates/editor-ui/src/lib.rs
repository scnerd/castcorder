//! The editor's window: a page, and what answers its requests.
//!
//! The page asks for everything by path, as from a web server. The app answers in the window
//! itself, with nothing listening on the network; the tests answer over HTTP, so a browser can
//! drive the same page.

mod studio;

pub use studio::Studio;

use serde::de::DeserializeOwned;
use serde_json::Value;

/// An answer to one request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answer {
    /// As in HTTP.
    pub status: u16,
    /// The content type.
    pub kind: &'static str,
    /// The content.
    pub body: Vec<u8>,
}

impl Answer {
    /// A value, as JSON.
    pub fn json(value: &Value) -> Self {
        Self {
            status: 200,
            kind: "application/json",
            body: value.to_string().into_bytes(),
        }
    }

    /// Why it can't be done, for the person to read.
    pub fn refused(status: u16, why: &str) -> Self {
        Self {
            status,
            ..Self::json(&serde_json::json!({ "error": why }))
        }
    }
}

/// What a request did not say, or said wrongly.
fn read<T: DeserializeOwned>(input: Value) -> editor_project::Result<T> {
    Ok(serde_json::from_value(input)?)
}

/// The page's own files, by path.
fn page(path: &str) -> Option<(&'static str, &'static [u8])> {
    Some(match path {
        "/" | "/index.html" => (
            "text/html; charset=utf-8",
            include_bytes!("../page/index.html"),
        ),
        "/app.css" => ("text/css; charset=utf-8", include_bytes!("../page/app.css")),
        "/app.js" => (
            "text/javascript; charset=utf-8",
            include_bytes!("../page/app.js"),
        ),
        "/editor.js" => (
            "text/javascript; charset=utf-8",
            include_bytes!("../page/editor.js"),
        ),
        "/pass.js" => (
            "text/javascript; charset=utf-8",
            include_bytes!("../page/pass.js"),
        ),
        "/words.js" => (
            "text/javascript; charset=utf-8",
            include_bytes!("../page/words.js"),
        ),
        "/tips.js" => (
            "text/javascript; charset=utf-8",
            include_bytes!("../page/tips.js"),
        ),
        "/lines.js" => (
            "text/javascript; charset=utf-8",
            include_bytes!("../page/lines.js"),
        ),
        "/listen.js" => (
            "text/javascript; charset=utf-8",
            include_bytes!("../page/listen.js"),
        ),
        "/strip.js" => (
            "text/javascript; charset=utf-8",
            include_bytes!("../page/strip.js"),
        ),
        "/removal.js" => (
            "text/javascript; charset=utf-8",
            include_bytes!("../page/removal.js"),
        ),
        "/scores.js" => (
            "text/javascript; charset=utf-8",
            include_bytes!("../page/scores.js"),
        ),
        "/write.js" => (
            "text/javascript; charset=utf-8",
            include_bytes!("../page/write.js"),
        ),
        "/parts.js" => (
            "text/javascript; charset=utf-8",
            include_bytes!("../page/parts.js"),
        ),
        "/tune.js" => (
            "text/javascript; charset=utf-8",
            include_bytes!("../page/tune.js"),
        ),
        "/draw.js" => (
            "text/javascript; charset=utf-8",
            include_bytes!("../page/draw.js"),
        ),
        _ => return None,
    })
}

/// Undoes percent-encoding. The page's own requests are always well-formed.
fn decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = |at: usize| (*bytes.get(at)? as char).to_digit(16);
        match (bytes[i], hex(i + 1), hex(i + 2)) {
            (b'%', Some(high), Some(low)) => {
                out.push((high * 16 + low) as u8);
                i += 3;
            }
            (byte, _, _) => {
                out.push(byte);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// What a request says, from its query.
pub fn input(query: &str) -> serde_json::Result<Value> {
    let input = decode(query);
    serde_json::from_str(if input.is_empty() { "null" } else { &input })
}

impl Studio {
    /// Answers a request for `path`. What a call needs to know is JSON in its query, because not
    /// every system's web view passes on a body.
    pub fn answer(&self, path: &str, query: &str) -> Answer {
        if let Some((kind, body)) = page(path) {
            return Answer {
                status: 200,
                kind,
                body: body.to_vec(),
            };
        }
        let Some(call) = path.strip_prefix("/api/") else {
            return Answer::refused(404, "there is nothing here");
        };
        let input = match input(query) {
            Ok(input) => input,
            Err(error) => return Answer::refused(400, &error.to_string()),
        };
        let bytes = match call {
            "audio" => Some(
                self.audio(input.clone())
                    .map(|all| all.iter().flat_map(|s| s.to_le_bytes()).collect()),
            ),
            "spectrum" => Some(self.spectrum(input.clone())),
            _ => None,
        };
        if let Some(bytes) = bytes {
            return match bytes {
                Ok(body) => Answer {
                    status: 200,
                    kind: "application/octet-stream",
                    body,
                },
                Err(error) => Answer::refused(400, &error.to_string()),
            };
        }
        match self.call(call, input) {
            // The window answers some calls itself, such as choosing a file. Here is no window.
            Err(error) if error.0.starts_with("there is no call") => Answer::refused(404, &error.0),
            Ok(value) => Answer::json(&value),
            Err(error) => Answer::refused(400, &error.to_string()),
        }
    }
}
