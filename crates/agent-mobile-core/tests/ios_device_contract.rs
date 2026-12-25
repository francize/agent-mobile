use agent_mobile_core::cli::{run_pull, run_push, run_shell};
use agent_mobile_core::device::{
    validate_ios_video_frame, Device, DeviceError, IosAttachment, IosDevice, IosHostStack,
    IosScreenMetrics, IosTransportBackend, Platform,
};
use agent_mobile_core::video_frame::{encode_video_frame, FrameFlags};
use parking_lot::Mutex;
use serde_json::{json, Value};
use std::net::TcpListener;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::sync::Arc;
use std::time::Duration;
use tungstenite::Message;

#[derive(Clone)]
struct LocalRunnerHost {
    endpoint: String,
    attachments: Arc<Mutex<usize>>,
}

struct RunnerUnavailableHost {
    installs: Arc<Mutex<Vec<String>>>,
}

struct RotatingRunnerHost {
    endpoint: String,
    attachments: AtomicUsize,
}

struct AuthenticatedRunnerHost {
    attachment: IosAttachment,
}

struct ContentionRunnerHost {
    endpoint: String,
    action_in_flight: Arc<AtomicBool>,
    concurrent_attachments: Arc<AtomicUsize>,
}

impl IosHostStack for ContentionRunnerHost {
    fn attach(&self, _serial: &str) -> Result<IosAttachment, DeviceError> {
        if self.action_in_flight.load(Ordering::SeqCst) {
            self.concurrent_attachments.fetch_add(1, Ordering::SeqCst);
        }
        Ok(IosAttachment {
            endpoint: self.endpoint.clone(),
            metrics: IosScreenMetrics {
                width_pixels: 1_000,
                height_pixels: 2_000,
                scale: 2.0,
            },
            backend: IosTransportBackend::LocalMock,
            auth_token: None,
        })
    }
}

impl IosHostStack for AuthenticatedRunnerHost {
    fn attach(&self, _serial: &str) -> Result<IosAttachment, DeviceError> {
        Ok(self.attachment.clone())
    }
}

impl IosHostStack for RotatingRunnerHost {
    fn attach(&self, _serial: &str) -> Result<IosAttachment, DeviceError> {
        let portrait = self.attachments.fetch_add(1, Ordering::SeqCst) == 0;
        Ok(IosAttachment {
            endpoint: self.endpoint.clone(),
            metrics: if portrait {
                IosScreenMetrics {
                    width_pixels: 1_000,
                    height_pixels: 2_000,
                    scale: 2.0,
                }
            } else {
                IosScreenMetrics {
                    width_pixels: 2_000,
                    height_pixels: 1_000,
                    scale: 2.0,
                }
            },
            backend: IosTransportBackend::LocalMock,
            auth_token: None,
        })
    }
}

impl IosHostStack for RunnerUnavailableHost {
    fn attach(&self, _serial: &str) -> Result<IosAttachment, DeviceError> {
        Err(DeviceError::msg("Runner is unavailable"))
    }

    fn install_app(&self, _serial: &str, path: &str) -> Result<(), DeviceError> {
        self.installs.lock().push(path.to_string());
        Ok(())
    }
}

impl IosHostStack for LocalRunnerHost {
    fn attach(&self, _serial: &str) -> Result<IosAttachment, DeviceError> {
        *self.attachments.lock() += 1;
        Ok(IosAttachment {
            endpoint: self.endpoint.clone(),
            metrics: IosScreenMetrics {
                width_pixels: 1_000,
                height_pixels: 2_000,
                scale: 2.0,
            },
            backend: IosTransportBackend::LocalMock,
            auth_token: None,
        })
    }
}

fn start_rpc_runner() -> (LocalRunnerHost, mpsc::Receiver<Value>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    start_rpc_runner_with_listener(listener)
}

fn start_rpc_runner_with_listener(
    listener: TcpListener,
) -> (LocalRunnerHost, mpsc::Receiver<Value>) {
    let endpoint = format!("ws://{}", listener.local_addr().unwrap());
    let (request_tx, request_rx) = mpsc::channel();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let request_tx = request_tx.clone();
            std::thread::spawn(move || {
                let mut socket = tungstenite::accept(stream).unwrap();
                let Ok(Message::Text(text)) = socket.read() else {
                    return;
                };
                let request: Value = serde_json::from_str(&text).unwrap();
                request_tx.send(request.clone()).unwrap();
                let result = if request["method"] == "/runner/getUITree" {
                    json!({
                        "elem_id": "root",
                        "elem_info": {
                            "type": "Application",
                            "rect": {"left": 0, "top": 0, "width": 500, "height": 1000},
                            "identifier": "app",
                            "label": "Demo",
                            "value": "",
                            "enabled": true,
                            "visible": true
                        },
                        "children": [{
                            "elem_id": "submit",
                            "elem_info": {
                                "type": "Button",
                                "rect": {"left": 10, "top": 20, "width": 100, "height": 40},
                                "identifier": "submit-button",
                                "label": "Submit",
                                "value": "",
                                "enabled": true,
                                "visible": true,
                                "selected": true
                            }
                        }, {
                            "elem_id": "wifi",
                            "elem_info": {
                                "type": "Switch",
                                "rect": {"left": 10, "top": 80, "width": 100, "height": 40},
                                "identifier": "wifi-switch",
                                "label": "Wi-Fi",
                                "value": "1",
                                "enabled": true,
                                "visible": true,
                                "selected": false,
                                "checked": true
                            }
                        }]
                    })
                } else {
                    json!({"ok": true})
                };
                socket
                    .send(Message::Text(
                        json!({
                            "jsonrpc": "2.0",
                            "id": request["id"],
                            "result": result
                        })
                        .to_string()
                        .into(),
                    ))
                    .unwrap();
            });
        }
    });
    (
        LocalRunnerHost {
            endpoint,
            attachments: Arc::new(Mutex::new(0)),
        },
        request_rx,
    )
}

fn start_video_runner() -> (LocalRunnerHost, mpsc::Receiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!("ws://{}", listener.local_addr().unwrap());
    let (command_tx, command_rx) = mpsc::channel();
    std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut socket = tungstenite::accept(stream).unwrap();
        loop {
            let Ok(Message::Text(command)) = socket.read() else {
                return;
            };
            command_tx.send(command.to_string()).unwrap();
            if command == "start" {
                let annex_b = [
                    0, 0, 0, 1, 0x67, 0x64, 0, 0x1f, 0, 0, 0, 1, 0x68, 0xee, 0x3c, 0x80, 0, 0, 0,
                    1, 0x65, 0x88, 0x84,
                ];
                socket
                    .send(Message::Binary(
                        encode_video_frame(
                            FrameFlags::KEY_FRAME | FrameFlags::CODEC_CONFIG,
                            1_000,
                            &annex_b,
                        )
                        .into(),
                    ))
                    .unwrap();
            }
        }
    });
    (
        LocalRunnerHost {
            endpoint,
            attachments: Arc::new(Mutex::new(0)),
        },
        command_rx,
    )
}

fn start_authenticated_rpc_runner() -> (AuthenticatedRunnerHost, mpsc::Receiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!("ws://{}", listener.local_addr().unwrap());
    let (message_tx, message_rx) = mpsc::channel();
    std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut socket = tungstenite::accept(stream).unwrap();
        let Message::Text(auth) = socket.read().unwrap() else {
            panic!("expected Runner authentication");
        };
        message_tx.send(auth.to_string()).unwrap();
        socket.send(Message::Text("auth_ok".into())).unwrap();
        let Message::Text(request) = socket.read().unwrap() else {
            panic!("expected JSON-RPC request");
        };
        let request: Value = serde_json::from_str(&request).unwrap();
        message_tx
            .send(request["method"].as_str().unwrap().to_string())
            .unwrap();
        socket
            .send(Message::Text(
                json!({"jsonrpc": "2.0", "id": request["id"], "result": {"ok": true}})
                    .to_string()
                    .into(),
            ))
            .unwrap();
    });
    (
        AuthenticatedRunnerHost {
            attachment: IosAttachment {
                endpoint,
                metrics: IosScreenMetrics {
                    width_pixels: 1_000,
                    height_pixels: 2_000,
                    scale: 2.0,
                },
                backend: IosTransportBackend::LocalMock,
                auth_token: Some("test-secret".into()),
            },
        },
        message_rx,
    )
}

fn start_slow_rpc_runner() -> (ContentionRunnerHost, mpsc::Receiver<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!("ws://{}", listener.local_addr().unwrap());
    let action_in_flight = Arc::new(AtomicBool::new(false));
    let concurrent_attachments = Arc::new(AtomicUsize::new(0));
    let server_in_flight = action_in_flight.clone();
    let (started_tx, started_rx) = mpsc::channel();
    std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut socket = tungstenite::accept(stream).unwrap();
        let Message::Text(request) = socket.read().unwrap() else {
            panic!("expected JSON-RPC request");
        };
        let request: Value = serde_json::from_str(&request).unwrap();
        server_in_flight.store(true, Ordering::SeqCst);
        started_tx.send(()).unwrap();
        std::thread::sleep(Duration::from_millis(250));
        socket
            .send(Message::Text(
                json!({"jsonrpc": "2.0", "id": request["id"], "result": {"ok": true}})
                    .to_string()
                    .into(),
            ))
            .unwrap();
        server_in_flight.store(false, Ordering::SeqCst);
    });
    (
        ContentionRunnerHost {
            endpoint,
            action_in_flight,
            concurrent_attachments,
        },
        started_rx,
    )
}

#[test]
fn ios_device_translates_pixel_gestures_to_normalized_seconds() {
    let (host, requests) = start_rpc_runner();
    let device = IosDevice::with_host("ios-local-001", Arc::new(host)).unwrap();

    device.tap(500, 500).unwrap();
    device.long_click(250, 1_000, 750).unwrap();
    device.drag(100, 200, 900, 1_800, 320).unwrap();

    let tap = requests.recv_timeout(Duration::from_secs(1)).unwrap();
    assert_eq!(tap["jsonrpc"], "2.0");
    assert_eq!(tap["method"], "/runner/tap");
    assert_eq!(tap["params"]["realCoordinates"], 0);
    assert_eq!(tap["params"]["x"], 0.5);
    assert_eq!(tap["params"]["y"], 0.25);

    let long = requests.recv_timeout(Duration::from_secs(1)).unwrap();
    assert_eq!(long["method"], "/runner/longPress");
    assert_eq!(long["params"]["x"], 0.25);
    assert_eq!(long["params"]["y"], 0.5);
    assert_eq!(long["params"]["duration"], 0.75);

    let drag = requests.recv_timeout(Duration::from_secs(1)).unwrap();
    assert_eq!(drag["method"], "/runner/drag");
    assert_eq!(drag["params"]["fromX"], 0.1);
    assert_eq!(drag["params"]["fromY"], 0.1);
    assert_eq!(drag["params"]["toX"], 0.9);
    assert_eq!(drag["params"]["toY"], 0.9);
    assert_eq!(drag["params"]["duration"], 0.32);
}

#[test]
fn video_format_waits_for_an_in_flight_runner_action() {
    let (host, action_started) = start_slow_rpc_runner();
    let concurrent_attachments = host.concurrent_attachments.clone();
    let device = Arc::new(IosDevice::with_host("ios-local-001", Arc::new(host)).unwrap());
    let gesture_device = device.clone();
    let gesture = std::thread::spawn(move || gesture_device.long_click(100, 200, 20_000));
    action_started.recv_timeout(Duration::from_secs(1)).unwrap();

    assert!(device.video_format().is_some());
    gesture.join().unwrap().unwrap();

    assert_eq!(
        concurrent_attachments.load(Ordering::SeqCst),
        0,
        "a health/metrics attachment ran concurrently with a Runner action"
    );
}

#[test]
fn ios_device_supports_shared_enter_and_back_key_contracts() {
    let (host, requests) = start_rpc_runner();
    let device = IosDevice::with_host("ios-local-001", Arc::new(host)).unwrap();

    device.send_key("enter").unwrap();
    device.send_key("back").unwrap();

    let enter = requests.recv_timeout(Duration::from_secs(1)).unwrap();
    assert_eq!(enter["method"], "/runner/pressKey");
    assert_eq!(enter["params"]["name"], "return");
    let back = requests.recv_timeout(Duration::from_secs(1)).unwrap();
    assert_eq!(back["method"], "/runner/pressKey");
    assert_eq!(back["params"]["name"], "back");
}

#[test]
fn ios_device_authenticates_before_sending_runner_commands() {
    let (host, messages) = start_authenticated_rpc_runner();
    let device = IosDevice::with_host("ios-local-001", Arc::new(host)).unwrap();

    device.tap(500, 500).unwrap();

    assert_eq!(
        messages.recv_timeout(Duration::from_secs(1)).unwrap(),
        "auth:test-secret"
    );
    assert_eq!(
        messages.recv_timeout(Duration::from_secs(1)).unwrap(),
        "/runner/tap"
    );
}

#[test]
fn ios_device_refreshes_screen_metrics_after_rotation() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!("ws://{}", listener.local_addr().unwrap());
    let (_, requests) = start_rpc_runner_with_listener(listener);
    let device = IosDevice::with_host(
        "ios-local-001",
        Arc::new(RotatingRunnerHost {
            endpoint,
            attachments: AtomicUsize::new(0),
        }),
    )
    .unwrap();

    device.tap(500, 500).unwrap();
    device.tap(500, 500).unwrap();

    let portrait = requests.recv_timeout(Duration::from_secs(1)).unwrap();
    let landscape = requests.recv_timeout(Duration::from_secs(1)).unwrap();
    assert_eq!(portrait["params"]["x"], 0.5);
    assert_eq!(portrait["params"]["y"], 0.25);
    assert_eq!(landscape["params"]["x"], 0.25);
    assert_eq!(landscape["params"]["y"], 0.5);
}

#[test]
fn ios_tree_points_are_exposed_as_trait_pixels() {
    let (host, requests) = start_rpc_runner();
    let device = IosDevice::with_host("ios-local-001", Arc::new(host)).unwrap();

    let tree = device.get_control_tree().unwrap();
    let request = requests.recv_timeout(Duration::from_secs(1)).unwrap();
    assert_eq!(request["method"], "/runner/getUITree");
    assert_eq!(tree.r#ref, "@e1");
    assert_eq!(tree.bounds.unwrap().w, 1_000);
    assert_eq!(tree.bounds.unwrap().h, 2_000);
    assert_eq!(tree.children[0].r#ref, "@e2");
    assert_eq!(
        tree.children[0].resource_id.as_deref(),
        Some("submit-button")
    );
    assert_eq!(tree.children[0].text.as_deref(), Some("Submit"));
    assert_eq!(tree.children[0].bounds.unwrap().x, 20);
    assert_eq!(tree.children[0].bounds.unwrap().y, 40);
    assert_eq!(tree.children[0].bounds.unwrap().w, 200);
    assert_eq!(tree.children[0].bounds.unwrap().h, 80);
    assert_eq!(tree.children[0].checked, None);
    assert_eq!(tree.children[1].checked, Some(true));
}

#[test]
fn ios_android_only_verbs_return_structured_unsupported_json() {
    let (host, _requests) = start_rpc_runner();
    let device = IosDevice::with_host("ios-local-001", Arc::new(host)).unwrap();
    assert_eq!(device.platform(), Platform::Ios);

    for value in [
        run_shell(&device, "id"),
        run_push(&device, "local", "/remote"),
        run_pull(&device, "/remote", "local"),
    ] {
        assert_eq!(value["success"], false, "{value}");
        assert_eq!(value["code"], "unsupported", "{value}");
        assert!(value["error"].as_str().unwrap().contains("iOS"), "{value}");
    }
}

#[test]
fn host_only_and_unsupported_verbs_do_not_require_a_running_runner() {
    let installs = Arc::new(Mutex::new(Vec::new()));
    let host = RunnerUnavailableHost {
        installs: installs.clone(),
    };
    let device = IosDevice::with_host("ios-local-001", Arc::new(host)).unwrap();

    device.install_app("Demo.ipa").unwrap();
    assert_eq!(installs.lock().as_slice(), ["Demo.ipa"]);
    assert!(matches!(
        device.shell("id"),
        Err(DeviceError::Unsupported(_))
    ));
    assert!(device
        .tap(1, 1)
        .unwrap_err()
        .to_string()
        .contains("unavailable"));
}

#[test]
fn ios_readiness_explicitly_attaches_the_lazy_runner() {
    let (host, _requests) = start_rpc_runner();
    let attachments = host.attachments.clone();
    let device = IosDevice::with_host("ios-local-001", Arc::new(host)).unwrap();
    assert_eq!(*attachments.lock(), 0);

    device.ensure_ready().unwrap();

    assert_eq!(*attachments.lock(), 1);
}

#[test]
fn ios_keyframe_record_payload_requires_annex_b_sps_pps_and_idr() {
    let annex_b = [
        0, 0, 0, 1, 0x67, 0x64, 0, 0x1f, // SPS
        0, 0, 0, 1, 0x68, 0xee, 0x3c, 0x80, // PPS
        0, 0, 0, 1, 0x65, 0x88, 0x84, // IDR
    ];
    let payload = encode_video_frame(
        FrameFlags::KEY_FRAME | FrameFlags::CODEC_CONFIG,
        42_000,
        &annex_b,
    );
    let frame = validate_ios_video_frame(&payload).unwrap();
    assert_eq!(frame.pts_us, 42_000);

    let invalid = encode_video_frame(FrameFlags::KEY_FRAME, 1, &[0, 0, 1, 0x65]);
    assert!(validate_ios_video_frame(&invalid)
        .unwrap_err()
        .contains("SPS/PPS"));
}

#[test]
fn ios_video_subscription_forwards_runner_frames_and_keyframe_requests() {
    let (host, commands) = start_video_runner();
    let device = IosDevice::with_host("ios-local-001", Arc::new(host)).unwrap();
    let frames = device.subscribe_video().unwrap();
    device.stream_start().unwrap();

    let payload = frames.recv_timeout(Duration::from_secs(2)).unwrap();
    assert_eq!(validate_ios_video_frame(&payload).unwrap().pts_us, 1_000);
    device.request_keyframe().unwrap();

    let mut observed = Vec::new();
    while let Ok(command) = commands.recv_timeout(Duration::from_secs(1)) {
        observed.push(command);
        if observed.iter().any(|command| command == "request_keyframe") {
            break;
        }
    }
    assert!(observed.iter().any(|command| command == "start"));
    assert!(observed.iter().any(|command| command == "request_keyframe"));
    device.stream_stop().unwrap();
    assert_eq!(
        commands.recv_timeout(Duration::from_secs(1)).unwrap(),
        "stop"
    );
}

#[test]
fn dropping_ios_device_stops_video_worker_and_releases_host_stack() {
    let (host, _requests) = start_rpc_runner();
    let host = Arc::new(host);
    let weak_host = Arc::downgrade(&host);
    let device = IosDevice::with_host("ios-local-001", host.clone()).unwrap();
    drop(host);
    let _frames = device.subscribe_video().unwrap();
    drop(device);

    for _ in 0..40 {
        if weak_host.upgrade().is_none() {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(
        weak_host.upgrade().is_none(),
        "video worker retained IosHostStack after IosDevice was dropped"
    );
}

#[test]
fn ios_runner_endpoint_must_be_loopback() {
    let host = LocalRunnerHost {
        endpoint: "ws://example.com:8100".into(),
        attachments: Arc::new(Mutex::new(0)),
    };

    let device = IosDevice::with_host("ios-remote-001", Arc::new(host)).unwrap();
    let error = device
        .tap(1, 1)
        .expect_err("remote Runner endpoint must be rejected on first Runner operation");
    assert!(error.to_string().contains("loopback"), "{error}");
}

#[test]
fn ios_runner_endpoint_supports_ipv6_loopback() {
    let Ok(listener) = TcpListener::bind("[::1]:0") else {
        return;
    };
    let (host, requests) = start_rpc_runner_with_listener(listener);
    let device = IosDevice::with_host("ios-ipv6-001", Arc::new(host)).unwrap();

    device.tap(500, 500).unwrap();

    let request = requests.recv_timeout(Duration::from_secs(1)).unwrap();
    assert_eq!(request["method"], "/runner/tap");
}
