//! Puts Apple's developer disk image on an iPhone, only ever on an explicit click. The services
//! that take touches are part of it. Apple signs it for one phone, so its server is asked.

use std::path::Path;
use std::time::Duration;

use idevice::amfi::AmfiClient;
use idevice::cryptexd::{Cryptex1Assets, CryptexdClient, CryptexdError};
use idevice::lockdown::LockdownClient;
use idevice::provider::UsbmuxdProvider;
use idevice::rsd::RsdHandshake;
use idevice::tcp::handle::AdapterHandle;
use idevice::tss::TSSRequest;
use idevice::{IdeviceError, IdeviceService, RsdService};
use sha2::{Digest, Sha384};
use tokio::time::{Instant, sleep};

use crate::cryptex::Installer;
use crate::lease::Lease;
use crate::tunnel::{
    DeveloperImage, Failure, LONG, SHORT, Stream, attach, connect_mounter, find_image,
    find_usb_device, has_touch_services, open_tunnel, provider, stage,
};
use crate::types::{SetupError, Unavailable};

/// From here on the image is installed as a cryptex. It fits every phone and survives a restart.
/// The older form names the phones it is for and is gone after a restart.
const CRYPTEX_SINCE: u32 = 27;
const SIGNING: Duration = Duration::from_secs(30);
/// 20 MB over USB. cryptexd can fail without ever answering.
const TRANSFER: Duration = Duration::from_secs(90);
/// The services start a moment after the image is there.
const SERVICES_START: Duration = Duration::from_secs(15);
const SERVICES_PAUSE: Duration = Duration::from_millis(500);

const MOUNT_PATH: &str = "/System/Developer";
const DDI_CRYPTEX: &str = "com.apple.MobileAsset.DDI";
/// What the image mounter calls the older form, when asked for a signature and when mounting.
const PERSONALIZED: (&str, &str) = ("DeveloperDiskImage", "Personalized");

type Signature = Vec<u8>;

/// Installs the image in `dir`, which has the layout of Xcode's `Restore` folder. `replace` first
/// takes away the one that is there, which interrupts whoever uses it.
pub async fn install_image(udid: &str, dir: &Path, replace: bool) -> Result<(), SetupError> {
    setup_image(udid, dir, replace, true).await
}

/// Mount a personalized image using only a signature already held by the phone.
/// Never request a new signature or remove an existing image.
pub async fn install_cached_image(udid: &str, dir: &Path) -> Result<(), SetupError> {
    setup_image(udid, dir, false, false).await
}

async fn setup_image(
    udid: &str,
    dir: &Path,
    replace: bool,
    allow_apple: bool,
) -> Result<(), SetupError> {
    let work = async {
        let _lease = Lease::acquire(udid).map_err(Failure::from)?;
        let mut iphone = Iphone::find(udid, dir, allow_apple).await?;
        install(&mut iphone, replace).await
    };
    work.await.map_err(|refusal: Refusal| refusal.report())
}

/// iOS hides the switch until a developer tool asks for it. This never turns it on.
pub async fn reveal_developer_mode(udid: &str) -> Result<(), SetupError> {
    let work = async {
        let device = stage("usbmuxd", SHORT, find_usb_device(udid)).await?;
        let provider = provider(&device);
        stage("developer mode option", LONG, async {
            let mut amfi = AmfiClient::connect(&provider).await?;
            amfi.reveal_developer_mode_option_in_ui().await
        })
        .await
    };
    work.await
        .map_err(|failure| Refusal::from(failure).report())
}

/// Never contains the UDID.
#[derive(Debug, PartialEq)]
struct Refusal {
    error: SetupError,
    detail: String,
}

impl Refusal {
    fn report(self) -> SetupError {
        tracing::warn!(detail = self.detail, "iPhone setup failed");
        self.error
    }

    /// Whatever is not the phone's fault is the server's or the network's.
    fn signing(failure: Failure) -> Self {
        let refusal = Self::from(failure);
        match refusal.error {
            SetupError::Other => Self {
                error: SetupError::Signing,
                ..refusal
            },
            _ => refusal,
        }
    }
}

impl From<Failure> for Refusal {
    fn from(failure: Failure) -> Self {
        let error = match failure.reason {
            Unavailable::Locked => SetupError::Locked,
            Unavailable::DeviceGone => SetupError::DeviceGone,
            _ => SetupError::Other,
        };
        Self {
            error,
            detail: failure.detail,
        }
    }
}

/// What the order of the steps depends on. The tests put a pretended phone here.
trait Target {
    async fn takes_touches(&mut self) -> Result<bool, Refusal>;
    async fn sign(&mut self) -> Result<Signature, Refusal>;
    async fn remove(&mut self) -> Result<(), Refusal>;
    async fn put(&mut self, signature: Signature) -> Result<(), Refusal>;
}

async fn install(target: &mut impl Target, replace: bool) -> Result<(), Refusal> {
    // Xcode may have been faster.
    if target.takes_touches().await? {
        return Ok(());
    }
    let mut signature = target.sign().await?;
    if replace {
        // Only now, or a phone without a network would be left with no image at all.
        target.remove().await?;
        // The phone may ask for another nonce afterwards.
        signature = target.sign().await?;
    }
    target.put(signature).await?;
    let deadline = Instant::now() + SERVICES_START;
    loop {
        // A phone that is busy starting services may also refuse a tunnel.
        let refusal = match target.takes_touches().await {
            Ok(true) => return Ok(()),
            Ok(false) => Refusal {
                error: SetupError::Other,
                detail: "the installed image offers no touch service".into(),
            },
            Err(refusal) => refusal,
        };
        if Instant::now() + SERVICES_PAUSE > deadline {
            return Err(refusal);
        }
        sleep(SERVICES_PAUSE).await;
    }
}

struct Iphone {
    allow_apple: bool,
    provider: UsbmuxdProvider,
    tunnel: Option<(AdapterHandle, RsdHandshake)>,
    image: Image,
}

enum Image {
    Cryptex(Box<Cryptex1Assets>),
    Personalized(Personalized),
}

/// The older form.
struct Personalized {
    dmg: Vec<u8>,
    trust_cache: Vec<u8>,
    build_manifest: plist::Dictionary,
}

fn cached_ticket(
    result: Result<Signature, IdeviceError>,
    allow_apple: bool,
) -> Result<Option<Signature>, IdeviceError> {
    match result {
        Ok(signature) if !signature.is_empty() => Ok(Some(signature)),
        _ if allow_apple => Ok(None),
        Ok(_) => Err(IdeviceError::NotFound),
        Err(e) => Err(e),
    }
}

impl Iphone {
    async fn find(udid: &str, dir: &Path, allow_apple: bool) -> Result<Self, Refusal> {
        let device = stage("usbmuxd", SHORT, find_usb_device(udid)).await?;
        let provider = provider(&device);
        let version = stage(
            "iOS version",
            LONG,
            lockdown_value(&provider, "ProductVersion"),
        );
        let version = version.await?;
        let major = version.as_string().and_then(major_version);
        let image = stage("image files", LONG, async {
            if major.is_none_or(|major| major >= CRYPTEX_SINCE) {
                let assets = Cryptex1Assets::load(dir).await?;
                return Ok(Image::Cryptex(Box::new(assets)));
            }
            Ok(Image::Personalized(Personalized::load(dir).await?))
        });
        Ok(Self {
            image: image.await?,
            allow_apple,
            provider,
            tunnel: None,
        })
    }

    /// The service list belongs to one tunnel and never changes, so a new list is a new tunnel.
    async fn open(&mut self) -> Result<&mut (AdapterHandle, RsdHandshake), Failure> {
        self.tunnel = None;
        let tunnel = open_tunnel(&self.provider).await?;
        Ok(self.tunnel.insert(tunnel))
    }

    /// cryptexd answers one question per connection.
    async fn cryptexd(&mut self) -> Result<CryptexdClient<Stream>, IdeviceError> {
        let (adapter, services) = self.tunnel.as_mut().ok_or(IdeviceError::ServiceNotFound)?;
        attach(adapter, services).await
    }

    async fn sign_cryptex(
        &mut self,
        identity: &plist::Dictionary,
        nonce_domain: u64,
    ) -> Result<Signature, IdeviceError> {
        let chip = self.cryptexd().await?;
        let chip = chip.read_personalization_identifiers().await?;
        let nonce = self.cryptexd().await?.cryptex_nonce(nonce_domain).await?;
        let mut request = TSSRequest::new();
        request.add_cryptex1_tags(identity, &chip, &nonce)?;
        ticket(request.send().await?).ok_or(CryptexdError::MissingField("Cryptex1,Ticket").into())
    }

    /// The phone keeps the signature of an image it has had before.
    async fn sign_personalized(&self, image: &Personalized) -> Result<Signature, IdeviceError> {
        let hash = Sha384::digest(&image.dmg).to_vec();
        let mut mounter = connect_mounter(&self.provider).await?;
        let kept = mounter.query_personalization_manifest(PERSONALIZED.0, hash);
        if let Some(signature) = cached_ticket(kept.await, self.allow_apple)? {
            return Ok(signature);
        }
        let chip = lockdown_value(&self.provider, "UniqueChipID").await?;
        let chip = chip.as_unsigned_integer().ok_or_else(|| {
            IdeviceError::UnexpectedResponse("the chip ID is not a number".into())
        })?;
        // The question above ends the connection when the answer is no.
        let mut mounter = connect_mounter(&self.provider).await?;
        mounter
            .get_manifest_from_tss(&image.build_manifest, chip)
            .await
    }

    /// Xcode installs a cryptex from iOS 26.4 on, so either form may be there.
    async fn remove_cryptex(&mut self) -> Result<(), IdeviceError> {
        let name = <CryptexdClient<Stream> as RsdService>::rsd_service_name();
        let services = self.tunnel.as_ref().map(|(_, services)| services);
        if !services.is_some_and(|list| list.services.contains_key(name.as_ref())) {
            return Ok(());
        }
        let installed = self.cryptexd().await?.copy_installed().await?;
        if installed.iter().all(|it| it.identifier != DDI_CRYPTEX) {
            return Ok(());
        }
        self.cryptexd().await?.uninstall(DDI_CRYPTEX, None).await
    }

    async fn unmount(&self) -> Result<(), IdeviceError> {
        let mut mounter = connect_mounter(&self.provider).await?;
        match find_image(&mounter.copy_devices().await?) {
            DeveloperImage::Absent => Ok(()),
            DeveloperImage::Mounted { .. } => mounter.unmount_image(MOUNT_PATH).await,
        }
    }
}

impl Target for Iphone {
    async fn takes_touches(&mut self) -> Result<bool, Refusal> {
        let (_, services) = self.open().await?;
        Ok(has_touch_services(services))
    }

    async fn sign(&mut self) -> Result<Signature, Refusal> {
        let signature = match &self.image {
            Image::Cryptex(_) if !self.allow_apple => {
                return Err(Refusal {
                    error: SetupError::Signing,
                    detail: "offline mode only supports personalized images".into(),
                });
            }
            Image::Cryptex(assets) => {
                let identity = assets.build_identity.clone();
                let domain = stage("image files", SHORT, async { assets.nonce_domain() }).await?;
                stage("signature", SIGNING, self.sign_cryptex(&identity, domain)).await
            }
            Image::Personalized(image) => {
                stage("signature", SIGNING, self.sign_personalized(image)).await
            }
        };
        signature.map_err(Refusal::signing)
    }

    async fn remove(&mut self) -> Result<(), Refusal> {
        stage("uninstall", TRANSFER, self.remove_cryptex()).await?;
        stage("unmount", TRANSFER, self.unmount()).await?;
        Ok(())
    }

    async fn put(&mut self, signature: Signature) -> Result<(), Refusal> {
        match &self.image {
            Image::Personalized(image) => {
                let mount = image.mount(&self.provider, signature);
                stage("mount", TRANSFER, mount).await?;
            }
            Image::Cryptex(assets) => {
                let tunnel = self.tunnel.as_mut();
                let install = async {
                    let (adapter, services) = tunnel.ok_or(IdeviceError::ServiceNotFound)?;
                    let installer: Installer = attach(adapter, services).await?;
                    installer.install(assets, &signature).await
                };
                stage("install", TRANSFER, install).await?;
            }
        }
        Ok(())
    }
}

impl Personalized {
    async fn load(dir: &Path) -> Result<Self, IdeviceError> {
        let build_manifest = tokio::fs::read(dir.join("BuildManifest.plist")).await?;
        let build_manifest: plist::Dictionary = plist::from_bytes(&build_manifest)?;
        let read = async |part: &str| {
            let path = part_path(&build_manifest, part).ok_or(IdeviceError::BadBuildManifest)?;
            Ok::<_, IdeviceError>(tokio::fs::read(dir.join(path)).await?)
        };
        Ok(Self {
            dmg: read("PersonalizedDMG").await?,
            trust_cache: read("LoadableTrustCache").await?,
            build_manifest,
        })
    }

    async fn mount(
        &self,
        provider: &UsbmuxdProvider,
        signature: Signature,
    ) -> Result<(), IdeviceError> {
        let mut mounter = connect_mounter(provider).await?;
        let trust_cache = Some(self.trust_cache.clone());
        mounter
            .upload_image(PERSONALIZED.1, &self.dmg, signature.clone())
            .await?;
        mounter
            .mount_image(PERSONALIZED.1, signature, trust_cache, None)
            .await
    }
}

/// Every phone in the manifest gets the same files.
fn part_path<'a>(build_manifest: &'a plist::Dictionary, part: &str) -> Option<&'a str> {
    let identities = build_manifest.get("BuildIdentities")?.as_array()?;
    identities.iter().find_map(|identity| {
        let manifest = identity.as_dictionary()?.get("Manifest")?.as_dictionary()?;
        let info = manifest.get(part)?.as_dictionary()?.get("Info")?;
        info.as_dictionary()?.get("Path")?.as_string()
    })
}

/// Older answers carry the ticket under the name of the application processor.
fn ticket(answer: plist::Value) -> Option<Signature> {
    let answer = answer.into_dictionary()?;
    let ticket = answer.get("Cryptex1,Ticket");
    let ticket = ticket.or_else(|| answer.get("ApImg4Ticket"))?;
    ticket.as_data().map(<[u8]>::to_vec)
}

fn major_version(version: &str) -> Option<u32> {
    version.split('.').next()?.parse().ok()
}

async fn lockdown_value(
    provider: &UsbmuxdProvider,
    key: &str,
) -> Result<plist::Value, IdeviceError> {
    let mut lockdown = LockdownClient::connect(provider).await?;
    let record = idevice::provider::IdeviceProvider::get_pairing_file(provider).await?;
    lockdown.start_session(&record).await?;
    lockdown.get_value(Some(key), None).await
}

#[cfg(test)]
#[path = "developer_image_tests.rs"]
mod tests;
