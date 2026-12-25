use tokio::net::TcpListener;

use super::*;

fn mux(udid: &str, device_id: u32) -> UsbmuxdDevice {
    UsbmuxdDevice {
        connection_type: Connection::Usb,
        udid: udid.into(),
        device_id,
    }
}

fn iphone(udid: &str, trust: Trust) -> DeviceSummary {
    DeviceSummary {
        id: udid.into(),
        trust,
        ..demo_phone()
    }
}

fn ids(list: &[DeviceSummary]) -> Vec<&str> {
    list.iter().map(|device| device.id.as_str()).collect()
}

/// Runs the merge loop. The fake phones answer after 10 ms.
fn start(
    answer: impl Fn(UsbmuxdDevice) -> DeviceSummary + Send + Sync + 'static,
) -> (
    mpsc::UnboundedSender<Change>,
    watch::Receiver<Vec<DeviceSummary>>,
) {
    start_slow(Duration::from_millis(10), answer)
}

/// What a phone answers is settled when it is asked.
fn start_slow(
    delay: Duration,
    answer: impl Fn(UsbmuxdDevice) -> DeviceSummary + Send + Sync + 'static,
) -> (
    mpsc::UnboundedSender<Change>,
    watch::Receiver<Vec<DeviceSummary>>,
) {
    let (changes, inbox) = mpsc::unbounded_channel();
    let (list, receiver) = watch::channel(Vec::new());
    let describe = move |device| {
        let summary = answer(device);
        async move {
            sleep(delay).await;
            summary
        }
    };
    tokio::spawn(async move { merge(inbox, &list, describe).await });
    (changes, receiver)
}

#[tokio::test(start_paused = true)]
async fn phones_and_android_devices_share_one_list() {
    let (changes, list) = start(|device| iphone(&device.udid, Trust::Trusted));
    let line = DeviceLine {
        serial: "a1".into(),
        state: "device".into(),
        extras: String::new(),
    };
    changes
        .send(Change::Android(vec![android_summary(&line)]))
        .unwrap();
    changes.send(Change::Attached(mux("w-one", 1))).unwrap();
    changes.send(Change::Attached(mux("w-two", 2))).unwrap();
    // usbmuxd may replay what the first listing already had.
    changes.send(Change::Attached(mux("w-one", 1))).unwrap();
    sleep(Duration::from_millis(50)).await;
    assert_eq!(ids(&list.borrow()), ["w-one", "w-two", "a1"]);
    changes.send(Change::Android(vec![])).unwrap();
    changes.send(Change::Detached(1)).unwrap();
    sleep(Duration::from_secs(2)).await;
    assert_eq!(ids(&list.borrow()), ["w-two"]);
}

#[tokio::test(start_paused = true)]
async fn network_phones_are_not_listed() {
    let (changes, list) = start(|device| iphone(&device.udid, Trust::Trusted));
    let address = Connection::Network([127, 0, 0, 1].into());
    let wireless = UsbmuxdDevice {
        connection_type: address,
        ..mux("w-air", 5)
    };
    changes.send(Change::Attached(wireless)).unwrap();
    sleep(Duration::from_secs(1)).await;
    assert!(list.borrow().is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_short_usb_dropout_does_not_change_the_list() {
    let (changes, mut list) = start(|device| iphone(&device.udid, Trust::Trusted));
    changes.send(Change::Attached(mux("w-dropout", 1))).unwrap();
    sleep(Duration::from_millis(50)).await;
    list.borrow_and_update();
    changes.send(Change::Detached(1)).unwrap();
    sleep(Duration::from_millis(500)).await;
    changes.send(Change::Attached(mux("w-dropout", 2))).unwrap();
    sleep(Duration::from_secs(5)).await;
    assert!(!list.has_changed().unwrap());
    // The old id is gone. Only the new one counts now.
    changes.send(Change::Detached(1)).unwrap();
    sleep(Duration::from_secs(5)).await;
    assert_eq!(ids(&list.borrow()), ["w-dropout"]);
    changes.send(Change::Detached(2)).unwrap();
    sleep(Duration::from_secs(2)).await;
    assert!(list.borrow().is_empty());
}

#[tokio::test(start_paused = true)]
async fn losing_usbmuxd_empties_the_list_and_a_restart_fills_it() {
    let (changes, list) = start(|device| iphone(&device.udid, Trust::Trusted));
    changes.send(Change::Attached(mux("w-restart", 7))).unwrap();
    sleep(Duration::from_millis(50)).await;
    changes.send(Change::UsbLost).unwrap();
    sleep(Duration::from_secs(2)).await;
    assert!(list.borrow().is_empty());
    changes.send(Change::Attached(mux("w-restart", 1))).unwrap();
    sleep(Duration::from_millis(50)).await;
    assert_eq!(ids(&list.borrow()), ["w-restart"]);
}

#[tokio::test(start_paused = true)]
async fn listening_again_backs_off_and_recovers() {
    let (changes, mut inbox) = mpsc::unbounded_channel();
    let start = Instant::now();
    let tries = std::sync::Mutex::new(Vec::new());
    let listen = || {
        let round = {
            let mut tries = tries.lock().unwrap();
            tries.push(start.elapsed().as_millis());
            tries.len()
        };
        async move {
            if round == 7 {
                sleep(Duration::from_secs(60)).await;
            }
            Err(IdeviceError::Timeout)
        }
    };
    let _ = timeout(Duration::from_secs(93), follow_usb(&changes, listen)).await;
    let tries = tries.into_inner().unwrap();
    let pauses: Vec<u128> = tries.windows(2).map(|pair| pair[1] - pair[0]).collect();
    // The seventh connection held for a minute, so the next pause is short again.
    assert_eq!(
        pauses,
        [500, 1000, 2000, 4000, 8000, 8000, 60_500, 1000, 2000, 4000]
    );
    assert!(matches!(inbox.recv().await, Some(Change::UsbLost)));
}

#[tokio::test(start_paused = true)]
async fn an_untrusted_phone_is_asked_again_until_trusted() {
    let asked = std::sync::atomic::AtomicU32::new(0);
    let (changes, list) = start(move |device| {
        let round = asked.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        assert!(round <= 2, "asked although trusted");
        iphone(
            &device.udid,
            if round < 2 {
                Trust::Untrusted
            } else {
                Trust::Trusted
            },
        )
    });
    changes.send(Change::Attached(mux("w-trust", 1))).unwrap();
    sleep(Duration::from_millis(50)).await;
    assert_eq!(list.borrow()[0].trust, Trust::Untrusted);
    sleep(Duration::from_secs(30)).await;
    assert_eq!(list.borrow()[0].trust, Trust::Trusted);
}

#[tokio::test(start_paused = true)]
async fn pairing_progress_shows_until_trusted() {
    let trusted = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let phone = trusted.clone();
    let (changes, list) = start(move |device| {
        let trusted = phone.load(std::sync::atomic::Ordering::Relaxed);
        iphone(
            &device.udid,
            if trusted {
                Trust::Trusted
            } else {
                Trust::Untrusted
            },
        )
    });
    changes.send(Change::Attached(mux("w-pairing", 1))).unwrap();
    sleep(Duration::from_millis(50)).await;
    for step in [Trust::Pending, Trust::Denied] {
        set_progress("w-pairing", Some(step));
        sleep(Duration::from_millis(50)).await;
        assert_eq!(list.borrow()[0].trust, step);
    }
    trusted.store(true, std::sync::atomic::Ordering::Relaxed);
    set_progress("w-pairing", None);
    sleep(Duration::from_millis(50)).await;
    assert_eq!(list.borrow()[0].trust, Trust::Trusted);
}

/// Whenever the answer comes, also while the list is still asking about the time before it.
#[tokio::test(start_paused = true)]
async fn a_finished_pairing_goes_straight_to_trusted() {
    const ANSWER: Duration = Duration::from_millis(300);
    for n in 1..=RECHECK.as_millis() as u64 / 100 {
        let udid = format!("w-paired-{n}");
        let paired = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let phone = paired.clone();
        let (changes, list) = start_slow(ANSWER, move |device| {
            let paired = phone.load(std::sync::atomic::Ordering::Relaxed);
            let trust = if paired {
                Trust::Trusted
            } else {
                Trust::Untrusted
            };
            iphone(&device.udid, trust)
        });
        changes.send(Change::Attached(mux(&udid, 1))).unwrap();
        sleep(ANSWER * 2).await;
        set_progress(&udid, Some(Trust::Pending));
        sleep(Duration::from_millis(100 * n)).await;
        paired.store(true, std::sync::atomic::Ordering::Relaxed);
        crate::pair::finished(&udid, Trust::Trusted);
        let mut waited = Duration::ZERO;
        while list.borrow()[0].trust != Trust::Trusted {
            assert_eq!(list.borrow()[0].trust, Trust::Pending, "after {waited:?}");
            assert!(waited < RECHECK * 2, "never trusted");
            sleep(Duration::from_millis(10)).await;
            waited += Duration::from_millis(10);
        }
        assert!(!progress().borrow().contains_key(&udid));
    }
}

#[test]
fn an_unreachable_phone_keeps_what_is_known() {
    let mut registry = Registry::default();
    let now = Instant::now();
    assert!(
        registry
            .apply(Change::Attached(mux("w-known", 1)), now)
            .is_some()
    );
    assert!(
        registry.list(&HashMap::new()).is_empty(),
        "nothing to show yet"
    );
    registry.described(1, iphone("w-known", Trust::Trusted));
    let silent = DeviceSummary {
        name: "iPhone".into(),
        os_version: String::new(),
        ..iphone("w-known", Trust::Unknown)
    };
    registry.described(1, silent.clone());
    assert_eq!(
        registry.list(&HashMap::new()),
        [iphone("w-known", Trust::Trusted)]
    );
    registry.described(
        1,
        DeviceSummary {
            trust: Trust::Locked,
            ..silent
        },
    );
    assert_eq!(
        registry.list(&HashMap::new()),
        [iphone("w-known", Trust::Locked)]
    );
}

#[test]
fn an_answer_for_an_old_connection_is_ignored() {
    let mut registry = Registry::default();
    let now = Instant::now();
    registry.apply(Change::Attached(mux("w-old", 1)), now);
    registry.apply(Change::Detached(1), now);
    assert!(
        registry
            .apply(Change::Attached(mux("w-old", 2)), now)
            .is_some()
    );
    registry.described(1, iphone("w-old", Trust::Trusted));
    assert!(registry.list(&HashMap::new()).is_empty());
}

#[test]
fn version_support() {
    let cases = [
        ("27", Support::Supported),
        ("27.0", Support::Supported),
        ("27.3.1", Support::Supported),
        ("28.1", Support::Supported),
        ("26.9", Support::Supported),
        ("18.0", Support::Supported),
        ("17.9.9", Support::Unverified),
        ("", Support::Unverified),
        ("beta", Support::Unverified),
        ("-27", Support::Unverified),
        ("99999999999.1", Support::Unverified),
    ];
    for (version, support) in cases {
        assert_eq!(support_for(version), support, "{version:?}");
    }
}

#[test]
fn unknown_models_have_no_marketing_name() {
    assert_eq!(marketing_name("iPhone14,8"), Some("iPhone 14 Plus"));
    assert_eq!(marketing_name("iPhone99,1"), None);
    assert_eq!(marketing_name(""), None);
}

#[test]
fn simulated_list_is_there_at_once() {
    for (platform, name) in [
        (Platform::Ios, "Demo iPhone"),
        (Platform::Android, "Demo Android"),
    ] {
        let list = DeviceWatcher::simulated(platform);
        assert!(list.has_changed().unwrap(), "the sender must stay alive");
        let devices = list.borrow();
        assert_eq!(devices.len(), 1);
        assert_eq!((devices[0].platform, &*devices[0].name), (platform, name));
        assert_eq!(
            (devices[0].support, devices[0].trust),
            (Support::Supported, Trust::Trusted)
        );
    }
}

/// A server on this machine that answers one request.
async fn fake_adb(reply: &'static [u8]) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut request = [0u8; 18];
        stream.read_exact(&mut request).await.unwrap();
        assert_eq!(&request, b"000ehost:devices-l");
        stream.write_all(reply).await.unwrap();
    });
    port
}

#[tokio::test]
async fn lists_what_the_adb_server_knows() {
    let port = fake_adb(
        b"OKAY006eA1 device product:p1 model:Pixel_9 device:d1\n\
          B2 unauthorized usb:1-1\n\
          C3 offline product:p3 model:X device:d3 transport:9\n",
    )
    .await;
    let devices = list_android(("127.0.0.1", port)).await.unwrap();
    assert_eq!(ids(&devices), ["A1", "B2", "C3"]);
    assert_eq!(
        (devices[0].name.as_str(), devices[0].product_type.as_str()),
        ("Pixel 9", "p1")
    );
    let trust: Vec<Trust> = devices.iter().map(|d| d.trust).collect();
    assert_eq!(trust, [Trust::Trusted, Trust::Untrusted, Trust::Unknown]);
    assert!(devices.iter().all(|d| d.support == Support::Unverified));
    assert_eq!(devices[1].model, "Android");
}

#[tokio::test]
async fn a_bad_or_absent_adb_server_is_an_error() {
    let port = fake_adb(b"FAIL0003bad").await;
    assert!(list_android(("127.0.0.1", port)).await.is_err());
    let port = fake_adb(b"OKAYzzzz").await;
    assert!(list_android(("127.0.0.1", port)).await.is_err());
    let unused = TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    assert!(list_android(("127.0.0.1", unused)).await.is_err());
}

#[test]
fn android_says_how_far_it_is_supported() {
    let facts = |answer| AndroidFacts::parse(answer).unwrap();
    let known = facts("13\n33\nMy Phone\n");
    assert_eq!((known.release.as_str(), known.sdk), ("13", 33));
    assert_eq!(known.name.as_deref(), Some("My Phone"));
    assert_eq!(known.support(), Support::Supported);
    assert_eq!(facts("16\r\n36\r\nnull\r\n").support(), Support::Unverified);
    assert_eq!(facts("16\r\n36\r\nnull\r\n").name, None);
    assert_eq!(facts("8.0.0\n26\n").support(), Support::Unverified);
    assert_eq!(facts("7.1.2\n25\n").support(), Support::Planned);
    for nothing in ["", "13", "13\n\n", "error: closed\nx\n"] {
        assert!(AndroidFacts::parse(nothing).is_none(), "{nothing:?}");
    }
}

#[tokio::test]
async fn a_phone_that_did_not_answer_is_asked_again_and_not_called_too_old() {
    let line = DeviceLine {
        serial: "DEMO-1".into(),
        state: "device".into(),
        extras: String::new(),
    };
    let nobody = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = nobody.local_addr().unwrap().port();
    drop(nobody);
    let mut known = HashMap::new();
    let mut device = android_summary(&line);
    describe_android(("127.0.0.1", port), &mut device, &mut known).await;
    assert_eq!(
        (device.support, device.trust),
        (Support::Unverified, Trust::Unknown)
    );
    assert!(known.is_empty());
}
