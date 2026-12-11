use std::path::PathBuf;

pub fn pick_save_backup(initial_name: &str) -> Option<PathBuf> {
    #[cfg(target_os = "windows")]
    {
        windows_pick(true, initial_name)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = initial_name;
        None
    }
}

pub fn pick_open_backup() -> Option<PathBuf> {
    #[cfg(target_os = "windows")]
    {
        windows_pick(false, "")
    }
    #[cfg(not(target_os = "windows"))]
    {
        None
    }
}

#[cfg(target_os = "windows")]
fn windows_pick(save: bool, initial_name: &str) -> Option<PathBuf> {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::UI::Controls::Dialogs::{
        GetOpenFileNameW, GetSaveFileNameW, OFN_EXPLORER, OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR,
        OFN_OVERWRITEPROMPT, OFN_PATHMUSTEXIST, OPENFILENAMEW,
    };

    let filter: Vec<u16> =
        "Şifreli Yedek (*.aio.json;*.json)\0*.aio.json;*.json\0Tüm Dosyalar (*.*)\0*.*\0\0"
            .encode_utf16()
            .collect();
    let title: Vec<u16> = if save {
        "Yedek dosyasını kaydet\0"
    } else {
        "Yedek dosyasını seç\0"
    }
    .encode_utf16()
    .collect();
    let def_ext: Vec<u16> = "json\0".encode_utf16().collect();

    let mut buffer = vec![0u16; 4096];
    let initial: Vec<u16> = initial_name.encode_utf16().collect();
    let copy_len = initial.len().min(buffer.len() - 1);
    buffer[..copy_len].copy_from_slice(&initial[..copy_len]);

    let mut ofn: OPENFILENAMEW = unsafe { std::mem::zeroed() };
    ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
    ofn.lpstrFilter = filter.as_ptr();
    ofn.nFilterIndex = 1;
    ofn.lpstrFile = buffer.as_mut_ptr();
    ofn.nMaxFile = buffer.len() as u32;
    ofn.lpstrTitle = title.as_ptr();
    ofn.lpstrDefExt = def_ext.as_ptr();
    ofn.Flags = if save {
        OFN_EXPLORER | OFN_PATHMUSTEXIST | OFN_OVERWRITEPROMPT | OFN_NOCHANGEDIR
    } else {
        OFN_EXPLORER | OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR
    };

    let ok = unsafe {
        if save {
            GetSaveFileNameW(&mut ofn)
        } else {
            GetOpenFileNameW(&mut ofn)
        }
    };
    if ok == 0 {
        return None;
    }
    let end = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
    if end == 0 {
        return None;
    }
    Some(PathBuf::from(OsString::from_wide(&buffer[..end])))
}
