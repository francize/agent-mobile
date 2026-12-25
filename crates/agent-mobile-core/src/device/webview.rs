//! Android WebView control tree via Chrome DevTools Protocol.
//!
//! Discovery:
//!   cat /proc/net/unix → @webview_devtools_remote_<pid> | @xweb_devtools_remote_<pid>
//!   adb forward tcp:PORT localabstract:<name>
//!   GET http://127.0.0.1:PORT/json → tabs
//! Tree:
//!   CDP Runtime.evaluate → DOM-like JSON with getBoundingClientRect
//!   map viewport rects → device pixels using container bounds

use crate::adb::AdbClient;
use crate::device::traits::{ControlNode, Rect};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::Duration;
use tungstenite::stream::MaybeTlsStream;
use tungstenite::{client::IntoClientRequest, connect, Message};

/// One WebView / XWeb DevTools abstract socket on device.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DevToolsSocket {
    /// Abstract name without leading `@` (e.g. `webview_devtools_remote_1234`).
    pub name: String,
    pub pid: Option<u32>,
    pub kind: String, // "webview" | "xweb" | "chrome"
}

/// One CDP target tab from `/json`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WebViewTab {
    pub id: String,
    pub title: String,
    pub url: String,
    pub typ: String,
    pub ws_url: String,
    #[serde(default)]
    pub description: String,
}

/// WebView container on the native tree (device pixels).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WebViewContainer {
    pub r#ref: String,
    pub bounds: Rect,
    #[serde(default)]
    pub class: Option<String>,
    #[serde(default)]
    pub package: Option<String>,
}

/// Parse `cat /proc/net/unix` for WebView debug endpoints.
pub fn parse_devtools_sockets(unix_table: &str) -> Vec<DevToolsSocket> {
    let mut out = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    for line in unix_table.lines() {
        let name = line.split_whitespace().last().unwrap_or("");
        let bare = name.strip_prefix('@').unwrap_or(name);
        if bare.is_empty() || !seen.insert(bare.to_string()) {
            continue;
        }
        let (kind, pid) = if let Some(rest) = bare.strip_prefix("webview_devtools_remote_") {
            ("webview", rest.parse().ok())
        } else if let Some(rest) = bare.strip_prefix("xweb_devtools_remote_") {
            ("xweb", rest.parse().ok())
        } else if bare == "chrome_devtools_remote" || bare.starts_with("chrome_devtools_remote_") {
            let pid = bare
                .strip_prefix("chrome_devtools_remote_")
                .and_then(|s| s.parse().ok());
            ("chrome", pid)
        } else {
            continue;
        };
        out.push(DevToolsSocket {
            name: bare.to_string(),
            pid,
            kind: kind.into(),
        });
    }
    out
}

/// List DevTools abstract sockets on the device.
pub fn list_devtools_sockets(adb: &AdbClient, serial: &str) -> Result<Vec<DevToolsSocket>, String> {
    let table = adb
        .shell(serial, "cat /proc/net/unix 2>/dev/null")
        .map_err(|e| e.to_string())?;
    Ok(parse_devtools_sockets(&table))
}

/// HTTP GET path on host:port, return body.
fn http_get(host_port: &str, path: &str) -> Result<String, String> {
    let mut stream =
        TcpStream::connect(host_port).map_err(|e| format!("connect {host_port}: {e}"))?;
    stream.set_read_timeout(Some(Duration::from_secs(5))).ok();
    stream.set_write_timeout(Some(Duration::from_secs(5))).ok();
    let req = format!("GET {path} HTTP/1.1\r\nHost: {host_port}\r\nConnection: close\r\n\r\n");
    stream
        .write_all(req.as_bytes())
        .map_err(|e| e.to_string())?;
    let mut buf = Vec::new();
    stream.read_to_end(&mut buf).map_err(|e| e.to_string())?;
    let text = String::from_utf8_lossy(&buf);
    // strip headers
    if let Some(idx) = text.find("\r\n\r\n") {
        Ok(text[idx + 4..].to_string())
    } else if let Some(idx) = text.find("\n\n") {
        Ok(text[idx + 2..].to_string())
    } else {
        Ok(text.into_owned())
    }
}

/// Parse Chrome `/json` list response.
pub fn parse_json_tabs(body: &str) -> Result<Vec<WebViewTab>, String> {
    let v: Value = serde_json::from_str(body.trim()).map_err(|e| format!("/json parse: {e}"))?;
    let arr = v
        .as_array()
        .ok_or_else(|| "/json is not an array".to_string())?;
    let mut tabs = Vec::new();
    for item in arr {
        let typ = item
            .get("type")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string();
        let ws = item
            .get("webSocketDebuggerUrl")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string();
        if ws.is_empty() {
            continue;
        }
        tabs.push(WebViewTab {
            id: item
                .get("id")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .to_string(),
            title: item
                .get("title")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .to_string(),
            url: item
                .get("url")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .to_string(),
            typ,
            ws_url: ws,
            description: item
                .get("description")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .to_string(),
        });
    }
    Ok(tabs)
}

/// Prefer page tabs, skip about:blank.
pub fn filter_page_tabs(tabs: Vec<WebViewTab>) -> Vec<WebViewTab> {
    let mut pages: Vec<_> = tabs
        .into_iter()
        .filter(|t| t.typ == "page" || t.typ.is_empty())
        .filter(|t| t.url != "about:blank" && !t.url.is_empty())
        .collect();
    if pages.is_empty() {
        return pages;
    }
    // Prefer attached when description has JSON attached flag
    let attached: Vec<_> = pages
        .iter()
        .filter(|t| {
            serde_json::from_str::<Value>(&t.description)
                .ok()
                .and_then(|v| v.get("attached").and_then(|a| a.as_bool()))
                .unwrap_or(true)
        })
        .cloned()
        .collect();
    if !attached.is_empty() {
        pages = attached;
    }
    pages
}

/// Forward a DevTools socket and list tabs. Returns (local_port, tabs). Caller may remove forward.
pub fn list_tabs_for_socket(
    adb: &AdbClient,
    serial: &str,
    socket: &DevToolsSocket,
) -> Result<(u16, Vec<WebViewTab>), String> {
    let port = adb
        .forward_localabstract(serial, 0, &socket.name)
        .map_err(|e| e.to_string())?;
    let body = match http_get(&format!("127.0.0.1:{port}"), "/json") {
        Ok(b) => b,
        Err(e) => {
            let _ = adb.remove_forward(serial, port);
            return Err(e);
        }
    };
    let tabs = parse_json_tabs(&body).inspect_err(|_| {
        let _ = adb.remove_forward(serial, port);
    })?;
    Ok((port, filter_page_tabs(tabs)))
}

/// List all page tabs across discovered sockets (first successful sockets merged).
pub fn list_all_webview_tabs(
    adb: &AdbClient,
    serial: &str,
) -> Result<(u16, String, Vec<WebViewTab>), String> {
    let sockets = list_devtools_sockets(adb, serial)?;
    if sockets.is_empty() {
        return Err(
            "no WebView debug sockets (enable setWebContentsDebuggingEnabled / use debuggable WebView)"
                .into(),
        );
    }
    let mut last_err = String::new();
    for sock in sockets {
        match list_tabs_for_socket(adb, serial, &sock) {
            Ok((port, tabs)) if !tabs.is_empty() => {
                return Ok((port, sock.name, tabs));
            }
            Ok((port, _)) => {
                let _ = adb.remove_forward(serial, port);
                last_err = format!("socket {} has no page tabs", sock.name);
            }
            Err(e) => last_err = e,
        }
    }
    Err(last_err)
}

/// Best-effort: wait for DevTools sockets to appear (app may enable debug late).
///
/// Shell and accessibility cannot call `WebView.setWebContentsDebuggingEnabled`
/// in a third-party process, so the app itself has to enable debugging.
///
/// We still:
/// 1. Poll `/proc/net/unix` a few times (webview may register after page load)
/// 2. Report focused package + debuggable flag for diagnosis
/// 3. Optionally force-stop+relaunch focused app if `AGENT_MOBILE_WEBVIEW_RELAUNCH=1`
///    (helps only when the app already enables debugging on create)
pub fn ensure_webview_debug_and_list_tabs(
    adb: &AdbClient,
    serial: &str,
) -> Result<(u16, String, Vec<WebViewTab>), String> {
    // Fast path
    if let Ok(r) = list_all_webview_tabs(adb, serial) {
        return Ok(r);
    }

    let focus_pkg = focused_package(adb, serial);
    let debuggable = focus_pkg
        .as_ref()
        .map(|p| package_is_debuggable(adb, serial, p))
        .unwrap_or(false);

    // Poll for late socket registration
    for _ in 0..8 {
        std::thread::sleep(std::time::Duration::from_millis(400));
        if let Ok(r) = list_all_webview_tabs(adb, serial) {
            return Ok(r);
        }
    }

    // Optional relaunch for apps that enable debugging only in Application.onCreate
    if std::env::var("AGENT_MOBILE_WEBVIEW_RELAUNCH")
        .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        .unwrap_or(false)
    {
        if let Some(ref pkg) = focus_pkg {
            let _ = adb.shell(serial, &format!("am force-stop {pkg}"));
            std::thread::sleep(std::time::Duration::from_millis(500));
            let _ = adb.shell(
                serial,
                &format!("monkey -p {pkg} -c android.intent.category.LAUNCHER 1"),
            );
            for _ in 0..10 {
                std::thread::sleep(std::time::Duration::from_millis(500));
                if let Ok(r) = list_all_webview_tabs(adb, serial) {
                    return Ok(r);
                }
            }
        }
    }

    let mut msg = String::from(
        "no WebView debug sockets after auto-wait. \
         Shell/a11y cannot force-enable remote debugging (the app must call setWebContentsDebuggingEnabled).",
    );
    if let Some(pkg) = focus_pkg {
        msg.push_str(&format!(" focused_package={pkg}"));
        msg.push_str(&format!(" debuggable={debuggable}"));
        if debuggable {
            msg.push_str(
                " (package is debuggable — ensure a WebView is on screen and page finished loading; \
                 retry Refresh. If still empty, app may not call setWebContentsDebuggingEnabled.)",
            );
        } else {
            msg.push_str(
                " (release build — debugging must be enabled by app code or inject; a11y alone cannot turn it on)",
            );
        }
    }
    msg.push_str(
        " Tip: set AGENT_MOBILE_WEBVIEW_RELAUNCH=1 to force-stop+relaunch focused app once.",
    );
    Err(msg)
}

fn focused_package(adb: &AdbClient, serial: &str) -> Option<String> {
    let out = adb
        .shell(
            serial,
            "dumpsys activity activities 2>/dev/null | grep -E 'mResumedActivity|mFocusedApp' | head -3",
        )
        .ok()?;
    // e.g. ... u0 com.example/.MainActivity ...
    for line in out.lines() {
        for tok in line.split_whitespace() {
            if let Some((pkg, _)) = tok.split_once('/') {
                if pkg.contains('.') && !pkg.starts_with("ActivityRecord") {
                    return Some(pkg.trim_start_matches('{').to_string());
                }
            }
        }
    }
    None
}

fn package_is_debuggable(adb: &AdbClient, serial: &str, package: &str) -> bool {
    let out = adb
        .shell(
            serial,
            &format!(
                "dumpsys package {package} 2>/dev/null | grep -E 'flags=|DEBUGGABLE' | head -5"
            ),
        )
        .unwrap_or_default();
    out.contains("DEBUGGABLE") || out.to_ascii_lowercase().contains("debuggable")
}

/// Map viewport-local DOM rect → device pixels using WebView container on screen.
pub fn map_dom_rect_to_device(dom: &Rect, container: &Rect, page_w: f64, page_h: f64) -> Rect {
    let pw = page_w.max(1.0);
    let ph = page_h.max(1.0);
    let sx = container.w as f64 / pw;
    let sy = container.h as f64 / ph;
    Rect {
        x: container.x + (dom.x as f64 * sx).round() as i32,
        y: container.y + (dom.y as f64 * sy).round() as i32,
        w: (dom.w as f64 * sx).round() as i32,
        h: (dom.h as f64 * sy).round() as i32,
    }
}

fn find_webviews_in_tree(node: &ControlNode, out: &mut Vec<WebViewContainer>) {
    let is_wv = node
        .class
        .as_deref()
        .map(|c| {
            c.contains("webkit.WebView")
                || c.ends_with(".WebView")
                || c.contains("smtt.webkit.WebView")
                || c.contains("tbs.core.webkit.WebView")
        })
        .unwrap_or(false);
    if is_wv {
        if let Some(b) = node.bounds {
            if b.w > 0 && b.h > 0 {
                out.push(WebViewContainer {
                    r#ref: node.r#ref.clone(),
                    bounds: b,
                    class: node.class.clone(),
                    package: None,
                });
            }
        }
    }
    for c in &node.children {
        find_webviews_in_tree(c, out);
    }
}

/// Collect WebView-like nodes from an a11y/native control tree.
pub fn find_webview_containers(root: &ControlNode) -> Vec<WebViewContainer> {
    let mut out = Vec::new();
    find_webviews_in_tree(root, &mut out);
    out
}

/// Minimal CDP client: one evaluate → JSON tree.
struct CdpSession {
    socket: tungstenite::WebSocket<MaybeTlsStream<TcpStream>>,
    next_id: u64,
}

impl CdpSession {
    fn connect(ws_url: &str) -> Result<Self, String> {
        // Chrome may advertise ws://localhost:PORT/... while we forwarded host port.
        let url = ws_url
            .replace("localhost", "127.0.0.1")
            .replace("[::1]", "127.0.0.1");
        let req = url
            .into_client_request()
            .map_err(|e| format!("ws request: {e}"))?;
        let (mut socket, _) = connect(req).map_err(|e| format!("ws connect: {e}"))?;
        // timeouts on underlying stream
        if let MaybeTlsStream::Plain(s) = socket.get_mut() {
            let _ = s.set_read_timeout(Some(Duration::from_secs(8)));
            let _ = s.set_write_timeout(Some(Duration::from_secs(5)));
        }
        Ok(Self { socket, next_id: 1 })
    }

    fn call(&mut self, method: &str, params: Value) -> Result<Value, String> {
        let id = self.next_id;
        self.next_id += 1;
        let msg = json!({ "id": id, "method": method, "params": params });
        self.socket
            .send(Message::Text(msg.to_string().into()))
            .map_err(|e| format!("ws send: {e}"))?;
        // read until matching id
        for _ in 0..50 {
            let msg = self.socket.read().map_err(|e| format!("ws read: {e}"))?;
            let text = match msg {
                Message::Text(t) => t.to_string(),
                Message::Binary(b) => String::from_utf8_lossy(&b).into_owned(),
                Message::Ping(p) => {
                    let _ = self.socket.send(Message::Pong(p));
                    continue;
                }
                Message::Close(_) => return Err("ws closed".into()),
                _ => continue,
            };
            let v: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
            if v.get("id").and_then(|x| x.as_u64()) == Some(id) {
                if let Some(err) = v.get("error") {
                    return Err(format!("CDP error: {err}"));
                }
                return Ok(v.get("result").cloned().unwrap_or(Value::Null));
            }
        }
        Err("CDP timeout waiting for response".into())
    }
}

const TREE_JS: &str = r#"(function(){
  function walk(el, depth){
    if(!el || depth>40) return null;
    if(el.nodeType!==1) return null;
    var r=el.getBoundingClientRect();
    var kids=[];
    for(var i=0;i<el.children.length;i++){
      var n=walk(el.children[i], depth+1);
      if(n) kids.push(n);
    }
    var text='';
    try{ text=(el.innerText||el.textContent||'').trim().slice(0,120);}catch(e){}
    var cls='';
    try{ cls=(typeof el.className==='string'?el.className:(el.className&&el.className.baseVal)||'');}catch(e){}
    return {
      tag: (el.tagName||'').toLowerCase(),
      id: el.id||'',
      className: cls,
      text: text,
      href: el.href||el.getAttribute&&el.getAttribute('href')||'',
      x: Math.round(r.x), y: Math.round(r.y),
      w: Math.round(r.width), h: Math.round(r.height),
      children: kids
    };
  }
  var root=walk(document.documentElement,0);
  return JSON.stringify({
    pageW: window.innerWidth||document.documentElement.clientWidth||1,
    pageH: window.innerHeight||document.documentElement.clientHeight||1,
    root: root
  });
})()"#;

fn dom_json_to_control(
    v: &Value,
    container: &Rect,
    page_w: f64,
    page_h: f64,
    counter: &mut u32,
) -> Option<ControlNode> {
    let tag = v.get("tag").and_then(|x| x.as_str()).unwrap_or("node");
    let text = v
        .get("text")
        .and_then(|x| x.as_str())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string());
    let id_attr = v
        .get("id")
        .and_then(|x| x.as_str())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string());
    let class_name = v
        .get("className")
        .and_then(|x| x.as_str())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string());
    let dom_rect = Rect {
        x: v.get("x").and_then(|x| x.as_i64()).unwrap_or(0) as i32,
        y: v.get("y").and_then(|x| x.as_i64()).unwrap_or(0) as i32,
        w: v.get("w").and_then(|x| x.as_i64()).unwrap_or(0) as i32,
        h: v.get("h").and_then(|x| x.as_i64()).unwrap_or(0) as i32,
    };
    let bounds = map_dom_rect_to_device(&dom_rect, container, page_w, page_h);
    let mut children = Vec::new();
    if let Some(arr) = v.get("children").and_then(|c| c.as_array()) {
        for c in arr {
            if let Some(n) = dom_json_to_control(c, container, page_w, page_h, counter) {
                children.push(n);
            }
        }
    }
    // Skip empty leaf with zero size and no children
    if children.is_empty() && (bounds.w <= 0 || bounds.h <= 0) && text.is_none() {
        return None;
    }
    *counter += 1;
    let r#ref = format!("@e{counter}");
    let resource_id = id_attr.map(|id| format!("#{id}"));
    Some(ControlNode {
        r#ref,
        class: Some(format!("html.{tag}")),
        text,
        resource_id,
        content_desc: class_name,
        bounds: Some(bounds),
        clickable: matches!(
            tag,
            "a" | "button" | "input" | "textarea" | "select" | "label"
        ),
        enabled: true,
        visible: bounds.w > 0 && bounds.h > 0,
        checked: None,
        children,
    })
}

/// Fetch DOM control tree for a tab's webSocketDebuggerUrl.
pub fn fetch_webview_tree(ws_url: &str, container: &Rect) -> Result<ControlNode, String> {
    let mut cdp = CdpSession::connect(ws_url)?;
    let _ = cdp.call("Runtime.enable", json!({}));
    let _ = cdp.call("DOM.enable", json!({}));
    let result = cdp.call(
        "Runtime.evaluate",
        json!({
            "expression": TREE_JS,
            "returnByValue": true,
            "awaitPromise": false,
        }),
    )?;
    let value = result
        .pointer("/result/value")
        .and_then(|v| v.as_str())
        .ok_or_else(|| format!("evaluate missing value: {result}"))?;
    let parsed: Value = serde_json::from_str(value).map_err(|e| format!("tree json: {e}"))?;
    let page_w = parsed
        .get("pageW")
        .and_then(|x| x.as_f64())
        .unwrap_or(container.w as f64)
        .max(1.0);
    let page_h = parsed
        .get("pageH")
        .and_then(|x| x.as_f64())
        .unwrap_or(container.h as f64)
        .max(1.0);
    let root_v = parsed
        .get("root")
        .ok_or_else(|| "tree missing root".to_string())?;
    let mut counter = 0u32;
    dom_json_to_control(root_v, container, page_w, page_h, &mut counter)
        .ok_or_else(|| "empty webview DOM tree".into())
}

/// High-level: discover, open first page tab, return tree + tab meta.
pub fn snapshot_webview(
    adb: &AdbClient,
    serial: &str,
    tab_id: Option<&str>,
    container: Option<Rect>,
) -> Result<(ControlNode, WebViewTab, u16), String> {
    let (port, _sock_name, tabs) = ensure_webview_debug_and_list_tabs(adb, serial)?;
    let tab = if let Some(id) = tab_id {
        tabs.into_iter()
            .find(|t| t.id == id)
            .ok_or_else(|| format!("tab {id} not found"))?
    } else {
        tabs.into_iter()
            .next()
            .ok_or_else(|| "no page tabs".to_string())?
    };
    // Rewrite ws URL host:port to our forwarded port if needed
    let ws_url = rewrite_ws_port(&tab.ws_url, port);
    let container = container.unwrap_or(Rect {
        x: 0,
        y: 0,
        w: 1080,
        h: 1920,
    });
    let tree = fetch_webview_tree(&ws_url, &container)?;
    Ok((tree, tab, port))
}

fn rewrite_ws_port(ws_url: &str, port: u16) -> String {
    // ws://localhost:XXXX/devtools/... → use our forward port
    if let Some(rest) = ws_url.strip_prefix("ws://") {
        if let Some(slash) = rest.find('/') {
            let path = &rest[slash..];
            return format!("ws://127.0.0.1:{port}{path}");
        }
    }
    if let Some(rest) = ws_url.strip_prefix("wss://") {
        if let Some(slash) = rest.find('/') {
            let path = &rest[slash..];
            return format!("ws://127.0.0.1:{port}{path}");
        }
    }
    ws_url.replace("localhost", "127.0.0.1").to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_unix_devtools_sockets() {
        let sample = r#"
Num       RefCount Protocol Flags    Type St Inode Path
00000000: 00000002 00000000 00010000 0001 01 12345 @webview_devtools_remote_4321
00000000: 00000002 00000000 00010000 0001 01 12346 @xweb_devtools_remote_99
00000000: 00000002 00000000 00010000 0001 01 12347 @chrome_devtools_remote
00000000: 00000002 00000000 00010000 0001 01 12348 @other_socket
"#;
        let socks = parse_devtools_sockets(sample);
        assert_eq!(socks.len(), 3);
        assert_eq!(socks[0].pid, Some(4321));
        assert_eq!(socks[0].kind, "webview");
        assert_eq!(socks[1].kind, "xweb");
        assert_eq!(socks[2].kind, "chrome");
    }

    #[test]
    fn parse_json_tabs_filters_ws() {
        let body = r#"[
          {"id":"1","type":"page","title":"Hi","url":"https://a.com","webSocketDebuggerUrl":"ws://localhost:1/devtools/page/1","description":"{\"attached\":true}"},
          {"id":"2","type":"service_worker","title":"sw","url":"","webSocketDebuggerUrl":"ws://localhost:1/devtools/page/2"},
          {"id":"3","type":"page","title":"blank","url":"about:blank","webSocketDebuggerUrl":"ws://localhost:1/devtools/page/3"}
        ]"#;
        let tabs = filter_page_tabs(parse_json_tabs(body).unwrap());
        assert_eq!(tabs.len(), 1);
        assert_eq!(tabs[0].id, "1");
    }

    #[test]
    fn map_rect_scales() {
        let container = Rect {
            x: 100,
            y: 200,
            w: 400,
            h: 800,
        };
        let dom = Rect {
            x: 50,
            y: 100,
            w: 100,
            h: 50,
        };
        // page 200x400 → scale 2
        let d = map_dom_rect_to_device(&dom, &container, 200.0, 400.0);
        assert_eq!(d.x, 100 + 100);
        assert_eq!(d.y, 200 + 200);
        assert_eq!(d.w, 200);
        assert_eq!(d.h, 100);
    }

    #[test]
    fn find_webview_containers_from_tree() {
        let root = ControlNode {
            r#ref: "@e1".into(),
            class: Some("android.widget.FrameLayout".into()),
            text: None,
            resource_id: None,
            content_desc: None,
            bounds: Some(Rect {
                x: 0,
                y: 0,
                w: 1080,
                h: 1920,
            }),
            clickable: false,
            enabled: true,
            visible: true,
            checked: None,
            children: vec![ControlNode {
                r#ref: "@e2".into(),
                class: Some("android.webkit.WebView".into()),
                text: None,
                resource_id: None,
                content_desc: None,
                bounds: Some(Rect {
                    x: 0,
                    y: 100,
                    w: 1080,
                    h: 1700,
                }),
                clickable: false,
                enabled: true,
                visible: true,
                checked: None,
                children: vec![],
            }],
        };
        let c = find_webview_containers(&root);
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].bounds.y, 100);
    }
}
