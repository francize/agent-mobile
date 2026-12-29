use super::*;

/// A phone whose touch services appear `after_put` looks after the image is on it.
#[derive(Default)]
struct Pretended {
    steps: Vec<String>,
    takes_touches: bool,
    after_put: Option<u32>,
    signatures: u8,
    fails: Option<(&'static str, SetupError)>,
}

impl Pretended {
    fn ready_after(looks: u32) -> Self {
        Self {
            after_put: Some(looks),
            ..Self::default()
        }
    }

    fn step(&mut self, name: impl Into<String>) -> Result<(), Refusal> {
        let name = name.into();
        let fails = self.fails.filter(|(step, _)| name.starts_with(step));
        self.steps.push(name);
        fails.map_or(Ok(()), |(step, error)| {
            Err(Refusal {
                error,
                detail: step.into(),
            })
        })
    }

    fn was_put(&self) -> bool {
        self.steps.iter().any(|step| step.starts_with("put"))
    }
}

impl Target for Pretended {
    async fn takes_touches(&mut self) -> Result<bool, Refusal> {
        if self.was_put() {
            match &mut self.after_put {
                Some(0) => self.takes_touches = true,
                Some(looks) => *looks -= 1,
                None => {}
            }
        }
        Ok(self.takes_touches)
    }

    async fn sign(&mut self) -> Result<Signature, Refusal> {
        self.step("sign")?;
        self.signatures += 1;
        Ok(vec![self.signatures])
    }

    async fn remove(&mut self) -> Result<(), Refusal> {
        self.step("remove")
    }

    async fn put(&mut self, signature: Signature) -> Result<(), Refusal> {
        self.step(format!("put {}", signature[0]))
    }
}

#[tokio::test(start_paused = true)]
async fn a_missing_image_is_signed_and_put_on_the_phone() {
    let mut phone = Pretended::ready_after(0);
    assert_eq!(install(&mut phone, false).await, Ok(()));
    assert_eq!(phone.steps, ["sign", "put 1"]);
}

#[tokio::test(start_paused = true)]
async fn a_phone_that_takes_touches_by_now_is_left_alone() {
    for replace in [false, true] {
        let mut phone = Pretended {
            takes_touches: true,
            ..Pretended::default()
        };
        assert_eq!(install(&mut phone, replace).await, Ok(()));
        assert!(phone.steps.is_empty(), "{:?}", phone.steps);
    }
}

#[tokio::test(start_paused = true)]
async fn an_old_image_goes_only_after_apple_has_signed_the_new_one() {
    let mut phone = Pretended::ready_after(0);
    assert_eq!(install(&mut phone, true).await, Ok(()));
    assert_eq!(phone.steps, ["sign", "remove", "sign", "put 2"]);

    let mut offline = Pretended {
        fails: Some(("sign", SetupError::Signing)),
        ..Pretended::default()
    };
    let refusal = install(&mut offline, true).await.unwrap_err();
    assert_eq!(refusal.error, SetupError::Signing);
    assert_eq!(offline.steps, ["sign"], "the old image stays");
}

#[tokio::test(start_paused = true)]
async fn a_failed_step_is_the_last_one() {
    let cases: [(_, &[&str]); 2] = [
        ("remove", &["sign", "remove"]),
        ("put", &["sign", "remove", "sign", "put 2"]),
    ];
    for (step, steps) in cases {
        let mut phone = Pretended {
            fails: Some((step, SetupError::Locked)),
            ..Pretended::default()
        };
        let refusal = install(&mut phone, true).await.unwrap_err();
        assert_eq!(refusal.error, SetupError::Locked, "{step}");
        assert_eq!(phone.steps, steps);
    }
}

#[tokio::test(start_paused = true)]
async fn it_is_installed_once_the_phone_takes_touches() {
    let start = Instant::now();
    let mut slow = Pretended::ready_after(6);
    assert_eq!(install(&mut slow, false).await, Ok(()));
    assert_eq!(start.elapsed(), SERVICES_PAUSE * 6);

    let start = Instant::now();
    let mut never = Pretended::default();
    let refusal = install(&mut never, false).await.unwrap_err();
    assert_eq!(refusal.error, SetupError::Other);
    let waited = start.elapsed();
    assert!(
        waited > SERVICES_START - SERVICES_PAUSE * 2 && waited <= SERVICES_START,
        "{waited:?}"
    );
}

#[test]
fn reasons_become_what_the_user_can_do_about_them() {
    use Unavailable::*;
    let cases = [
        (Locked, SetupError::Locked, SetupError::Locked),
        (DeviceGone, SetupError::DeviceGone, SetupError::DeviceGone),
        (Error, SetupError::Other, SetupError::Signing),
        (Busy, SetupError::Other, SetupError::Signing),
        (Untrusted, SetupError::Other, SetupError::Signing),
    ];
    for (reason, anywhere, while_signing) in cases {
        let failure = || Failure {
            reason,
            detail: "stage: why".into(),
            transient: false,
        };
        assert_eq!(Refusal::from(failure()).error, anywhere, "{reason:?}");
        let signing = Refusal::signing(failure());
        assert_eq!(signing.error, while_signing, "{reason:?}");
        assert_eq!(signing.detail, "stage: why");
    }
}

fn dictionary(pairs: &[(&str, plist::Value)]) -> plist::Dictionary {
    let pairs = pairs.iter().map(|(k, v)| (k.to_string(), v.clone()));
    pairs.collect()
}

fn part(path: &str) -> plist::Value {
    dictionary(&[("Info", dictionary(&[("Path", path.into())]).into())]).into()
}

/// The cryptex comes first, so that it has to be passed over.
fn build_manifest(dmg: &str, trust_cache: &str) -> plist::Dictionary {
    let cryptex = dictionary(&[("Cryptex1,GenericDmg", part("cryptex.dmg"))]);
    let personalized = dictionary(&[
        ("PersonalizedDMG", part(dmg)),
        ("LoadableTrustCache", part(trust_cache)),
    ]);
    let identities = [cryptex, personalized]
        .map(|manifest| dictionary(&[("Manifest", manifest.into())]).into())
        .to_vec();
    dictionary(&[("BuildIdentities", plist::Value::Array(identities))])
}

#[tokio::test]
async fn files_are_found_through_the_manifest_in_both_layouts() {
    let layouts = [
        ("1.dmg", "Firmware/1.dmg.trustcache"),
        ("Image.dmg", "Image.dmg.trustcache"),
    ];
    for (dmg, trust_cache) in layouts {
        let folder = tempfile::tempdir().unwrap();
        let dir = folder.path();
        std::fs::create_dir(dir.join("Firmware")).unwrap();
        let manifest = plist::Value::from(build_manifest(dmg, trust_cache));
        manifest
            .to_file_xml(dir.join("BuildManifest.plist"))
            .unwrap();
        std::fs::write(dir.join(dmg), "image").unwrap();
        assert!(Personalized::load(dir).await.is_err(), "half of the files");
        std::fs::write(dir.join(trust_cache), "trusted").unwrap();
        let image = Personalized::load(dir).await.unwrap();
        assert_eq!(
            (&*image.dmg, &*image.trust_cache),
            (&b"image"[..], &b"trusted"[..])
        );
    }
    assert!(Personalized::load(Path::new("/nowhere")).await.is_err());
}

#[test]
fn the_ticket_is_found_under_either_name() {
    let data = |bytes: &[u8]| plist::Value::Data(bytes.to_vec());
    let both = [
        ("ApImg4Ticket", data(b"old")),
        ("Cryptex1,Ticket", data(b"new")),
    ];
    assert_eq!(ticket(dictionary(&both).into()), Some(b"new".to_vec()));
    assert_eq!(ticket(dictionary(&both[..1]).into()), Some(b"old".to_vec()));
    assert_eq!(
        ticket(dictionary(&[("Cryptex1,Ticket", "text".into())]).into()),
        None
    );
    assert_eq!(ticket("no dictionary".into()), None);
}

#[test]
fn versions_have_a_major_part() {
    let versions = [
        ("27.3.1", Some(27)),
        ("18", Some(18)),
        ("", None),
        ("beta", None),
    ];
    for (text, major) in versions {
        assert_eq!(major_version(text), major, "{text}");
    }
}

#[test]
fn cache_miss_permits_a_signing_request_only_with_consent() {
    for allow in [true, false] {
        assert_eq!(cached_ticket(Ok(vec![1]), allow).unwrap(), Some(vec![1]));
        for result in [Ok(vec![]), Err(IdeviceError::NotFound)] {
            assert_eq!(matches!(cached_ticket(result, allow), Ok(None)), allow);
        }
    }
}
