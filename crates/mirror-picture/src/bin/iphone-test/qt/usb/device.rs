//! Only the matching composite child's own WinUSB interface may receive the switch request.
use anyhow::{Context, Result, bail, ensure};
use std::{
    io,
    ptr::{null, null_mut},
};
use windows_sys::{
    Win32::{
        Devices::{DeviceAndDriverInstallation::*, Usb::*},
        Foundation::{
            CloseHandle, ERROR_SEM_TIMEOUT, GENERIC_READ, GENERIC_WRITE, HANDLE,
            INVALID_HANDLE_VALUE,
        },
        Storage::FileSystem::{
            CreateFileW, FILE_FLAG_OVERLAPPED, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
        },
        System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_MULTI_SZ, RRF_RT_REG_SZ, RegGetValueW},
    },
    core::GUID,
};

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

fn strings(data: &[u16]) -> impl Iterator<Item = String> + '_ {
    data.split(|&u| u == 0)
        .take_while(|v| !v.is_empty())
        .map(String::from_utf16_lossy)
}

fn matches_parent(id: &str, serial: &str) -> bool {
    let Some((prefix, part)) = id.rsplit_once('\\') else {
        return false;
    };
    !serial.is_empty()
        && prefix.eq_ignore_ascii_case(r"USB\VID_05AC&PID_12A8")
        && part
            .replace('-', "")
            .eq_ignore_ascii_case(&serial.replace('-', ""))
}

fn node(serial: &str, report: bool) -> Result<String> {
    // SAFETY: CM routines receive NUL-terminated inputs and sizes in UTF-16 code units.
    unsafe {
        let mut n = 0;
        let flags = CM_GETIDLIST_FILTER_PRESENT;
        ensure!(
            CM_Get_Device_ID_List_SizeW(&mut n, null(), flags) == CR_SUCCESS
                && (1..=4_000_000).contains(&n),
            "USB list size"
        );
        let mut buf = vec![0u16; n as usize];
        ensure!(
            CM_Get_Device_ID_ListW(null(), buf.as_mut_ptr(), n, flags) == CR_SUCCESS,
            "USB list changed / 请重试"
        );
        if report {
            for id in strings(&buf) {
                let Some((prefix, _)) = id.rsplit_once('\\') else {
                    continue;
                };
                let upper = prefix.to_ascii_uppercase();
                let Some(rest) = upper.strip_prefix(r"USB\VID_05AC&PID_") else {
                    continue;
                };
                let Some(pid) = rest
                    .get(..4)
                    .filter(|v| v.bytes().all(|b| b.is_ascii_hexdigit()))
                else {
                    continue;
                };
                let interface = rest
                    .get(4..)
                    .and_then(|v| v.strip_prefix("&MI_"))
                    .filter(|v| v.len() == 2 && v.bytes().all(|b| b.is_ascii_hexdigit()));
                let driver = values(&format!(r"SYSTEM\CurrentControlSet\Enum\{id}"), "Service")
                    .into_iter()
                    .next()
                    .unwrap_or_else(|| "unknown".into());
                if let Some(mi) = interface {
                    println!("PID_{pid} MI_{mi} · driver / 驱动 {driver}");
                } else if rest.len() == 4 {
                    println!(
                        "PID_{pid} · parent match / 父设备匹配 {} · driver / 驱动 {driver}",
                        matches_parent(&id, serial)
                    );
                }
            }
        }
        let mut seen = false;
        for id in strings(&buf) {
            if !id
                .to_ascii_uppercase()
                .starts_with(r"USB\VID_05AC&PID_12A8&MI_02\")
            {
                continue;
            }
            seen = true;
            let (mut child, mut parent) = (0, 0);
            let mut name = [0u16; 512];
            if CM_Locate_DevNodeW(&mut child, wide(&id).as_ptr(), 0) != CR_SUCCESS
                || CM_Get_Parent(&mut parent, child, 0) != CR_SUCCESS
                || CM_Get_Device_IDW(parent, name.as_mut_ptr(), name.len() as u32, 0) != CR_SUCCESS
            {
                continue;
            }
            if strings(&name)
                .next()
                .is_some_and(|p| matches_parent(&p, serial))
            {
                return Ok(id);
            }
        }
        ensure!(
            !seen,
            "MI_02 found but parent unverified / 找到 MI_02，未能确认所属手机，未切换接口"
        );
    }
    bail!("No matching MI_02 / 未发现这部手机的 MI_02 接口，请保留苹果驱动，使用模式 5")
}

fn values(key: &str, name: &str) -> Vec<String> {
    let mut buf = [0u16; 2048];
    let mut size = std::mem::size_of_val(&buf) as u32;
    // SAFETY: read only named string values under the selected device. Size is in bytes.
    let code = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            wide(key).as_ptr(),
            wide(name).as_ptr(),
            RRF_RT_REG_MULTI_SZ | RRF_RT_REG_SZ,
            null_mut(),
            buf.as_mut_ptr().cast(),
            &mut size,
        )
    };
    if code != 0 {
        return Vec::new();
    }
    strings(&buf).collect()
}

fn path(serial: &str, report: bool) -> Result<Vec<u16>> {
    let id = node(serial, report)?;
    let key = format!(r"SYSTEM\CurrentControlSet\Enum\{id}");
    let driver = values(&key, "Service")
        .into_iter()
        .next()
        .unwrap_or_else(|| "unknown".into());
    if report {
        println!("MI_02 · driver / 驱动: {driver}");
    }
    ensure!(
        driver.eq_ignore_ascii_case("WinUSB"),
        "MI_02 needs WinUSB / 此接口未就绪，未更改驱动，请用模式 5"
    );
    let params = format!(r"{key}\Device Parameters");
    for name in ["DeviceInterfaceGUIDs", "DeviceInterfaceGUID"] {
        for text in values(&params, name) {
            let digits = text.replace(['{', '}', '-'], "");
            let Ok(number) = u128::from_str_radix(&digits, 16) else {
                continue;
            };
            let guid = GUID::from_u128(number);
            let mut n = 0;
            let instance = wide(&id);
            // SAFETY: restrict enumeration to this child and its registered interface class.
            unsafe {
                if CM_Get_Device_Interface_List_SizeW(&mut n, &guid, instance.as_ptr(), 0)
                    != CR_SUCCESS
                    || !(2..=65536).contains(&n)
                {
                    continue;
                }
                let mut buf = vec![0u16; n as usize];
                if CM_Get_Device_Interface_ListW(&guid, instance.as_ptr(), buf.as_mut_ptr(), n, 0)
                    == CR_SUCCESS
                    && let Some(p) = strings(&buf).next()
                {
                    return Ok(wide(&p));
                }
            }
        }
    }
    bail!("WinUSB interface path unavailable / 未找到 MI_02 注册的 WinUSB 接口路径")
}

pub(super) struct Device {
    file: HANDLE,
    handle: WINUSB_INTERFACE_HANDLE,
    desc: USB_INTERFACE_DESCRIPTOR,
    input: u8,
    output: u8,
}

impl Drop for Device {
    fn drop(&mut self) {
        // SAFETY: the handles are owned by this object and all transfers are synchronous.
        unsafe {
            if !self.handle.is_null() {
                WinUsb_Free(self.handle);
            }
            CloseHandle(self.file);
        }
    }
}

fn check(success: i32) -> io::Result<()> {
    if success == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

impl Device {
    pub(super) fn open(serial: &str, report: bool) -> Result<Self> {
        let path = path(serial, report)?;
        // SAFETY: path is terminated. WinUSB requires FILE_FLAG_OVERLAPPED even for sync calls.
        unsafe {
            let file = CreateFileW(
                path.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                null(),
                OPEN_EXISTING,
                FILE_FLAG_OVERLAPPED,
                null_mut(),
            );
            if file == INVALID_HANDLE_VALUE {
                return Err(io::Error::last_os_error()).context("Open MI_02");
            }
            let mut dev = Self {
                file,
                handle: null_mut(),
                desc: Default::default(),
                input: 0,
                output: 0,
            };
            check(WinUsb_Initialize(file, &mut dev.handle)).context("WinUSB initialize")?;
            check(WinUsb_QueryInterfaceSettings(dev.handle, 0, &mut dev.desc))
                .context("MI_02 descriptor")?;
            ensure!(
                dev.desc.bInterfaceNumber == 2,
                "Unexpected interface / 接口不匹配"
            );
            if report {
                println!(
                    "WinUSB OK · MI_02 · class {:02X}/{:02X}",
                    dev.desc.bInterfaceClass, dev.desc.bInterfaceSubClass
                );
            }
            Ok(dev)
        }
    }

    pub(super) fn active(&self) -> bool {
        self.desc.bInterfaceClass == 0xff && self.desc.bInterfaceSubClass == 0x2a
    }

    fn timeout(&self, pipe: u8, ms: u32) -> Result<()> {
        // SAFETY: the policy takes a single ULONG by address.
        unsafe {
            check(WinUsb_SetPipePolicy(
                self.handle,
                pipe,
                PIPE_TRANSFER_TIMEOUT,
                4,
                (&ms as *const u32).cast(),
            ))?;
        }
        Ok(())
    }

    pub(super) fn switch(&self, on: bool) -> Result<()> {
        // Use the default five-second control timeout. Pipe policies below are for bulk I/O.
        let request = WINUSB_SETUP_PACKET {
            RequestType: 0x40,
            Request: 0x52,
            Value: 0,
            Index: if on { 2 } else { 0 },
            Length: 0,
        };
        let mut n = 0;
        // SAFETY: the request has no data phase. Re-enumeration may interrupt completion.
        unsafe {
            check(WinUsb_ControlTransfer(
                self.handle,
                request,
                null_mut(),
                0,
                &mut n,
                null(),
            ))?;
        }
        Ok(())
    }

    pub(super) fn prepare(&mut self) -> Result<()> {
        ensure!(self.active(), "Not QuickTime");
        // SAFETY: endpoint indices come from this interface's active descriptor.
        unsafe {
            for i in 0..self.desc.bNumEndpoints {
                let mut info = WINUSB_PIPE_INFORMATION::default();
                check(WinUsb_QueryPipe(self.handle, 0, i, &mut info))?;
                if info.PipeType == UsbdPipeTypeBulk {
                    if info.PipeId & 0x80 != 0 {
                        self.input = info.PipeId;
                    } else {
                        self.output = info.PipeId;
                    }
                }
            }
            ensure!(
                self.input != 0 && self.output != 0,
                "Missing QuickTime bulk pipes / 缺少视频端点"
            );
            for pipe in [self.input, self.output] {
                self.timeout(pipe, 500)?;
                check(WinUsb_ResetPipe(self.handle, pipe))?;
            }
        }
        println!(
            "QuickTime FF/2A · IN {:02X} · OUT {:02X}",
            self.input, self.output
        );
        Ok(())
    }

    pub(super) fn read(&self, buf: &mut [u8]) -> Result<usize> {
        let mut n = 0;
        // SAFETY: the synchronous call borrows the entire writable buffer.
        let read = unsafe {
            check(WinUsb_ReadPipe(
                self.handle,
                self.input,
                buf.as_mut_ptr(),
                buf.len() as u32,
                &mut n,
                null(),
            ))
        };
        match read {
            Err(e) if e.raw_os_error() == Some(ERROR_SEM_TIMEOUT as i32) => Ok(0),
            other => {
                other.context("QuickTime read")?;
                Ok(n as usize)
            }
        }
    }

    pub(super) fn send(&self, data: &[u8]) -> Result<()> {
        let mut n = 0;
        // SAFETY: data stays alive until the bounded write completes.
        unsafe {
            check(WinUsb_WritePipe(
                self.handle,
                self.output,
                data.as_ptr(),
                data.len() as u32,
                &mut n,
                null(),
            ))?;
        }
        ensure!(n as usize == data.len(), "Partial QuickTime write");
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn select_only_the_intended_parent() {
        assert!(matches_parent(r"USB\VID_05AC&PID_12A8\ABC123", "abc-123"));
        assert!(!matches_parent(r"USB\VID_05AC&PID_12A8\ABC123", "ABC999"));
        assert!(!matches_parent(
            r"USB\VID_05AC&PID_12A8&MI_01\ABC123",
            "ABC123"
        ));
    }
}
