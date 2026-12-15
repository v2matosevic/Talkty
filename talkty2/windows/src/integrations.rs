//! Optional ADE drafts. Only submit to the verified loopback receiver.
use crate::{protect, store};
use anyhow::{Context, Result, ensure};
use reqwest::{Url, blocking::Client, redirect::Policy};
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    time::Duration,
};
use uuid::Uuid;
use windows_sys::Win32::{Foundation::CloseHandle, System::Threading::*};

const CAPTURE: &str = "hephaestus-capture";
struct Service {
    client: Client,
    url: Url,
    token: String,
}
fn local(url: &str) -> Result<Url> {
    let u = Url::parse(url)?;
    ensure!(
        matches!(u.scheme(), "http" | "https")
            && u.username().is_empty()
            && u.password().is_none()
            && u.fragment().is_none()
            && u.query().is_none(),
        "Expected local service address"
    );
    let host = u.host_str().unwrap_or_default();
    ensure!(
        matches!(host, "localhost" | "[::1]")
            || host
                .parse::<std::net::IpAddr>()
                .is_ok_and(|ip| ip.is_loopback()),
        "Only loopback services are allowed"
    );
    Ok(u)
}
fn live(pid: u32) -> bool {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return false;
        }
        let mut code = 0;
        let alive = GetExitCodeProcess(h, &mut code) != 0 && code == 259;
        CloseHandle(h);
        alive
    }
}
fn service() -> Result<Service> {
    let file = PathBuf::from(std::env::var_os("LOCALAPPDATA").context("Local app data missing")?)
        .join(format!("Version2/services/{CAPTURE}.json"));
    let raw = fs::read(file)
        .ok()
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        .unwrap_or_default();
    let record = raw["service"] == CAPTURE
        && raw["pid"]
            .as_u64()
            .and_then(|p| u32::try_from(p).ok())
            .is_some_and(live);
    ensure!(record, "Open ADE with a compatible capture receiver first.");
    let url = local(raw["url"].as_str().context("No service URL")?)?;
    let token = raw["token"].as_str().unwrap_or_default().to_string();
    ensure!(
        raw["recordVersion"] == 1
            && token.len() >= 32
            && url.scheme() == "http"
            && url.path() == "/"
            && Uuid::parse_str(raw["instanceId"].as_str().unwrap_or("")).is_ok(),
        "Invalid capture service identity"
    );
    let client = Client::builder()
        .no_proxy()
        .redirect(Policy::none())
        .retry(reqwest::retry::never())
        .timeout(Duration::from_secs(15))
        .build()?;
    let probe: Value = client
        .get(url.join("/health")?)
        .timeout(Duration::from_millis(1200))
        .send()?
        .error_for_status()?
        .json()?;
    ensure!(
        probe["service"] == CAPTURE
            && probe["instanceId"] == raw["instanceId"]
            && probe["protocolVersion"] == 1,
        "Capture protocol mismatch. Nothing sent."
    );
    Ok(Service { client, url, token })
}
pub fn destinations() -> Result<Vec<Value>> {
    let s = service()?;
    let data: Value = s
        .client
        .get(s.url.join("/destinations")?)
        .header("x-capture-token", s.token)
        .send()?
        .error_for_status()?
        .json()?;
    Ok(data["destinations"]
        .as_array()
        .context("Missing destinations")?
        .clone())
}
pub fn save_draft(dir: &Path, target: &Value, text: &str) -> Result<PathBuf> {
    let id = Uuid::new_v4().to_string();
    let file = dir.join("outbox").join(format!("{id}.capture"));
    let body = json!({"operationId":id,"captureId":Uuid::new_v4().to_string(),"destination":target,"text":text,"source":"talkty","revision":"1"});
    store::atomic(&file, &protect::seal(&serde_json::to_vec(&body)?)?)?;
    Ok(file)
}
pub fn outbox(dir: &Path) -> Vec<PathBuf> {
    let mut files: Vec<_> = fs::read_dir(dir.join("outbox"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|f| f.path())
        .filter(|p| p.extension().is_some_and(|x| x == "capture"))
        .collect();
    files.sort();
    files
}
pub fn submit(file: &Path) -> Result<String> {
    let body: Value = serde_json::from_slice(&protect::open(&fs::read(file)?)?)?;
    let id = body["operationId"].as_str().context("Invalid operation")?;
    ensure!(
        Uuid::parse_str(id).is_ok() && file.file_stem().is_some_and(|f| f == id),
        "Draft receipt does not match"
    );
    let s = service()?;
    let receipt: Value = match s
        .client
        .post(s.url.join("/drafts")?)
        .header("x-capture-token", &s.token)
        .json(&body)
        .send()
        .and_then(|r| r.error_for_status()?.json())
    {
        Ok(v) => v,
        Err(_) => s
            .client
            .get(s.url.join(&format!("/operations/{id}"))?)
            .header("x-capture-token", &s.token)
            .timeout(Duration::from_secs(2))
            .send()
            .and_then(|r| r.error_for_status()?.json())
            .context("Draft delivery uncertain. Saved for receipt lookup.")?,
    };
    ensure!(
        receipt["operationId"] == id
            && receipt["destination"] == body["destination"]
            && matches!(receipt["state"].as_str(), Some("staged" | "submitted")),
        "Draft was not confirmed. Kept for retry."
    );
    fs::remove_file(file)?;
    Ok("Draft confirmed by ADE".into())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn local_only() {
        assert!(local("http://127.0.0.1:17765/").is_ok());
        for bad in [
            "http://localhost.example.com",
            "http://user@localhost",
            "file:///tmp/x",
            "http://10.1.1.1",
            "https://example.com",
        ] {
            assert!(local(bad).is_err())
        }
    }
    #[test]
    fn durable_drafts() {
        let t = tempfile::tempdir().unwrap();
        let target = json!({"workspaceId":"test"});
        let f = save_draft(t.path(), &target, "example sentence").unwrap();
        assert_eq!(outbox(t.path()).len(), 1);
        let data = fs::read(f).unwrap();
        assert!(!String::from_utf8_lossy(&data).contains("example sentence"));
        let p: Value = serde_json::from_slice(&protect::open(&data).unwrap()).unwrap();
        assert_eq!(p["destination"], target)
    }
}
