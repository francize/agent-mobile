"""Assemble the Windows desktop from an authenticated build and pinned USB files."""
import argparse
import hashlib
import io
import struct
import zipfile
from pathlib import Path

PINS = {
    "libusb0.sys": "cda0070fe4f7c5de5d3bb06fa6d7e29e6f6740c0f2fa319fb5c1af235d78d616",
    "libusb0.dll": "0cd18719d5701e9cc642fc93a83f13830931d6f29f664fedbdf212bcb7c349bd",
    "source/libusb-win32-1.4.0.2-source.zip":
        "9508e8c63950dcbe589748a6b2662962edb46535bcd3eaeb4974a83c6c6b3a85",
}
WORKER = "runtime/AgentMobile.Usb.exe"


def sha(data):
    return hashlib.sha256(data).hexdigest()


def check_pe(data, subsystem):
    offset = struct.unpack_from("<I", data, 0x3C)[0]
    if (data[:2] != b"MZ" or data[offset:offset+6] != b"PE\0\0\x64\x86"
            or struct.unpack_from("<H", data, offset+24+68)[0] != subsystem):
        raise ValueError("Expected x64 desktop or worker PE")


def collect(build, usb):
    files = {name: (build / name).read_bytes()
             for name in ("AgentMobile.exe", WORKER, "NOTICE.txt", "LICENSE.txt")}
    check_pe(files["AgentMobile.exe"], 2)
    check_pe(files[WORKER], 3)
    if sha(files[WORKER]).upper().encode("utf-16-le") not in files["AgentMobile.exe"]:
        raise ValueError("Worker does not match the desktop build")
    for name, digest in PINS.items():
        data = (usb / name).read_bytes()
        if sha(data) != digest:
            raise ValueError("Unrecognized component " + name)
        if name.endswith(".zip"):
            files[name] = data
            with zipfile.ZipFile(io.BytesIO(data)) as source:
                for doc in ("COPYING_LGPL", "COPYING_GPL", "AUTHORS", "installer_license"):
                    files["source/" + doc + ".txt"] = source.read(
                        "libusb-win32-release_1.4.0.2/libusb/" + doc + ".txt")
        else:
            files["runtime/" + name] = data
    guide = Path(__file__).with_name("guide.txt").read_text(encoding="utf-8")
    files["README.txt"] = guide.replace("\n", "\r\n").encode("utf-8-sig")
    files["SHA256.txt"] = "".join(sha(data) + "  " + name + "\n"
                                  for name, data in sorted(files.items())).encode("ascii")
    return files


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("build", type=Path)
    p.add_argument("usb", type=Path)
    p.add_argument("output", type=Path)
    args = p.parse_args()
    files = collect(args.build, args.usb)
    with zipfile.ZipFile(args.output, "x") as package:
        for name, data in sorted(files.items()):
            info = zipfile.ZipInfo("AgentMobile/" + name)
            info.create_system = 0
            info.external_attr = 0x20
            package.writestr(info, data, compress_type=zipfile.ZIP_DEFLATED, compresslevel=9)
    with zipfile.ZipFile(args.output) as package:
        if package.testzip() is not None:
            raise ValueError("Broken archive")
    print(sha(args.output.read_bytes()), args.output)


if __name__ == "__main__":
    main()
