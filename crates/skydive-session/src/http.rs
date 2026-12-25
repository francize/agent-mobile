//! One HTTP configuration for every request to OpenAI.
use anyhow::{Context, Result};
use reqwest::{Client, NoProxy, Proxy, redirect::Policy};
use std::time::Duration;

const USER_AGENT: &str = concat!("AgentMobile/", env!("CARGO_PKG_VERSION"));
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
const TOTAL_TIMEOUT: Duration = Duration::from_secs(60);
/// The first one that is set serves every request. The app puts the Mac's own proxy into the first.
const PROXY_VARIABLES: [&str; 3] = ["HTTPS_PROXY", "HTTP_PROXY", "ALL_PROXY"];
const NEVER_PROXIED: &str = "localhost,127.0.0.1,::1";

pub(crate) fn client() -> Result<Client> {
    build(|name| std::env::var(name).ok())
}

fn build(environment: impl Fn(&str) -> Option<String>) -> Result<Client> {
    // The requests carry a token, so none of them follows a redirect.
    let mut client = Client::builder()
        .user_agent(USER_AGENT)
        .connect_timeout(CONNECT_TIMEOUT)
        .timeout(TOTAL_TIMEOUT)
        .redirect(Policy::none())
        .no_proxy();
    let variable = |name: &str| {
        [name.to_owned(), name.to_lowercase()]
            .iter()
            .filter_map(|name| environment(name))
            .find(|value| !value.trim().is_empty())
    };
    if let Some(address) = PROXY_VARIABLES.into_iter().find_map(variable) {
        let direct = variable("NO_PROXY").unwrap_or_default();
        let direct = NoProxy::from_string(&format!("{direct},{NEVER_PROXIED}"));
        let proxy = Proxy::all(address.trim()).context("the address of the proxy is not valid")?;
        client = client.proxy(proxy.no_proxy(direct));
    }
    client.build().context("could not set up HTTPS")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::serve_http;
    use tokio::{io::AsyncReadExt, net::TcpListener};

    async fn listen() -> (TcpListener, String) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap().to_string();
        (listener, address)
    }

    fn with(variables: &[(&str, &str)]) -> Result<Client> {
        build(|name| {
            let (_, value) = variables.iter().find(|(key, _)| *key == name)?;
            Some((*value).to_owned())
        })
    }

    #[tokio::test]
    async fn any_proxy_variable_serves_all_requests() {
        for name in ["HTTPS_PROXY", "http_proxy", "ALL_PROXY"] {
            let (listener, address) = listen().await;
            let requests = serve_http(listener, "200 OK", "proxied".into());
            let proxy = format!("http://{address}");
            let client = with(&[(name, &proxy), ("NO_PROXY", "direct.invalid")]).unwrap();
            let answer = client.get("http://service.invalid/path").send().await;
            assert_eq!(answer.unwrap().text().await.unwrap(), "proxied", "{name}");
            let line = requests.lock().unwrap()[0].0.clone();
            assert_eq!(line, "GET http://service.invalid/path HTTP/1.1");
            // An exception is not sent there, so its made-up name leads nowhere.
            assert!(client.get("http://direct.invalid/").send().await.is_err());
            assert_eq!(requests.lock().unwrap().len(), 1);
        }
    }

    #[tokio::test]
    async fn this_mac_is_never_reached_through_a_proxy() {
        let (listener, address) = listen().await;
        let requests = serve_http(listener, "200 OK", String::new());
        let client = with(&[("HTTPS_PROXY", "http://127.0.0.1:1")]).unwrap();
        let answer = client.get(format!("http://{address}/")).send().await;
        assert!(answer.unwrap().status().is_success());
        assert_eq!(requests.lock().unwrap()[0].0, "GET / HTTP/1.1");
    }

    #[test]
    fn a_blank_proxy_is_none_and_a_wrong_one_is_an_error() {
        assert!(with(&[("HTTPS_PROXY", " ")]).is_ok());
        let error = with(&[("HTTPS_PROXY", "http://")]).unwrap_err();
        assert!(error.to_string().contains("proxy"));
    }

    /// The other tests speak plain HTTP and would pass in a build without TLS.
    #[tokio::test]
    async fn https_is_built_in() {
        const TLS_HANDSHAKE: u8 = 22;
        let (listener, address) = listen().await;
        let first = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            stream.read_u8().await.unwrap()
        });
        let url = format!("https://{address}/");
        assert!(with(&[]).unwrap().get(url).send().await.is_err());
        assert_eq!(first.await.unwrap(), TLS_HANDSHAKE);
    }
}
