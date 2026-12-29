//! Only the matching composite child's own WinUSB interface may receive the switch request.
pub(super) mod binding;
mod hub;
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

fn ids() -> Result<Vec<u16>> {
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
        Ok(buf)
    }
}

pub(super) fn inspect(serial: &str) -> Result<bool> {
    let buf = ids()?;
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

    match hub::inspect(serial, &buf) {
        Ok(active) => Ok(active),
        Err(e) => {
            println!("Hub check unavailable / 无法读取集线器配置 {e:#}");
            Ok(false)
        }
    }
}

fn node(serial: &str, mi: u8) -> Result<String> {
    let buf = ids()?;
    // SAFETY: the child ID is terminated and name is a sized UTF-16 buffer.
    unsafe {
        let prefix = format!(r"USB\VID_05AC&PID_12A8&MI_{mi:02X}\");
        for id in strings(&buf) {
            if !id.to_ascii_uppercase().starts_with(&prefix) {
                continue;
            }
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
    }
    bail!("No matching MI_{mi:02X} / 未匹配到目标手机接口 MI_{mi:02X}")
}

pub(super) fn filter_present(serial: &str) -> Result<bool> {
    let devices = ids()?;
    let id = strings(&devices)
        .find(|id| matches_parent(id, serial))
        .context("No matching parent / 未找到匹配的父设备")?;
    let key = format!(r"SYSTEM\CurrentControlSet\Enum\{id}");
    ensure!(
        values(&key, "Service")
            .iter()
            .any(|v| v.eq_ignore_ascii_case("usbccgp")),
        "Expected usbccgp / 需要复合父设备"
    );
    Ok(values(&key, "UpperFilters")
        .iter()
        .any(|v| v.eq_ignore_ascii_case("libusb0")))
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

pub(super) fn management_started(serial: &str) -> Result<bool> {
    let id = node(serial, 1)?;
    let (mut child, mut parent) = (0, 0);
    // SAFETY: the present child was matched by parent serial. Recheck its parent
    // and require both devnodes to be started with no problem code.
    unsafe {
        if CM_Locate_DevNodeW(&mut child, wide(&id).as_ptr(), 0) != CR_SUCCESS
            || CM_Get_Parent(&mut parent, child, 0) != CR_SUCCESS
        {
            return Ok(false);
        }
        let mut name = [0; 512];
        if CM_Get_Device_IDW(parent, name.as_mut_ptr(), name.len() as u32, 0) != CR_SUCCESS
            || !strings(&name)
                .next()
                .is_some_and(|p| matches_parent(&p, serial))
        {
            return Ok(false);
        }
        for dev in [parent, child] {
            let (mut status, mut problem) = (0, 0);
            if CM_Get_DevNode_Status(&mut status, &mut problem, dev, 0) != CR_SUCCESS
                || problem != 0
                || status & DN_STARTED == 0
            {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

pub(super) fn report_children(serial: &str) {
    for mi in [1, 2] {
        let Ok(id) = node(serial, mi) else {
            println!("MI_{mi:02X} absent / 子设备未枚举");
            continue;
        };
        let key = format!(r"SYSTEM\CurrentControlSet\Enum\{id}");
        let service = values(&key, "Service")
            .into_iter()
            .next()
            .unwrap_or_else(|| "none".into());
        let winusb = values(&key, "CompatibleIDs")
            .iter()
            .any(|s| s.eq_ignore_ascii_case(r"USB\MS_COMP_WINUSB"));
        let (mut node, mut status, mut problem) = (0, 0, 0);
        // SAFETY: use the present child instance of the matched parent. All outputs are local.
        let known = unsafe {
            CM_Locate_DevNodeW(&mut node, wide(&id).as_ptr(), 0) == CR_SUCCESS
                && CM_Get_DevNode_Status(&mut status, &mut problem, node, 0) == CR_SUCCESS
        };
        println!(
            "MI_{mi:02X} driver / 驱动 {service} · problem / 问题码 {:?} · WinUSB compatible / 兼容标识 {winusb}",
            known.then_some(problem)
        );
    }
}

fn path(serial: &str, mi: u8, report: bool) -> Result<Vec<u16>> {
    let id = node(serial, mi)?;
    let key = format!(r"SYSTEM\CurrentControlSet\Enum\{id}");
    let driver = values(&key, "Service")
        .into_iter()
        .next()
        .unwrap_or_else(|| "unknown".into());
    if report {
        println!("MI_{mi:02X} · driver / 驱动: {driver}");
    }
    ensure!(
        driver.eq_ignore_ascii_case("WinUSB"),
        "MI_{mi:02X} needs WinUSB / 该接口未使用 WinUSB，未更改驱动"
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
    bail!("WinUSB interface path unavailable / 未找到 MI_{mi:02X} 注册的 WinUSB 接口路径")
}

// Hold a deny-share handle on the Apple management child before attempting
// direct traffic via the parent. Never stop a service or rebind this child.
pub(super) struct Exclusive(HANDLE);
impl Drop for Exclusive {
    fn drop(&mut self) {
        // SAFETY: acquired once by exclusive_mux and never handed to WinUSB.
        unsafe {
            CloseHandle(self.0);
        }
    }
}
pub(super) fn exclusive_mux(serial: &str) -> Result<Exclusive> {
    let name = path(serial, 1, false)?;
    // SAFETY: terminated path from the exact child. Refuse any sharing, including
    // with a stale Apple process that still has the data interface open.
    let file = unsafe {
        CreateFileW(
            name.as_ptr(),
            GENERIC_READ | GENERIC_WRITE,
            0,
            null(),
            OPEN_EXISTING,
            FILE_FLAG_OVERLAPPED,
            null_mut(),
        )
    };
    if file == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error()).context("MI_01 busy / 通信接口占用中");
    }
    let guard = Exclusive(file);
    ensure!(
        path(serial, 1, false)? == name && management_started(serial)?,
        "MI_01 changed"
    );
    Ok(guard)
}

pub(super) struct Device {
    file: HANDLE,
    handle: WINUSB_INTERFACE_HANDLE,
    associated: WINUSB_INTERFACE_HANDLE,
    desc: USB_INTERFACE_DESCRIPTOR,
    input: u8,
    output: u8,
}

impl Drop for Device {
    fn drop(&mut self) {
        // SAFETY: the handles are owned by this object and all transfers are synchronous.
        unsafe {
            if !self.associated.is_null() {
                WinUsb_Free(self.associated);
            }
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

fn is_video(d: &USB_INTERFACE_DESCRIPTOR) -> bool {
    d.bInterfaceNumber >= 2 && d.bInterfaceClass == 0xff && d.bInterfaceSubClass == 0x2a
}
fn valid_control(mi: u8, d: &USB_INTERFACE_DESCRIPTOR) -> bool {
    d.bInterfaceNumber == mi
        && d.bInterfaceClass == 0xff
        && match mi {
            1 => d.bInterfaceSubClass == 0xfe && d.bInterfaceProtocol == 2,
            2 => d.bInterfaceSubClass == 0xfd || is_video(d),
            _ => false,
        }
}
impl Device {
    pub(super) fn control(serial: &str, report: bool) -> Result<Self> {
        match Self::open(serial, 2, report) {
            Ok(dev) => Ok(dev),
            Err(e) => {
                if report {
                    println!("MI_02 unavailable / 不可用 {e:#}");
                }
                let dev = Self::open(serial, 1, false).context(
                    "MI_01 control unavailable / 控制接口无法打开，保留驱动，使用模式 5",
                )?;
                if report {
                    println!("MI_01 control only / 仅用于设备控制请求");
                }
                Ok(dev)
            }
        }
    }

    pub(super) fn initial(serial: &str) -> Result<Self> {
        ensure!(
            !inspect(serial)?,
            "Video configuration already active / 请先关闭其他采集程序并重新插拔"
        );
        let mut dev = Self::control(serial, true)?;
        if dev.desc.bInterfaceNumber == 1 {
            dev.find_associated();
        }
        Ok(dev)
    }

    pub(super) fn separate_video(serial: &str) -> Result<Self> {
        // Never open the Apple USBMux child while probing for an independent video path.
        let mut video = Self::open(serial, 2, false)?;
        video.prepare()?;
        Ok(video)
    }

    pub(super) fn video(serial: &str) -> Result<Self> {
        if let Ok(dev) = Self::open(serial, 2, false)
            && dev.active()
        {
            return Ok(dev);
        }
        // A grouped WinUSB function may have no separate PnP node for video.
        let mut dev = Self::open(serial, 1, false)?;
        dev.find_associated();
        ensure!(
            dev.active(),
            "No active FF/2A / 当前 USB 配置没有可访问的视频接口"
        );
        Ok(dev)
    }

    fn find_associated(&mut self) {
        for index in 0..8 {
            let mut h = null_mut();
            // SAFETY: keep the primary handle alive, free every associated handle once.
            unsafe {
                if WinUsb_GetAssociatedInterface(self.handle, index, &mut h) == 0 {
                    break;
                }
                let mut desc = USB_INTERFACE_DESCRIPTOR::default();
                if WinUsb_QueryInterfaceSettings(h, 0, &mut desc) != 0 && is_video(&desc) {
                    self.associated = h;
                    self.desc = desc;
                    return;
                }
                WinUsb_Free(h);
            }
        }
    }

    fn pipes(&self) -> WINUSB_INTERFACE_HANDLE {
        if self.associated.is_null() {
            self.handle
        } else {
            self.associated
        }
    }

    fn open(serial: &str, mi: u8, report: bool) -> Result<Self> {
        let path = path(serial, mi, report)?;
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
                return Err(io::Error::last_os_error())
                    .with_context(|| format!("Open MI_{mi:02X}"));
            }
            let mut dev = Self {
                file,
                handle: null_mut(),
                associated: null_mut(),
                desc: Default::default(),
                input: 0,
                output: 0,
            };
            check(WinUsb_Initialize(file, &mut dev.handle)).context("WinUSB initialize")?;
            check(WinUsb_QueryInterfaceSettings(dev.handle, 0, &mut dev.desc))
                .with_context(|| format!("MI_{mi:02X} descriptor"))?;
            ensure!(
                valid_control(mi, &dev.desc),
                "Unexpected interface / 接口不匹配"
            );
            if report {
                println!(
                    "WinUSB OK · MI_{mi:02X} · class {:02X}/{:02X}",
                    dev.desc.bInterfaceClass, dev.desc.bInterfaceSubClass
                );
            }
            Ok(dev)
        }
    }

    pub(super) fn active(&self) -> bool {
        is_video(&self.desc)
    }

    fn timeout(&self, pipe: u8, ms: u32) -> Result<()> {
        // SAFETY: the policy takes a single ULONG by address.
        unsafe {
            check(WinUsb_SetPipePolicy(
                self.pipes(),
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
                check(WinUsb_QueryPipe(self.pipes(), 0, i, &mut info))?;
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
                check(WinUsb_ResetPipe(self.pipes(), pipe))?;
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
                self.pipes(),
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
                self.pipes(),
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

// libusb-win32 publishes its numbered direct-access link on the parent interface.
pub(super) fn filter_slot(serial: &str) -> Result<u8> {
    use windows_sys::Win32::System::Registry::{KEY_QUERY_VALUE, RRF_RT_REG_DWORD, RegCloseKey};
    let id = strings(&ids()?)
        .find(|id| matches_parent(id, serial))
        .context("Missing USB parent")?;
    let instance = wide(&id);
    let guid = GUID::from_u128(0xf9f3ff14_ae21_48a0_8a25_8011a7a931d9);
    let mut n = 0;
    // SAFETY: query only this present instance. Open an existing key for reading
    // and close it before checking the returned DWORD.
    unsafe {
        let rc = CM_Get_Device_Interface_List_SizeW(&mut n, &guid, instance.as_ptr(), 0);
        ensure!(
            rc == CR_SUCCESS && (2..=65536).contains(&n),
            "Filter interface / 过滤接口 rc={rc} size={n}"
        );
        let mut buf = vec![0u16; n as usize];
        let rc = CM_Get_Device_Interface_ListW(&guid, instance.as_ptr(), buf.as_mut_ptr(), n, 0);
        ensure!(
            rc == CR_SUCCESS && strings(&buf).count() == 1,
            "Expected one filter interface / 过滤接口数量异常 rc={rc}"
        );
        let mut key = null_mut();
        let rc = CM_Open_Device_Interface_KeyW(
            buf.as_ptr(),
            KEY_QUERY_VALUE,
            RegDisposition_OpenExisting,
            &mut key,
            0,
        );
        ensure!(rc == CR_SUCCESS, "Filter key / 接口注册表 rc={rc}");
        let mut slot = 0u32;
        let mut size = 4;
        let rc = RegGetValueW(
            key,
            null(),
            wide("LUsb0").as_ptr(),
            RRF_RT_REG_DWORD,
            null_mut(),
            (&raw mut slot).cast(),
            &mut size,
        );
        RegCloseKey(key);
        ensure!(
            rc == 0 && size == 4 && (1..=255).contains(&slot),
            "Filter link / 接口编号 rc={rc} value={slot}"
        );
        Ok(slot as u8)
    }
}

// Only the OS utility is elevated. No command shell, driver installation,
// hardware-ID selection, parent restart or automatic reboot.
pub(super) fn restart_mux(serial: &str) -> Result<()> {
    use windows_sys::{
        Win32::{
            Foundation::WAIT_OBJECT_0,
            System::{
                SystemInformation::GetSystemDirectoryW,
                Threading::{GetExitCodeProcess, WaitForSingleObject},
            },
            UI::Shell::{
                SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW,
            },
        },
        core::w,
    };
    ensure!(
        filter_present(serial)?,
        "Original filter missing / 原手机过滤接口不可用"
    );
    let id = node(serial, 1)?;
    ensure!(
        crate::qt::identity::mux_instance(&id),
        "Unexpected MI_01 instance"
    );
    let key = format!(r"SYSTEM\CurrentControlSet\Enum\{id}");
    ensure!(
        values(&key, "Service")
            .iter()
            .any(|s| s.eq_ignore_ascii_case("WINUSB")),
        "MI_01 needs WinUSB"
    );
    let args = wide(&format!(r#"/restart-device "{id}""#));
    let mut dir = [0u16; 512];
    // SAFETY: all strings are NUL terminated and live through the call.
    // The process handle is closed on every path following a successful launch.
    unsafe {
        let n = GetSystemDirectoryW(dir.as_mut_ptr(), dir.len() as u32) as usize;
        ensure!(n > 0 && n < dir.len(), "System directory unavailable");
        let exe = wide(&format!(r"{}\pnputil.exe", String::from_utf16(&dir[..n])?));
        let mut info = SHELLEXECUTEINFOW {
            cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC,
            lpVerb: w!("runas"),
            lpFile: exe.as_ptr(),
            lpDirectory: dir.as_ptr(),
            lpParameters: args.as_ptr(),
            nShow: 1,
            ..Default::default()
        };
        check(ShellExecuteExW(&mut info))?;
        ensure!(!info.hProcess.is_null(), "Missing PnPUtil handle");
        let mut code = 0;
        let done = WaitForSingleObject(info.hProcess, 15000) == WAIT_OBJECT_0
            && GetExitCodeProcess(info.hProcess, &mut code) != 0;
        CloseHandle(info.hProcess);
        ensure!(
            done,
            "PnPUtil completion unknown / 未确认完成，请等待命令退出"
        );
        ensure!(
            code != 3010,
            "3010 · Windows restart required / 请保存工作并重启电脑，本次不再请求重启接口"
        );
        ensure!(code == 0, "PnPUtil MI_01 exit / 返回 {code}");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mux_cannot_be_used_as_video() {
        let mut d = USB_INTERFACE_DESCRIPTOR {
            bInterfaceNumber: 1,
            bInterfaceClass: 255,
            bInterfaceSubClass: 254,
            bInterfaceProtocol: 2,
            ..Default::default()
        };
        assert!(valid_control(1, &d));
        assert!(!is_video(&d));
        d.bInterfaceSubClass = 42;
        assert!(!valid_control(1, &d));
        assert!(!is_video(&d));
        d.bInterfaceNumber = 2;
        assert!(is_video(&d));
        assert!(valid_control(2, &d));
        d.bInterfaceSubClass = 253;
        assert!(!is_video(&d));
        d.bInterfaceClass = 2;
        assert!(!valid_control(2, &d));
    }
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
