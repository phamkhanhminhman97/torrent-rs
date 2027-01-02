// SPDX-FileCopyrightText: 2026 The superseedr Contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The menu bar. The items that belong to torrent-rust only tell the page what was chosen.

use tauri::{
    AppHandle, Emitter, Wry,
    menu::{AboutMetadata, Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu},
};

use crate::{prefs::Words, window};

/// Items the page answers to, by the names in the contract.
const PAGE_ITEMS: [&str; 6] = ["add", "settings", "find", "toggle", "remove", "reveal"];

pub fn set(app: &AppHandle, words: Words) -> tauri::Result<()> {
    let say = |vi: &'static str, en: &'static str| words.pick(vi, en);
    let item =
        |id: &str, text: &str, keys: &str| MenuItem::with_id(app, id, text, true, Some(keys));
    let line = || PredefinedMenuItem::separator(app);
    let about = AboutMetadata {
        name: Some("torrent-rust".into()),
        version: Some(app.package_info().version.to_string()),
        copyright: Some("© 2026 The superseedr Contributors".into()),
        credits: Some(
            say(
                "Xây trên superseedr, phần mềm tự do theo giấy phép GPL-3.0-or-later. Không kèm bảo hành.",
                "Built on superseedr. Free software under GPL-3.0-or-later, with no warranty.",
            )
            .into(),
        ),
        ..AboutMetadata::default()
    };
    let own = Submenu::with_items(
        app,
        "torrent-rust",
        true,
        &[
            &PredefinedMenuItem::about(
                app,
                Some(say("Giới thiệu về torrent-rust", "About torrent-rust")),
                Some(about),
            )?,
            &line()?,
            &item("settings", say("Cài đặt…", "Settings…"), "Cmd+,")?,
            &line()?,
            &PredefinedMenuItem::services(app, Some(say("Dịch vụ", "Services")))?,
            &line()?,
            &PredefinedMenuItem::hide(app, Some(say("Ẩn torrent-rust", "Hide torrent-rust")))?,
            &PredefinedMenuItem::hide_others(app, Some(say("Ẩn các app khác", "Hide Others")))?,
            &PredefinedMenuItem::show_all(app, Some(say("Hiện tất cả", "Show All")))?,
            &line()?,
            &PredefinedMenuItem::quit(app, Some(say("Thoát torrent-rust", "Quit torrent-rust")))?,
        ],
    )?;
    let file = Submenu::with_items(
        app,
        say("Tệp", "File"),
        true,
        &[
            &item("add", say("Thêm torrent…", "Add Torrent…"), "Cmd+N")?,
            &line()?,
            &PredefinedMenuItem::close_window(app, Some(say("Đóng cửa sổ", "Close Window")))?,
        ],
    )?;
    let edit = Submenu::with_items(
        app,
        say("Sửa", "Edit"),
        true,
        &[
            &PredefinedMenuItem::undo(app, Some(say("Hoàn tác", "Undo")))?,
            &PredefinedMenuItem::redo(app, Some(say("Làm lại", "Redo")))?,
            &line()?,
            &PredefinedMenuItem::cut(app, Some(say("Cắt", "Cut")))?,
            &PredefinedMenuItem::copy(app, Some(say("Chép", "Copy")))?,
            &PredefinedMenuItem::paste(app, Some(say("Dán", "Paste")))?,
            &PredefinedMenuItem::select_all(app, Some(say("Chọn tất cả", "Select All")))?,
            &line()?,
            &item("find", say("Tìm", "Find"), "Cmd+F")?,
        ],
    )?;
    let torrent = Submenu::with_items(
        app,
        "Torrent",
        true,
        &[
            &item(
                "toggle",
                say("Tạm dừng hoặc tải tiếp", "Pause or Resume"),
                "Cmd+P",
            )?,
            &item("reveal", say("Mở trong Finder", "Show in Finder"), "Cmd+R")?,
            &line()?,
            &item("remove", say("Xoá…", "Remove…"), "Cmd+Backspace")?,
        ],
    )?;
    let windows = Submenu::with_items(
        app,
        say("Cửa sổ", "Window"),
        true,
        &[
            &PredefinedMenuItem::minimize(app, Some(say("Thu nhỏ", "Minimize")))?,
            &PredefinedMenuItem::maximize(app, Some(say("Phóng to", "Zoom")))?,
            &PredefinedMenuItem::fullscreen(app, Some(say("Toàn màn hình", "Full Screen")))?,
            &line()?,
            &PredefinedMenuItem::bring_all_to_front(
                app,
                Some(say("Đưa tất cả lên trước", "Bring All to Front")),
            )?,
        ],
    )?;
    app.set_menu(Menu::<Wry>::with_items(
        app,
        &[&own, &file, &edit, &torrent, &windows],
    )?)?;
    windows.set_as_windows_menu_for_nsapp()
}

pub fn on_event(app: &AppHandle, event: MenuEvent) {
    let id = event.id.as_ref();
    if PAGE_ITEMS.contains(&id) {
        window::show(app);
        let _ = app.emit("menu", id);
    }
}
