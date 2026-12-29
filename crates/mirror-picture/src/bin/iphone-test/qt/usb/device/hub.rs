//! Read the selected phone's configuration descriptors via its parent hub.
//! This works independently of whether another process owns the WinUSB pipe.
use super::{check, matches_parent, strings, wide};
use crate::qt::config;
use anyhow::{Context, Result, ensure};
use std::{
    io,
    mem::{offset_of, size_of},
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Devices::{DeviceAndDriverInstallation::*, Usb::*},
    Foundation::{CloseHandle, GENERIC_WRITE, HANDLE, INVALID_HANDLE_VALUE},
    Storage::FileSystem::{CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING},
    System::IO::DeviceIoControl,
};

struct Hub(HANDLE);
impl Drop for Hub {
    fn drop(&mut self) {
        // SAFETY: sole owner of the synchronous hub handle.
        unsafe {
            CloseHandle(self.0);
        }
    }
}

impl Hub {
    fn query(&self, code: u32, data: &mut [u8]) -> Result<usize> {
        let mut n = 0;
        let len = u32::try_from(data.len())?;
        let ptr = data.as_mut_ptr().cast();
        // SAFETY: both buffered queries use the same buffer for synchronous input/output.
        unsafe {
            check(DeviceIoControl(
                self.0,
                code,
                ptr,
                len,
                ptr,
                len,
                &mut n,
                null_mut(),
            ))?;
        }
        ensure!(n <= len, "Invalid hub reply");
        Ok(n as usize)
    }
    fn descriptor(&self, port: u32, index: u8, length: u16) -> Result<Vec<u8>> {
        const HEADER: usize = offset_of!(USB_DESCRIPTOR_REQUEST, Data);
        let mut buf = vec![0; HEADER + usize::from(length)];
        buf[..4].copy_from_slice(&port.to_le_bytes());
        buf[4..10].copy_from_slice(&[0x80, 6, index, 2, 0, 0]);
        buf[10..12].copy_from_slice(&length.to_le_bytes());
        let n = self.query(IOCTL_USB_GET_DESCRIPTOR_FROM_NODE_CONNECTION, &mut buf)?;
        ensure!(n == buf.len(), "Short configuration reply");
        Ok(buf.split_off(HEADER))
    }
}

pub(super) fn inspect(serial: &str, ids: &[u16]) -> Result<bool> {
    Ok(selected(serial, ids)?.is_some())
}

pub(super) fn selected(serial: &str, ids: &[u16]) -> Result<Option<(u8, u8)>> {
    let id = strings(ids)
        .find(|id| matches_parent(id, serial))
        .context("No matching USB parent")?;
    let (mut node, mut parent, mut port, mut size) = (0, 0, 0u32, 4);
    let mut name = [0u16; 512];
    // SAFETY: all CM strings are terminated and the address property is a DWORD.
    let hub = unsafe {
        ensure!(
            CM_Locate_DevNodeW(&mut node, wide(&id).as_ptr(), 0) == CR_SUCCESS
                && CM_Get_Parent(&mut parent, node, 0) == CR_SUCCESS
                && CM_Get_Device_IDW(parent, name.as_mut_ptr(), name.len() as u32, 0) == CR_SUCCESS
                && CM_Get_DevNode_Registry_PropertyW(
                    node,
                    CM_DRP_ADDRESS,
                    null_mut(),
                    (&mut port as *mut u32).cast(),
                    &mut size,
                    0
                ) == CR_SUCCESS
                && size == 4
                && (1..=255).contains(&port),
            "Hub port unavailable"
        );
        let mut paths = [0u16; 2048];
        ensure!(
            CM_Get_Device_Interface_ListW(
                &GUID_DEVINTERFACE_USB_HUB,
                name.as_ptr(),
                paths.as_mut_ptr(),
                paths.len() as u32,
                0
            ) == CR_SUCCESS
                && paths[0] != 0,
            "Hub path unavailable"
        );
        let h = CreateFileW(
            paths.as_ptr(),
            GENERIC_WRITE,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            null(),
            OPEN_EXISTING,
            0,
            null_mut(),
        );
        if h == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error()).context("Open hub");
        }
        Hub(h)
    };
    let mut info =
        [0u8; size_of::<USB_NODE_CONNECTION_INFORMATION_EX>() + 32 * size_of::<USB_PIPE_INFO>()];
    info[..4].copy_from_slice(&port.to_le_bytes());
    let n = hub.query(IOCTL_USB_GET_NODE_CONNECTION_INFORMATION_EX, &mut info)?;
    ensure!(
        n >= offset_of!(USB_NODE_CONNECTION_INFORMATION_EX, PipeList),
        "Short hub reply"
    );
    // Read only the packed device descriptor, avoiding any bool or enum fields.
    let offset = offset_of!(USB_NODE_CONNECTION_INFORMATION_EX, DeviceDescriptor);
    // SAFETY: info contains the fixed header. All fields of the descriptor are integers.
    let desc = unsafe {
        info.as_ptr()
            .add(offset)
            .cast::<USB_DEVICE_DESCRIPTOR>()
            .read_unaligned()
    };
    ensure!(
        desc.idVendor == 0x05ac
            && desc.idProduct == 0x12a8
            && (1..=16).contains(&desc.bNumConfigurations),
        "Unexpected USB device"
    );
    let active = info[offset_of!(
        USB_NODE_CONNECTION_INFORMATION_EX,
        CurrentConfigurationValue
    )];
    println!(
        "USB active / 当前配置 {active} · total / 总数 {}",
        desc.bNumConfigurations
    );
    let mut advertised = false;
    for index in 0..desc.bNumConfigurations {
        let head = hub.descriptor(port, index, 9)?;
        let length = u16::from_le_bytes([head[2], head[3]]);
        ensure!(
            (9..=16384).contains(&length),
            "Unexpected USB configuration length"
        );
        let cfg = config::parse(&hub.descriptor(port, index, length)?)?;
        if cfg.video.is_some() {
            advertised = true;
            if cfg.value == active {
                println!(
                    "FF/2A selected / 当前配置已含视频接口 MI_{:02X}",
                    cfg.video.unwrap_or_default()
                );
                return Ok(cfg.video.map(|mi| (active, mi)));
            }
        }
        let video = cfg
            .video
            .map_or_else(|| "-".into(), |v| format!("MI_{v:02X}"));
        println!(
            "Config / 配置 {} · mux {} · FF/2A {video}",
            cfg.value, cfg.mux
        );
    }
    if advertised {
        println!("FF/2A not selected / 手机提供视频配置，Windows 未选中");
    } else {
        println!("No FF/2A advertised / 当前未发现视频配置");
    }
    Ok(None)
}
