//! Manual binding of the Windows inbox WinUSB driver to ONE video function.
//! Never supply a hardware ID to an update API or install a new driver package.
use super::*;
use windows_sys::{
    Win32::{
        Foundation::{ERROR_FILE_NOT_FOUND, ERROR_NO_MORE_ITEMS},
        System::{Registry::*, SystemInformation::GetWindowsDirectoryW, Threading::*},
        UI::Shell::IsUserAnAdmin,
    },
    core::w,
};

const INTERFACE: &str = "{F87B3460-3E70-48B9-96EB-4C41906547CA}";
const JOURNAL: &str = r"SOFTWARE\AgentMobile\QuickTimeFilterV1";
const ENUM: &str = r"SYSTEM\CurrentControlSet\Enum";
const HOLD: *const u16 = w!("Local\\AgentMobileMI02MaintenanceV1");

pub(in crate::qt::usb) struct Hold(HANDLE);
impl Drop for Hold {
    fn drop(&mut self) {
        // SAFETY: only this owner closes the event.
        unsafe {
            CloseHandle(self.0);
        }
    }
}
pub(in crate::qt::usb) fn hold() -> Result<Hold> {
    // SAFETY: process-local guard for the named maintenance window.
    let h = unsafe { CreateEventW(null(), 1, 0, HOLD) };
    ensure!(
        !h.is_null(),
        "Cannot advertise maintenance / 无法建立维护窗口"
    );
    Ok(Hold(h))
}

fn one(path: &str, key: &str) -> Result<String> {
    let mut v = values(path, key);
    ensure!(v.len() == 1, "Expected one {key} / 属性不存在或不唯一");
    Ok(v.remove(0))
}

fn target() -> Result<(String, String)> {
    let extra = format!(r"{JOURNAL}\ComparisonPhone");
    let parent = if values(JOURNAL, "Platform") == ["27"] {
        ensure!(
            values(&extra, "Platform") == ["18"],
            "Missing iOS 18 snapshot"
        );
        one(&extra, "Parent")?
    } else {
        one(JOURNAL, "Parent")?
    };
    let serial = parent.rsplit_once('\\').context("Invalid snapshot")?.1;
    ensure!(
        crate::qt::identity::canonical(serial.as_bytes()).is_some()
            && matches_parent(&parent, serial)
            && filter_present(serial)?,
        "Original filtered phone required / 需要原过滤设备"
    );
    let list = ids()?;
    ensure!(
        strings(&list)
            .filter(|s| s
                .to_ascii_uppercase()
                .starts_with(r"USB\VID_05AC&PID_12A8\"))
            .count()
            == 1,
        "Connect one iPhone / 仅连接原手机"
    );
    let mux = node(serial, 1)?;
    ensure!(
        one(&format!(r"{ENUM}\{mux}"), "Service")?.eq_ignore_ascii_case("WINUSB"),
        "Apple MI_01 changed / 苹果接口变化"
    );
    let child = node(serial, 2)?;
    let key = format!(r"{ENUM}\{child}");
    ensure!(
        video_child(&child, &values(&key, "CompatibleIDs")),
        "MI_02 is not FF/2A / 视频接口类型不匹配"
    );
    Ok((serial.to_owned(), child))
}

struct List(HDEVINFO);
impl Drop for List {
    fn drop(&mut self) {
        // SAFETY: owns the list and all driver nodes in it.
        unsafe {
            SetupDiDestroyDeviceInfoList(self.0);
        }
    }
}

fn text(v: &[u16]) -> String {
    String::from_utf16_lossy(&v[..v.iter().position(|&x| x == 0).unwrap_or(v.len())])
}

impl List {
    fn new(install: bool) -> Result<Self> {
        // SAFETY: global class list restricted to the exact system INF. No device is modified.
        unsafe {
            let set = SetupDiCreateDeviceInfoList(null(), null_mut());
            if set == -1 {
                return Err(io::Error::last_os_error().into());
            }
            let list = Self(set);
            if !install {
                return Ok(list);
            }
            let mut params = SP_DEVINSTALL_PARAMS_W {
                cbSize: size_of::<SP_DEVINSTALL_PARAMS_W>() as u32,
                ..Default::default()
            };
            check(SetupDiGetDeviceInstallParamsW(set, null(), &mut params))?;
            params.Flags |= DI_ENUMSINGLEINF;
            params.FlagsEx |= DI_FLAGSEX_ALLOWEXCLUDEDDRVS;
            let mut buf = [0; 260];
            let n = GetWindowsDirectoryW(buf.as_mut_ptr(), 260) as usize;
            ensure!(n > 0 && n < buf.len(), "Windows directory unavailable");
            let path = wide(&format!(r"{}\INF\winusb.inf", text(&buf)));
            ensure!(
                path.len() <= params.DriverPath.len(),
                "Windows path too long"
            );
            params.DriverPath[..path.len()].copy_from_slice(&path);
            check(SetupDiSetDeviceInstallParamsW(set, null(), &params))?;
            check(SetupDiBuildDriverInfoList(
                set,
                null_mut(),
                SPDIT_CLASSDRIVER,
            ))
            .context("Windows winusb.inf")?;
            Ok(list)
        }
    }
    fn open(&self, id: &str, install: bool) -> Result<SP_DEVINFO_DATA> {
        let mut d = SP_DEVINFO_DATA {
            cbSize: size_of::<SP_DEVINFO_DATA>() as u32,
            ..Default::default()
        };
        // SAFETY: open one existing instance by ID, inheriting the vetted class list.
        unsafe {
            check(SetupDiOpenDeviceInfoW(
                self.0,
                wide(id).as_ptr(),
                null_mut(),
                if install { DIOD_INHERIT_CLASSDRVS } else { 0 },
                &mut d,
            ))?;
        }
        Ok(d)
    }
    fn inbox(&self, device: *const SP_DEVINFO_DATA) -> Result<SP_DRVINFO_DATA_V2_W> {
        #[repr(C)]
        struct Detail {
            head: SP_DRVINFO_DETAIL_DATA_W,
            extra: [u16; 4096],
        }
        let mut found = None;
        for i in 0..64 {
            let mut driver = SP_DRVINFO_DATA_V2_W {
                cbSize: size_of::<SP_DRVINFO_DATA_V2_W>() as u32,
                ..Default::default()
            };
            // SAFETY: fixed-size, aligned detail storage with space for the variable ID list.
            unsafe {
                if SetupDiEnumDriverInfoW(self.0, device, SPDIT_CLASSDRIVER, i, &mut driver) == 0 {
                    let err = io::Error::last_os_error();
                    if err.raw_os_error() == Some(ERROR_NO_MORE_ITEMS as i32) {
                        break;
                    }
                    return Err(err.into());
                }
                let mut detail = Detail {
                    head: SP_DRVINFO_DETAIL_DATA_W {
                        cbSize: size_of::<SP_DRVINFO_DETAIL_DATA_W>() as u32,
                        ..Default::default()
                    },
                    extra: [0; 4096],
                };
                check(SetupDiGetDriverInfoDetailW(
                    self.0,
                    device,
                    &driver,
                    (&mut detail as *mut Detail).cast(),
                    size_of::<Detail>() as u32,
                    null_mut(),
                ))?;
                let pos = std::mem::offset_of!(SP_DRVINFO_DETAIL_DATA_W, HardwareID);
                let id = std::slice::from_raw_parts(
                    (&detail as *const Detail)
                        .cast::<u8>()
                        .add(pos)
                        .cast::<u16>(),
                    4096,
                );
                if !text(id).eq_ignore_ascii_case(r"USB\MS_COMP_WINUSB") {
                    continue;
                }
                let mut info = SP_DRVINSTALL_PARAMS {
                    cbSize: size_of::<SP_DRVINSTALL_PARAMS>() as u32,
                    ..Default::default()
                };
                check(SetupDiGetDriverInstallParamsW(
                    self.0, device, &driver, &mut info,
                ))?;
                println!("Windows WinUSB · flags / 驱动标记 0x{:x}", info.Flags);
                ensure!(
                    text(&detail.head.InfFileName)
                        .to_ascii_lowercase()
                        .ends_with(r"\winusb.inf")
                        && text(&driver.ProviderName).eq_ignore_ascii_case("Microsoft")
                        && info.Flags & DNF_BAD_DRIVER == 0
                        && info.Flags & (DNF_INBOX_DRIVER | DNF_INF_IS_SIGNED)
                            == DNF_INBOX_DRIVER | DNF_INF_IS_SIGNED,
                    "Signed inbox WinUSB not verified / 未确认系统签名驱动"
                );
                ensure!(found.is_none(), "Multiple WinUSB models");
                found = Some(driver);
            }
        }
        found.context("No inbox WinUSB model / 未找到系统 WinUSB 型号")
    }
}

pub(in crate::qt::usb) fn inspect(serial: &str) -> Result<bool> {
    let (expected, child) = target()?;
    ensure!(
        matches_parent(&format!(r"USB\VID_05AC&PID_12A8\{expected}"), serial),
        "Wrong parent"
    );
    let list = List::new(true)?;
    let dev = list.open(&child, true)?;
    list.inbox(&dev)?;
    println!("MI_02 inbox candidate verified / 已确认系统候选驱动，尚未验证安装");
    let key = format!(r"{ENUM}\{child}");
    Ok(values(&key, "Service")
        .iter()
        .any(|s| s.eq_ignore_ascii_case("WinUSB")))
}

fn parameters(list: &List, d: &SP_DEVINFO_DATA) -> Result<()> {
    // SAFETY: per-device hardware key of this MI_02 only. Never replace registered GUIDs.
    unsafe {
        let h = SetupDiCreateDevRegKeyW(list.0, d, DICS_FLAG_GLOBAL, 0, DIREG_DEV, null(), null());
        ensure!(
            !h.is_null() && h != INVALID_HANDLE_VALUE,
            "Cannot open MI_02 device key / 请检查管理员权限"
        );
        let missing = |name| {
            RegQueryValueExW(h, name, null(), null_mut(), null_mut(), null_mut())
                == ERROR_FILE_NOT_FOUND
        };
        let clear = missing(w!("DeviceInterfaceGUIDs")) && missing(w!("DeviceInterfaceGUID"));
        let data = wide(&format!("{INTERFACE}\0"));
        let ok = clear
            && RegSetValueExW(
                h,
                w!("DeviceInterfaceGUIDs"),
                0,
                REG_MULTI_SZ,
                data.as_ptr().cast(),
                (data.len() * 2) as u32,
            ) == 0;
        RegCloseKey(h);
        ensure!(ok, "Cannot reserve video GUID / 接口已有注册或无法写入");
    }
    Ok(())
}

fn vacant(path: &str, name: &str) -> bool {
    // Missing is different from inaccessible or malformed.
    unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            wide(path).as_ptr(),
            wide(name).as_ptr(),
            RRF_RT_ANY,
            null_mut(),
            null_mut(),
            null_mut(),
        ) == ERROR_FILE_NOT_FOUND
    }
}

fn video_child(id: &str, compatible: &[String]) -> bool {
    id.rsplit_once('\\').is_some_and(|(prefix, tail)| {
        !tail.is_empty() && prefix.eq_ignore_ascii_case(r"USB\VID_05AC&PID_12A8&MI_02")
    }) && compatible
        .iter()
        .any(|s| s.eq_ignore_ascii_case(r"USB\Class_FF&SubClass_2A"))
}

pub(in crate::qt::usb) fn change(remove: bool) -> Result<()> {
    // SAFETY: query only the current process token.
    ensure!(
        unsafe { IsUserAnAdmin() } != 0,
        "Administrator required / 需要单独以管理员身份运行"
    );
    let maintenance = || -> Result<Hold> {
        // SAFETY: open only an existing maintenance event, never create one here.
        let h = unsafe { OpenEventW(0x00100000, 0, HOLD) };
        ensure!(!h.is_null(), "Start mode 14 first / 请先保持模式 14 运行");
        Ok(Hold(h))
    };
    drop(maintenance()?);
    let (serial, child) = target()?;
    crate::desktop::check(&serial)?;
    let key = format!(r"{ENUM}\{child}");
    let list = List::new(!remove)?;
    let d = list.open(&child, !remove)?;
    let driver = if remove { None } else { Some(list.inbox(&d)?) };
    println!(
        "Only this iPhone's MI_02. Close sync and previews. USB may disconnect. / 仅操作原手机 MI_02，请先关闭同步和预览，USB 可能断开。"
    );
    crate::confirm(if remove { "REMOVE" } else { "INSTALL" })?;
    let _hold = maintenance()?;
    ensure!(
        target()? == (serial.clone(), child) && hub::selected(&serial, &ids()?)? == Some((5, 2)),
        "USB changed / 当前配置或设备不匹配"
    );
    let params = format!(r"{key}\Device Parameters");
    let service = values(&key, "Service");
    let mut reboot = 0;
    // SAFETY: the scoped list and exact original devnode stay live throughout. No
    // wildcard or class-wide installation. A reboot is always left to the user.
    unsafe {
        let (mut status, mut problem) = (0, 0);
        ensure!(
            CM_Get_DevNode_Status(&mut status, &mut problem, d.DevInst, 0) == CR_SUCCESS,
            "Device left"
        );
        if let Some(driver) = driver {
            ensure!(
                vacant(&key, "Service")
                    && problem == 28
                    && vacant(&key, "Driver")
                    && vacant(&key, "UpperFilters")
                    && vacant(&key, "LowerFilters"),
                "Expected unbound MI_02 code 28 / 拒绝覆盖已有驱动"
            );
            parameters(&list, &d)?;
            check(DiInstallDevice(null_mut(),list.0,&d,&driver,DIIDFLAG_NOFINISHINSTALLUI,&mut reboot)).context("Install failed · use mode 16 before closing 14 / 安装失败，请保持模式 14 并运行 16 清理")?;
        } else {
            ensure!(
                one(&params, "DeviceInterfaceGUIDs")? == INTERFACE,
                "No matching install marker / 无本工具标记"
            );
            if !service.is_empty() {
                let class = one(&key, "Driver")?;
                ensure!(
                    service.len() == 1
                        && service[0].eq_ignore_ascii_case("WinUSB")
                        && one(
                            &format!(r"SYSTEM\CurrentControlSet\Control\Class\{class}"),
                            "InfPath"
                        )?
                        .eq_ignore_ascii_case("winusb.inf"),
                    "Driver changed / 驱动已变化，停止回退"
                );
            } else {
                ensure!(
                    problem == 28 && vacant(&key, "Service") && vacant(&key, "Driver"),
                    "Unexpected MI_02 state"
                );
                let h =
                    SetupDiOpenDevRegKey(list.0, &d, DICS_FLAG_GLOBAL, 0, DIREG_DEV, KEY_SET_VALUE);
                ensure!(
                    h != INVALID_HANDLE_VALUE && !h.is_null(),
                    "MI_02 key unavailable"
                );
                let status = RegDeleteValueW(h, w!("DeviceInterfaceGUIDs"));
                RegCloseKey(h);
                ensure!(status == 0, "MI_02 cleanup error {status}");
                println!("Removed reserved GUID / 未绑定驱动，仅撤销预留接口标识");
                return Ok(());
            }
            check(DiUninstallDevice(null_mut(), list.0, &d, 0, &mut reboot))?;
        }
    }
    if reboot != 0 && crate::desktop::enabled() {
        std::process::exit(3010);
    }
    if reboot != 0 {
        println!("Restart Windows required / 保存工作后重启电脑");
    } else {
        println!(
            "Request completed · verify after USB reconnect / 请求完成，退出模式 14 后重新连接验证"
        );
    }
    Ok(())
}

#[test]
fn system_driver_catalog_only() {
    List::new(true).unwrap().inbox(null()).unwrap();
}

#[test]
fn reject_other_functions_even_when_driverless() {
    let video = [r"USB\Class_FF&SubClass_2A".to_string()];
    let id = r"USB\VID_05AC&PID_12A8&MI_02\MOCK";
    assert!(video_child(id, &video));
    assert!(!video_child(id, &[r"USB\Class_FF&SubClass_FE".into()]));
    for suffix in ["MI_00", "MI_01", "MI_020", ""] {
        assert!(!video_child(&id.replace("MI_02", suffix), &video));
    }
}
