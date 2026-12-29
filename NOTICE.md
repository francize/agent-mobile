# Third-party notices

AgentMobile itself is MIT licensed, see [LICENSE](LICENSE). This file covers the third-party code that it contains or links. The app bundle ships a copy in `Contents/Resources`, next to `THIRD-PARTY-LICENSES.txt` with the full licence texts of every linked crate.

AgentMobile is an independent project. It is not affiliated with, endorsed by or supported by OpenAI or Apple. ChatGPT and Skydive are trademarks of OpenAI. iPhone, macOS and Xcode are trademarks of Apple Inc.

## Main components

| Component | Used for | Licence | Source |
| --- | --- | --- | --- |
| idevice 0.1.68 and jktcp | usbmuxd, pairing, CoreDevice tunnel, HID, developer disk image | MIT, Jackson Coxson | <https://github.com/jkcoxson/idevice> |
| webrtc-rs 0.17 | WebRTC peer | MIT or Apache-2.0, used under MIT | <https://github.com/webrtc-rs/webrtc> |
| libopus | audio codec, linked statically | BSD-3-Clause | <https://opus-codec.org> |
| audiopus_sys, opus-rs | bindings to libopus | ISC, MIT or Apache-2.0 | <https://github.com/lakelezz/audiopus_sys>, <https://github.com/SpaceManiac/opus-rs> |
| cpal | microphone input | Apache-2.0 | <https://github.com/RustAudio/cpal> |
| WebDriverAgent, one adapted function | foreground app lookup in `ios/AgentMobileRunner`. Not part of the Mac app | BSD-3-Clause | <https://github.com/appium/WebDriverAgent> |

The Android robot in the device list is modified from work created and shared by Google and used according to terms described in the [Creative Commons 3.0 Attribution License](https://creativecommons.org/licenses/by/3.0/). Android is a trademark of Google LLC.

Apple's developer disk image is not part of this repository or of the app. When the user asks for it, the app takes it from Xcode on the same Mac, or downloads it from <https://github.com/doronz88/DeveloperDiskImage>, which is not affiliated with this project or with Apple.

pymobiledevice3 (GPL-3.0-or-later) is mentioned in the documentation as an external tool. None of its code is included, linked or shipped.

## idevice, jktcp and webrtc-rs

```text
MIT License

Copyright (c) Jackson Coxson (idevice, jktcp)
Copyright (c) 2021 WebRTC.rs (webrtc-rs)

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

The same MIT terms apply to the other crates listed as MIT below, each with its own copyright holder.

## Opus

```text
Copyright 2001-2023 Xiph.Org, Skype Limited, Octasic,
                    Jean-Marc Valin, Timothy B. Terriberry,
                    CSIRO, Gregory Maxwell, Mark Borgerding,
                    Erik de Castro Lopo, Mozilla, Amazon

Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions
are met:

- Redistributions of source code must retain the above copyright
notice, this list of conditions and the following disclaimer.

- Redistributions in binary form must reproduce the above copyright
notice, this list of conditions and the following disclaimer in the
documentation and/or other materials provided with the distribution.

- Neither the name of Internet Society, IETF or IETF Trust, nor the
names of specific contributors, may be used to endorse or promote
products derived from this software without specific prior written
permission.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS
``AS IS'' AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT
LIMITED TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR
A PARTICULAR PURPOSE ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT OWNER
OR CONTRIBUTORS BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL,
EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO,
PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES; LOSS OF USE, DATA, OR
PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF
LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING
NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE OF THIS
SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.

Opus is subject to the royalty-free patent licenses which are
specified at:

Xiph.Org Foundation:
https://datatracker.ietf.org/ipr/1524/

Microsoft Corporation:
https://datatracker.ietf.org/ipr/1914/

Broadcom Corporation:
https://datatracker.ietf.org/ipr/1526/
```

## audiopus_sys

```text
ISC License

Copyright (c) 2019, Lakelezz

Permission to use, copy, modify, and/or distribute this software for any
purpose with or without fee is hereby granted, provided that the above
copyright notice and this permission notice appear in all copies.

THE SOFTWARE IS PROVIDED "AS IS" AND THE AUTHOR DISCLAIMS ALL WARRANTIES
WITH REGARD TO THIS SOFTWARE INCLUDING ALL IMPLIED WARRANTIES OF
MERCHANTABILITY AND FITNESS. IN NO EVENT SHALL THE AUTHOR BE LIABLE FOR
ANY SPECIAL, DIRECT, INDIRECT, OR CONSEQUENTIAL DAMAGES OR ANY DAMAGES
WHATSOEVER RESULTING FROM LOSS OF USE, DATA OR PROFITS, WHETHER IN AN
ACTION OF CONTRACT, NEGLIGENCE OR OTHER TORTIOUS ACTION, ARISING OUT OF
OR IN CONNECTION WITH THE USE OR PERFORMANCE OF THIS SOFTWARE.
```

## WebDriverAgent

Applies to `ios/AgentMobileRunner/AgentMobileRunnerUITests/ForegroundApplicationResolver.m`. Origin and changes are recorded in [UPSTREAM_PATCHES.md](ios/AgentMobileRunner/UPSTREAM_PATCHES.md).

```text
Copyright (c) 2015-present, Facebook, Inc. All rights reserved.

Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions are met:

 * Redistributions of source code must retain the above copyright notice,
   this list of conditions and the following disclaimer.

 * Redistributions in binary form must reproduce the above copyright
   notice, this list of conditions and the following disclaimer in the
   documentation and/or other materials provided with the distribution.

 * Neither the name Facebook nor the names of its contributors may be used
   to endorse or promote products derived from this software without
   specific prior written permission.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS"
AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE
ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS BE
LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR
CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF
SUBSTITUTE GOODS OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS
INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN
CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE)
ARISING IN ANY WAY OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE
POSSIBILITY OF SUCH DAMAGE.

```

## Other BSD-3-Clause code

- curve25519-dalek and x25519-dalek. Copyright (c) 2016-2021 isis agora lovecruft, Henry de Valence. Portions Copyright (c) 2012 The Go Authors.
- subtle. Copyright (c) 2016-2024 Isis Agora Lovecruft, Henry de Valence.
- matchit, parts taken from httprouter. Copyright (c) 2013, Julien Schmidt.

```text
Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions are
met:

1. Redistributions of source code must retain the above copyright
notice, this list of conditions and the following disclaimer.

2. Redistributions in binary form must reproduce the above copyright
notice, this list of conditions and the following disclaimer in the
documentation and/or other materials provided with the distribution.

3. Neither the name of the copyright holder nor the names of its
contributors may be used to endorse or promote products derived from
this software without specific prior written permission.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS
IS" AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED
TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A
PARTICULAR PURPOSE ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT
HOLDER OR CONTRIBUTORS BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL,
SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED
TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES; LOSS OF USE, DATA, OR
PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF
LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING
NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE OF THIS
SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE. 
```

## All crates in the programs of the app

361 crates on `aarch64-apple-darwin` in `mirror-helper` and `agent-mobile-cli` together, our own five and procedural macros included, counted from the lock file. `scripts/third-party-licenses.py` collects their licence texts from the sources that Cargo built. The packaging script puts the result into the app, and the release workflow puts one into each command line archive. A few packages carry their licence only in their source repository; the list names it.

| Licence | Crates |
| --- | --- |
| MIT or Apache-2.0, in either order | 241 |
| MIT | 70 |
| Unicode-3.0 | 18, the ICU4X family |
| Zlib or Apache-2.0 or MIT | dispatch2, objc2-audio-toolbox, objc2-core-audio, objc2-core-audio-types, objc2-core-foundation, tinyvec |
| Apache-2.0 | cpal, flagset, sync_wrapper, waitgroup |
| BSD-3-Clause | curve25519-dalek, subtle, x25519-dalek |
| ISC | audiopus_sys, rustls-webpki, untrusted |
| (MIT or Apache-2.0) and Unicode-3.0 | unicode-ident, unicode-normalization |
| MIT and BSD-3-Clause | matchit |
| Apache-2.0 and ISC | ring |
| MPL-2.0, unmodified | option-ext, source at <https://github.com/soc/option-ext> |
| CDLA-Permissive-2.0 | webpki-roots |
| Another choice that includes MIT or Apache-2.0 | adler2, byteorder, hyper-rustls, mach2, memchr, miniz_oxide, rustix, rustls, ryu, zerocopy |

Repeat the count after a dependency change:

```bash
cargo tree --locked -p mirror-helper -p agent-mobile-cli -e normal --target aarch64-apple-darwin --prefix none -f '{p}|{l}' | sed 's/ (\*)//' | grep . | sort -u
```

## QuickTime USB implementation references

The Windows QuickTime test uses a Rust adaptation of protocol and WinUSB handling from
[DeviceShell](https://github.com/doplerer/DeviceShell/tree/627deac9797956621591da673df5066b902f4f51/internal/ios/quicktime)
and [quicktime_video_hack](https://github.com/danielpaulus/quicktime_video_hack).
The compatibility check also used local protocol fixtures from [tether](https://github.com/troymoder/tether).
No device recordings, USB driver packages or certificates are bundled.

MIT License

Copyright (c) 2026 doplerer

Copyright (c) 2019 danielpaulus

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.

The optional Windows parent-filter experiment uses the published C ABI of
[libusb-win32 1.4.0.2](https://github.com/mcuee/libusb-win32/releases/tag/release_1.4.0.2).
The portable Windows desktop package includes the upstream x64 libusb0.dll
and libusb0.sys, with corresponding source and license texts under source/.
The desktop requests confirmation and elevation before installing drivers.
The standalone test executable contains neither binary.

The one-shot QuickTime startup recovery uses USB protocol observations from
[Mirract transport](https://github.com/RayrenSX/iPhoneMirror/blob/main/src/Core/src/Transport/LibUsb0Transport.cpp)
and [session handling](https://github.com/RayrenSX/iPhoneMirror/blob/main/src/Core/src/Capture/CaptureSession.cpp).
The Rust implementation reuses this project's QuickTime packet encoder.


The optional Windows QuickTime shutdown experiment uses protocol observations from
[Mirract capture shutdown](https://github.com/RayrenSX/iPhoneMirror/blob/30e07cad0c9a90e701f3778ce368cef363d3eb34/src/Core/src/Capture/CaptureSession.cpp)
and [USB recovery](https://github.com/RayrenSX/iPhoneMirror/blob/30e07cad0c9a90e701f3778ce368cef363d3eb34/src/Core/src/Capture/UsbConfigurationRestorePolicy.h).
The desktop does not include a third-party USBMux proxy.

The experimental Rust in-process USBMux transport uses wire-format observations
from [Mirract USBMux](https://github.com/RayrenSX/iPhoneMirror/blob/30e07cad0c9a90e701f3778ce368cef363d3eb34/tools/iostouch/qt/usbmux_usb.py).
No Python proxy is bundled.
