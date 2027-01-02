//! ym-rs-setup: скачивает последнюю версию ym-rs.exe с GitHub Releases,
//! проверяет SHA-256, ставит в %LOCALAPPDATA%\Programs\ym-rs, создаёт ярлыки
//! и запись в «Установленных приложениях». Без внешних зависимостей.
//!
//! Ярлыки создаются через COM (IShellLinkW), процессы закрываются через
//! Toolhelp API, отложенное удаление каталога выполняет сам установщик в
//! режиме `--cleanup-dir` — без PowerShell и cmd.exe.

#![windows_subsystem = "console"]

mod http;
mod sha256;

use std::env;
use std::ffi::c_void;
use std::fs;
use std::io::{self, Write};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::ptr;

const REPO: &str = "El0Dimasso/ym-rs";
const LATEST_API: &str = "https://api.github.com/repos/El0Dimasso/ym-rs/releases/latest";
const APP_URL: &str = "https://github.com/El0Dimasso/ym-rs/releases/latest/download/ym-rs.exe";
const SUMS_URL: &str = "https://github.com/El0Dimasso/ym-rs/releases/latest/download/SHA256SUMS.txt";
const UNINSTALL_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\ym-rs";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const DETACHED_PROCESS: u32 = 0x0000_0008;

const CLSID_SHELL_LINK: Guid = Guid {
    data1: 0x0002_1401,
    data2: 0,
    data3: 0,
    data4: [0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46],
};
const IID_ISHELL_LINK_W: Guid = Guid {
    data1: 0x0002_14F9,
    data2: 0,
    data3: 0,
    data4: [0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46],
};
const IID_IPERSIST_FILE: Guid = Guid {
    data1: 0x0000_010B,
    data2: 0,
    data3: 0,
    data4: [0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46],
};

#[repr(C)]
struct Guid {
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
}

const FOLDERID_DESKTOP: Guid = Guid {
    data1: 0xB4BF_CC3A,
    data2: 0xDB2C,
    data3: 0x424C,
    data4: [0xB0, 0x29, 0x7F, 0xE9, 0x9A, 0x87, 0xC6, 0x41],
};

type Hkey = *mut c_void;

#[repr(C)]
struct ProcessEntry32W {
    dw_size: u32,
    cnt_usage: u32,
    th32_process_id: u32,
    th32_default_heap_id: usize,
    th32_module_id: u32,
    cnt_threads: u32,
    th32_parent_process_id: u32,
    pc_pri_class_base: i32,
    dw_flags: u32,
    sz_exe_file: [u16; 260],
}

#[link(name = "kernel32")]
extern "system" {
    fn SetConsoleOutputCP(code_page: u32) -> i32;
    fn CreateToolhelp32Snapshot(flags: u32, pid: u32) -> *mut c_void;
    fn Process32FirstW(snapshot: *mut c_void, entry: *mut ProcessEntry32W) -> i32;
    fn Process32NextW(snapshot: *mut c_void, entry: *mut ProcessEntry32W) -> i32;
    fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut c_void;
    fn QueryFullProcessImageNameW(process: *mut c_void, flags: u32, name: *mut u16, size: *mut u32) -> i32;
    fn TerminateProcess(process: *mut c_void, code: u32) -> i32;
    fn CloseHandle(handle: *mut c_void) -> i32;
    fn MoveFileExW(existing: *const u16, new_name: *const u16, flags: u32) -> i32;
}

#[link(name = "shell32")]
extern "system" {
    fn SHGetKnownFolderPath(rfid: *const Guid, flags: u32, token: *mut c_void, path: *mut *mut u16) -> i32;
}

#[link(name = "ole32")]
extern "system" {
    fn CoTaskMemFree(pv: *mut c_void);
    fn CoInitializeEx(reserved: *mut c_void, coinit: u32) -> i32;
    fn CoUninitialize();
    fn CoCreateInstance(
        clsid: *const Guid,
        outer: *mut c_void,
        clsctx: u32,
        iid: *const Guid,
        out: *mut *mut c_void,
    ) -> i32;
}

#[link(name = "advapi32")]
extern "system" {
    fn RegCreateKeyExW(
        hkey: Hkey,
        subkey: *const u16,
        reserved: u32,
        class: *mut u16,
        options: u32,
        sam: u32,
        security: *mut c_void,
        result: *mut Hkey,
        disposition: *mut u32,
    ) -> i32;
    fn RegSetValueExW(
        hkey: Hkey,
        name: *const u16,
        reserved: u32,
        ty: u32,
        data: *const u8,
        cb: u32,
    ) -> i32;
    fn RegDeleteTreeW(hkey: Hkey, subkey: *const u16) -> i32;
    fn RegCloseKey(hkey: Hkey) -> i32;
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

#[derive(Debug, Default, PartialEq)]
struct Args {
    uninstall: bool,
    silent: bool,
    no_launch: bool,
    no_shortcuts: bool,
    no_registry: bool,
    help: bool,
    dir: Option<PathBuf>,
    cleanup_dir: Option<PathBuf>,
}

fn parse_args<I: IntoIterator<Item = String>>(iter: I) -> Result<Args, String> {
    let mut a = Args::default();
    let mut it = iter.into_iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--uninstall" => a.uninstall = true,
            "--silent" => a.silent = true,
            "--no-launch" => a.no_launch = true,
            "--no-shortcuts" => a.no_shortcuts = true,
            "--no-registry" => a.no_registry = true,
            "--help" | "-h" => {
                a.help = true;
                return Ok(a);
            }
            "--dir" => {
                let v = it.next().ok_or_else(|| "После --dir нужен путь к каталогу".to_string())?;
                if v.is_empty() {
                    return Err("Пустой путь после --dir".into());
                }
                a.dir = Some(PathBuf::from(v));
            }
            other if other.starts_with("--dir=") => {
                let v = &other["--dir=".len()..];
                if v.is_empty() {
                    return Err("Пустой путь в --dir=".into());
                }
                a.dir = Some(PathBuf::from(v));
            }
            "--cleanup-dir" => {
                let v = it.next().ok_or_else(|| "После --cleanup-dir нужен путь".to_string())?;
                if v.is_empty() {
                    return Err("Пустой путь после --cleanup-dir".into());
                }
                a.cleanup_dir = Some(PathBuf::from(v));
            }
            other if other.starts_with("--cleanup-dir=") => {
                let v = &other["--cleanup-dir=".len()..];
                if v.is_empty() {
                    return Err("Пустой путь в --cleanup-dir=".into());
                }
                a.cleanup_dir = Some(PathBuf::from(v));
            }
            other => return Err(format!("Неизвестный аргумент: {other} (см. --help)")),
        }
    }
    Ok(a)
}

fn parse_sums(text: &str, filename: &str) -> Option<String> {
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut parts = line.split_whitespace();
        let hash = parts.next()?;
        let name = parts.next()?;
        let name = name.trim_start_matches('*');
        if name.eq_ignore_ascii_case(filename)
            && hash.len() == 64
            && hash.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

fn version_from_release_json(json: &str) -> Option<String> {
    let key = "\"tag_name\"";
    let pos = json.find(key)?;
    let rest = json[pos + key.len()..].trim_start();
    let rest = rest.strip_prefix(':')?.trim_start();
    let rest = rest.strip_prefix('"')?;
    let end = rest.find('"')?;
    let tag = rest[..end].trim();
    let v = tag.trim_start_matches(|c| c == 'v' || c == 'V');
    if v.is_empty() {
        None
    } else {
        Some(v.to_string())
    }
}

fn default_install_dir() -> PathBuf {
    match env::var_os("LOCALAPPDATA") {
        Some(v) if !v.is_empty() => PathBuf::from(v).join("Programs").join("ym-rs"),
        _ => env::temp_dir().join("Programs").join("ym-rs"),
    }
}

/// Тестируемая часть установки: положить src в dir\ym-rs.exe, сохранив
/// предыдущую версию как ym-rs.exe.old (переименование запущенного exe разрешено).
fn install_file(dir: &Path, src: &Path) -> Result<(), String> {
    fs::create_dir_all(dir).map_err(|e| format!("Не удалось создать каталог {}: {e}", dir.display()))?;
    let dst = dir.join("ym-rs.exe");
    let old = dir.join("ym-rs.exe.old");
    if old.exists() {
        let _ = fs::remove_file(&old);
    }
    let mut moved_to: Option<PathBuf> = None;
    if dst.exists() {
        let target_old = if old.exists() {
            dir.join(format!("ym-rs.exe.old.{}", std::process::id()))
        } else {
            old.clone()
        };
        fs::rename(&dst, &target_old).map_err(|_| "Закройте ym-rs и повторите установку.".to_string())?;
        moved_to = Some(target_old);
    }
    match fs::copy(src, &dst) {
        Ok(_) => Ok(()),
        Err(e) => {
            let _ = fs::remove_file(&dst);
            if let Some(old_path) = moved_to {
                let _ = fs::rename(&old_path, &dst);
            }
            Err(format!("Не удалось установить ym-rs.exe: {e}"))
        }
    }
}

fn desktop_dir() -> Option<PathBuf> {
    unsafe {
        let mut p: *mut u16 = ptr::null_mut();
        let hr = SHGetKnownFolderPath(&FOLDERID_DESKTOP, 0, ptr::null_mut(), &mut p);
        if hr == 0 && !p.is_null() {
            let mut len = 0usize;
            while *p.add(len) != 0 {
                len += 1;
            }
            let s = String::from_utf16_lossy(std::slice::from_raw_parts(p, len));
            CoTaskMemFree(p as *mut c_void);
            if !s.is_empty() {
                return Some(PathBuf::from(s));
            }
        }
    }
    if let Some(up) = env::var_os("USERPROFILE") {
        let d = PathBuf::from(up).join("Desktop");
        if d.exists() {
            return Some(d);
        }
    }
    if let Some(od) = env::var_os("OneDrive") {
        let d = PathBuf::from(od).join("Desktop");
        if d.exists() {
            return Some(d);
        }
    }
    None
}

fn desktop_lnk() -> Option<PathBuf> {
    desktop_dir().map(|d| d.join("ym-rs.lnk"))
}

fn startmenu_lnk() -> Option<PathBuf> {
    env::var_os("APPDATA").map(|a| {
        PathBuf::from(a)
            .join("Microsoft")
            .join("Windows")
            .join("Start Menu")
            .join("Programs")
            .join("ym-rs.lnk")
    })
}

unsafe fn vtable_entry(obj: *mut c_void, slot: usize) -> *const c_void {
    let vtable = *(obj as *const *const *const c_void);
    *vtable.add(slot)
}

/// Creates a .lnk shortcut natively through IShellLinkW + IPersistFile.
fn create_shortcut(lnk: &Path, dir: &Path) -> Result<(), String> {
    if let Some(parent) = lnk.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("Не удалось создать {}: {e}", parent.display()))?;
    }
    let target = wide(&dir.join("ym-rs.exe").to_string_lossy());
    let workdir = wide(&dir.to_string_lossy());
    let icon = wide(&dir.join("ym-rs.exe").to_string_lossy());
    let desc = wide("ym-rs — Яндекс Музыка на Rust");
    let lnk_w = wide(&lnk.to_string_lossy());
    unsafe {
        let init = CoInitializeEx(ptr::null_mut(), 0x2);
        let did_init = init == 0 || init == 1;
        if init < 0 {
            return Err(format!("Не удалось инициализировать COM (код 0x{:08X})", init as u32));
        }
        let mut link: *mut c_void = ptr::null_mut();
        let hr = CoCreateInstance(
            &CLSID_SHELL_LINK,
            ptr::null_mut(),
            1,
            &IID_ISHELL_LINK_W,
            &mut link,
        );
        if hr < 0 || link.is_null() {
            if did_init {
                CoUninitialize();
            }
            return Err(format!("Не удалось создать ярлык {} (COM 0x{:08X})", lnk.display(), hr as u32));
        }
        type SetPathFn = unsafe extern "system" fn(*mut c_void, *const u16) -> i32;
        type SetDescriptionFn = unsafe extern "system" fn(*mut c_void, *const u16) -> i32;
        type SetWorkingDirectoryFn = unsafe extern "system" fn(*mut c_void, *const u16) -> i32;
        type SetIconLocationFn = unsafe extern "system" fn(*mut c_void, *const u16, i32) -> i32;
        type QueryInterfaceFn =
            unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> i32;
        type ReleaseFn = unsafe extern "system" fn(*mut c_void) -> u32;
        type SaveFn = unsafe extern "system" fn(*mut c_void, *const u16, i32) -> i32;

        let mut result = Ok(());
        let set_path: SetPathFn = std::mem::transmute(vtable_entry(link, 20));
        let set_desc: SetDescriptionFn = std::mem::transmute(vtable_entry(link, 7));
        let set_dir: SetWorkingDirectoryFn = std::mem::transmute(vtable_entry(link, 9));
        let set_icon: SetIconLocationFn = std::mem::transmute(vtable_entry(link, 17));
        if set_path(link, target.as_ptr()) < 0
            || set_desc(link, desc.as_ptr()) < 0
            || set_dir(link, workdir.as_ptr()) < 0
            || set_icon(link, icon.as_ptr(), 0) < 0
        {
            result = Err(format!("Не удалось заполнить ярлык {}", lnk.display()));
        }
        if result.is_ok() {
            let qi: QueryInterfaceFn = std::mem::transmute(vtable_entry(link, 0));
            let mut pf: *mut c_void = ptr::null_mut();
            let qhr = qi(link, &IID_IPERSIST_FILE, &mut pf);
            if qhr < 0 || pf.is_null() {
                result = Err(format!("Не удалось сохранить ярлык {} (COM 0x{:08X})", lnk.display(), qhr as u32));
            } else {
                let save: SaveFn = std::mem::transmute(vtable_entry(pf, 6));
                let shr = save(pf, lnk_w.as_ptr(), 1);
                if shr < 0 {
                    result = Err(format!("Не удалось сохранить ярлык {} (COM 0x{:08X})", lnk.display(), shr as u32));
                }
                let rel: ReleaseFn = std::mem::transmute(vtable_entry(pf, 2));
                rel(pf);
            }
        }
        let rel: ReleaseFn = std::mem::transmute(vtable_entry(link, 2));
        rel(link);
        if did_init {
            CoUninitialize();
        }
        result
    }
}

fn create_shortcuts(dir: &Path) -> Result<(), String> {
    let mut made = false;
    if let Some(p) = desktop_lnk() {
        create_shortcut(&p, dir)?;
        println!("Ярлык на рабочем столе: {}", p.display());
        made = true;
    }
    if let Some(p) = startmenu_lnk() {
        create_shortcut(&p, dir)?;
        println!("Ярлык в меню «Пуск»: {}", p.display());
        made = true;
    }
    if !made {
        return Err("Не удалось определить папки для ярлыков".into());
    }
    Ok(())
}

fn reg_set_sz(h: Hkey, name: &str, value: &str) -> i32 {
    let n = wide(name);
    let v = wide(value);
    unsafe {
        RegSetValueExW(
            h,
            n.as_ptr(),
            0,
            1, // REG_SZ
            v.as_ptr() as *const u8,
            (v.len() * 2) as u32,
        )
    }
}

fn reg_set_dword(h: Hkey, name: &str, value: u32) -> i32 {
    let n = wide(name);
    unsafe {
        RegSetValueExW(
            h,
            n.as_ptr(),
            0,
            4, // REG_DWORD
            &value as *const u32 as *const u8,
            4,
        )
    }
}

fn write_uninstall_registry(dir: &Path, version: &str, exe_size: u64) -> Result<(), String> {
    let sub = wide(UNINSTALL_KEY);
    let mut hkey: Hkey = ptr::null_mut();
    let mut disp: u32 = 0;
    let hkcu = 0x8000_0001usize as Hkey;
    let r = unsafe {
        RegCreateKeyExW(
            hkcu,
            sub.as_ptr(),
            0,
            ptr::null_mut(),
            0,
            0x20006, // KEY_WRITE
            ptr::null_mut(),
            &mut hkey,
            &mut disp,
        )
    };
    if r != 0 {
        return Err(format!("Не удалось открыть ключ реестра HKCU\\{UNINSTALL_KEY} (код {r})"));
    }
    let dir_s = dir.to_string_lossy().to_string();
    let exe_s = dir.join("ym-rs.exe").to_string_lossy().to_string();
    let setup_s = dir.join("ym-rs-setup.exe").to_string_lossy().to_string();
    let res = (|| -> Result<(), String> {
        let set = |name: &str, val: &str| -> Result<(), String> {
            let rc = reg_set_sz(hkey, name, val);
            if rc == 0 {
                Ok(())
            } else {
                Err(format!("Не удалось записать {name} в реестр (код {rc})"))
            }
        };
        set("DisplayName", "ym-rs — неофициальный клиент Яндекс Музыки")?;
        set("DisplayVersion", version)?;
        set("Publisher", "El0Dimasso")?;
        set("InstallLocation", &dir_s)?;
        set("DisplayIcon", &format!("{exe_s},0"))?;
        set("UninstallString", &format!("\"{setup_s}\" --uninstall"))?;
        for (n, v) in [("NoModify", 1u32), ("NoRepair", 1u32)] {
            let rc = reg_set_dword(hkey, n, v);
            if rc != 0 {
                return Err(format!("Не удалось записать {n} в реестр (код {rc})"));
            }
        }
        let kb = ((exe_size + 1023) / 1024).max(1) as u32;
        let rc = reg_set_dword(hkey, "EstimatedSize", kb);
        if rc != 0 {
            return Err(format!("Не удалось записать EstimatedSize в реестр (код {rc})"));
        }
        Ok(())
    })();
    unsafe {
        RegCloseKey(hkey);
    }
    res
}

fn delete_uninstall_registry() {
    let sub = wide(UNINSTALL_KEY);
    let hkcu = 0x8000_0001usize as Hkey;
    unsafe {
        RegDeleteTreeW(hkcu, sub.as_ptr());
    }
}

fn pause_if_needed(silent: bool) {
    if silent {
        return;
    }
    println!();
    print!("Нажмите Enter…");
    let _ = io::stdout().flush();
    let mut line = String::new();
    let _ = io::stdin().read_line(&mut line);
}

fn print_help() {
    println!(
        "ym-rs-setup — установщик ym-rs\n\
         \n\
         Использование: ym-rs-setup.exe [параметры]\n\
         \n\
         Параметры:\n\
         \x20 --uninstall        удалить ym-rs\n\
         \x20 --silent           без паузы в конце (и без автозапуска)\n\
         \x20 --no-launch        не запускать приложение после установки\n\
         \x20 --dir <путь>       каталог установки (по умолчанию %LOCALAPPDATA%\\Programs\\ym-rs)\n\
         \x20 --no-shortcuts     не создавать ярлыки\n\
         \x20 --no-registry      не писать запись в «Установленные приложения»\n\
         \x20 --help             эта справка\n\
         \n\
         Установщик скачивает последнюю версию ym-rs.exe с GitHub Releases\n\
         ({repo}), проверяет SHA-256 и ставит приложение в выбранный каталог."
    , repo = REPO);
}

fn install(args: &Args) -> Result<(), String> {
    let dir = args.dir.clone().unwrap_or_else(default_install_dir);
    println!("Установка ym-rs в {}…", dir.display());
    fs::create_dir_all(&dir).map_err(|e| format!("Не удалось создать каталог {}: {e}", dir.display()))?;

    let version = match http::get_text(
        LATEST_API,
        &[("User-Agent", "ym-rs-setup"), ("Accept", "application/vnd.github+json")],
        15000,
    ) {
        Ok((200, body)) => version_from_release_json(&body),
        _ => None,
    };
    match &version {
        Some(v) => println!("Версия: {v}"),
        None => println!("Версия: последняя"),
    }

    let tmp_dir = env::temp_dir().join("ym-rs-setup");
    fs::create_dir_all(&tmp_dir).map_err(|e| format!("Не удалось создать {}: {e}", tmp_dir.display()))?;
    let part = tmp_dir.join("ym-rs.exe.part");
    let _ = fs::remove_file(&part);

    http::download(
        APP_URL,
        &[("User-Agent", "ym-rs-setup"), ("Accept", "application/octet-stream")],
        &part,
        "ym-rs.exe",
        60000,
    )?;

    let (status, sums) = http::get_text(SUMS_URL, &[("User-Agent", "ym-rs-setup")], 20000)
        .map_err(|e| format!("Не удалось скачать SHA256SUMS.txt: {e}"))?;
    if status != 200 {
        let _ = fs::remove_file(&part);
        return Err(format!(
            "Не удалось скачать SHA256SUMS.txt (HTTP {status}). Проверьте интернет и повторите."
        ));
    }
    let expected = match parse_sums(&sums, "ym-rs.exe") {
        Some(v) => v,
        None => {
            let _ = fs::remove_file(&part);
            return Err("В SHA256SUMS.txt нет контрольной суммы для ym-rs.exe.".into());
        }
    };
    let bytes = fs::read(&part).map_err(|e| format!("Не удалось прочитать скачанный файл: {e}"))?;
    let actual = sha256::hex(&sha256::sha256(&bytes));
    if !actual.eq_ignore_ascii_case(&expected) {
        let _ = fs::remove_file(&part);
        return Err(
            "Контрольная сумма не совпала — скачивание повреждено или подменено. Повторите запуск."
                .into(),
        );
    }
    println!("SHA-256 проверен.");

    if let Err(e) = install_file(&dir, &part) {
        let _ = fs::remove_file(&part);
        return Err(e);
    }
    let _ = fs::remove_file(&part);

    // Копия установщика для удаления/переустановки.
    if let Ok(cur) = env::current_exe() {
        let dst = dir.join("ym-rs-setup.exe");
        let same = match (fs::canonicalize(&cur), fs::canonicalize(&dst)) {
            (Ok(a), Ok(b)) => a == b,
            _ => false,
        };
        if !same {
            let _ = fs::copy(&cur, &dst);
        }
    }

    if !args.no_shortcuts {
        create_shortcuts(&dir)?;
    }
    if !args.no_registry {
        let ver = version.as_deref().unwrap_or("0.1.0");
        let size = fs::metadata(dir.join("ym-rs.exe")).map(|m| m.len()).unwrap_or(0);
        write_uninstall_registry(&dir, ver, size)?;
        println!("Запись в «Установленных приложениях» создана.");
    }

    println!("Готово: ym-rs установлен в {}.", dir.display());
    if !args.no_launch && !args.silent {
        println!("Запускаем ym-rs…");
        Command::new(dir.join("ym-rs.exe"))
            .current_dir(&dir)
            .spawn()
            .map_err(|e| format!("Не удалось запустить ym-rs.exe: {e}"))?;
    }
    Ok(())
}

/// Closes only the ym-rs.exe process that belongs to this install directory.
fn terminate_installed_processes(dir: &Path) {
    let target = dir.join("ym-rs.exe");
    let target_s = target.to_string_lossy();
    unsafe {
        let snap = CreateToolhelp32Snapshot(2, 0);
        if snap.is_null() || snap as isize == -1 {
            return;
        }
        let mut entry: ProcessEntry32W = std::mem::zeroed();
        entry.dw_size = std::mem::size_of::<ProcessEntry32W>() as u32;
        if Process32FirstW(snap, &mut entry) != 0 {
            loop {
                let name_len = entry
                    .sz_exe_file
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(entry.sz_exe_file.len());
                let name = String::from_utf16_lossy(&entry.sz_exe_file[..name_len]);
                if name.eq_ignore_ascii_case("ym-rs.exe") {
                    let proc = OpenProcess(0x1001, 0, entry.th32_process_id);
                    if !proc.is_null() {
                        let mut buf = [0u16; 1024];
                        let mut len = buf.len() as u32;
                        if QueryFullProcessImageNameW(proc, 0, buf.as_mut_ptr(), &mut len) != 0 {
                            let path = String::from_utf16_lossy(&buf[..len as usize]);
                            if path.eq_ignore_ascii_case(&target_s) {
                                let _ = TerminateProcess(proc, 0);
                            }
                        }
                        CloseHandle(proc);
                    }
                }
                if Process32NextW(snap, &mut entry) == 0 {
                    break;
                }
            }
        }
        CloseHandle(snap);
    }
}

fn remove_dir_with_retries(dir: &Path) {
    for _ in 0..150 {
        if !dir.exists() {
            break;
        }
        let _ = fs::remove_dir_all(dir);
        if !dir.exists() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}

fn cleanup_removed_dir(dir: &Path) {
    remove_dir_with_retries(dir);
    // The helper lives in %TEMP%; schedule its own cleanup for next reboot.
    if let Ok(cur) = env::current_exe() {
        let w = wide(&cur.to_string_lossy());
        unsafe {
            let _ = MoveFileExW(w.as_ptr(), ptr::null(), 4); // MOVEFILE_DELAY_UNTIL_REBOOT
        }
    }
}

fn schedule_cleanup(dir: &Path) {
    let Ok(cur) = env::current_exe() else {
        return;
    };
    let tmp = env::temp_dir().join(format!("ym-rs-uninstall-{}.exe", std::process::id()));
    if fs::copy(&cur, &tmp).is_err() {
        return;
    }
    let _ = Command::new(&tmp)
        .arg("--cleanup-dir")
        .arg(dir)
        .arg("--silent")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW | DETACHED_PROCESS)
        .spawn();
}

fn uninstall(args: &Args) -> Result<(), String> {
    let dir = args.dir.clone().unwrap_or_else(default_install_dir);
    println!("Удаление ym-rs из {}…", dir.display());

    terminate_installed_processes(&dir);
    std::thread::sleep(std::time::Duration::from_millis(500));

    if !args.no_shortcuts {
        for p in [desktop_lnk(), startmenu_lnk()].into_iter().flatten() {
            if p.exists() {
                let _ = fs::remove_file(&p);
            }
        }
    }
    if !args.no_registry {
        delete_uninstall_registry();
    }

    if dir.exists() {
        let _ = fs::remove_file(dir.join("ym-rs.exe"));
        let _ = fs::remove_file(dir.join("ym-rs-setup.exe"));
        let _ = fs::remove_file(dir.join("ym-rs.exe.old"));
        if let Ok(rd) = fs::read_dir(&dir) {
            for e in rd.flatten() {
                let name = e.file_name().to_string_lossy().to_string();
                if name.starts_with("ym-rs.exe.old.") {
                    let _ = fs::remove_file(e.path());
                }
            }
        }
        // Если каталог уже пуст — удаляем сразу; иначе (запущенный установщик
        // из этого каталога) передаём удаление временной копии себя же.
        if fs::remove_dir(&dir).is_err() && dir.exists() {
            schedule_cleanup(&dir);
        }
    }
    println!("ym-rs удалён.");
    Ok(())
}

fn main() {
    unsafe {
        SetConsoleOutputCP(65001);
    }
    let raw: Vec<String> = env::args().skip(1).collect();
    let silent_hint = raw.iter().any(|a| a == "--silent");
    let args = match parse_args(raw) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("Ошибка: {e}");
            pause_if_needed(silent_hint);
            std::process::exit(1);
        }
    };
    if let Some(dir) = args.cleanup_dir.clone() {
        // Hidden helper started by `uninstall`: wait until the uninstaller
        // exits, remove the install directory, then delete the helper itself.
        cleanup_removed_dir(&dir);
        return;
    }
    if args.help {
        print_help();
        return;
    }
    let result = if args.uninstall {
        uninstall(&args)
    } else {
        install(&args)
    };
    match result {
        Ok(()) => {
            pause_if_needed(args.silent);
        }
        Err(e) => {
            eprintln!("Ошибка: {e}");
            pause_if_needed(args.silent);
            std::process::exit(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_args_handles_flags_and_dir() {
        let a = parse_args([
            "--uninstall".to_string(),
            "--dir".to_string(),
            "C:\\Temp\\ym test".to_string(),
            "--silent".to_string(),
            "--no-launch".to_string(),
            "--no-shortcuts".to_string(),
            "--no-registry".to_string(),
        ])
        .unwrap();
        assert!(a.uninstall && a.silent && a.no_launch && a.no_shortcuts && a.no_registry);
        assert_eq!(a.dir, Some(PathBuf::from("C:\\Temp\\ym test")));
        let b = parse_args(["--dir=C:\\x".to_string(), "--help".to_string()]).unwrap();
        assert!(b.help);
        assert_eq!(b.dir, Some(PathBuf::from("C:\\x")));
        let c = parse_args([
            "--cleanup-dir".to_string(),
            "C:\\Temp\\old".to_string(),
            "--silent".to_string(),
        ])
        .unwrap();
        assert_eq!(c.cleanup_dir, Some(PathBuf::from("C:\\Temp\\old")));
        let d = parse_args([
            "--cleanup-dir=C:\\Temp\\old2".to_string(),
            "--silent".to_string(),
        ])
        .unwrap();
        assert_eq!(d.cleanup_dir, Some(PathBuf::from("C:\\Temp\\old2")));
        assert!(parse_args(["--cleanup-dir".to_string()]).is_err());
        assert!(parse_args(["--cleanup-dir=".to_string()]).is_err());
        assert!(parse_args(["--nope".to_string()]).is_err());
        assert!(parse_args(["--dir".to_string()]).is_err());
    }

    #[test]
    fn create_shortcut_writes_lnk_file() {
        let dir = env::temp_dir().join(format!("ym-rs-shortcut-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let lnk = dir.join("Ярлык тест.lnk");
        create_shortcut(&lnk, &dir).unwrap();
        let meta = fs::metadata(&lnk).unwrap();
        assert!(meta.len() > 100, "shortcut is too small: {}", meta.len());
        let bytes = fs::read(&lnk).unwrap();
        // .lnk files start with the Shell Link header magic.
        assert_eq!(&bytes[..4], &[0x4C, 0x00, 0x00, 0x00]);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn remove_dir_with_retries_deletes_nested_tree() {
        let dir = env::temp_dir().join(format!("ym-rs-cleanup-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("sub")).unwrap();
        fs::write(dir.join("a.txt"), b"x").unwrap();
        fs::write(dir.join("sub").join("b.bin"), b"yy").unwrap();
        remove_dir_with_retries(&dir);
        assert!(!dir.exists());
    }

    #[test]
    fn parse_sums_variants() {
        let h = "BA7816BF8F01CFEA414140DE5DAE2223B00361A396177A9CB410FF61F20015AD";
        let text = format!("{h}  ym-rs.exe\n0123  other.exe\n");
        assert_eq!(parse_sums(&text, "ym-rs.exe").as_deref(), Some(h.to_ascii_lowercase().as_str()));
        let star = format!("{h} *ym-rs.exe\n");
        assert_eq!(parse_sums(&star, "ym-rs.exe").as_deref(), Some(h.to_ascii_lowercase().as_str()));
        let upper_name = format!("{h}  YM-RS.EXE\n");
        assert!(parse_sums(&upper_name, "ym-rs.exe").is_some());
        assert!(parse_sums(&text, "missing.exe").is_none());
        assert!(parse_sums(&format!("zz  ym-rs.exe"), "ym-rs.exe").is_none());
        assert!(parse_sums(&format!("{h}  ym-rs-setup.exe"), "ym-rs.exe").is_none());
    }

    #[test]
    fn version_from_release_json_works() {
        let json = r#"{"url":"https://api.github.com/x","tag_name": "v0.1.0","name":"ym-rs 0.1.0"}"#;
        assert_eq!(version_from_release_json(json).as_deref(), Some("0.1.0"));
        let compact = r#"{"tag_name":"v1.2.3"}"#;
        assert_eq!(version_from_release_json(compact).as_deref(), Some("1.2.3"));
        assert_eq!(version_from_release_json(r#"{"tag_name":"v2.0.0-beta"}"#).as_deref(), Some("2.0.0-beta"));
        assert!(version_from_release_json(r#"{"name":"x"}"#).is_none());
        assert!(version_from_release_json(r#"{"tag_name":""}"#).is_none());
        assert!(version_from_release_json(r#"{"tag_name":"v"}"#).is_none());
    }

    #[test]
    fn install_file_swaps_and_keeps_old() {
        let base = env::temp_dir().join(format!(
            "ym-rs-setup-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let dir = base.join("install");
        let src_dir = base.join("src");
        fs::create_dir_all(&src_dir).unwrap();
        let src = src_dir.join("download.exe");
        fs::write(src_dir.join("new.exe"), b"v2").unwrap();
        install_file(&dir, &src_dir.join("new.exe")).unwrap();
        assert_eq!(fs::read(dir.join("ym-rs.exe")).unwrap(), b"v2");
        assert!(!dir.join("ym-rs.exe.old").exists());

        fs::write(src_dir.join("new.exe"), b"v3").unwrap();
        install_file(&dir, &src_dir.join("new.exe")).unwrap();
        assert_eq!(fs::read(dir.join("ym-rs.exe")).unwrap(), b"v3");
        assert_eq!(fs::read(dir.join("ym-rs.exe.old")).unwrap(), b"v2");

        fs::write(src_dir.join("new.exe"), b"v4").unwrap();
        install_file(&dir, &src_dir.join("new.exe")).unwrap();
        assert_eq!(fs::read(dir.join("ym-rs.exe")).unwrap(), b"v4");
        assert_eq!(fs::read(dir.join("ym-rs.exe.old")).unwrap(), b"v3");

        fs::write(&src, b"bad").unwrap();
        let _ = fs::remove_file(&src);
        assert!(install_file(&dir, &src).is_err());
        assert_eq!(fs::read(dir.join("ym-rs.exe")).unwrap(), b"v4");
        let _ = fs::remove_dir_all(&base);
    }
}
