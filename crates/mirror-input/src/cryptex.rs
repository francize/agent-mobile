//! Installs a cryptex. idevice 0.1.68 sends the persistence of the nonce in place of that of the image. That is fixed
//! upstream but not released; from the next release on, `CryptexdClient::install` can take over.

use std::borrow::Cow;

use idevice::cryptexd::{
    CLIENT_VERSION, Cryptex1Assets, CryptexdError, DDI_IMAGE_TYPE_INDEX, DDI_NONCE_PERSISTENCE,
    DDI_PERSISTENCE,
};
use idevice::xpc::{Dictionary, RemoteXpcClient, XPCObject};
use idevice::{IdeviceError, RsdService};

use crate::tunnel::Stream;

/// A fresh connection to cryptexd.
pub(crate) struct Installer(Stream);

impl RsdService for Installer {
    fn rsd_service_name() -> Cow<'static, str> {
        "com.apple.security.cryptexd.remote".into()
    }

    async fn from_stream(stream: Stream) -> Result<Self, IdeviceError> {
        Ok(Self(stream))
    }
}

impl Installer {
    /// The phone answers after it has read everything, or on some errors not at all.
    pub async fn install(
        self,
        assets: &Cryptex1Assets,
        signature: &[u8],
    ) -> Result<(), IdeviceError> {
        let files: [(&str, &[u8]); 5] = [
            ("image", &assets.image),
            ("trustcache", &assets.trustcache),
            ("im4m", signature),
            ("info", &assets.info),
            ("volumehash", &assets.volumehash),
        ];
        let request = request(assets.cryptex1_properties()?, &files);
        let mut client = RemoteXpcClient::new(self.0).await?;
        client.do_handshake().await?;
        client.send_object(request, true).await?;
        for (id, (_, bytes)) in (1..).zip(files) {
            client.send_file_transfer(id, bytes).await?;
        }
        check(&client.recv().await?)
    }
}

/// Announces the files, which follow on streams of their own.
fn request(properties: Dictionary, files: &[(&str, &[u8])]) -> XPCObject {
    let files = (1..).zip(files).map(|(msg_id, (name, bytes))| {
        let size = dictionary([("s", XPCObject::UInt64(bytes.len() as u64))]);
        let data = Box::new(size);
        (*name, XPCObject::FileTransfer { msg_id, data })
    });
    let options = [
        ("auth", XPCObject::UInt64(0)),
        ("client-version", XPCObject::UInt64(CLIENT_VERSION)),
        ("cryptex1-properties", XPCObject::Dictionary(properties)),
        ("image-type-index", XPCObject::Int64(DDI_IMAGE_TYPE_INDEX)),
        (
            "nonce-persistence",
            XPCObject::UInt64(DDI_NONCE_PERSISTENCE),
        ),
        ("persistence", XPCObject::UInt64(DDI_PERSISTENCE)),
    ];
    dictionary([
        ("routine", XPCObject::String("install".into())),
        ("argv", dictionary(options.into_iter().chain(files))),
    ])
}

fn dictionary<'a>(pairs: impl IntoIterator<Item = (&'a str, XPCObject)>) -> XPCObject {
    let pairs = pairs.into_iter().map(|(key, value)| (key.into(), value));
    XPCObject::Dictionary(pairs.collect())
}

/// Success is an `error` of 0. A `cferr` comes in its place.
fn check(answer: &plist::Value) -> Result<(), IdeviceError> {
    let answer = answer
        .as_dictionary()
        .ok_or(CryptexdError::MissingField("(root)"))?;
    let number = |from: &plist::Dictionary, key: &str| {
        let value = from.get(key).and_then(plist::Value::as_signed_integer);
        value.unwrap_or_default()
    };
    let detail = match answer.get("cferr").and_then(plist::Value::as_dictionary) {
        Some(error) => {
            let domain = error.get("cferr_domain").and_then(plist::Value::as_string);
            let code = number(error, "cferr_code");
            format!("{} {code}", domain.unwrap_or("cferr"))
        }
        None => match number(answer, "error") {
            0 => return Ok(()),
            code => format!("errno {code}"),
        },
    };
    let routine = "install".into();
    Err(CryptexdError::RoutineFailed { routine, detail }.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn argv(request: XPCObject) -> Dictionary {
        let XPCObject::Dictionary(mut request) = request else {
            panic!("not a dictionary")
        };
        assert_eq!(request["routine"], XPCObject::String("install".into()));
        match request.swap_remove("argv") {
            Some(XPCObject::Dictionary(argv)) => argv,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn the_image_outlives_a_restart() {
        let argv = argv(request(Dictionary::new(), &[]));
        assert_eq!(argv["persistence"], XPCObject::UInt64(2));
        assert_eq!(argv["nonce-persistence"], XPCObject::UInt64(1));
        assert_eq!(argv["image-type-index"], XPCObject::Int64(10));
    }

    #[test]
    fn files_are_announced_with_their_size_in_the_order_they_are_sent() {
        let argv = argv(request(
            Dictionary::new(),
            &[("image", b"12345"), ("info", b"")],
        ));
        for (name, id, size) in [("image", 1, 5), ("info", 2, 0)] {
            let data = Box::new(dictionary([("s", XPCObject::UInt64(size))]));
            assert_eq!(argv[name], XPCObject::FileTransfer { msg_id: id, data });
        }
    }

    #[test]
    fn only_an_error_of_zero_is_a_success() {
        let answer = |key: &str, value: plist::Value| {
            let mut answer = plist::Dictionary::new();
            answer.insert(key.into(), value);
            plist::Value::from(answer)
        };
        assert!(check(&answer("error", 0.into())).is_ok());
        assert!(check(&answer("argv", "nothing about errors".into())).is_ok());
        assert!(check(&"text".into()).is_err());
        let refused = check(&answer("error", 13.into())).unwrap_err().to_string();
        assert!(refused.contains("errno 13"), "{refused}");
        let error = answer("cferr_code", 3.into());
        let refused = check(&answer("cferr", error)).unwrap_err().to_string();
        assert!(refused.contains("cferr 3"), "{refused}");
    }
}
