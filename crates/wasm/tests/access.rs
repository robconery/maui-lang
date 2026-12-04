//! Runs host.js's Cloudflare Access check for real, in headless Chrome, against tokens signed
//! with a key made for the test. The page posts its results back to the test's server.
//! Skipped, with a note, when no Chrome is installed.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::Command;

const HOST_JS: &str = include_str!("../src/host.js");

const PAGE: &str = r#"<!doctype html><html><body><pre id="out">running</pre>
<script type="module">
const out = document.getElementById("out");
const realFetch = globalThis.fetch.bind(globalThis);
try {
  const { createHost } = await import("/host.js");
  const alg = { name: "RSASSA-PKCS1-v1_5", modulusLength: 2048, publicExponent: new Uint8Array([1, 0, 1]), hash: "SHA-256" };
  const mine = await crypto.subtle.generateKey(alg, true, ["sign", "verify"]);
  const other = await crypto.subtle.generateKey(alg, true, ["sign", "verify"]);
  const jwk = { ...(await crypto.subtle.exportKey("jwk", mine.publicKey)), kid: "k1" };
  let certFetches = 0;
  globalThis.fetch = async (u) => {
    if (String(u) === "https://team.example.com/cdn-cgi/access/certs") {
      certFetches += 1;
      return new Response(JSON.stringify({ keys: [jwk] }));
    }
    throw new Error("unexpected fetch " + u);
  };
  const enc = new TextEncoder();
  const b64u = (b) => btoa(String.fromCharCode(...new Uint8Array(b))).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
  const part = (o) => b64u(enc.encode(JSON.stringify(o)));
  const now = Math.floor(Date.now() / 1000);
  async function token(claims, kid = "k1", key = mine.privateKey) {
    const h = part({ alg: "RS256", kid });
    const p = part(claims);
    return `${h}.${p}.${b64u(await crypto.subtle.sign("RSASSA-PKCS1-v1_5", key, enc.encode(`${h}.${p}`)))}`;
  }
  const good = { aud: ["aud-1"], exp: now + 600 };
  const host = createHost(null, {}, { "/index.html": ["text/html", "hi"] });
  const env = { POLICY_AUD: "aud-1", TEAM_DOMAIN: "https://team.example.com/" };
  const ask = async (t, e = env) => {
    const headers = t ? { "cf-access-jwt-assertion": t } : {};
    const r = await host.fetch(new Request("http://app.test/", { headers }), e);
    return r.status === 500 ? `500 ${(await r.json()).error}` : String(r.status);
  };
  const good_token = await token(good);
  const [h, , s] = good_token.split(".");
  const results = {
    off: await ask(null, {}),
    half: await ask(null, { POLICY_AUD: "aud-1" }),
    none: await ask(null),
    good: await ask(good_token),
    good_again: await ask(good_token),
    wrong_audience: await ask(await token({ ...good, aud: "aud-2" })),
    expired: await ask(await token({ ...good, exp: now - 5 })),
    tampered: await ask(`${h}.${part({ ...good, aud: ["aud-1", "x"] })}.${s}`),
    other_key: await ask(await token(good, "k1", other.privateKey)),
    garbage: await ask("not.a.token"),
  };
  results.fetches_before_unknown = certFetches;
  results.unknown_kid = await ask(await token(good, "k9"));
  results.fetches_after_unknown = certFetches;
  results.unknown_kid_again = await ask(await token(good, "k8"));
  results.fetches_after_second_unknown = certFetches;
  out.textContent = JSON.stringify(results);
} catch (e) {
  out.textContent = "failed: " + e;
}
await realFetch("/result", { method: "POST", body: out.textContent });
</script></body></html>"#;

fn find_browser() -> Option<PathBuf> {
    let names = [
        "google-chrome",
        "google-chrome-stable",
        "chromium",
        "chromium-browser",
        "microsoft-edge",
        "chrome",
    ];
    let path = std::env::var_os("PATH").unwrap_or_default();
    for dir in std::env::split_paths(&path) {
        for n in names {
            if dir.join(n).is_file() {
                return Some(dir.join(n));
            }
        }
    }
    [
        "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
        "/Applications/Chromium.app/Contents/MacOS/Chromium",
        "/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
    ]
    .iter()
    .map(PathBuf::from)
    .find(|p| p.is_file())
}

#[test]
fn access_tokens_are_checked_for_real() {
    let Some(browser) = find_browser() else {
        eprintln!("skipped: no Chrome, Chromium or Edge to run host.js in");
        return;
    };
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let addr = listener.local_addr().unwrap();
    let (tx, rx) = std::sync::mpsc::channel::<String>();
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let mut line = String::new();
            let mut r = BufReader::new(&stream);
            let _ = r.read_line(&mut line);
            let mut length = 0;
            loop {
                let mut h = String::new();
                if r.read_line(&mut h).map(|n| n == 0).unwrap_or(true) || h == "\r\n" {
                    break;
                }
                if let Some(v) = h.to_ascii_lowercase().strip_prefix("content-length:") {
                    length = v.trim().parse().unwrap_or(0);
                }
            }
            if line.starts_with("POST /result") {
                let mut body = vec![0; length];
                let _ = r.read_exact(&mut body);
                let _ = tx.send(String::from_utf8_lossy(&body).to_string());
                let _ = write!(stream, "HTTP/1.1 204 No Content\r\nconnection: close\r\n\r\n");
                continue;
            }
            let (ctype, body) = if line.contains("/host.js") {
                ("text/javascript", HOST_JS)
            } else {
                ("text/html", PAGE)
            };
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\ncontent-type: {ctype}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    let profile = std::env::temp_dir().join(format!("maui-access-test-{}", std::process::id()));
    let mut chrome = Command::new(browser)
        .args(["--headless", "--disable-gpu", "--no-first-run", "--no-default-browser-check"])
        .arg(format!("--user-data-dir={}", profile.display()))
        .arg(format!("http://{addr}/"))
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let text = rx.recv_timeout(std::time::Duration::from_secs(60));
    let _ = chrome.kill();
    let _ = chrome.wait();
    let _ = std::fs::remove_dir_all(&profile);
    let text = text.expect("the page never posted its results");
    let want = [
        r#""off":"200""#,
        r#""half":"500 sign-in is half set up: TEAM_DOMAIN is missing""#,
        r#""none":"403""#,
        r#""good":"200""#,
        r#""good_again":"200""#,
        r#""wrong_audience":"403""#,
        r#""expired":"403""#,
        r#""tampered":"403""#,
        r#""other_key":"403""#,
        r#""garbage":"403""#,
        // A key id it hasn't seen fetches the keys again once; a second one within a minute doesn't.
        r#""fetches_before_unknown":1"#,
        r#""unknown_kid":"403""#,
        r#""fetches_after_unknown":2"#,
        r#""unknown_kid_again":"403""#,
        r#""fetches_after_second_unknown":2"#,
    ];
    for w in want {
        assert!(text.contains(w), "missing {w} in {text}");
    }
}
